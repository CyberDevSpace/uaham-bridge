//! The window: what the bridge is listening to, what went to the site, the
//! settings, and how to set the loggers up.

use crate::config::{Config, Problem, RESEND_SLOTS};
use crate::engine::{
    ApplyResult, BindError, Command, Entry, Event, Input, ListenerStatus, Outcome, Part, Shared,
    State, VERSION,
};
use crate::i18n::{Lang, uk_plural};
use crate::update::{Blocked, Status as UpdateStatus};
use eframe::egui::{self, Color32, RichText};
use egui_extras::{Column, TableBuilder};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const GREEN: Color32 = Color32::from_rgb(0x2e, 0xa0, 0x4f);
const AMBER: Color32 = Color32::from_rgb(0xd9, 0x9a, 0x06);
const RED: Color32 = Color32::from_rgb(0xd6, 0x45, 0x45);
const GREY: Color32 = Color32::from_rgb(0x8a, 0x8f, 0x98);
const SITE_BRIDGE_PAGE: &str = "uahamaward.com/account/bridge";

/// Run once the window exists; returns whether it made a tray.
pub type OnStart = Box<dyn FnOnce(&egui::Context) -> bool>;

/// What the program around the window decides.
pub struct Controls {
    /// «Quit»: the bridge stops.
    pub quit: Arc<dyn Fn() + Send + Sync>,
    /// Whether a tray icon exists, so that a closed window is not a stopped bridge.
    pub tray: bool,
    /// Where the window's context is kept while it is open, for the tray to reach.
    pub context: Arc<Mutex<Option<egui::Context>>>,
    /// Run once the window exists, on the main thread; returns whether it made a tray.
    pub on_start: Option<OnStart>,
    /// On macOS a closed window is hidden rather than closed: the tray lives in
    /// the same run loop as the window.
    pub hide_instead_of_close: Option<Arc<dyn Fn() + Send + Sync>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Status,
    Journal,
    Settings,
    Help,
}

struct BridgeWindow {
    shared: Arc<Shared>,
    controls: Controls,
    tab: Tab,
    draft: Config,
    editing: bool,
    asking_to_quit: bool,
    show_events: bool,
    show_notes: bool,
    logo: egui::TextureHandle,
}

/// Shows the window until it is closed.
pub fn open(shared: &Arc<Shared>, controls: Controls) -> Result<(), String> {
    let lang = Lang::resolve(shared.state().config.language.as_deref());
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("UaHam Bridge")
        .with_app_id("uaham-bridge")
        .with_inner_size([820.0, 600.0])
        .with_min_inner_size([640.0, 440.0]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-256.png")) {
        viewport = viewport.with_icon(Arc::new(icon));
    }
    let _ = lang;

    let mut controls = Some(controls);
    let mut result = Ok(());
    // The graphics interface wgpu picks first (Direct3D 12 on Windows, with its
    // software renderer where there is no graphics card), then Vulkan, then
    // OpenGL: a remote desktop or a virtual machine has one of them.
    for backends in [
        None,
        Some(egui_wgpu::wgpu::Backends::VULKAN),
        Some(egui_wgpu::wgpu::Backends::GL),
    ] {
        let mut setup = egui_wgpu::WgpuSetupCreateNew::default();
        if let Some(backends) = backends {
            setup.instance_descriptor.backends = backends;
        }
        let mut options = eframe::NativeOptions {
            viewport: viewport.clone(),
            centered: true,
            run_and_return: true,
            ..Default::default()
        };
        options.wgpu_options.wgpu_setup = egui_wgpu::WgpuSetup::CreateNew(setup);
        let mut opened = false;
        result = eframe::run_native(
            "uaham-bridge",
            options,
            Box::new(|creation| {
                opened = true;
                let controls = controls.take().expect("the window opens once per call");
                Ok(Box::new(BridgeWindow::new(
                    &creation.egui_ctx,
                    shared.clone(),
                    controls,
                )))
            }),
        )
        .map_err(|e| e.to_string());
        if result.is_ok() || opened {
            break;
        }
    }
    result
}

impl BridgeWindow {
    fn new(ctx: &egui::Context, shared: Arc<Shared>, mut controls: Controls) -> Self {
        if let Some(start) = controls.on_start.take() {
            controls.tray = start(ctx);
        }
        *controls.context.lock().unwrap() = Some(ctx.clone());
        let repaint = ctx.clone();
        shared.on_change(move || repaint.request_repaint());

        let logo = {
            let image = image::load_from_memory(include_bytes!("../assets/icon-128.png"))
                .expect("png")
                .into_rgba8();
            let size = [image.width() as usize, image.height() as usize];
            let pixels = egui::ColorImage::from_rgba_unmultiplied(size, &image.into_raw());
            ctx.load_texture("logo", pixels, egui::TextureOptions::LINEAR)
        };
        let draft = shared.state().config.clone();
        Self {
            shared,
            controls,
            tab: Tab::Status,
            draft,
            editing: false,
            asking_to_quit: false,
            show_events: false,
            show_notes: false,
            logo,
        }
    }
}

impl Drop for BridgeWindow {
    fn drop(&mut self) {
        *self.controls.context.lock().unwrap() = None;
    }
}

