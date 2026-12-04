//! The window and the tray around the bridge, and how the program ends.
//!
//! On Windows and Linux a closed window is really closed and opened again from
//! the tray: Wayland cannot hide a window, and a window that does not exist
//! cannot fail to come back. The tray lives on a thread of its own there. On
//! macOS the tray can only live in the main run loop, which the window owns,
//! so the window stays and the application is hidden instead.

use crate::engine::{Shared, UiSignal};
use crate::gui::{self, Controls};
use crate::tray::{Action, ActionFn, Tray};
use eframe::egui;
use std::sync::{Arc, Mutex, OnceLock};

/// Runs until the operator quits. Returns `false` if no window could be opened
/// at all, so the caller can carry on without one.
pub fn run(shared: Arc<Shared>, start_hidden: bool) -> bool {
    #[cfg(target_os = "macos")]
    return mac::run(shared, start_hidden);
    #[cfg(not(target_os = "macos"))]
    return desktop::run(shared, start_hidden);
}

#[cfg(not(target_os = "macos"))]
mod desktop {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;

    enum Wake {
        Show,
        Quit,
    }

    pub fn run(shared: Arc<Shared>, start_hidden: bool) -> bool {
        let context: Arc<Mutex<Option<egui::Context>>> = Arc::new(Mutex::new(None));
        let quitting = Arc::new(AtomicBool::new(false));
        let tray_slot: Arc<OnceLock<Arc<Tray>>> = Arc::new(OnceLock::new());
        let (wake, woken) = mpsc::channel::<Wake>();

        let show = {
            let (context, wake) = (context.clone(), wake.clone());
            move || match context.lock().unwrap().clone() {
                Some(ctx) => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    ctx.request_repaint();
                }
                None => {
                    let _ = wake.send(Wake::Show);
                }
            }
        };
        let quit: Arc<dyn Fn() + Send + Sync> = {
            let (context, wake, quitting) = (context.clone(), wake.clone(), quitting.clone());
            Arc::new(move || {
                quitting.store(true, Ordering::SeqCst);
                match context.lock().unwrap().clone() {
                    Some(ctx) => {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        ctx.request_repaint();
                    }
                    None => {
                        let _ = wake.send(Wake::Quit);
                    }
                }
            })
        };

        {
            let (show, tray_slot) = (show.clone(), tray_slot.clone());
            shared.set_ui(move |signal| match signal {
                UiSignal::Show => show(),
                UiSignal::Restart(command) => restart(tray_slot.get(), command),
            });
        }
        let act: ActionFn = {
            let (show, quit) = (show.clone(), quit.clone());
            Arc::new(move |action| match action {
                Action::Show => show(),
                Action::Quit => quit(),
            })
        };
        let tray = Tray::start(&shared, act);
        if let Some(tray) = &tray {
            let _ = tray_slot.set(tray.clone());
        }

        let mut open = !start_hidden || tray.is_none();
        let mut ever_opened = false;
        loop {
            if open {
                let controls = Controls {
                    quit: quit.clone(),
                    tray: tray.is_some(),
                    context: context.clone(),
                    on_start: None,
                    hide_instead_of_close: None,
                };
                let result = gui::open(&shared, controls);
                *context.lock().unwrap() = None;
                if result.is_err() && !ever_opened {
                    if let Some(tray) = &tray {
                        tray.shutdown();
                    }
                    return false;
                }
                ever_opened = true;
                let keep_running = tray.is_some() && shared.state().config.close_to_tray;
                if quitting.load(Ordering::SeqCst) || !keep_running {
                    break;
                }
            }
            open = match woken.recv() {
                Ok(Wake::Show) => true,
                Ok(Wake::Quit) | Err(_) => break,
            };
        }
        if let Some(tray) = &tray {
            tray.shutdown();
        }
        true
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::MainThreadMarker;

    fn on_main(f: impl FnOnce(MainThreadMarker) + Send + 'static) {
        match MainThreadMarker::new() {
            Some(mtm) => f(mtm),
            None => dispatch2::DispatchQueue::main().exec_async(move || {
                if let Some(mtm) = MainThreadMarker::new() {
                    f(mtm)
                }
            }),
        }
    }

    fn hide() {
        on_main(|mtm| NSApplication::sharedApplication(mtm).hide(None));
    }

    #[allow(deprecated)]
    fn show(context: &Arc<Mutex<Option<egui::Context>>>) {
        let context = context.clone();
        on_main(move |mtm| {
            let app = NSApplication::sharedApplication(mtm);
            app.unhide(None);
            app.activateIgnoringOtherApps(true);
            if let Some(ctx) = context.lock().unwrap().clone() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                ctx.request_repaint();
            }
        });
    }

    pub fn run(shared: Arc<Shared>, start_hidden: bool) -> bool {
        let context: Arc<Mutex<Option<egui::Context>>> = Arc::new(Mutex::new(None));
        let tray_slot: Arc<OnceLock<Arc<Tray>>> = Arc::new(OnceLock::new());
        let quit: Arc<dyn Fn() + Send + Sync> = {
            let tray_slot = tray_slot.clone();
            Arc::new(move || {
                if let Some(tray) = tray_slot.get() {
                    tray.shutdown();
                }
                std::process::exit(0);
            })
        };
        {
            let (context, tray_slot) = (context.clone(), tray_slot.clone());
            shared.set_ui(move |signal| match signal {
                UiSignal::Show => show(&context),
                UiSignal::Restart(command) => restart(tray_slot.get(), command),
            });
        }
        let on_start: gui::OnStart = {
            let (shared, context, quit, tray_slot) = (
                shared.clone(),
                context.clone(),
                quit.clone(),
                tray_slot.clone(),
            );
            Box::new(move |_ctx| {
                let act: ActionFn = Arc::new(move |action| match action {
                    Action::Show => show(&context),
                    Action::Quit => quit(),
                });
                let tray = Tray::start(&shared, act);
                let made = tray.is_some();
                if let Some(tray) = tray {
                    let _ = tray_slot.set(tray);
                }
                if made && start_hidden {
                    hide();
                }
                made
            })
        };
        let controls = Controls {
            quit,
            tray: false,
            context,
            on_start: Some(on_start),
            hide_instead_of_close: Some(Arc::new(hide)),
        };
        let opened = gui::open(&shared, controls).is_ok();
        if let Some(tray) = tray_slot.get() {
            tray.shutdown();
        }
        opened
    }
}

/// The new version is in place: start it and leave.
fn restart(tray: Option<&Arc<Tray>>, mut command: std::process::Command) {
    if let Some(tray) = tray {
        tray.shutdown();
    }
    let _ = command.spawn();
    std::process::exit(0);
}
