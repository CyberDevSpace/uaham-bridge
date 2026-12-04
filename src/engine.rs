//! The bridge itself: the UDP listeners, the WebSocket the platform's log page
//! connects to, the forwarding to other programs, and the state the window and
//! the tray show.
//!
//! The protocol towards the page is the Go bridge's, unchanged
//! (`frontend/src/hooks/useLocalBridge.ts` in UaHamAward): `ws://127.0.0.1:8080/ws`,
//! or the first free port of the twenty after it; a `hello` with the version and
//! the ports on connecting; a `qso_logged` per contact; a `ws_port_changed`
//! before the port moves. Two things are new and optional, so a page that does
//! not know them loses nothing: every `qso_logged` carries an `id`, and a page
//! may answer it with `qso_result` — saved, a duplicate, or refused with the
//! server's words — which is what lets the journal say what reached the site.

use crate::config::{Config, Problem, RESEND_SLOTS, ResendTarget};
use crate::qso::{Qso, Source};
use crate::update;
use crate::{adif, n1mm, wsjtx};
use chrono::{DateTime, Local};
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use std::collections::VecDeque;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::{Message, http};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// How far past the requested port to look for a free one. The page probes
/// the same window (`BRIDGE_PORT_SCAN_SPAN` on the platform).
pub const WS_PORT_SCAN_SPAN: u16 = 20;
const JOURNAL_LIMIT: usize = 1000;
const PING_EVERY: Duration = Duration::from_secs(30);
/// A page that has not answered for this long is gone: a laptop lid closed
/// leaves its socket open on this side forever otherwise.
const PAGE_SILENCE_LIMIT: Duration = Duration::from_secs(75);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Wsjtx,
    N1mm,
}

/// Why a port could not be taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BindError {
    InUse,
    Denied,
    Other(String),
}