impl eframe::App for BridgeWindow {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(hide) = &self.controls.hide_instead_of_close
            && self.controls.tray
            && ctx.input(|i| i.viewport().close_requested())
            && self.shared.state().config.close_to_tray
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            hide();
        }
        // The «N seconds ago» figures move on their own.
        ctx.request_repaint_after(std::time::Duration::from_secs(1));

        let shared = self.shared.clone();
        let state = shared.state();
        let lang = Lang::resolve(state.config.language.as_deref());
        if !self.editing {
            self.draft = state.config.clone();
        }

        let mut commands = Vec::new();
        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.add_space(6.0);
            self.header(ui, lang, &state, &mut commands);
            update_banner(ui, lang, &state, &mut commands, &mut self.show_notes);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                for (tab, label) in [
                    (Tab::Status, lang.t("Стан", "Status")),
                    (Tab::Journal, lang.t("Журнал", "Journal")),
                    (Tab::Settings, lang.t("Налаштування", "Settings")),
                    (Tab::Help, lang.t("Довідка", "Help")),
                ] {
                    ui.selectable_value(&mut self.tab, tab, RichText::new(label).size(15.0));
                }
            });
            ui.add_space(4.0);
        });
        egui::CentralPanel::default().show(ctx, |ui| match self.tab {
            Tab::Status => {
                egui::ScrollArea::vertical().show(ui, |ui| status_tab(ui, lang, &state));
            }
            Tab::Journal => journal_tab(ui, lang, &state, &mut self.show_events, &mut commands),
            Tab::Settings => {
                egui::ScrollArea::vertical()
                    .show(ui, |ui| self.settings_tab(ui, lang, &state, &mut commands));
            }
            Tab::Help => {
                egui::ScrollArea::vertical().show(ui, |ui| help_tab(ui, lang));
            }
        });
        let pages = state.pages;
        drop(state);

        if self.asking_to_quit {
            let modal = egui::Modal::new(egui::Id::new("quit")).show(ctx, |ui| {
                ui.set_max_width(380.0);
                ui.heading(lang.t("Завершити роботу моста?", "Quit the bridge?"));
                ui.add_space(6.0);
                ui.label(if pages > 0 {
                    lang.t(
                        "Зв'язки з WSJT-X і N1MM+ перестануть надходити на сайт, доки міст знову не запустять.",
                        "Contacts from WSJT-X and N1MM+ will stop reaching the site until the bridge is started again.",
                    )
                } else {
                    lang.t("Міст перестане приймати зв'язки.", "The bridge will stop receiving contacts.")
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button(RichText::new(lang.t("Завершити", "Quit")).color(RED)).clicked() {
                        (self.controls.quit)();
                    }
                    if ui.button(lang.t("Скасувати", "Cancel")).clicked() {
                        self.asking_to_quit = false;
                    }
                });
            });
            if modal.should_close() {
                self.asking_to_quit = false;
            }
        }

        for command in commands {
            if matches!(command, Command::Apply(_)) {
                self.editing = false;
            }
            self.shared.send(command);
        }
    }
}

impl BridgeWindow {
    fn header(
        &mut self,
        ui: &mut egui::Ui,
        lang: Lang,
        state: &State,
        commands: &mut Vec<Command>,
    ) {
        ui.horizontal(|ui| {
            ui.add(egui::Image::new(&self.logo).fit_to_exact_size(egui::vec2(34.0, 34.0)));
            ui.vertical(|ui| {
                ui.label(RichText::new("UaHam Bridge").size(20.0).strong());
                ui.label(
                    RichText::new(format!(
                        "{} · {VERSION}",
                        lang.t("WSJT-X і N1MM+ до uahamaward.com", "WSJT-X and N1MM+ to uahamaward.com")
                    ))
                    .small()
                    .color(GREY),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let quit = ui.button(RichText::new(lang.t("Завершити роботу", "Quit")));
                let hint = if self.controls.tray {
                    lang.t(
                        "Закрите вікно ховається в трей, а міст працює далі. Ця кнопка зупиняє міст.",
                        "A closed window hides in the tray and the bridge keeps running. This button stops it.",
                    )
                } else {
                    lang.t("Зупиняє міст.", "Stops the bridge.")
                };
                if quit.on_hover_text(hint).clicked() {
                    self.asking_to_quit = true;
                }
                ui.add_space(8.0);
                let mut chosen = state.config.language.clone();
                egui::ComboBox::from_id_salt("lang")
                    .selected_text(match chosen.as_deref() {
                        Some("en") => "English",
                        Some("uk") => "Українська",
                        _ => lang.t("Мова системи", "System language"),
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut chosen, Some("uk".to_string()), "Українська");
                        ui.selectable_value(&mut chosen, Some("en".to_string()), "English");
                        ui.selectable_value(&mut chosen, None, lang.t("Мова системи", "System language"));
                    });
                if chosen != state.config.language {
                    commands.push(Command::Apply(Config { language: chosen, ..state.config.clone() }));
                }
            });
        });
    }

