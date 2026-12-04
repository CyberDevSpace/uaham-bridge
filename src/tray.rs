//! The icon next to the clock: a menu with «Show» and «Quit», and a tip that
//! says how many contacts went to the site and whether everything is connected.
//!
//! Three implementations behind one face, because the three systems disagree
//! about where a tray icon may live:
//! - Windows: any thread with a message loop, so it gets one of its own and
//!   keeps working while no window is open.
//! - Linux: the StatusNotifierItem protocol over D-Bus (KDE, and GNOME with the
//!   AppIndicator extension), served from a thread of `ksni`'s.
//! - macOS: the main thread only, inside the application's own run loop; it is
//!   created by the window and updated through the main dispatch queue.

use crate::engine::{BindError, Shared, State};
use crate::i18n::Lang;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Show,
    Quit,
}

pub type ActionFn = Arc<dyn Fn(Action) + Send + Sync>;

/// What the icon shows, computed from the state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Texts {
    pub tooltip: String,
    /// The line in the menu with the figures.
    pub status: String,
    pub show: String,
    pub quit: String,
}

impl Texts {
    pub fn of(state: &State) -> Texts {
        let lang = Lang::resolve(state.config.language.as_deref());
        let t = &state.totals;
        let mut figures = format!(
            "{}: {}",
            lang.t("Передано на сайт", "Sent to the site"),
            t.handed
        );
        if t.saved > 0 {
            figures += &format!(" · {}: {}", lang.t("записано", "saved"), t.saved);
        }
        let problem = [(&state.wsjtx, "WSJT-X"), (&state.n1mm, "N1MM+")]
            .into_iter()
            .find_map(|(l, name)| {
                (l.enabled && l.error.is_some()).then(|| {
                    let why = match l.error {
                        Some(BindError::InUse) => lang.t("порт зайнятий", "port in use"),
                        _ => lang.t("не слухаю", "not listening"),
                    };
                    format!("⚠ {name} {}: {why}", l.port)
                })
            });
        let link = match (state.web_port, state.pages) {
            (None, _) => format!(
                "⚠ {}",
                lang.t("сайт не може підключитися", "the site cannot connect")
            ),
            (Some(_), 0) => format!(
                "⚠ {}",
                lang.t("сторінку лога не відкрито", "no log page open")
            ),
            (Some(_), n) => format!("{}: {n}", lang.t("сторінок лога", "log pages")),
        };
        let state_line = problem.unwrap_or(link);
        Texts {
            tooltip: format!("UaHam Bridge\n{figures}\n{state_line}"),
            status: figures,
            show: lang.t("Показати вікно", "Show window").to_string(),
            quit: lang.t("Завершити роботу", "Quit").to_string(),
        }
    }
}

/// A running icon.
pub struct Tray {
    handle: platform::Handle,
    shown: Mutex<Texts>,
}

impl Tray {
    /// Starts the icon, or `None` where the desktop has no tray to put it in.
    /// On macOS this must be called on the main thread, inside the window.
    pub fn start(shared: &Arc<Shared>, act: ActionFn) -> Option<Arc<Tray>> {
        let texts = Texts::of(&shared.state());
        let handle = platform::start(icon_rgba(), act, texts.clone())?;
        let tray = Arc::new(Tray {
            handle,
            shown: Mutex::new(texts),
        });
        let weak = Arc::downgrade(&tray);
        let source = Arc::downgrade(shared);
        shared.on_change(move || {
            if let (Some(tray), Some(shared)) = (weak.upgrade(), source.upgrade()) {
                let texts = Texts::of(&shared.state());
                let mut shown = crate::engine::lock(&tray.shown);
                if *shown != texts {
                    *shown = texts.clone();
                    tray.handle.update(texts);
                }
            }
        });
        Some(tray)
    }

    /// Takes the icon away. Windows would otherwise leave a ghost of it in the
    /// tray until the mouse passes over.
    pub fn shutdown(&self) {
        self.handle.shutdown();
    }
}

/// The medal, 64 pixels square, as RGBA.
fn icon_rgba() -> (Vec<u8>, u32, u32) {
    let image = image::load_from_memory(include_bytes!("../assets/icon-64.png"))
        .expect("the icon is a PNG")
        .into_rgba8();
    let (w, h) = image.dimensions();
    (image.into_raw(), w, h)
}