impl From<std::io::Error> for BindError {
    fn from(error: std::io::Error) -> Self {
        match error.kind() {
            std::io::ErrorKind::AddrInUse => BindError::InUse,
            std::io::ErrorKind::PermissionDenied => BindError::Denied,
            _ => BindError::Other(error.to_string()),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ListenerStatus {
    pub enabled: bool,
    pub port: u16,
    /// The port actually listened on, which for port 0 is the system's choice.
    pub bound: Option<u16>,
    pub error: Option<BindError>,
    pub packets: u64,
    pub contacts: u64,
    pub last_packet: Option<Instant>,
    /// Listening on every address, not only on this computer's.
    pub network: bool,
    /// The sending program as it names itself: `WSJT-X`, `JTDX`, `N1MM+`.
    pub peer: String,
}

/// What became of a contact after it was handed to the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// No log page was open: the contact went nowhere.
    Unsent,
    /// Handed to the page, which has not said what the site answered.
    Handed,
    Failed(String),
    Duplicate,
    Saved,
}

impl Outcome {
    fn rank(&self) -> u8 {
        match self {
            Outcome::Unsent => 0,
            Outcome::Handed => 1,
            Outcome::Failed(_) => 2,
            Outcome::Duplicate => 3,
            Outcome::Saved => 4,
        }
    }
}

#[derive(Clone, Debug)]
pub struct QsoEntry {
    pub id: u64,
    pub at: DateTime<Local>,
    pub qso: Qso,
    pub source: Source,
    pub pages: usize,
    pub outcome: Outcome,
}

/// What the journal records besides contacts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Started,
    PageConnected,
    PageDisconnected,
    /// A contact changed or deleted in N1MM+, which the site does not hear of.
    N1mmChanged {
        call: String,
        deleted: bool,
    },
    /// A packet that looked like a logger's but could not be read.
    Unreadable(Input),
    WebPortMoved {
        from: u16,
        to: u16,
    },
}

#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)] // a journal of a thousand rows, most of them contacts
pub enum Entry {
    Qso(QsoEntry),
    Event { at: DateTime<Local>, event: Event },
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Totals {
    pub received: u64,
    pub handed: u64,
    pub unsent: u64,
    pub saved: u64,
    pub duplicates: u64,
    pub failed: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ResendStatus {
    pub sent: u64,
    pub errors: u64,
}

/// The answer to the last «Save» in the settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApplyResult {
    Saved,
    Invalid(Problem),
    Failed(Vec<(Part, BindError)>),
    NotSaved(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Wsjtx,
    N1mm,
    Web,
    Resend,
}

pub struct State {
    /// What is running and saved.
    pub config: Config,
    pub config_path: PathBuf,
    pub wsjtx: ListenerStatus,
    pub n1mm: ListenerStatus,
    pub web_port: Option<u16>,
    pub web_error: Option<BindError>,
    pub pages: usize,
    pub totals: Totals,
    pub journal: VecDeque<Entry>,
    pub resend: [ResendStatus; RESEND_SLOTS],
    pub update: update::Status,
    pub apply_result: Option<ApplyResult>,
}

impl State {
    fn record(&mut self, entry: Entry) {
        if self.journal.len() == JOURNAL_LIMIT {
            self.journal.pop_front();
        }
        self.journal.push_back(entry);
    }

    fn event(&mut self, event: Event) {
        self.record(Entry::Event {
            at: Local::now(),
            event,
        });
    }

    pub fn last_qso(&self) -> Option<&QsoEntry> {
        self.journal.iter().rev().find_map(|e| match e {
            Entry::Qso(q) => Some(q),
            Entry::Event { .. } => None,
        })
    }
}

/// Asked of the program around the bridge: the window and the tray.
#[allow(clippy::large_enum_variant)] // sent once in a while, never stored
pub enum UiSignal {
    /// Bring the window up: a page or a second copy asked for it.
    Show,
    /// The new version is in place: leave, and start this.
    Restart(std::process::Command),
}

pub enum Command {
    Apply(Config),
    CheckUpdate,
    InstallUpdate,
    ClearJournal,
}

type Callback = Box<dyn Fn() + Send + Sync>;
type UiHandler = Box<dyn Fn(UiSignal) + Send + Sync>;

pub struct Shared {
    state: Mutex<State>,
    on_change: Mutex<Vec<Callback>>,
    ui: Mutex<Option<UiHandler>>,
    commands: mpsc::UnboundedSender<Command>,
}

/// A lock that a panic elsewhere does not break. The bridge runs for days:
/// one fault in a window callback must not stop contacts from being delivered.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Shared {
    /// A bridge with nothing running, for drawing the window from a made-up state.
    #[cfg(test)]
    pub fn detached(state: State) -> Arc<Shared> {
        let (commands, _) = mpsc::unbounded_channel();
        Arc::new(Shared {
            state: Mutex::new(state),
            on_change: Mutex::new(Vec::new()),
            ui: Mutex::new(None),
            commands,
        })
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    /// Called after every change of the state, without its lock held.
    pub fn on_change(&self, f: impl Fn() + Send + Sync + 'static) {
        lock(&self.on_change).push(Box::new(f));
    }

    pub fn set_ui(&self, f: impl Fn(UiSignal) + Send + Sync + 'static) {
        *lock(&self.ui) = Some(Box::new(f));
    }

    fn signal(&self, signal: UiSignal) {
        if let Some(f) = lock(&self.ui).as_ref() {
            f(signal);
        }
    }

    fn update<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        let result = f(&mut self.state());
        self.changed();
        result
    }

    pub(crate) fn update_status(&self, f: impl FnOnce(&mut update::Status)) {
        self.update(|s| f(&mut s.update));
    }

    fn changed(&self) {
        // These run on the engine's own threads: a window or tray callback that
        // panics would otherwise take the UDP reader that called it down too.
        for f in lock(&self.on_change).iter() {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
        }
    }
}

/// Starts the bridge on `runtime` with the settings from `path`.
pub fn start(runtime: &tokio::runtime::Handle, config: Config, path: PathBuf) -> Arc<Shared> {
    let (commands, receiver) = mpsc::unbounded_channel();
    let shared = Arc::new(Shared {
        state: Mutex::new(State {
            config: config.clone(),
            config_path: path,
            wsjtx: ListenerStatus::default(),
            n1mm: ListenerStatus::default(),
            web_port: None,
            web_error: None,
            pages: 0,
            totals: Totals::default(),
            journal: VecDeque::new(),
            resend: Default::default(),
            update: update::Status::default(),
            apply_result: None,
        }),
        on_change: Mutex::new(Vec::new()),
        ui: Mutex::new(None),
        commands,
    });
    let (tx, _) = broadcast::channel(256);
    let hub = Arc::new(Hub {
        shared: shared.clone(),
        tx,
        resend: Mutex::new(Vec::new()),
        next_id: AtomicU64::new(1),
    });
    let engine = Engine {
        shared: shared.clone(),
        hub,
        wsjtx: None,
        n1mm: None,
        web: None,
    };
    runtime.spawn(engine.run(config, receiver));
    shared
}

/// What the tasks share: the way to the pages and the forwarding sockets.
struct Hub {
    shared: Arc<Shared>,
    tx: broadcast::Sender<Arc<str>>,
    resend: Mutex<Vec<Option<std::net::UdpSocket>>>,
    next_id: AtomicU64,
}

struct Engine {
    shared: Arc<Shared>,
    hub: Arc<Hub>,
    wsjtx: Option<JoinHandle<()>>,
    n1mm: Option<JoinHandle<()>>,
    /// The accepting task and the port asked for, which may not be the one
    /// bound when it was busy.
    web: Option<(JoinHandle<()>, u16)>,
}

impl Engine {
    async fn run(mut self, config: Config, mut commands: mpsc::UnboundedReceiver<Command>) {
        update::cleanup_previous();
        self.shared.update(|s| s.event(Event::Started));
        self.apply(config, true).await;
        let updates = tokio::spawn(update::watch(self.shared.clone()));

        while let Some(command) = commands.recv().await {
            match command {
                Command::Apply(config) => self.apply(config, false).await,
                Command::CheckUpdate => {
                    let shared = self.shared.clone();
                    tokio::spawn(async move { update::check_now(&shared).await });
                }
                Command::InstallUpdate => {
                    let shared = self.shared.clone();
                    if let Some(restart) = update::install(&shared).await {
                        // The replacement takes the same ports: let them go first.
                        self.stop();
                        updates.abort();
                        tokio::time::sleep(Duration::from_millis(300)).await;
                        self.shared.signal(UiSignal::Restart(restart));
                    }
                }
                Command::ClearJournal => self.shared.update(|s| {
                    s.journal.clear();
                    s.totals = Totals::default();
                }),
            }
        }
    }