    fn settings_tab(
        &mut self,
        ui: &mut egui::Ui,
        lang: Lang,
        state: &State,
        commands: &mut Vec<Command>,
    ) {
        let before = self.draft.clone();
        let d = &mut self.draft;
        ui.add_space(4.0);

        section(ui, "WSJT-X / JTDX / WSJT-Z", |ui| {
            ui.horizontal(|ui| {
                ui.checkbox(
                    &mut d.wsjtx_enabled,
                    lang.t("Приймати зв'язки", "Receive contacts"),
                );
                ui.add_space(16.0);
                ui.label(lang.t("UDP-порт", "UDP port"));
                ui.add_enabled(
                    d.wsjtx_enabled,
                    egui::DragValue::new(&mut d.udp_port).range(0..=65535),
                );
            });
            hint(
                ui,
                lang.t(
                    "У WSJT-X: File > Settings > Reporting > UDP Server: 127.0.0.1 і це саме число (зазвичай 2237).",
                    "In WSJT-X: File > Settings > Reporting > UDP Server: 127.0.0.1 and this number (usually 2237).",
                ),
            );
        });

        section(ui, "N1MM+ Logger", |ui| {
            ui.horizontal(|ui| {
                ui.checkbox(
                    &mut d.n1mm_enabled,
                    lang.t("Приймати зв'язки", "Receive contacts"),
                );
                ui.add_space(16.0);
                ui.label(lang.t("UDP-порт", "UDP port"));
                ui.add_enabled(
                    d.n1mm_enabled,
                    egui::DragValue::new(&mut d.n1mm_port).range(0..=65535),
                );
            });
            hint(
                ui,
                lang.t(
                    "У N1MM+: Config > Configure Ports, Mode Control, Winkey, etc… > Broadcast Data > галочка Contacts, адреса 127.0.0.1:12060.",
                    "In N1MM+: Config > Configure Ports, Mode Control, Winkey, etc… > Broadcast Data > tick Contacts, address 127.0.0.1:12060.",
                ),
            );
        });

        section(
            ui,
            lang.t("Інший комп'ютер", "Another computer"),
            |ui| {
                ui.checkbox(
                    &mut d.accept_network,
                    lang.t(
                        "Приймати пакети з інших комп'ютерів мережі",
                        "Accept packets from other computers on the network",
                    ),
                );
                hint(
                ui,
                lang.t(
                    "Лише якщо WSJT-X чи N1MM+ працює на іншому комп'ютері: там замість 127.0.0.1 вкажіть адресу цього, а Windows спитає дозволу брандмауера. Без галочки міст чує лише програми цього комп'ютера, і ніхто в мережі не підкине в лог чужих зв'язків.",
                    "Only if WSJT-X or N1MM+ runs on another computer: give it this computer's address instead of 127.0.0.1, and Windows will ask for a firewall permission. Unticked, the bridge hears only this computer's programs, and nobody on the network can slip contacts into the log.",
                ),
            );
            },
        );

        section(
            ui,
            lang.t("Сторінка лога на сайті", "The log page on the site"),
            |ui| {
                ui.horizontal(|ui| {
                    ui.label(lang.t("Порт", "Port"));
                    ui.add(egui::DragValue::new(&mut d.ws_port).range(0..=65535));
                });
                hint(
                ui,
                lang.t(
                    "Змінюйте, лише якщо 8080 зайнятий. На сайті тоді натисніть олівець біля кнопки «Підключити WSJT-X» і введіть це число.",
                    "Change it only if 8080 is taken. Then press the pencil next to «Connect WSJT-X» on the site and enter this number.",
                ),
            );
            },
        );

        section(
            ui,
            lang.t("Пересилання пакетів WSJT-X", "Forwarding WSJT-X packets"),
            |ui| {
                hint(
                ui,
                lang.t(
                    "WSJT-X шле пакети лише на одну адресу. Щоб JTAlert чи GridTracker працювали разом із мостом, міст повторює кожен пакет на ці порти без змін.",
                    "WSJT-X sends to one address only. For JTAlert or GridTracker to run alongside, the bridge repeats every packet to these ports unchanged.",
                ),
            );
                for i in 0..RESEND_SLOTS {
                    let target = &mut d.resend[i];
                    let figures = state.resend[i];
                    ui.horizontal(|ui| {
                        ui.checkbox(
                            &mut target.enabled,
                            format!("{} {}", lang.t("Порт", "Port"), i + 1),
                        );
                        ui.add_enabled(
                            target.enabled,
                            egui::DragValue::new(&mut target.port).range(0..=65535),
                        );
                        if target.enabled && (figures.sent > 0 || figures.errors > 0) {
                            ui.label(
                                RichText::new(format!(
                                    "{} {} · {} {}",
                                    lang.t("надіслано", "sent"),
                                    figures.sent,
                                    lang.t("помилок", "errors"),
                                    figures.errors
                                ))
                                .small()
                                .color(if figures.errors > 0 { AMBER } else { GREY }),
                            );
                        }
                    });
                }
            },
        );

        section(ui, lang.t("Програма", "Program"), |ui| {
            if self.controls.tray {
                ui.checkbox(
                    &mut d.close_to_tray,
                    lang.t(
                        "Закрите вікно ховати в трей, міст працює далі",
                        "Closing the window hides it in the tray; the bridge keeps running",
                    ),
                );
            }
            ui.horizontal(|ui| {
                ui.checkbox(
                    &mut d.check_updates,
                    lang.t(
                        "Перевіряти оновлення раз на добу",
                        "Check for updates once a day",
                    ),
                );
                if ui.button(lang.t("Перевірити зараз", "Check now")).clicked() {
                    commands.push(Command::CheckUpdate);
                }
            });
            hint(
                ui,
                &format!(
                    "{}: {}",
                    lang.t("Файл налаштувань", "Settings file"),
                    state.config_path.display()
                ),
            );
        });

        if *d != before {
            self.editing = true;
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let save = ui.add_enabled(
                self.editing,
                egui::Button::new(RichText::new(lang.t("Зберегти", "Save")).strong()),
            );
            if save.clicked() {
                commands.push(Command::Apply(self.draft.clone()));
            }
            if ui
                .add_enabled(
                    self.editing,
                    egui::Button::new(lang.t("Скасувати зміни", "Discard changes")),
                )
                .clicked()
            {
                self.editing = false;
            }
        });
        if let Some(result) = &state.apply_result {
            ui.add_space(4.0);
            let (text, color) = apply_message(lang, result);
            ui.label(RichText::new(text).color(color));
        }
    }
}

fn section(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::group(ui.style())
        .inner_margin(10.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).strong().size(15.0));
            ui.add_space(4.0);
            body(ui);
        });
    ui.add_space(8.0);
}

fn hint(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).small().color(GREY));
}

/// A label in a column of fixed width, aligned left.
fn cell(ui: &mut egui::Ui, width: f32, text: RichText) {
    ui.allocate_ui_with_layout(
        egui::vec2(width, 18.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_width(width);
            ui.label(text);
        },
    );
}

fn dot(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 6.0, color);
}

fn ago(lang: Lang, at: Instant) -> String {
    let s = at.elapsed().as_secs();
    match s {
        0..=4 => lang.t("щойно", "just now").to_string(),
        5..=59 => format!("{s} {}", lang.t("с тому", "s ago")),
        60..=3599 => format!("{} {}", s / 60, lang.t("хв тому", "min ago")),
        _ => format!("{} {}", s / 3600, lang.t("год тому", "h ago")),
    }
}

fn bind_error(lang: Lang, error: &BindError) -> String {
    match error {
        BindError::InUse => lang
            .t(
                "порт зайнятий іншою програмою",
                "the port is taken by another program",
            )
            .to_string(),
        BindError::Denied => lang
            .t(
                "порт тримає інша програма або закрила система",
                "the port is held by another program or closed by the system",
            )
            .to_string(),
        BindError::Other(e) => e.clone(),
    }
}

