//! UaHam Bridge: contacts from WSJT-X, JTDX, WSJT-Z and N1MM+ Logger to the
//! award log on uahamaward.com.

// A window program on Windows: no console behind it.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod adif;
mod app;
mod bands;
mod config;
mod engine;
mod gui;
mod i18n;
mod n1mm;
mod ports;
mod qso;
mod tray;
mod update;
mod wsjtx;

use config::{Config, RESEND_SLOTS, ResendTarget};
use std::time::Duration;

const HELP: &str = "\
uaham-bridge — contacts from WSJT-X and N1MM+ Logger to uahamaward.com

  -udp-port N         UDP port WSJT-X reports to (default 2237; 0 = any free)
  -n1mm-port N        UDP port N1MM+ broadcasts contacts to (default 12060)
  -ws-port N          port the site's log page connects to (default 8080)
  -resend 2238,2239   repeat WSJT-X packets to these local ports (\"none\" = off)
  -no-update-check    never ask the site for a newer version
  -update-url URL     where to look for new versions
  -minimized          start with the window hidden in the tray
  -headless           no window, no tray: write what happens to the console
  -v, -version        print the version

Flags beat the environment (UAHAM_BRIDGE_UDP_PORT, UAHAM_BRIDGE_WS_PORT,
UAHAM_BRIDGE_N1MM_PORT, UAHAM_BRIDGE_RESEND, UAHAM_BRIDGE_UPDATE_URL), which
beats the settings file, which beats the defaults.
";

#[derive(Default)]
struct Args {
    udp_port: Option<String>,
    n1mm_port: Option<String>,
    ws_port: Option<String>,
    resend: Option<String>,
    update_url: Option<String>,
    no_update_check: bool,
    minimized: bool,
    headless: bool,
    version: bool,
    help: bool,
}

/// `-flag`, `--flag`, `-flag value` and `-flag=value`, as Go's `flag` package
/// took them: scripts written for the 1.x bridge keep working.
fn parse_args(raw: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut args = Args::default();
    let mut raw = raw.into_iter();
    while let Some(arg) = raw.next() {
        let Some(flag) = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-')) else {
            return Err(format!("unexpected argument {arg:?}"));
        };
        let (name, inline) = match flag.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (flag, None),
        };
        let mut value = || {
            inline
                .clone()
                .or_else(|| raw.next())
                .ok_or(format!("-{name} needs a value"))
        };
        match name {
            "udp-port" => args.udp_port = Some(value()?),
            "n1mm-port" => args.n1mm_port = Some(value()?),
            "ws-port" => args.ws_port = Some(value()?),
            "resend" => args.resend = Some(value()?),
            "update-url" => args.update_url = Some(value()?),
            "no-update-check" => args.no_update_check = true,
            // The 1.x bridge opened its settings in a browser; this one does not.
            "no-browser" => {}
            "minimized" => args.minimized = true,
            "headless" => args.headless = true,
            "v" | "version" => args.version = true,
            "h" | "help" => args.help = true,
            other => return Err(format!("unknown flag -{other}")),
        }
    }
    Ok(args)
}

fn port(value: &str, what: &str) -> Result<u16, String> {
    value
        .trim()
        .parse::<u16>()
        .map_err(|_| format!("{what}: {value:?} is not a port between 0 and 65535"))
}

fn resend_spec(spec: &str) -> Result<Vec<ResendTarget>, String> {
    let spec = spec.trim();
    if spec.eq_ignore_ascii_case("none") || spec.eq_ignore_ascii_case("off") {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let p = port(part, "-resend")?;
        if p == 0 || out.len() == RESEND_SLOTS {
            return Err(format!(
                "-resend: at most {RESEND_SLOTS} ports between 1 and 65535"
            ));
        }
        out.push(ResendTarget {
            enabled: true,
            port: p,
        });
    }
    Ok(out)
}

/// Flags, then the environment, over the settings file.
fn overlay(config: &mut Config, args: &Args) -> Result<(), String> {
    let pick = |flag: &Option<String>, env: &str| {
        flag.clone()
            .or_else(|| std::env::var(env).ok().filter(|v| !v.trim().is_empty()))
    };
    if let Some(v) = pick(&args.udp_port, "UAHAM_BRIDGE_UDP_PORT") {
        config.udp_port = port(&v, "udp port")?;
    }
    if let Some(v) = pick(&args.n1mm_port, "UAHAM_BRIDGE_N1MM_PORT") {
        config.n1mm_port = port(&v, "n1mm port")?;
    }
    if let Some(v) = pick(&args.ws_port, "UAHAM_BRIDGE_WS_PORT") {
        config.ws_port = port(&v, "ws port")?;
    }
    if let Some(v) = pick(&args.resend, "UAHAM_BRIDGE_RESEND") {
        config.resend = resend_spec(&v)?;
        *config = std::mem::take(config).normalized();
    }
    if args.no_update_check {
        config.check_updates = false;
    }
    Ok(())
}