    fn stop(&mut self) {
        for task in [
            self.wsjtx.take(),
            self.n1mm.take(),
            self.web.take().map(|(t, _)| t),
        ]
        .into_iter()
        .flatten()
        {
            task.abort();
        }
        lock(&self.hub.resend).clear();
    }

    /// Applies settings. At startup every part starts on its own and a busy
    /// port shows as the state of that part; from the settings a part that
    /// cannot start keeps running as it was, and only what started is saved.
    async fn apply(&mut self, next: Config, startup: bool) {
        let next = next.normalized();
        if let Some(problem) = next.problem() {
            self.shared
                .update(|s| s.apply_result = Some(ApplyResult::Invalid(problem)));
            return;
        }
        let mut effective = if startup {
            next.clone()
        } else {
            self.shared.state().config.clone()
        };
        effective.language = next.language.clone();
        effective.check_updates = next.check_updates;
        effective.close_to_tray = next.close_to_tray;
        let mut failures = Vec::new();

        let network = next.accept_network;
        match self
            .set_listener(
                Input::Wsjtx,
                next.wsjtx_enabled,
                next.udp_port,
                network,
                startup,
            )
            .await
        {
            Ok(()) => {
                (effective.wsjtx_enabled, effective.udp_port) = (next.wsjtx_enabled, next.udp_port)
            }
            Err(e) => failures.push((Part::Wsjtx, e)),
        }
        match self
            .set_listener(
                Input::N1mm,
                next.n1mm_enabled,
                next.n1mm_port,
                network,
                startup,
            )
            .await
        {
            Ok(()) => {
                (effective.n1mm_enabled, effective.n1mm_port) = (next.n1mm_enabled, next.n1mm_port)
            }
            Err(e) => failures.push((Part::N1mm, e)),
        }
        if !failures
            .iter()
            .any(|(part, _)| matches!(part, Part::Wsjtx | Part::N1mm))
        {
            effective.accept_network = network;
        }
        match self.hub.set_resend(&next.resend) {
            Ok(()) => effective.resend = next.resend.clone(),
            Err(e) => failures.push((Part::Resend, e)),
        }
        match self.set_web(next.ws_port, startup) {
            Ok(()) => effective.ws_port = next.ws_port,
            Err(e) => failures.push((Part::Web, e)),
        }

        let path = self.shared.state().config_path.clone();
        let saved = if startup {
            Ok(())
        } else {
            effective.save(&path)
        };
        self.shared.update(|s| {
            s.config = effective;
            s.apply_result = if startup {
                None
            } else if !failures.is_empty() {
                Some(ApplyResult::Failed(failures))
            } else if let Err(e) = saved {
                Some(ApplyResult::NotSaved(e.to_string()))
            } else {
                Some(ApplyResult::Saved)
            };
        });
    }