/// One row of «where contacts come from».
fn listener_row(ui: &mut egui::Ui, lang: Lang, name: &str, input: Input, l: &ListenerStatus) {
    let (color, text) = if !l.enabled {
        (GREY, lang.t("вимкнено", "off").to_string())
    } else if let Some(error) = &l.error {
        (RED, bind_error(lang, error))
    } else if let Some(at) = l.last_packet {
        let who = if l.peer.is_empty() {
            String::new()
        } else {
            format!("{} · ", l.peer)
        };
        let fresh = at.elapsed().as_secs() < 60 || input == Input::N1mm;
        (
            if fresh { GREEN } else { AMBER },
            format!(
                "{who}{} {} · {} {}",
                lang.t("останній пакет", "last packet"),
                ago(lang, at),
                lang.t("зв'язків", "contacts"),
                l.contacts
            ),
        )
    } else {
        match input {
            Input::Wsjtx => (
                AMBER,
                lang.t(
                    "слухаю, але пакетів ще не було — WSJT-X запущений і налаштований?",
                    "listening, no packets yet — is WSJT-X running and set up?",
                )
                .to_string(),
            ),
            Input::N1mm => (
                GREEN,
                lang.t(
                    "слухаю; N1MM+ шле пакет, лише коли записує зв'язок",
                    "listening; N1MM+ sends a packet only when it logs a contact",
                )
                .to_string(),
            ),
        }
    };
    ui.horizontal(|ui| {
        dot(ui, color);
        cell(ui, 190.0, RichText::new(name).strong());
        let port = match l.bound {
            Some(p) => format!("UDP {p}"),
            None if l.enabled => format!("UDP {}", l.port),
            None => "—".to_string(),
        };
        cell(ui, 80.0, RichText::new(port).monospace());
        status_text(ui, text, color);
    });
    if input == Input::Wsjtx && l.enabled && l.error == Some(BindError::InUse) {
        ui.label(
            RichText::new(lang.t(
                "Найчастіше це N1MM+, JTAlert, GridTracker або друга копія мосту. Якщо WSJT-X у вас працює через N1MM+, вимкніть цей приймач у налаштуваннях — зв'язки прийдуть від N1MM+.",
                "Usually N1MM+, JTAlert, GridTracker or a second copy of the bridge. If WSJT-X runs through N1MM+, switch this off in the settings: the contacts come from N1MM+.",
            ))
            .small()
            .color(GREY),
        );
    }
    if input == Input::N1mm && l.enabled && l.error == Some(BindError::InUse) {
        ui.label(
            RichText::new(lang.t(
                "Часто цей порт тримає сам N1MM+. Поставте тут інший, наприклад 12061, у вкладці «Налаштування», і той самий у N1MM+: Config > Configure Ports, Mode Control, Winkey, etc… > Broadcast Data > Contacts > 127.0.0.1:12061.",
                "N1MM+ itself often holds this port. Set another one in the Settings tab, say 12061, and the same in N1MM+: Config > Configure Ports, Mode Control, Winkey, etc… > Broadcast Data > Contacts > 127.0.0.1:12061.",
            ))
            .small()
            .color(GREY),
        );
    }
}

/// The state of a row: wraps within the window rather than running past its edge.
fn status_text(ui: &mut egui::Ui, text: String, color: Color32) {
    ui.add(egui::Label::new(RichText::new(text).color(color)).wrap());
}

fn status_tab(ui: &mut egui::Ui, lang: Lang, state: &State) {
    ui.add_space(4.0);
    section(
        ui,
        lang.t("Звідки беру зв'язки", "Where contacts come from"),
        |ui| {
            listener_row(
                ui,
                lang,
                "WSJT-X / JTDX / WSJT-Z",
                Input::Wsjtx,
                &state.wsjtx,
            );
            ui.add_space(2.0);
            listener_row(ui, lang, "N1MM+ Logger", Input::N1mm, &state.n1mm);
        },
    );

    section(
        ui,
        lang.t("Куди передаю", "Where they go"),
        |ui| {
            let (color, text) = match (state.web_port, &state.web_error, state.pages) {
            (None, Some(e), _) => (RED, bind_error(lang, e)),
            (None, None, _) => (GREY, lang.t("запускаюсь…", "starting…").to_string()),
            (Some(_), _, 0) => (
                AMBER,
                lang.t(
                    "жодної сторінки — відкрийте на сайті лог нагороди й натисніть «Підключити WSJT-X»",
                    "no page — open the award's log on the site and press «Connect WSJT-X»",
                )
                .to_string(),
            ),
            (Some(_), _, n) => (
                GREEN,
                match lang {
                    Lang::Uk => format!("підключено {n} {}", uk_plural(n as u64, "сторінку", "сторінки", "сторінок")),
                    Lang::En => format!("{n} page{} connected", if n == 1 { "" } else { "s" }),
                },
            ),
        };
            ui.horizontal(|ui| {
                dot(ui, color);
                cell(
                    ui,
                    190.0,
                    RichText::new(lang.t("Лог нагороди на сайті", "The award log on the site"))
                        .strong(),
                );
                let port = state.web_port.map_or("—".to_string(), |p| {
                    format!("{} {p}", lang.t("порт", "port"))
                });
                cell(ui, 80.0, RichText::new(port).monospace());
                status_text(ui, text, color);
            });
            hint(
            ui,
            lang.t(
                "Міст передає зв'язки відкритій сторінці лога, а вона записує їх на сайт. Поки сторінка закрита, зв'язки нікуди не йдуть.",
                "The bridge hands contacts to the open log page, which saves them on the site. While no page is open, contacts go nowhere.",
            ),
        );
        },
    );

    section(ui, lang.t("Від запуску", "Since start"), |ui| {
        let t = &state.totals;
        egui::Grid::new("totals")
            .num_columns(6)
            .spacing([22.0, 4.0])
            .show(ui, |ui| {
                let cells = [
                    (lang.t("Отримано", "Received"), t.received, None),
                    (
                        lang.t("Передано на сайт", "Sent to the site"),
                        t.handed,
                        None,
                    ),
                    (lang.t("Записано", "Saved"), t.saved, Some(GREEN)),
                    (
                        lang.t("Уже були в лозі", "Already logged"),
                        t.duplicates,
                        None,
                    ),
                    (lang.t("Відмовлено", "Refused"), t.failed, Some(RED)),
                    (lang.t("Не передано", "Not sent"), t.unsent, Some(AMBER)),
                ];
                for (label, _, _) in cells {
                    ui.label(RichText::new(label).small().color(GREY));
                }
                ui.end_row();
                for (_, value, color) in cells {
                    let mut text = RichText::new(value.to_string()).size(24.0).strong();
                    if let Some(c) = color.filter(|_| value > 0) {
                        text = text.color(c);
                    }
                    ui.label(text);
                }
                ui.end_row();
            });
        if let Some(last) = state.last_qso() {
            ui.add_space(6.0);
            let q = &last.qso;
            ui.label(format!(
                "{}: {} · {} · {} · {} UTC · {}",
                lang.t("Останній", "Last"),
                q.worked_callsign,
                q.band,
                q.mode,
                q.worked_at.get(11..16).unwrap_or(""),
                last.source.label()
            ));
        }
    });
}