#[cfg(windows)]
mod platform {
    use super::{Action, ActionFn, Texts};
    use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
    use std::time::Duration;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
    };

    enum Message {
        Update(Texts),
        Shutdown(Sender<()>),
    }

    pub struct Handle(Sender<Message>);

    impl Handle {
        pub fn update(&self, texts: Texts) {
            let _ = self.0.send(Message::Update(texts));
        }

        pub fn shutdown(&self) {
            let (ack, done) = channel();
            if self.0.send(Message::Shutdown(ack)).is_ok() {
                let _ = done.recv_timeout(Duration::from_secs(1));
            }
        }
    }

    pub fn start((rgba, w, h): (Vec<u8>, u32, u32), act: ActionFn, texts: Texts) -> Option<Handle> {
        let (tx, rx) = channel();
        let (ready, started) = channel();
        std::thread::Builder::new()
            .name("tray".into())
            .spawn(move || run(rgba, w, h, act, texts, rx, ready))
            .ok()?;
        started.recv().ok()?.then_some(Handle(tx))
    }

    fn run(
        rgba: Vec<u8>,
        w: u32,
        h: u32,
        act: ActionFn,
        texts: Texts,
        rx: Receiver<Message>,
        ready: Sender<bool>,
    ) {
        let show = MenuItem::new(&texts.show, true, None);
        let status = MenuItem::new(&texts.status, false, None);
        let quit = MenuItem::new(&texts.quit, true, None);
        let menu = Menu::new();
        let built = menu
            .append_items(&[
                &show,
                &PredefinedMenuItem::separator(),
                &status,
                &PredefinedMenuItem::separator(),
                &quit,
            ])
            .ok()
            .and_then(|()| Icon::from_rgba(rgba, w, h).ok())
            .and_then(|icon| {
                TrayIconBuilder::new()
                    .with_icon(icon)
                    .with_tooltip(&texts.tooltip)
                    .with_menu(Box::new(menu))
                    .with_menu_on_left_click(false)
                    .build()
                    .ok()
            });
        let Some(tray) = built else {
            let _ = ready.send(false);
            return;
        };
        let _ = ready.send(true);

        loop {
            // The icon's window lives on this thread: its messages are ours to deliver.
            unsafe {
                let mut msg: MSG = std::mem::zeroed();
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            while let Ok(event) = MenuEvent::receiver().try_recv() {
                if event.id == *show.id() {
                    act(Action::Show);
                } else if event.id == *quit.id() {
                    act(Action::Quit);
                }
            }
            while let Ok(event) = TrayIconEvent::receiver().try_recv() {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
                | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } = event
                {
                    act(Action::Show);
                }
            }
            match rx.recv_timeout(Duration::from_millis(40)) {
                Ok(Message::Update(texts)) => {
                    let _ = tray.set_tooltip(Some(&texts.tooltip));
                    status.set_text(&texts.status);
                    show.set_text(&texts.show);
                    quit.set_text(&texts.quit);
                }
                Ok(Message::Shutdown(ack)) => {
                    drop(tray);
                    let _ = ack.send(());
                    return;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::{Action, ActionFn, Texts};
    use ksni::blocking::TrayMethods;
    use ksni::menu::{MenuItem, StandardItem};
    use std::sync::mpsc::{Sender, channel};
    use std::time::Duration;

    struct BridgeTray {
        texts: Texts,
        icon: Vec<ksni::Icon>,
        act: ActionFn,
    }

    impl ksni::Tray for BridgeTray {
        fn id(&self) -> String {
            "uaham-bridge".into()
        }

        fn title(&self) -> String {
            "UaHam Bridge".into()
        }

        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            self.icon.clone()
        }

        fn tool_tip(&self) -> ksni::ToolTip {
            let (title, description) = self
                .texts
                .tooltip
                .split_once('\n')
                .unwrap_or((&self.texts.tooltip, ""));
            ksni::ToolTip {
                title: title.into(),
                description: description.into(),
                ..Default::default()
            }
        }

        fn activate(&mut self, _x: i32, _y: i32) {
            (self.act)(Action::Show);
        }

        fn menu(&self) -> Vec<MenuItem<Self>> {
            vec![
                StandardItem {
                    label: self.texts.show.clone(),
                    activate: Box::new(|tray: &mut Self| (tray.act)(Action::Show)),
                    ..Default::default()
                }
                .into(),
                MenuItem::Separator,
                StandardItem {
                    label: self.texts.status.clone(),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
                MenuItem::Separator,
                StandardItem {
                    label: self.texts.quit.clone(),
                    icon_name: "application-exit".into(),
                    activate: Box::new(|tray: &mut Self| (tray.act)(Action::Quit)),
                    ..Default::default()
                }
                .into(),
            ]
        }
    }

    enum Message {
        Update(Texts),
        Shutdown(Sender<()>),
    }

    /// `ksni`'s blocking handle runs a runtime of its own for every call, which
    /// panics on a thread that already drives one — and the state changes on
    /// the engine's runtime threads. So the icon is updated from a thread of
    /// its own, fed through a channel.
    pub struct Handle(Sender<Message>);

    impl Handle {
        pub fn update(&self, texts: Texts) {
            let _ = self.0.send(Message::Update(texts));
        }

        pub fn shutdown(&self) {
            let (ack, done) = channel();
            if self.0.send(Message::Shutdown(ack)).is_ok() {
                let _ = done.recv_timeout(Duration::from_secs(2));
            }
        }
    }

    pub fn start((rgba, w, h): (Vec<u8>, u32, u32), act: ActionFn, texts: Texts) -> Option<Handle> {
        // StatusNotifierItem wants ARGB in network byte order.
        let data = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|[r, g, b, a]| [*a, *r, *g, *b])
            .collect();
        let icon = vec![ksni::Icon {
            width: w as i32,
            height: h as i32,
            data,
        }];
        let (tx, rx) = channel::<Message>();
        let (ready, started) = channel();
        std::thread::Builder::new()
            .name("tray".into())
            .spawn(move || {
                // No StatusNotifierWatcher (a bare window manager, GNOME without
                // the AppIndicator extension): no icon, and the window says so.
                let Ok(handle) = BridgeTray { texts, icon, act }.spawn() else {
                    let _ = ready.send(false);
                    return;
                };
                let _ = ready.send(true);
                for message in rx {
                    match message {
                        Message::Update(texts) => {
                            handle.update(|tray| tray.texts = texts);
                        }
                        Message::Shutdown(ack) => {
                            handle.shutdown().wait();
                            let _ = ack.send(());
                            return;
                        }
                    }
                }
            })
            .ok()?;
        started.recv().ok()?.then_some(Handle(tx))
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::{Action, ActionFn, Texts};
    use std::cell::RefCell;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

    struct Live {
        tray: TrayIcon,
        status: MenuItem,
        show: MenuItem,
        quit: MenuItem,
    }

    thread_local! {
        static LIVE: RefCell<Option<Live>> = const { RefCell::new(None) };
    }

    pub struct Handle;

    fn on_main(f: impl FnOnce() + Send + 'static) {
        if objc2_foundation::MainThreadMarker::new().is_some() {
            f();
        } else {
            dispatch2::DispatchQueue::main().exec_async(f);
        }
    }

    impl Handle {
        pub fn update(&self, texts: Texts) {
            on_main(move || {
                LIVE.with(|live| {
                    if let Some(live) = live.borrow().as_ref() {
                        let _ = live.tray.set_tooltip(Some(&texts.tooltip));
                        live.status.set_text(&texts.status);
                        live.show.set_text(&texts.show);
                        live.quit.set_text(&texts.quit);
                    }
                });
            });
        }

        pub fn shutdown(&self) {
            on_main(|| LIVE.with(|live| drop(live.borrow_mut().take())));
        }
    }

    pub fn start((rgba, w, h): (Vec<u8>, u32, u32), act: ActionFn, texts: Texts) -> Option<Handle> {
        objc2_foundation::MainThreadMarker::new()?;
        let show = MenuItem::new(&texts.show, true, None);
        let status = MenuItem::new(&texts.status, false, None);
        let quit = MenuItem::new(&texts.quit, true, None);
        let menu = Menu::new();
        menu.append_items(&[
            &show,
            &PredefinedMenuItem::separator(),
            &status,
            &PredefinedMenuItem::separator(),
            &quit,
        ])
        .ok()?;
        let tray = TrayIconBuilder::new()
            .with_icon(Icon::from_rgba(rgba, w, h).ok()?)
            .with_tooltip(&texts.tooltip)
            .with_menu(Box::new(menu))
            .build()
            .ok()?;
        let (show_id, quit_id) = (show.id().clone(), quit.id().clone());
        // Called on the main thread by AppKit itself, so it works while the
        // window is hidden and nothing else of the program is drawing.
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
            if event.id == show_id {
                act(Action::Show);
            } else if event.id == quit_id {
                act(Action::Quit);
            }
        })));
        LIVE.with(|live| {
            *live.borrow_mut() = Some(Live {
                tray,
                status,
                show,
                quit,
            })
        });
        Some(Handle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{ListenerStatus, Totals};

    #[test]
    fn the_tip_says_what_went_to_the_site_and_what_is_wrong() {
        let mut state = crate::engine::tests_support::state();
        state.config.language = Some("uk".into());
        state.totals = Totals {
            handed: 12,
            saved: 11,
            ..Default::default()
        };
        state.web_port = Some(8080);
        state.pages = 1;
        let texts = Texts::of(&state);
        assert_eq!(
            texts.tooltip,
            "UaHam Bridge\nПередано на сайт: 12 · записано: 11\nсторінок лога: 1"
        );

        state.wsjtx = ListenerStatus {
            enabled: true,
            port: 2237,
            error: Some(BindError::InUse),
            ..Default::default()
        };
        assert!(
            Texts::of(&state)
                .tooltip
                .ends_with("⚠ WSJT-X 2237: порт зайнятий")
        );

        state.wsjtx.error = None;
        state.pages = 0;
        state.config.language = Some("en".into());
        assert!(Texts::of(&state).tooltip.ends_with("⚠ no log page open"));
    }
}