    async fn set_listener(
        &mut self,
        input: Input,
        enabled: bool,
        port: u16,
        network: bool,
        startup: bool,
    ) -> Result<(), BindError> {
        let task = match input {
            Input::Wsjtx => &mut self.wsjtx,
            Input::N1mm => &mut self.n1mm,
        };
        let running = self.shared.state().clone_listener(input);

        if !enabled {
            if let Some(t) = task.take() {
                t.abort();
            }
            self.shared.update(|s| {
                let l = s.listener_mut(input);
                (l.enabled, l.port, l.bound, l.error) = (false, port, None, None);
            });
            return Ok(());
        }
        let same_port = task.is_some() && running.bound.is_some() && running.port == port;
        if same_port && running.network == network {
            self.shared.update(|s| s.listener_mut(input).enabled = true);
            return Ok(());
        }
        if same_port {
            // Only the addresses change: the old socket holds the port, and
            // has to be gone before the new one can take it.
            if let Some(t) = task.take() {
                t.abort();
                let _ = t.await;
            }
        }
        match bind_udp(port, network) {
            Ok(socket) => {
                let bound = socket.local_addr().map(|a| a.port()).unwrap_or(port);
                if let Some(t) = task.take() {
                    t.abort();
                }
                *task = Some(tokio::spawn(read_udp(socket, input, self.hub.clone())));
                self.shared.update(|s| {
                    let l = s.listener_mut(input);
                    (l.enabled, l.port, l.bound, l.error, l.network) =
                        (true, port, Some(bound), None, network);
                });
                Ok(())
            }
            Err(e) => {
                let error = BindError::from(e);
                if startup || task.is_none() {
                    self.shared.update(|s| {
                        let l = s.listener_mut(input);
                        (l.enabled, l.port, l.bound, l.error) =
                            (true, port, None, Some(error.clone()));
                    });
                }
                Err(error)
            }
        }
    }