fn outcome_text(lang: Lang, outcome: &Outcome) -> (String, Color32) {
    match outcome {
        Outcome::Unsent => (
            lang.t(
                "не передано: сторінку лога не відкрито",
                "not sent: no log page open",
            )
            .into(),
            RED,
        ),
        Outcome::Handed => (
            lang.t("передано на сторінку", "handed to the page").into(),
            GREY,
        ),
        Outcome::Saved => (lang.t("записано ✔", "saved ✔").into(), GREEN),
        Outcome::Duplicate => (lang.t("уже був у лозі", "already in the log").into(), GREY),
        Outcome::Failed(why) if why.is_empty() => {
            (lang.t("сайт відмовив", "refused by the site").into(), RED)
        }
        Outcome::Failed(why) => (format!("{}: {why}", lang.t("відмовлено", "refused")), RED),
    }
}

fn event_text(lang: Lang, event: &Event) -> String {
    match event {
        Event::Started => format!("{} {VERSION}", lang.t("Міст запущено,", "Bridge started,")),
        Event::PageConnected => lang
            .t("Сторінка лога підключилася", "A log page connected")
            .into(),
        Event::PageDisconnected => lang
            .t("Сторінка лога відключилася", "A log page disconnected")
            .into(),
        Event::N1mmChanged {
            call,
            deleted: false,
        } => format!(
            "{} {call}. {}",
            lang.t(
                "У N1MM+ змінено зв'язок з",
                "In N1MM+ a contact was changed:"
            ),
            lang.t(
                "Сайт цього не бачить — виправте в лозі нагороди.",
                "The site does not see it: fix it in the award log."
            )
        ),
        Event::N1mmChanged {
            call,
            deleted: true,
        } => format!(
            "{} {call}. {}",
            lang.t(
                "У N1MM+ видалено зв'язок з",
                "In N1MM+ a contact was deleted:"
            ),
            lang.t("На сайті він лишився.", "It stays on the site.")
        ),
        Event::Unreadable(Input::Wsjtx) => lang
            .t(
                "Пакет на порт WSJT-X не вдалося прочитати",
                "A packet on the WSJT-X port could not be read",
            )
            .into(),
        Event::Unreadable(Input::N1mm) => lang
            .t(
                "Пакет від N1MM+ не вдалося прочитати",
                "A packet from N1MM+ could not be read",
            )
            .into(),
        Event::WebPortMoved { from, to } => format!(
            "{} {from} {} {to}",
            lang.t("Порт для сайту змінено з", "The site's port moved from"),
            lang.t("на", "to")
        ),
    }
}

fn journal_tab(
    ui: &mut egui::Ui,
    lang: Lang,
    state: &State,
    show_events: &mut bool,
    commands: &mut Vec<Command>,
) {
    let rows: Vec<&Entry> = state
        .journal
        .iter()
        .rev()
        .filter(|e| {
            *show_events
                || matches!(e, Entry::Qso(_))
                || matches!(
                    e,
                    Entry::Event {
                        event: Event::N1mmChanged { .. },
                        ..
                    }
                )
        })
        .collect();
    ui.horizontal(|ui| {
        let n = state.totals.received;
        ui.label(match lang {
            Lang::Uk => format!(
                "{n} {} від запуску",
                uk_plural(n, "зв'язок", "зв'язки", "зв'язків")
            ),
            Lang::En => format!("{n} contact{} since start", if n == 1 { "" } else { "s" }),
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button(lang.t("Очистити", "Clear")).clicked() {
                commands.push(Command::ClearJournal);
            }
            ui.checkbox(show_events, lang.t("Показувати події", "Show events"));
        });
    });
    ui.add_space(4.0);
    if rows.is_empty() {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(lang.t("Зв'язків ще не було.", "No contacts yet.")).color(GREY));
            ui.label(
                RichText::new(lang.t(
                    "Щойно WSJT-X чи N1MM+ запише зв'язок, він з'явиться тут разом із тим, що відповів сайт.",
                    "As soon as WSJT-X or N1MM+ logs a contact, it appears here with what the site answered.",
                ))
                .small()
                .color(GREY),
            );
        });
        return;
    }
    TableBuilder::new(ui)
        .striped(true)
        .resizable(true)
        .column(Column::exact(64.0))
        .column(Column::initial(90.0).at_least(70.0))
        .column(Column::exact(48.0))
        .column(Column::exact(46.0))
        .column(Column::initial(80.0))
        .column(Column::initial(70.0))
        .column(Column::exact(56.0))
        .column(Column::remainder().at_least(160.0))
        .header(20.0, |mut header| {
            for title in [
                lang.t("Час", "Time"),
                lang.t("Позивний", "Callsign"),
                lang.t("Діап.", "Band"),
                lang.t("Вид", "Mode"),
                lang.t("кГц", "kHz"),
                "RST",
                lang.t("Звідки", "From"),
                lang.t("Що з ним", "Outcome"),
            ] {
                header.col(|ui| {
                    ui.label(RichText::new(title).small().strong());
                });
            }
        })
        .body(|body| {
            body.rows(20.0, rows.len(), |mut row| {
                match rows[row.index()] {
                    Entry::Qso(e) => {
                        let q = &e.qso;
                        let (outcome, color) = outcome_text(lang, &e.outcome);
                        let cells = [
                            e.at.format("%H:%M:%S").to_string(),
                            q.worked_callsign.clone(),
                            q.band.clone(),
                            q.mode.clone(),
                            q.frequency.clone(),
                            format!("{}/{}", q.rst_sent, q.rst_recv),
                            e.source.label().to_string(),
                        ];
                        for (i, cell) in cells.into_iter().enumerate() {
                            row.col(|ui| {
                                let text = RichText::new(cell);
                                ui.label(if i == 1 { text.strong().monospace() } else { text });
                            });
                        }
                        row.col(|ui| {
                            // One line per row: a long refusal is cut, and read in full on hover.
                            let hover = match &e.outcome {
                                Outcome::Handed => lang
                                    .t(
                                        "Сторінка не сказала, що відповів сайт. Оновіть сторінку лога, щоб бачити це.",
                                        "The page did not say what the site answered. Reload the log page to see it.",
                                    )
                                    .to_string(),
                                _ => outcome.clone(),
                            };
                            ui.add(egui::Label::new(RichText::new(outcome).color(color)).truncate())
                                .on_hover_text(hover);
                        });
                    }
                    Entry::Event { at, event } => {
                        row.col(|ui| {
                            ui.label(RichText::new(at.format("%H:%M:%S").to_string()).color(GREY));
                        });
                        for _ in 0..6 {
                            row.col(|_| {});
                        }
                        row.col(|ui| {
                            let text = event_text(lang, event);
                            ui.add(egui::Label::new(RichText::new(&text).italics().color(GREY)).truncate())
                                .on_hover_text(text);
                        });
                    }
                }
            });
        });
}