/// Whether a bridge with a window is already running; if so it is asked to
/// show itself, and this copy has nothing to do.
///
/// Every port the bridge could have moved to is asked, not just the one in
/// the settings: a WSJT-X build that talks to the site holds 8080, the bridge
/// then runs on 8081, and a second copy that knocked on 8080 alone found
/// WSJT-X there, started anyway and took 8082 (seen on the lab, 2026-12-04).
fn running_elsewhere(runtime: &tokio::runtime::Runtime, ws_port: u16) -> bool {
    use futures_util::StreamExt;
    use futures_util::stream::FuturesUnordered;
    if ws_port == 0 {
        return false;
    }
    let last = ws_port.saturating_add(engine::WS_PORT_SCAN_SPAN - 1);
    runtime.block_on(async {
        let mut asked: FuturesUnordered<_> = (ws_port..=last).map(ask_to_show).collect();
        let found = async {
            while let Some(answer) = asked.next().await {
                if answer.is_some() {
                    return true;
                }
            }
            false
        };
        tokio::time::timeout(Duration::from_millis(1500), found)
            .await
            .unwrap_or(false)
    })
}

/// Asks whatever listens on `port` to show its window, if it is this bridge.
async fn ask_to_show(port: u16) -> Option<()> {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/ws"))
        .await
        .ok()?;
    let Some(Ok(Message::Text(text))) = socket.next().await else {
        return None;
    };
    let hello: serde_json::Value = serde_json::from_str(&text).ok()?;
    if hello["info"]["app"] != "uaham-bridge" {
        // The 1.x bridge, WSJT-X, or something else: not a copy of this one.
        return None;
    }
    // Windows keeps a background process from taking the focus; this copy
    // was started by the operator and may hand that right on.
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(
            windows_sys::Win32::UI::WindowsAndMessaging::ASFW_ANY,
        );
    }
    socket
        .send(Message::text(r#"{"type":"show_window"}"#))
        .await
        .ok()?;
    let _ = socket.close(None).await;
    Some(())
}

/// No window: what happens goes to the console. For a Raspberry Pi without a
/// desktop, a service, or a system where no window could be opened.
fn headless(shared: std::sync::Arc<engine::Shared>) -> ! {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let printed = std::sync::Arc::new(AtomicUsize::new(0));
    let source = std::sync::Arc::downgrade(&shared);
    println!(
        "UaHam Bridge {} — {}",
        engine::VERSION,
        shared.state().config_path.display()
    );
    shared.on_change(move || {
        let Some(shared) = source.upgrade() else {
            return;
        };
        let state = shared.state();
        let len = state.journal.len();
        let from = printed.swap(len, Ordering::SeqCst).min(len);
        for entry in state.journal.iter().skip(from) {
            match entry {
                engine::Entry::Qso(e) => println!(
                    "{} {} {} {} {} → {}",
                    e.at.format("%H:%M:%S"),
                    e.source.label(),
                    e.qso.worked_callsign,
                    e.qso.band,
                    e.qso.mode,
                    if e.pages == 0 {
                        "no log page open".to_string()
                    } else {
                        format!("{} page(s)", e.pages)
                    }
                ),
                engine::Entry::Event { at, event } => {
                    println!("{} {event:?}", at.format("%H:%M:%S"))
                }
            }
        }
    });
    loop {
        std::thread::park();
    }
}

#[cfg(windows)]
fn attach_console() {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[cfg(not(windows))]
fn attach_console() {}

fn main() {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(e) => {
            attach_console();
            eprintln!("{e}\n\n{HELP}");
            std::process::exit(2);
        }
    };
    if args.version || args.help || args.headless {
        attach_console();
    }
    if args.version {
        println!(
            "uaham-bridge {} ({}/{})",
            engine::VERSION,
            std::env::consts::OS,
            std::env::consts::ARCH
        );
        return;
    }
    if args.help {
        print!("{HELP}");
        return;
    }

    let update_url = args.update_url.clone().or_else(|| {
        std::env::var("UAHAM_BRIDGE_UPDATE_URL")
            .ok()
            .filter(|v| !v.is_empty())
    });
    update::init(update_url);
    let (mut config, path) = Config::load();
    if let Err(e) = overlay(&mut config, &args) {
        attach_console();
        eprintln!("{e}");
        std::process::exit(2);
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .thread_name("bridge")
        .build()
        .expect("the runtime starts");
    if !args.headless && running_elsewhere(&runtime, config.ws_port) {
        return;
    }
    let shared = engine::start(runtime.handle(), config, path);

    if args.headless || !app::run(shared.clone(), args.minimized) {
        headless(shared);
    }
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Result<Args, String> {
        parse_args(list.iter().map(|s| s.to_string()))
    }

    #[test]
    fn takes_the_flags_the_go_bridge_took() {
        let a = args(&[
            "-udp-port",
            "2238",
            "--ws-port=8081",
            "-no-browser",
            "-resend",
            "2239,2240",
        ])
        .unwrap();
        assert_eq!(a.udp_port.as_deref(), Some("2238"));
        assert_eq!(a.ws_port.as_deref(), Some("8081"));
        assert_eq!(a.resend.as_deref(), Some("2239,2240"));
        assert!(args(&["-bogus"]).is_err());
        assert!(args(&["-udp-port"]).is_err());
    }

    #[test]
    fn a_flag_beats_the_file() {
        let mut config = Config {
            udp_port: 2237,
            ..Default::default()
        };
        overlay(
            &mut config,
            &args(&["-udp-port", "2238", "-resend", "2239"]).unwrap(),
        )
        .unwrap();
        assert_eq!(config.udp_port, 2238);
        assert_eq!(
            config.resend[0],
            ResendTarget {
                enabled: true,
                port: 2239
            }
        );
        assert_eq!(config.resend.len(), RESEND_SLOTS);
        assert!(overlay(&mut config, &args(&["-ws-port", "70000"]).unwrap()).is_err());
    }
}