    fn set_web(&mut self, port: u16, startup: bool) -> Result<(), BindError> {
        if let Some((_, asked)) = &self.web
            && *asked == port
        {
            return Ok(());
        }
        match bind_ws(port) {
            Ok(listener) => {
                let bound = listener.local_addr().map(|a| a.port()).unwrap_or(port);
                let previous = self.shared.state().web_port;
                if let Some(from) = previous.filter(|p| *p != bound) {
                    // Over the sockets still open on the old port, so the pages
                    // follow instead of going quiet.
                    self.hub.publish(json!({
                        "type": "ws_port_changed",
                        "info": self.hub.info(Some(bound)),
                        "timestamp": now_rfc3339(),
                    }));
                    self.shared
                        .update(|s| s.event(Event::WebPortMoved { from, to: bound }));
                }
                if let Some((t, _)) = self.web.take() {
                    t.abort();
                }
                self.web = Some((tokio::spawn(accept_pages(listener, self.hub.clone())), port));
                self.shared
                    .update(|s| (s.web_port, s.web_error) = (Some(bound), None));
                Ok(())
            }
            Err(e) => {
                let error = BindError::from(e);
                if startup || self.web.is_none() {
                    self.shared
                        .update(|s| (s.web_port, s.web_error) = (None, Some(error.clone())));
                }
                Err(error)
            }
        }
    }
}

impl State {
    fn clone_listener(&self, input: Input) -> ListenerStatus {
        match input {
            Input::Wsjtx => self.wsjtx.clone(),
            Input::N1mm => self.n1mm.clone(),
        }
    }