fn update_banner(
    ui: &mut egui::Ui,
    lang: Lang,
    state: &State,
    commands: &mut Vec<Command>,
    show_notes: &mut bool,
) {
    let frame = |ui: &mut egui::Ui, color: Color32, body: &mut dyn FnMut(&mut egui::Ui)| {
        ui.add_space(6.0);
        egui::Frame::new()
            .fill(color.gamma_multiply(0.15))
            .stroke(egui::Stroke::new(1.0_f32, color))
            .corner_radius(6.0)
            .inner_margin(8.0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                body(ui);
            });
    };
    match &state.update {
        UpdateStatus::Available(a) => frame(ui, GREEN, &mut |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{} {} ({} {VERSION})",
                        lang.t("Доступна версія", "Version"),
                        a.version,
                        lang.t("у вас", "you have")
                    ))
                    .strong(),
                );
                let button = egui::Button::new(
                    RichText::new(lang.t("Оновити", "Update"))
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(GREEN);
                if a.blocked.is_none() && ui.add(button).clicked() {
                    commands.push(Command::InstallUpdate);
                }
                let notes = lang.t(&a.notes.uk, &a.notes.en);
                if !notes.is_empty() {
                    ui.toggle_value(show_notes, lang.t("Що нового", "What's new"));
                }
            });
            match &a.blocked {
                None => hint(
                    ui,
                    lang.t(
                        "Міст перезапуститься за кілька секунд. Не оновлюйте посеред зв'язку.",
                        "The bridge restarts in a few seconds. Do not update in the middle of a contact.",
                    ),
                ),
                Some(Blocked::NoBuild) | Some(Blocked::ReadOnly) | Some(Blocked::NoPkexec) => hint(
                    ui,
                    &format!(
                        "{} {SITE_BRIDGE_PAGE}",
                        lang.t(
                            "Тут оновити не вийде — завантажте нову версію з",
                            "This copy cannot update itself: download the new version from"
                        )
                    ),
                ),
            }
            let notes = lang.t(&a.notes.uk, &a.notes.en);
            if *show_notes && !notes.is_empty() {
                ui.separator();
                ui.label(notes);
            }
        }),
        UpdateStatus::Downloading {
            version,
            done,
            total,
        } => frame(ui, GREEN, &mut |ui| {
            let fraction = if *total > 0 {
                *done as f32 / *total as f32
            } else {
                0.0
            };
            ui.label(format!(
                "{} {version}…",
                lang.t("Завантажую", "Downloading")
            ));
            ui.add(egui::ProgressBar::new(fraction).show_percentage());
        }),
        UpdateStatus::Installing { version } => frame(ui, GREEN, &mut |ui| {
            ui.label(format!(
                "{} {version}. {}",
                lang.t("Встановлюю", "Installing"),
                lang.t("Міст зараз перезапуститься.", "The bridge restarts now.")
            ));
        }),
        UpdateStatus::Failed(why) => frame(ui, RED, &mut |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{}: {why}",
                        lang.t("Оновлення не вдалося", "The update failed")
                    ))
                    .color(RED),
                );
                if ui.button(lang.t("Спробувати ще", "Try again")).clicked() {
                    commands.push(Command::CheckUpdate);
                }
            });
        }),
        _ => {}
    }
}

fn apply_message(lang: Lang, result: &ApplyResult) -> (String, Color32) {
    match result {
        ApplyResult::Saved => (
            lang.t("Збережено й застосовано.", "Saved and applied.")
                .into(),
            GREEN,
        ),
        ApplyResult::NotSaved(e) => (
            format!(
                "{} {e}",
                lang.t(
                    "Застосовано, але файл не записався:",
                    "Applied, but the file was not written:"
                )
            ),
            AMBER,
        ),
        ApplyResult::Invalid(problem) => (
            match problem {
                Problem::SameUdpPort(p) => format!(
                    "{} {p}.",
                    lang.t(
                        "WSJT-X і N1MM+ не можуть слухати один порт:",
                        "WSJT-X and N1MM+ cannot share a port:"
                    )
                ),
                Problem::ResendWithoutPort => lang
                    .t(
                        "Вкажіть порт пересилання або зніміть галочку.",
                        "Enter a forwarding port or untick it.",
                    )
                    .into(),
                Problem::ResendToItself(p) => format!(
                    "{} {p}.",
                    lang.t(
                        "Пакети ходили б по колу: це порт самого мосту,",
                        "Packets would go round in circles: this is the bridge's own port,"
                    )
                ),
                Problem::ResendTwice(p) => format!(
                    "{} {p}.",
                    lang.t("Двічі вказано порт", "The same port twice:")
                ),
            },
            RED,
        ),
        ApplyResult::Failed(parts) => {
            let list: Vec<String> = parts
                .iter()
                .map(|(part, e)| {
                    let name = match part {
                        Part::Wsjtx => "WSJT-X",
                        Part::N1mm => "N1MM+",
                        Part::Web => lang.t("порт для сайту", "the site's port"),
                        Part::Resend => lang.t("пересилання", "forwarding"),
                    };
                    format!("{name}: {}", bind_error(lang, e))
                })
                .collect();
            (
                format!(
                    "{} {}",
                    lang.t(
                        "Не застосовано, працює як було —",
                        "Not applied, running as before —"
                    ),
                    list.join("; ")
                ),
                RED,
            )
        }
    }
}

fn help_tab(ui: &mut egui::Ui, lang: Lang) {
    ui.add_space(4.0);
    let step = |ui: &mut egui::Ui, n: usize, title: &str, body: &str| {
        ui.horizontal_top(|ui| {
            ui.label(RichText::new(format!("{n}.")).size(18.0).strong());
            ui.vertical(|ui| {
                ui.label(RichText::new(title).strong());
                ui.label(body);
            });
        });
        ui.add_space(8.0);
    };
    ui.heading(lang.t("Як це працює", "How it works"));
    ui.label(lang.t(
        "WSJT-X або N1MM+ записує зв'язок і повідомляє про нього по UDP. Міст приймає повідомлення й передає зв'язок відкритій сторінці лога нагороди на uahamaward.com, а сторінка записує його на сайт.",
        "WSJT-X or N1MM+ logs a contact and announces it over UDP. The bridge receives it and hands it to the award log page open on uahamaward.com, which saves it on the site.",
    ));
    ui.add_space(10.0);
    step(
        ui,
        1,
        lang.t("Запустіть міст", "Start the bridge"),
        lang.t(
            "Ця програма. Закрите вікно ховається в трей біля годинника, міст працює далі. Зупиняє його кнопка «Завершити роботу».",
            "This program. A closed window hides in the tray next to the clock and the bridge keeps running. «Quit» stops it.",
        ),
    );
    step(
        ui,
        2,
        lang.t("WSJT-X, JTDX або WSJT-Z", "WSJT-X, JTDX or WSJT-Z"),
        lang.t(
            "File > Settings > Reporting. У полі UDP Server — 127.0.0.1, порт 2237. Це первинний сервер, не «Secondary UDP Server».",
            "File > Settings > Reporting. UDP Server: 127.0.0.1, port 2237. This is the primary server, not «Secondary UDP Server».",
        ),
    );
    step(
        ui,
        3,
        "N1MM+ Logger",
        lang.t(
            "Config > Configure Ports, Mode Control, Winkey, etc… > вкладка Broadcast Data. Поставте галочку Contacts і впишіть 127.0.0.1:12060. Якщо WSJT-X запускається з N1MM+, налаштуйте лише N1MM+, а приймач WSJT-X у мості вимкніть: порт 2237 тоді тримає сам N1MM+.",
            "Config > Configure Ports, Mode Control, Winkey, etc… > Broadcast Data tab. Tick Contacts and enter 127.0.0.1:12060. If WSJT-X is started from N1MM+, set up N1MM+ only and switch the bridge's WSJT-X receiver off: N1MM+ holds port 2237 then.",
        ),
    );
    step(
        ui,
        4,
        lang.t("Сторінка лога на сайті", "The log page on the site"),
        lang.t(
            "Відкрийте на uahamaward.com лог своєї нагороди й натисніть «Підключити WSJT-X». Поки ця сторінка відкрита, кожен записаний зв'язок з'являється в лозі. Закрита сторінка — зв'язки нікуди не йдуть.",
            "Open your award's log on uahamaward.com and press «Connect WSJT-X». While that page is open, every logged contact appears in the log. With the page closed, contacts go nowhere.",
        ),
    );
    step(
        ui,
        5,
        lang.t("Перевірте", "Check"),
        lang.t(
            "На вкладці «Стан» усі рядки зелені. Після першого зв'язку у «Журналі» видно «записано ✔».",
            "On «Status» every row is green. After the first contact the «Journal» shows «saved ✔».",
        ),
    );
    ui.add_space(6.0);
    ui.heading(lang.t("Якщо не працює", "If it does not work"));
    for (q, a) in [
        (
            lang.t("«Порт зайнятий»", "«The port is taken»"),
            lang.t(
                "Порт тримає інша програма: N1MM+, JTAlert, GridTracker або друга копія мосту. Закрийте її або змініть порт і в мості, і в програмі, що шле пакети.",
                "Another program holds the port: N1MM+, JTAlert, GridTracker or a second copy of the bridge. Close it, or change the port both here and in the sending program.",
            ),
        ),
        (
            lang.t("WSJT-X «пакетів ще не було»", "WSJT-X «no packets yet»"),
            lang.t(
                "WSJT-X шле пакет що 15 секунд. Якщо їх немає, у WSJT-X інший порт або адреса, або він шле на Secondary UDP Server.",
                "WSJT-X sends a packet every 15 seconds. If none arrive, WSJT-X has another port or address, or sends to the Secondary UDP Server.",
            ),
        ),
        (
            lang.t("WSJT-X чи N1MM+ на іншому комп'ютері", "WSJT-X or N1MM+ on another computer"),
            lang.t(
                "Поставте в налаштуваннях моста галочку «Приймати пакети з інших комп'ютерів мережі», а в програмі вкажіть адресу комп'ютера, де працює міст і відкрито лог на сайті.",
                "Tick «Accept packets from other computers on the network» in the bridge's settings, and give the program the address of the computer where the bridge runs and the log is open.",
            ),
        ),
        (
            lang.t("«Не передано: сторінку лога не відкрито»", "«Not sent: no log page open»"),
            lang.t(
                "Відкрийте лог нагороди й натисніть «Підключити WSJT-X». Пропущені зв'язки додайте вручну або імпортом ADIF.",
                "Open the award log and press «Connect WSJT-X». Add the missed contacts by hand or by ADIF import.",
            ),
        ),
    ] {
        ui.label(RichText::new(q).strong());
        ui.label(a);
        ui.add_space(6.0);
    }
    hint(
        ui,
        &format!(
            "{} {SITE_BRIDGE_PAGE}",
            lang.t(
                "Докладна інструкція зі знімками екрана:",
                "Step-by-step guide with screenshots:"
            )
        ),
    );
}

#[cfg(test)]
mod window_tests {
    use super::*;
    use crate::engine::tests_support;
    use egui_kittest::kittest::Queryable;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn quit_asks_first_and_then_stops_the_bridge() {
        let mut state = tests_support::state();
        state.config.language = Some("uk".into());
        let shared = Shared::detached(state);
        let quit = Arc::new(AtomicBool::new(false));
        let controls = Controls {
            quit: {
                let quit = quit.clone();
                Arc::new(move || quit.store(true, Ordering::SeqCst))
            },
            tray: true,
            context: Arc::new(Mutex::new(None)),
            on_start: None,
            hide_instead_of_close: None,
        };
        let mut harness = egui_kittest::Harness::builder()
            .with_size(egui::vec2(820.0, 600.0))
            .build_eframe(|cc| BridgeWindow::new(&cc.egui_ctx, shared.clone(), controls));
        harness.run_steps(2);

        harness.get_by_label("Завершити роботу").click();
        harness.run_steps(2);
        assert!(!quit.load(Ordering::SeqCst), "one press only asks");
        harness.get_by_label("Скасувати").click();
        harness.run_steps(2);
        assert!(
            harness.query_by_label("Завершити").is_none(),
            "cancel closes the question"
        );

        harness.get_by_label("Завершити роботу").click();
        harness.run_steps(2);
        harness.get_by_label("Завершити").click();
        harness.run_steps(2);
        assert!(quit.load(Ordering::SeqCst));
    }
}