    fn listener_mut(&mut self, input: Input) -> &mut ListenerStatus {
        match input {
            Input::Wsjtx => &mut self.wsjtx,
            Input::N1mm => &mut self.n1mm,
        }
    }
}

fn bind_udp(port: u16, network: bool) -> std::io::Result<UdpSocket> {
    let address = if network {
        Ipv4Addr::UNSPECIFIED
    } else {
        Ipv4Addr::LOCALHOST
    };
    let socket = bind(socket2::Type::DGRAM, (address, port).into())?;
    UdpSocket::from_std(socket.into())
}

/// The requested port, or the first free one after it; 0 is any free port.
/// Loopback only: the page that connects runs on this computer.
fn bind_ws(port: u16) -> std::io::Result<TcpListener> {
    let ports: Vec<u16> = if port == 0 {
        vec![0]
    } else {
        (port..=port.saturating_add(WS_PORT_SCAN_SPAN - 1)).collect()
    };
    let mut first_error = None;
    for p in ports {
        let listening = bind(socket2::Type::STREAM, (Ipv4Addr::LOCALHOST, p).into())
            .and_then(|socket| socket.listen(128).map(|()| socket));
        match listening {
            Ok(socket) => return TcpListener::from_std(socket.into()),
            Err(e) => {
                first_error.get_or_insert(e);
            }
        }
    }
    Err(first_error.unwrap_or_else(|| std::io::Error::from(std::io::ErrorKind::AddrInUse)))
}

/// A socket on `address` that does not share its port with another program.
///
/// On Windows a port another program listens on is refused here, before the
/// system would let this one in beside it (see `ports`), and exclusive use
/// keeps a program started later from doing the same to the bridge.
fn bind(kind: socket2::Type, address: SocketAddr) -> std::io::Result<socket2::Socket> {
    let which = if kind == socket2::Type::STREAM {
        crate::ports::Kind::Tcp
    } else {
        crate::ports::Kind::Udp
    };
    if crate::ports::held_by_another(which, address.port()) {
        return Err(std::io::ErrorKind::AddrInUse.into());
    }
    let socket = socket2::Socket::new(socket2::Domain::IPV4, kind, None)?;
    #[cfg(windows)]
    exclusive(&socket)?;
    // What std does for a listener: a restart finds the port free at once,
    // not after the old connections' TIME_WAIT.
    #[cfg(unix)]
    if kind == socket2::Type::STREAM {
        socket.set_reuse_address(true)?;
    }
    socket.bind(&address.into())?;
    socket.set_nonblocking(true)?;
    Ok(socket)
}

#[cfg(windows)]
fn exclusive(socket: &socket2::Socket) -> std::io::Result<()> {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{
        SO_EXCLUSIVEADDRUSE, SOCKET, SOL_SOCKET, setsockopt,
    };
    let on: i32 = 1;
    let result = unsafe {
        setsockopt(
            socket.as_raw_socket() as SOCKET,
            SOL_SOCKET,
            SO_EXCLUSIVEADDRUSE,
            (&on as *const i32).cast(),
            std::mem::size_of::<i32>() as i32,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

async fn read_udp(socket: UdpSocket, input: Input, hub: Arc<Hub>) {
    let mut buf = vec![0u8; 65536];
    loop {
        match socket.recv_from(&mut buf).await {
            Ok((n, from)) => {
                let data = &buf[..n];
                // Forwarded first and unread, so a program downstream gets its
                // copy whatever this bridge makes of it.
                if input == Input::Wsjtx {
                    hub.forward(data);
                }
                hub.packet(input, data, from);
            }
            // Windows reports an ICMP refusal to an earlier datagram on the next
            // read; it is not this socket's failure.
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    }
}

impl Hub {
    fn packet(&self, input: Input, data: &[u8], from: SocketAddr) {
        let mut contact = None;
        let mut event = None;
        let mut peer = None;

        if let Some(packet) = wsjtx::parse(data) {
            peer = Some(packet.id.clone());
            if let Some(adif) = packet.adif {
                match adif::qso_from_adif(&adif) {
                    Some(qso) => contact = Some((qso, Source::Wsjtx)),
                    None => event = Some(Event::Unreadable(input)),
                }
            }
        } else if n1mm::is_n1mm(data) {
            // N1MM+ often runs on another computer: the address says which.
            peer = Some(if from.ip().is_loopback() {
                String::new()
            } else {
                from.ip().to_string()
            });
            match n1mm::parse(data) {
                Some(n1mm::Message::Contact(qso)) => contact = Some((qso, Source::N1mm)),
                Some(n1mm::Message::Replaced { call }) => {
                    event = Some(Event::N1mmChanged {
                        call,
                        deleted: false,
                    })
                }
                Some(n1mm::Message::Deleted { call }) => {
                    event = Some(Event::N1mmChanged {
                        call,
                        deleted: true,
                    })
                }
                Some(n1mm::Message::Other(_)) => {}
                None => event = Some(Event::Unreadable(input)),
            }
        }

        self.shared.update(|s| {
            let l = match input {
                Input::Wsjtx => &mut s.wsjtx,
                Input::N1mm => &mut s.n1mm,
            };
            l.packets += 1;
            l.last_packet = Some(Instant::now());
            if let Some(peer) = peer {
                l.peer = peer;
            }
            if contact.is_some() {
                l.contacts += 1;
            }
            if let Some(event) = event {
                s.event(event);
            }
        });
        if let Some((qso, source)) = contact {
            self.deliver(qso, source);
        }
    }

    fn deliver(&self, qso: Qso, source: Source) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let pages = self.publish(json!({
            "type": "qso_logged",
            "id": id,
            "payload": qso,
            "timestamp": now_rfc3339(),
        }));
        self.shared.update(|s| {
            s.totals.received += 1;
            if pages == 0 {
                s.totals.unsent += 1;
            } else {
                s.totals.handed += 1;
            }
            let outcome = if pages == 0 {
                Outcome::Unsent
            } else {
                Outcome::Handed
            };
            s.record(Entry::Qso(QsoEntry {
                id,
                at: Local::now(),
                qso,
                source,
                pages,
                outcome,
            }));
        });
    }

    /// Sends to every page; returns how many there were.
    fn publish(&self, message: serde_json::Value) -> usize {
        self.tx.send(Arc::from(message.to_string())).unwrap_or(0)
    }

    fn info(&self, web_port: Option<u16>) -> serde_json::Value {
        let s = self.shared.state();
        json!({
            "version": VERSION,
            "app": "uaham-bridge",
            "udpPort": s.wsjtx.bound.or(s.n1mm.bound).unwrap_or(0),
            "n1mmPort": s.n1mm.bound.unwrap_or(0),
            "wsPort": web_port.or(s.web_port).unwrap_or(0),
        })
    }

    /// What a page says back.
    fn page_message(&self, text: &str) {
        let Ok(message) = serde_json::from_str::<serde_json::Value>(text) else {
            return;
        };
        match message["type"].as_str() {
            Some("qso_result") => {
                let Some(id) = message["id"].as_u64() else {
                    return;
                };
                let outcome = match message["status"].as_str() {
                    Some("saved") => Outcome::Saved,
                    Some("duplicate") => Outcome::Duplicate,
                    Some("failed") => {
                        let text: String = message["message"]
                            .as_str()
                            .unwrap_or("")
                            .chars()
                            .take(300)
                            .collect();
                        Outcome::Failed(text)
                    }
                    _ => return,
                };
                self.shared.update(|s| s.settle(id, outcome));
            }
            Some("show_window") => self.shared.signal(UiSignal::Show),
            _ => {}
        }
    }

    fn set_resend(&self, targets: &[ResendTarget]) -> Result<(), BindError> {
        let mut sockets = Vec::with_capacity(RESEND_SLOTS);
        for target in targets.iter().take(RESEND_SLOTS) {
            if !target.enabled {
                sockets.push(None);
                continue;
            }
            let socket = std::net::UdpSocket::bind(("127.0.0.1", 0))?;
            socket.connect(("127.0.0.1", target.port))?;
            socket.set_nonblocking(true)?;
            sockets.push(Some(socket));
        }
        let previous = self.shared.state().config.resend.clone();
        *lock(&self.resend) = sockets;
        self.shared.update(|s| {
            for (i, target) in targets.iter().enumerate().take(RESEND_SLOTS) {
                if previous.get(i) != Some(target) {
                    s.resend[i] = ResendStatus::default();
                }
            }
        });
        Ok(())
    }

    fn forward(&self, data: &[u8]) {
        let results: Vec<(usize, bool)> = lock(&self.resend)
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.as_ref().map(|s| (i, s.send(data).is_ok())))
            .collect();
        if results.is_empty() {
            return;
        }
        self.shared.update(|s| {
            for (i, ok) in results {
                if ok {
                    s.resend[i].sent += 1;
                } else {
                    s.resend[i].errors += 1;
                }
            }
        });
    }
}

impl State {
    /// What a page reported for contact `id`. With two pages open both post it,
    /// and the site keeps one: the better answer stands.
    fn settle(&mut self, id: u64, outcome: Outcome) {
        let Some(entry) = self.journal.iter_mut().rev().find_map(|e| match e {
            Entry::Qso(q) if q.id == id => Some(q),
            _ => None,
        }) else {
            return;
        };
        if outcome.rank() <= entry.outcome.rank() {
            return;
        }
        let totals = &mut self.totals;
        match entry.outcome {
            Outcome::Failed(_) => totals.failed -= 1,
            Outcome::Duplicate => totals.duplicates -= 1,
            _ => {}
        }
        match outcome {
            Outcome::Saved => totals.saved += 1,
            Outcome::Duplicate => totals.duplicates += 1,
            Outcome::Failed(_) => totals.failed += 1,
            _ => {}
        }
        entry.outcome = outcome;
    }
}

async fn accept_pages(listener: TcpListener, hub: Arc<Hub>) {
    loop {
        if let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(serve_page(stream, hub.clone()));
        }
    }
}

async fn serve_page(stream: TcpStream, hub: Arc<Hub>) {
    let _ = stream.set_nodelay(true);
    if !wants_websocket(&stream).await {
        answer_plainly(stream).await;
        return;
    }
    let check_path = |request: &Request, response: Response| -> Result<Response, ErrorResponse> {
        if request.uri().path() == "/ws" {
            Ok(response)
        } else {
            let mut refusal = ErrorResponse::new(Some("Not found".into()));
            *refusal.status_mut() = http::StatusCode::NOT_FOUND;
            Err(refusal)
        }
    };
    let Ok(socket) = tokio_tungstenite::accept_hdr_async(stream, check_path).await else {
        return;
    };
    let (mut sink, mut incoming) = socket.split();
    let mut pages = hub.tx.subscribe();

    let hello = json!({ "type": "hello", "info": hub.info(None), "timestamp": now_rfc3339() });
    if sink.send(Message::text(hello.to_string())).await.is_err() {
        return;
    }
    hub.shared.update(|s| {
        s.pages = hub.tx.receiver_count();
        s.event(Event::PageConnected);
    });

    let mut ping = tokio::time::interval(PING_EVERY);
    ping.tick().await;
    let mut heard = Instant::now();
    loop {
        tokio::select! {
            message = pages.recv() => match message {
                Ok(text) => if sink.send(Message::text(text.to_string())).await.is_err() { break },
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            },
            _ = ping.tick() => {
                if heard.elapsed() > PAGE_SILENCE_LIMIT
                    || sink.send(Message::Ping(Default::default())).await.is_err()
                {
                    break;
                }
            }
            message = incoming.next() => match message {
                Some(Ok(Message::Text(text))) => { heard = Instant::now(); hub.page_message(&text) }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                Some(Ok(_)) => heard = Instant::now(),
            },
        }
    }
    drop(pages);
    hub.shared.update(|s| {
        s.pages = hub.tx.receiver_count();
        s.event(Event::PageDisconnected);
    });
}

/// Whether the request on this connection is a WebSocket handshake, read
/// without taking it off the socket.
async fn wants_websocket(stream: &TcpStream) -> bool {
    let read = async {
        let mut buf = [0u8; 4096];
        loop {
            let n = stream.peek(&mut buf).await.ok()?;
            if n == 0 {
                return None;
            }
            let head = &buf[..n];
            if head.windows(4).any(|w| w == b"\r\n\r\n") || n == buf.len() {
                let head = String::from_utf8_lossy(head).to_ascii_lowercase();
                return Some(head.contains("upgrade: websocket"));
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(5), read)
        .await
        .ok()
        .flatten()
        .unwrap_or(false)
}

/// For whoever opens the address in a browser out of habit: the 1.x bridge
/// had its settings there. A sentence, not a page.
async fn answer_plainly(mut stream: TcpStream) {
    use tokio::io::AsyncWriteExt;
    let body = format!(
        "UaHam Bridge {VERSION}\n\n\
         Міст працює. Його налаштування — у вікні програми: іконка в треї біля годинника.\n\
         The bridge is running. Its settings are in the program's window: the icon next to the clock.\n"
    );
    let reply = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(reply.as_bytes()).await;
    let _ = stream.shutdown().await;
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

#[cfg(test)]
pub mod tests_support {
    use super::*;

    pub fn entry(id: u64, outcome: Outcome) -> Entry {
        Entry::Qso(QsoEntry {
            id,
            at: Local::now(),
            qso: Qso::default(),
            source: Source::Wsjtx,
            pages: 2,
            outcome,
        })
    }

    pub fn state() -> State {
        State {
            config: Config::default(),
            config_path: PathBuf::new(),
            wsjtx: ListenerStatus::default(),
            n1mm: ListenerStatus::default(),
            web_port: None,
            web_error: None,
            pages: 0,
            totals: Totals::default(),
            journal: VecDeque::new(),
            resend: Default::default(),
            update: update::Status::default(),
            apply_result: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::tests_support::*;
    use super::*;

    #[test]
    fn two_pages_answering_count_once_and_the_better_answer_stands() {
        let mut s = state();
        s.totals.handed = 1;
        s.journal.push_back(entry(7, Outcome::Handed));
        s.settle(7, Outcome::Failed("timeout".into()));
        assert_eq!(s.totals.failed, 1);
        s.settle(7, Outcome::Saved);
        assert_eq!((s.totals.failed, s.totals.saved), (0, 1));
        s.settle(7, Outcome::Duplicate);
        assert_eq!(
            (s.totals.saved, s.totals.duplicates),
            (1, 0),
            "saved by one page, a duplicate for the other"
        );
        s.settle(99, Outcome::Saved);
        assert_eq!(s.totals.saved, 1, "an unknown id changes nothing");
    }
}