/// The pictures in the README and on the platform's guide page, drawn from a
/// made-up state so that they are the same every time:
/// `cargo test screenshots -- --ignored` writes `docs/screenshots/<lang>/*.png`.
#[cfg(test)]
mod screenshots {
    use super::*;
    use crate::engine::{QsoEntry, Totals, tests_support};
    use crate::qso::{Qso, Source};
    use crate::update::Available;
    use chrono::{Local, TimeZone};
    use std::path::PathBuf;
    use std::time::Duration;

    fn at(h: u32, m: u32, s: u32) -> chrono::DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 4, h, m, s).unwrap()
    }

    #[allow(clippy::too_many_arguments)]
    fn contact(
        id: u64,
        when: (u32, u32, u32),
        call: &str,
        band: &str,
        khz: &str,
        mode: &str,
        rst: (&str, &str),
        source: Source,
        outcome: Outcome,
    ) -> Entry {
        let (h, m, s) = when;
        Entry::Qso(QsoEntry {
            id,
            at: at(h, m, s),
            qso: Qso {
                worked_callsign: call.into(),
                band: band.into(),
                frequency: khz.into(),
                mode: mode.into(),
                rst_sent: rst.0.into(),
                rst_recv: rst.1.into(),
                worked_at: format!("2026-12-04T{h:02}:{m:02}:{s:02}Z"),
                activator_callsign: "EM35UARL".into(),
                ..Default::default()
            },
            source,
            pages: usize::from(outcome != Outcome::Unsent),
            outcome,
        })
    }

    fn demo(lang: &str) -> State {
        let ago = |s| Instant::now().checked_sub(Duration::from_secs(s));
        let mut state = tests_support::state();
        state.config.language = Some(lang.into());
        state.config_path =
            PathBuf::from(r"C:\Users\Operator\AppData\Roaming\UaHam Bridge\uaham-bridge.json");
        state.wsjtx = ListenerStatus {
            enabled: true,
            port: 2237,
            bound: Some(2237),
            packets: 412,
            contacts: 3,
            last_packet: ago(3),
            peer: "WSJT-X".into(),
            error: None,
            network: false,
        };
        state.n1mm = ListenerStatus {
            enabled: true,
            port: 12060,
            bound: Some(12060),
            packets: 3,
            contacts: 3,
            last_packet: ago(95),
            peer: String::new(),
            error: None,
            network: false,
        };
        state.web_port = Some(8080);
        state.pages = 1;
        state.totals = Totals {
            received: 6,
            handed: 5,
            unsent: 1,
            saved: 3,
            duplicates: 1,
            failed: 1,
        };
        let journal = [
            Entry::Event {
                at: at(13, 55, 0),
                event: Event::Started,
            },
            contact(
                1,
                (13, 58, 30),
                "UT2UB",
                "20m",
                "14074",
                "FT8",
                ("-12", "-08"),
                Source::Wsjtx,
                Outcome::Unsent,
            ),
            Entry::Event {
                at: at(14, 1, 10),
                event: Event::PageConnected,
            },
            contact(
                2,
                (14, 2, 5),
                "SP9XYZ",
                "20m",
                "14075.215",
                "FT8",
                ("-10", "-14"),
                Source::Wsjtx,
                Outcome::Saved,
            ),
            contact(
                3,
                (14, 2, 6),
                "DL1ABC",
                "40m",
                "7047.65",
                "FT4",
                ("-03", "+02"),
                Source::Wsjtx,
                Outcome::Duplicate,
            ),
            contact(
                4,
                (14, 2, 7),
                "UR5EQF",
                "40m",
                "7115.5",
                "SSB",
                ("59", "59"),
                Source::N1mm,
                Outcome::Saved,
            ),
            contact(
                5,
                (14, 2, 8),
                "R1XXX",
                "80m",
                "3710",
                "SSB",
                ("59", "59"),
                Source::N1mm,
                Outcome::Failed(
                    if lang == "uk" {
                        "позивний не пройшов перевірку"
                    } else {
                        "the callsign did not pass the check"
                    }
                    .into(),
                ),
            ),
            contact(
                6,
                (14, 2, 9),
                "OK1DEF",
                "20m",
                "14025",
                "CW",
                ("599", "579"),
                Source::N1mm,
                Outcome::Saved,
            ),
        ];
        state.journal = journal.into_iter().collect();
        state
    }

    #[test]
    #[ignore = "draws with wgpu; run with --ignored to refresh docs/screenshots"]
    fn screenshots() {
        let shots = [
            ("status", Tab::Status, false),
            ("journal", Tab::Journal, false),
            ("settings", Tab::Settings, false),
            ("help", Tab::Help, false),
            ("update", Tab::Status, true),
        ];
        for lang in ["uk", "en"] {
            let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("docs/screenshots")
                .join(lang);
            std::fs::create_dir_all(&dir).unwrap();
            for (name, tab, update) in shots {
                let mut state = demo(lang);
                if update {
                    state.update = UpdateStatus::Available(Available::demo(
                        "2.1.0",
                        "Міст показує, з якого комп'ютера прийшов зв'язок N1MM+.",
                        "The bridge shows which computer an N1MM+ contact came from.",
                    ));
                }
                let shared = Shared::detached(state);
                let controls = Controls {
                    quit: Arc::new(|| {}),
                    tray: true,
                    context: Arc::new(Mutex::new(None)),
                    on_start: None,
                    hide_instead_of_close: None,
                };
                let mut harness = egui_kittest::Harness::builder()
                    .with_size(egui::vec2(820.0, 600.0))
                    .with_pixels_per_point(1.5)
                    .wgpu()
                    .build_eframe(|cc| {
                        let mut window = BridgeWindow::new(&cc.egui_ctx, shared.clone(), controls);
                        window.tab = tab;
                        window
                    });
                harness.run_steps(4);
                let image = harness.render().expect("wgpu draws the window");
                image.save(dir.join(format!("{name}.png"))).unwrap();
            }
        }
    }
}
