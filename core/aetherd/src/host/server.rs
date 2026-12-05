//! The two TCP ports a VARA-compatible host expects, wired to the control API.
//!
//! A command port that speaks [`vara`](crate::host::vara), and a data port beside it carrying
//! payload bytes in both directions. The adapter is a *client* of the modem's own control
//! API — it sends `connect`, `send` and `disconnect` and listens for `state`, `ptt` and
//! `data` events — so it needs no privileged access to the station and cannot get at the
//! modem's internals. Everything it can do, a scripted client could do too.
//!
//! One host at a time. The published interface has no notion of several hosts sharing a
//! radio, and two programs taking turns keying one transmitter is not a situation to invent
//! semantics for. A new connection replaces the one attached, as it would on a VARA that had
//! been restarted: RMS Trimode restarts its "VARA program" when a command goes unanswered and
//! opens the ports again without closing the old ones, and a modem that refused the newcomer
//! left the gateway deaf until Trimode itself was restarted (ADR-0096).

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use serde_json::json;

use crate::{
    control::{
        methods::to_base64,
        protocol::{ApiError, ConnectionKind, ControlHandle, Request, Response},
    },
    host::vara::{DEFAULT_COMMAND_PORT, HostAction, HostState, Notification},
    polled::{Closer, PolledStream},
};

/// How the host interface is exposed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostConfig {
    /// Whether to listen at all.
    pub enabled: bool,
    /// Address for the command port. The data port is the next one up.
    pub bind: String,
    /// Print every command line received and every line sent, to standard error. Every
    /// client differs a little in what it sends, and the first run against a new one is
    /// a conversation worth reading verbatim.
    pub trace: bool,
    /// How long a count of bytes still to send goes unsaid before `BUFFER` says it again
    /// (ADR-0109). Not a setting: [`BUFFER_REPEAT`], which the tests shorten.
    pub buffer_repeat: Duration,
    /// How long a program in its own session must have written nothing on the data port, and
    /// been handed nothing, before a `DISCONNECT` that comes while its data is still going is
    /// taken for its inactivity timer (ADR-0134). Not a setting: [`PROGRAM_IDLE`], which the
    /// tests shorten.
    pub program_idle: Duration,
    /// How soon after one held for the program's timer a `DISCONNECT` goes through: the operator
    /// means it (ADR-0134). Not a setting: [`SECOND_DISCONNECT`], which the tests shorten.
    pub second_disconnect: Duration,
}

impl Default for HostConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            bind: format!("127.0.0.1:{DEFAULT_COMMAND_PORT}"),
            trace: false,
            buffer_repeat: BUFFER_REPEAT,
            program_idle: PROGRAM_IDLE,
            second_disconnect: SECOND_DISCONNECT,
        }
    }
}

/// Why the host interface would not start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostError {
    /// An address could not be parsed or bound.
    Bind(String),
}

impl core::fmt::Display for HostError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Bind(detail) => write!(f, "host interface: {detail}"),
        }
    }
}

impl core::error::Error for HostError {}

/// How often to tell a quiet host that the modem is still there.
const KEEPALIVE: Duration = Duration::from_secs(10);

/// The longest a count of bytes still to send goes unsaid in a program's session (ADR-0109).
/// Pat (its VARA driver, Pat-Vara 1.2.0, `vara/conn.go`) waits for room in the buffer, and for the
/// last bytes to go, on `BUFFER` lines alone, and gives up after a minute with none: "write:
/// buffer timeout". The count stands still while a burst goes unacknowledged, and the link holds
/// through two minutes of that on the tone floor (ADR-0033). Mercury found it on the air (its
/// issue 397: a Winlink upload dropped after 93 s near 0 dB) and says the count again after 50 s;
/// so does this.
pub const BUFFER_REPEAT: Duration = Duration::from_secs(50);
/// How long a program must have been quiet in its own session for its `DISCONNECT` to be taken
/// for an inactivity timer (ADR-0134). Winlink Express 1.8.6.0 sends `DISCONNECT` exactly 300 s
/// after its last write to the data port in a P2P session ("P2P session inactivity timeout"),
/// whatever the modem says meanwhile: it writes a whole message at once, so a message that takes
/// longer than five minutes to cross was cut off (WD5EMA's 50 kB file, 2026-11-24, at 224
/// bit/s). A real end comes seconds after the program's last write or the last data it was
/// handed — the `FQ` it sent or read. 240 s is under the 300 with room, and far over any real
/// end (Mercury measured 4.1 s at most over 112 of them, its pull request 581).
pub const PROGRAM_IDLE: Duration = Duration::from_secs(240);
/// A `DISCONNECT` that comes within this of one held for the program's timer goes through: an
/// operator who means it presses Disconnect again (ADR-0134).
pub const SECOND_DISCONNECT: Duration = Duration::from_secs(60);
/// The longest what is queued may take, at the rate the session has delivered, for the
/// program's timer `DISCONNECT` to be held (ADR-0134 §6, the author's choice of 2026-11-25).
/// Past it the transfer could not finish in any time an operator waits: on 2026-11-24 a
/// 161 kB file at 67 bit/s needed about five hours, and Winlink Express said *Disconnecting*
/// every five minutes while the modem carried on. Acted on, the `DISCONNECT` closes the session
/// at once (ADR-0135) and the program hears `DISCONNECTED`.
pub const HOLD_FINISH_S: f64 = 900.0;
/// How long a read waits for the program before the notification path gets a turn.
const POLL: Duration = Duration::from_millis(50);

/// How long `VarAC`'s TUNE button keys the radio: the longest tone the modem plays
/// (`Station::tune`), which the program's `TUNE OFF` cuts short.
const TUNE_S: f64 = 10.0;

/// The longest a host's `DISCONNECTED` waits for the station's closing identifier (ADR-0075):
/// a slave whose session ended without a DISC sends it on its own a link timeout on, listening
/// first. Past it the host is told anyway — it must not wait for ever.
const CLOSING_ID_WAIT: Duration = Duration::from_secs(150);

/// How long a `CONNECTED` held for the end of a listening window waits once the program has
/// heard the call's `PENDING` (ADR-0100). A program holding its scan for a pending call sends no
/// `LISTEN` at all: KK4ODA-1's Trimode, 2026-11-06, logged its scan's `LISTEN=False` and
/// `LISTEN=True` "while … Pending=True" and sent neither, and the `CONNECTED` held for a
/// `LISTEN ON` waited two minutes for one. Its scan finishes the deaf step it is in (half a second)
/// and holds listening, so the `CONNECTED` goes this long after the `PENDING`. Unless its
/// `LISTEN OFF` crossed the `PENDING`: then it holds with `LISTEN` off and ignores the `CONNECTED`,
/// and the adapter says `CANCELPENDING` and tells the call again once it listens (ADR-0100 §4).
const PENDING_SETTLE: Duration = Duration::from_millis(1500);

/// How long after a program's `LISTEN ON` it is told of a call held for it (`PENDING`, then
/// `CONNECTED`). RMS Trimode marks itself listening only once its `LISTEN ON` has been answered,
/// on a thread of its own, and reads what follows the `OK` without waiting for it: a held call's
/// `PENDING` and `CONNECTED` written 1 ms after the `OK` were "ignored while LISTEN=OFF" and the
/// session was never served (the Trimode bench, 2026-11-19 16:28:45), where the same lines 241 ms
/// after it were taken. Its listening window lasts about three seconds.
const LISTEN_ON_SETTLE: Duration = Duration::from_millis(300);

/// The longest a called session's `CONNECTED` waits for the keying of its acceptance to be told
/// as `PTT ON` (ADR-0103). RMS Trimode judges a link hung when no PTT has come for some minutes
/// at the moment it hears `CONNECTED`, and the acceptance's keying, the station's last
/// transmission before it, had never been told. The acceptance goes in the slot the call
/// grants, which opens after the call's end: a both-ways try is taken when its OFDM part is
/// read, 5.4 s before its tone part ends (ADR-0126), and the gap after it holds the level (up
/// to 2 s on a call's last try), the turnaround and answer gap (at most 1.5 s and 2 s) and the
/// keying. 4 s had covered the call before protocol 13, read at its end; on the harness's
/// three-station gateway, run nearer real time, the `CONNECTED` went before the key. One the
/// rules or the keying gate refuse never keys, and the `CONNECTED` goes all the same.
const ACCEPTANCE_KEY_WAIT: Duration = Duration::from_secs(12);

/// A called session's acceptance, between the station taking the call and the program hearing
/// `CONNECTED` (ADR-0103).
#[derive(Debug, Clone, Copy)]
struct Acceptance {
    /// When the station took the call: the `CONNECTED` waits `ACCEPTANCE_KEY_WAIT` from here at
    /// most for the acceptance to key.
    taken: Instant,
    /// The acceptance has keyed.
    keyed: bool,
    /// The program was told so as it happened: a program with `LISTEN` off is told nothing
    /// while it is off, and is told the keying with the `PENDING` once it listens.
    told: bool,
}

/// A running VARA-compatible host interface. Stops when dropped.
pub struct HostServer {
    /// The command port, after any port-zero assignment.
    pub command_address: std::net::SocketAddr,
    /// The data port.
    pub data_address: std::net::SocketAddr,
    running: Arc<AtomicBool>,
    /// Whether a host program holds the command port right now. Shared with the status
    /// display, which is how an operator sees that Winlink Express or Pat is attached.
    pub connected: Arc<AtomicBool>,
    /// What the adapter has to say for the daemon's log, taken by the run loop
    /// ([`take_notes`](Self::take_notes)): a program attaching, leaving or replaced, and a
    /// `CONNECTED` held for a scanning one.
    pub notes: Notes,
}

/// Lines for the daemon's log, kept by the adapter's threads until the run loop takes them.
pub type Notes = Arc<Mutex<Vec<crate::kiss::Note>>>;

/// Keep a line for the log; the oldest go first if nobody is taking them.
/// How long what this station has queued would take at the rate its session has delivered, and
/// that rate in bit/s, when it is longer than [`HOLD_FINISH_S`] (ADR-0134 §6); `None` when it would
/// go in time, or while the modem cannot say (the session's rate is known only after its data has
/// been acknowledged for half a minute, ADR-0135).
fn hopeless_queue(handle: &ControlHandle) -> Option<(f64, f64)> {
    let status = handle.call(request("status", json!({}))).ok()?.result?;
    let finish_s = status["queue_finish_s"].as_f64()?;
    let rate_bps = status["session_rate_bps"].as_f64().unwrap_or(0.0);
    (finish_s > HOLD_FINISH_S).then_some((finish_s, rate_bps))
}

/// Milliseconds since the epoch, as the status reports times.
fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn note(notes: &Notes, warn: bool, text: impl Into<String>) {
    if let Ok(mut notes) = notes.lock() {
        if notes.len() >= 256 {
            notes.remove(0);
        }
        notes.push(crate::kiss::Note {
            warn,
            text: text.into(),
        });
    }
}

impl std::fmt::Debug for HostServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostServer")
            .field("command", &self.command_address)
            .field("data", &self.data_address)
            .finish_non_exhaustive()
    }
}

impl Drop for HostServer {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
        for address in [self.command_address, self.data_address] {
            let _ = TcpStream::connect_timeout(&address, Duration::from_millis(200));
        }
    }
}

/// The payload stream shared between the data connection and the command loop.
#[derive(Debug, Default)]
struct DataPipe {
    /// Bytes the host wrote, waiting to be handed to the modem.
    to_radio: Vec<u8>,
    /// Bytes the modem delivered, waiting to go to the host.
    to_host: Vec<u8>,
}

impl HostServer {
    /// Bind both ports and start serving.
    ///
    /// # Errors
    /// If either address cannot be bound. The data port is the command port plus one, which
    /// is what every client of the published interface expects.
    pub fn start(
        config: &HostConfig,
        handle: ControlHandle,
        flags: crate::kiss::HostFlags,
    ) -> Result<Self, HostError> {
        let (command, data) = bind_pair(&config.bind)?;
        let command_address = command
            .local_addr()
            .map_err(|e| HostError::Bind(format!("{e}")))?;
        let data_address = data
            .local_addr()
            .map_err(|e| HostError::Bind(format!("{e}")))?;

        let running = Arc::new(AtomicBool::new(true));
        let pipe: Arc<Mutex<DataPipe>> = Arc::new(Mutex::new(DataPipe::default()));
        let busy = Arc::new(AtomicBool::new(false));
        let connected = Arc::clone(&flags.attached);
        let notes: Notes = Arc::default();

        spawn_data_loop(
            data,
            Arc::clone(&pipe),
            Arc::clone(&running),
            Arc::clone(&notes),
            config.trace,
        )?;
        spawn_command_loop(
            command,
            Shared {
                handle,
                pipe,
                busy,
                running: Arc::clone(&running),
                flags,
                notes: Arc::clone(&notes),
                trace: config.trace,
                buffer_repeat: config.buffer_repeat,
                program_idle: config.program_idle,
                second_disconnect: config.second_disconnect,
            },
        )?;

        Ok(Self {
            command_address,
            data_address,
            running,
            connected,
            notes,
        })
    }

    /// The adapter's lines for the log since the last call.
    #[must_use]
    pub fn take_notes(&self) -> Vec<crate::kiss::Note> {
        self.notes
            .lock()
            .map(|mut notes| std::mem::take(&mut *notes))
            .unwrap_or_default()
    }
}

/// What every connection of the command port shares.
#[derive(Clone)]
struct Shared {
    handle: ControlHandle,
    pipe: Arc<Mutex<DataPipe>>,
    busy: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    flags: crate::kiss::HostFlags,
    notes: Notes,
    trace: bool,
    buffer_repeat: Duration,
    program_idle: Duration,
    second_disconnect: Duration,
}

/// Bind the command port and the data port beside it.
///
/// Every client of the published interface assumes the data port is the command port plus
/// one, so they have to be taken together. Asking for port zero means "any free pair", which
/// needs a search: the operating system hands out one ephemeral port at a time and has no
/// notion of a consecutive pair, so a candidate is probed and retried until both are free.
/// A scanning host's beat, learned from its own `LISTEN` commands, so that a `CONNECTED` is
/// not written in the last moments of a listening window. RMS Trimode turns LISTEN off for the
/// half second it is deaf between scan steps and ignores a CONNECTED that arrives then
/// (ADR-0051). Held for a LISTEN that is already off, the CONNECTED still raced one written just
/// before the host's LISTEN OFF: each end sent its line before reading the other's, the adapter
/// believed the host listening and the host believed itself deaf — found by the soak runner
/// (`soak-40022`, 2026-10-08). Near the end of a window the two cross; so there the CONNECTED
/// waits for the next LISTEN on, as it would in the deaf blip.
#[derive(Debug, Default, Clone)]
struct Scan {
    /// When LISTEN last went on.
    on_since: Option<Instant>,
    /// The last few listening windows, LISTEN on to LISTEN off.
    windows: Vec<Duration>,
}

impl Scan {
    /// How many windows are kept, and how many make a beat.
    const KEEP: usize = 4;
    const BEAT: usize = 2;
    /// The least of the end of a window kept clear.
    const LEAST_GUARD: Duration = Duration::from_millis(50);

    /// LISTEN went from `was` to `now_on` at `at`.
    fn listen(&mut self, was: bool, now_on: bool, at: Instant) {
        match (was, now_on) {
            (false, true) => self.on_since = Some(at),
            (true, false) => {
                if let Some(since) = self.on_since.take() {
                    self.windows.push(at.saturating_duration_since(since));
                    if self.windows.len() > Self::KEEP {
                        self.windows.remove(0);
                    }
                }
            }
            _ => {}
        }
    }

    /// Whether a CONNECTED written at `at` could cross the host's next LISTEN OFF: the host
    /// scans (two windows seen), and `at` lies in the last quarter of the shortest of them.
    /// A host that has stopped scanning — its window run well past the beat with no LISTEN OFF
    /// — is listening, not late.
    fn late(&self, at: Instant) -> bool {
        let Some(since) = self.on_since else {
            return false;
        };
        if self.windows.len() < Self::BEAT {
            return false;
        }
        let Some(&window) = self.windows.iter().min() else {
            return false;
        };
        let guard = (window / 4).max(Self::LEAST_GUARD);
        let open = at.saturating_duration_since(since);
        open + guard >= window && open < window * 2
    }
}

/// Whether the program has been listening long enough to take what is said of a call: `LISTEN`
/// on, and on for `LISTEN_ON_SETTLE` since it last came on.
fn listening_settled(host: &HostState, on_since: Option<Instant>, now: Instant) -> bool {
    host.listening
        && on_since.is_none_or(|at| now.saturating_duration_since(at) >= LISTEN_ON_SETTLE)
}

fn bind_pair(address: &str) -> Result<(TcpListener, TcpListener), HostError> {
    let wanted: std::net::SocketAddr = address
        .parse()
        .map_err(|e| HostError::Bind(format!("{address} is not an address: {e}")))?;

    if wanted.port() != 0 {
        let command = TcpListener::bind(wanted).map_err(|e| {
            HostError::Bind(if e.kind() == std::io::ErrorKind::AddrInUse {
                format!(
                    "{wanted} is already in use: another modem — VARA itself, perhaps — or \
                     another aetherd is listening there. Stop it, or change [host] bind"
                )
            } else {
                format!("cannot listen on {wanted}: {e}")
            })
        })?;
        let mut data_address = wanted;
        data_address.set_port(wanted.port() + 1);
        let data = TcpListener::bind(data_address).map_err(|e| {
            HostError::Bind(format!(
                "the command port bound but the data port {data_address} did not: {e}. \
                 Clients expect them to be consecutive, so both have to be free."
            ))
        })?;
        return Ok((command, data));
    }

    let mut last = String::new();
    for _ in 0..32 {
        // let the system pick a port, then claim that one and its neighbour explicitly
        let Ok(probe) = TcpListener::bind(wanted) else {
            continue;
        };
        let Ok(chosen) = probe.local_addr() else {
            continue;
        };
        drop(probe);
        let mut data_address = chosen;
        let Some(next) = chosen.port().checked_add(1) else {
            continue;
        };
        data_address.set_port(next);
        match (TcpListener::bind(chosen), TcpListener::bind(data_address)) {
            (Ok(command), Ok(data)) => return Ok((command, data)),
            (command, data) => {
                last = match (command, data) {
                    (Err(e), _) | (_, Err(e)) => e.to_string(),
                    _ => unreachable!("both succeeded in the arm above"),
                };
            }
        }
    }
    Err(HostError::Bind(format!(
        "could not find a free consecutive port pair: {last}"
    )))
}

fn spawn_data_loop(
    listener: TcpListener,
    pipe: Arc<Mutex<DataPipe>>,
    running: Arc<AtomicBool>,
    notes: Notes,
    trace: bool,
) -> Result<(), HostError> {
    std::thread::Builder::new()
        .name("aetherd-host-data".to_owned())
        .spawn(move || {
            // The connection served now, and a count of them: a newer one replaces it. A host
            // that opens the data port again has let go of the old one whether it closed it or
            // not — Trimode's restart of its "VARA program" does not — and a port that served
            // the old one alone would never have read a byte from the new (ADR-0096).
            let generation = Arc::new(std::sync::atomic::AtomicU64::new(0));
            let mut current: Option<Closer> = None;
            for stream in listener.incoming() {
                if !running.load(Ordering::Relaxed) {
                    return;
                }
                let Ok(stream) = stream else { continue };
                // counted first, so the old connection's thread knows it was let go, not
                // closed, when the close wakes it
                let mine = generation.fetch_add(1, Ordering::SeqCst) + 1;
                if let Some(old) = current.take() {
                    old.close();
                }
                // What an older connection wrote and was not sent was its program's, and goes
                // with it. Dropped here, not when a program attaches to the command port: a
                // program that opens both ports and writes at once can have its first bytes in
                // the pipe before the command port's thread has taken it, and a reset there
                // lost them (`payload_written_to_the_data_port_reaches_the_modem`, flaky under
                // load). The old connection appends only while it is current, under this lock,
                // so nothing of it lands after the reset.
                if let Ok(mut pipe) = pipe.lock() {
                    pipe.to_radio.clear();
                }
                data_note(&notes, trace, mine, "opened by the program");
                // each read waits at most `POLL`, never on a read timeout on the socket
                // (`polled.rs`)
                let reader = match PolledStream::new(&stream, POLL, "aetherd-host-data-read") {
                    Ok(reader) => reader,
                    Err(error) => {
                        data_note(&notes, trace, mine, &format!("failed: {error}"));
                        continue;
                    }
                };
                current = Some(reader.closer());
                let (pipe, running, generation, notes) = (
                    Arc::clone(&pipe),
                    Arc::clone(&running),
                    Arc::clone(&generation),
                    Arc::clone(&notes),
                );
                let _ = std::thread::Builder::new()
                    .name("aetherd-host-data-conn".to_owned())
                    .spawn(move || {
                        let end = serve_data(&stream, reader, &pipe, &running, &|| {
                            generation.load(Ordering::SeqCst) == mine
                        });
                        match end {
                            DataEnd::Stopped => {}
                            DataEnd::Closed => {
                                data_note(&notes, trace, mine, "closed by the program");
                            }
                            DataEnd::Replaced => {
                                data_note(&notes, trace, mine, "let go for a newer one");
                            }
                            DataEnd::Failed(error) => {
                                data_note(&notes, trace, mine, &format!("failed: {error}"));
                            }
                        }
                    });
            }
        })
        .map(|_| ())
        .map_err(|e| HostError::Bind(format!("cannot start the data thread: {e}")))
}

/// Say for the log when a program opens or closes the data port. Whether RMS Trimode closes its
/// data connection after it writes `FQ`, as its way of asking the modem to hang up once that is
/// sent, is what the next gateway session should show: the rest of the published interface has
/// nothing it could be (the bench of 2026-11-07).
fn data_note(notes: &Notes, trace: bool, connection: u64, what: &str) {
    let text = format!("data port: connection {connection} {what}");
    if trace {
        eprintln!("host data: connection {connection} {what}");
    }
    note(notes, false, text);
}

/// Why a data connection stopped being served.
#[derive(Debug, PartialEq, Eq)]
enum DataEnd {
    /// The adapter is shutting down.
    Stopped,
    /// The program closed it.
    Closed,
    /// The program opened another, which is served now.
    Replaced,
    /// Reading or writing it failed.
    Failed(String),
}

/// Move payload bytes both ways for one data connection, while it is the current one.
fn serve_data(
    stream: &TcpStream,
    mut reader: PolledStream,
    pipe: &Arc<Mutex<DataPipe>>,
    running: &AtomicBool,
    current: &dyn Fn() -> bool,
) -> DataEnd {
    let mut writer = stream;
    let mut buffer = [0u8; 8192];
    loop {
        if !running.load(Ordering::Relaxed) {
            return DataEnd::Stopped;
        }
        if !current() {
            return DataEnd::Replaced;
        }
        match reader.read(&mut buffer) {
            // a connection shut down for a newer one reads as closed too
            Ok(0) if !current() => return DataEnd::Replaced,
            Ok(0) => return DataEnd::Closed,
            Ok(count) => {
                // a connection let go for a newer one adds nothing after the newer one's reset
                if let Ok(mut pipe) = pipe.lock() {
                    if !current() {
                        return DataEnd::Replaced;
                    }
                    pipe.to_radio.extend_from_slice(&buffer[..count]);
                }
            }
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock
                    || error.kind() == std::io::ErrorKind::TimedOut => {}
            // the newer connection shut this one down: it was let go, not lost
            Err(_) if !current() => return DataEnd::Replaced,
            Err(error) => return DataEnd::Failed(error.to_string()),
        }

        let outbound = pipe
            .lock()
            .map(|mut pipe| std::mem::take(&mut pipe.to_host))
            .unwrap_or_default();
        if !outbound.is_empty()
            && let Err(error) = writer.write_all(&outbound)
        {
            return if current() {
                DataEnd::Failed(error.to_string())
            } else {
                DataEnd::Replaced
            };
        }
    }
}

/// How long a new connection waits for the one it replaces to let go.
const TAKEOVER_WAIT: Duration = Duration::from_secs(3);

fn spawn_command_loop(listener: TcpListener, shared: Shared) -> Result<(), HostError> {
    let taken = Arc::clone(&shared.flags.attached);
    std::thread::Builder::new()
        .name("aetherd-host-cmd".to_owned())
        .spawn(move || {
            // the connection attached now, and when its program last said anything
            let mut current: Option<(Closer, Arc<Mutex<Instant>>)> = None;
            for stream in listener.incoming() {
                if !shared.running.load(Ordering::Relaxed) {
                    return;
                }
                let Ok(stream) = stream else { continue };
                let peer = stream
                    .peer_addr()
                    .map_or_else(|_| "an unknown address".to_owned(), |peer| peer.to_string());
                if taken.load(Ordering::SeqCst) {
                    // One host at a time, the newest: a program that connects again has let
                    // go of the old connection whether or not it closed it. RMS Trimode,
                    // restarting its "VARA program", opened the port again every two minutes
                    // and was told WRONG for nine, the gateway deaf, until it was restarted by
                    // hand (KK4ODA-1, 2026-10-25). The old connection is shut and its thread
                    // given a moment to put the flags back before this one takes them.
                    let quiet = current
                        .as_ref()
                        .and_then(|(_, said)| said.lock().ok().map(|at| at.elapsed()))
                        .map_or(0, |quiet| quiet.as_secs());
                    if let Some((old, _)) = current.take() {
                        old.close();
                    }
                    let deadline = Instant::now() + TAKEOVER_WAIT;
                    while taken.load(Ordering::SeqCst) && Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    if taken.load(Ordering::SeqCst) {
                        note(
                            &shared.notes,
                            true,
                            format!(
                                "a program connected from {peer} and was refused: the one \
                                 attached would not let go"
                            ),
                        );
                        let _ = (&stream).write_all(b"WRONG\r");
                        continue;
                    }
                    note(
                        &shared.notes,
                        true,
                        format!(
                            "a program connected from {peer} while another was attached \
                             (quiet {quiet} s): it replaces it, as on a VARA started again"
                        ),
                    );
                } else {
                    note(
                        &shared.notes,
                        false,
                        format!("a program attached from {peer}"),
                    );
                }
                // each read waits at most `POLL`, never on a read timeout on the socket
                // (`polled.rs`)
                let Ok(reader) = PolledStream::new(&stream, POLL, "aetherd-host-read") else {
                    let _ = (&stream).write_all(b"WRONG\r");
                    continue;
                };
                taken.store(true, Ordering::SeqCst);
                // a newcomer is not sent what the modem delivered to the last program and it
                // did not read. What the last program wrote and was not sent goes when the
                // newcomer opens the data port (`spawn_data_loop`): its own first bytes may be
                // in the pipe already, written the moment it connected.
                if let Ok(mut pipe) = shared.pipe.lock() {
                    pipe.to_host.clear();
                }
                let said = Arc::new(Mutex::new(Instant::now()));
                current = Some((reader.closer(), Arc::clone(&said)));
                // A connection is served on its own thread so the listener keeps accepting.
                // Without that a second host would never be answered, which looks to its
                // operator exactly like a hung radio.
                let shared = shared.clone();
                let spawned = std::thread::Builder::new()
                    .name("aetherd-host-conn".to_owned())
                    .spawn(move || {
                        serve_commands(&stream, reader, &shared, &said);
                        note(
                            &shared.notes,
                            false,
                            format!("the program from {peer} left"),
                        );
                        // what this host said about the KISS port goes with it; the station
                        // takes back its bandwidth too, on the run loop's next pass (ADR-0026).
                        // Its claim on callsigns went as `serve_commands` returned, with its
                        // connection — before `attached` goes false, so a program that replaces
                        // it claims after the old claim is gone (ADR-0106)
                        let flags = &shared.flags;
                        flags.chat.store(false, Ordering::SeqCst);
                        flags.ignore_dcd.store(false, Ordering::SeqCst);
                        flags.cw_id.store(false, Ordering::SeqCst);
                        flags.disconnect_held_ms.store(0, Ordering::SeqCst);
                        flags.attached.store(false, Ordering::SeqCst);
                    });
                if spawned.is_err() {
                    taken.store(false, Ordering::SeqCst);
                }
            }
        })
        .map(|_| ())
        .map_err(|e| HostError::Bind(format!("cannot start the command thread: {e}")))
}

/// One host connection: commands in, replies and notifications out. `said` is when the
/// program last sent a line.
#[allow(clippy::too_many_lines)]
fn serve_commands(
    stream: &TcpStream,
    reader: PolledStream,
    shared: &Shared,
    said: &Mutex<Instant>,
) {
    let Shared {
        handle,
        pipe,
        busy,
        running,
        flags,
        notes,
        trace,
        buffer_repeat,
        program_idle,
        second_disconnect,
    } = shared;
    let trace = *trace;
    let buffer_repeat = *buffer_repeat;
    let program_idle = *program_idle;
    let second_disconnect = *second_disconnect;
    // This program's own connection to the modem: its requests carry it, the callsigns it
    // claims are held by it, and the sessions they bring up are its own — told it by the
    // `owner` of the state events. When it goes, its claim goes with it (ADR-0106).
    let program = handle.open(ConnectionKind::Host);
    let mine = program.id().id;
    let handle = program.handle();
    let mut reader = BufReader::new(reader);
    let mut writer = stream;
    let mut host = HostState::default();
    // the bandwidth the station runs decides which `BW<n>` is accepted and what
    // `CONNECTED` reports; asked once, when the host connects
    let capabilities = handle
        .call(request("capabilities", json!({})))
        .ok()
        .and_then(|response| response.result)
        .unwrap_or(serde_json::Value::Null);
    if let Some(hz) = capabilities["bandwidth_hz"]
        .as_u64()
        .and_then(|hz| u32::try_from(hz).ok())
    {
        host.bandwidth_hz = hz;
    }
    // the net bit rate of each mode, for the BITRATE line a host shows as the link speed
    let mut bit_rates = bit_rates_of(&capabilities);
    let mut last_mode: Option<usize> = None;
    let events = handle.subscribe();
    let mut last_keepalive = std::time::Instant::now();
    // when a BUFFER line last went, whatever said it (ADR-0109)
    let mut buffer_said = Instant::now();
    let mut connected_to: Option<String> = None;
    // a call this host placed that has neither come up nor been said to have ended: a host
    // waits for CONNECTED or DISCONNECTED after its CONNECT, and would wait for ever on neither
    let mut calling = false;
    // A `connected` the station formed while the host's LISTEN was off, held until it is on
    // again. A scanning RMS (Trimode) toggles LISTEN off for the fraction of a second it is
    // deaf between scan steps, and ignores a CONNECTED that lands in that window ("Ignoring
    // CONNECTED while LISTEN=FALSE"); answering a call takes a second or two over the air, so
    // the CONNECTED can arrive in a later deaf blip than the listening window the call was
    // answered in. The session is up on both modems — only the host has to hear of it while it
    // is listening, so the notification waits for the next LISTEN on (ADR-0051, the RMS Trimode
    // bench 2026-10-07).
    let mut pending_connected: Option<serde_json::Value> = None;
    // A `DISCONNECTED` held for the station's closing identifier (ADR-0075): told the session
    // is over, VarAC goes back to its calling frequency, a scanning Trimode changes channel and
    // Winlink Express may place its next call — over the Morse that ends the session. Said once
    // the identifier has gone out (`identified`), or after `CLOSING_ID_WAIT` whatever happened.
    let mut disconnect_held: Option<Instant> = None;
    let mut scan = Scan::default();
    // PENDING said for a call whose CONNECTED is held: should the session end before the
    // CONNECTED is said, the host hears CANCELPENDING, as from VARA
    let mut pending_said = false;
    // when that PENDING was said: a program holding its scan for it sends no LISTEN, so the
    // CONNECTED waits `PENDING_SETTLE` from here, not for a LISTEN ON (ADR-0100)
    let mut pending_at: Option<Instant> = None;
    // A session is up, or its closing identifier still to go, that the program was not told
    // of: the panel's, or a call answered while the program was not listening. A program that
    // does not key the radio hears no PTT for it (ADR-0096). A call it heard the PENDING of is
    // its own, CONNECTED or not yet.
    let mut untold = false;
    // A called session's acceptance, from its `connected` to its CONNECTED: the CONNECTED waits
    // for it to key, at most `ACCEPTANCE_KEY_WAIT`, and comes after a PTT ON for it. Trimode
    // judges a link hung when it hears CONNECTED with no PTT for minutes, and the acceptance had
    // been the one keying never told (ADR-0103).
    let mut acceptance: Option<Acceptance> = None;
    // the station is keyed now, whether the program was told or not
    let mut keyed_now = false;
    // the CONNECTED held now was held for the program to be listening, which the log says
    let mut held_for_listen = false;
    // the program was told PTT ON and has not been told PTT OFF
    let mut ptt_told = false;
    // the PENDING of a call taken while the program had LISTEN off went the moment it listened
    // again, and it has not turned LISTEN off since: it heard it, so the CONNECTED does not
    // say it a second time
    let mut pending_on_listen = false;
    // when the program last turned LISTEN on: it is told of a held call `LISTEN_ON_SETTLE` after
    let mut listen_on_at: Option<Instant> = None;
    // A PENDING said for a frame that may be a call while it arrives, before it is decoded
    // (ADR-0138): a scanning program holds its scan, and the radio stays on the dial the call
    // is coming in on. It becomes the call's PENDING if the call is taken; if not, the program
    // hears CANCELPENDING and scans on.
    let mut arrival_pending = false;
    // A PENDING said for a control-API radio lease (ADR-0146): holds across LISTEN OFF, unlike
    // arrival_pending. Cleared only on radio.release or the holding connection dropping.
    let mut lease_pending = false;

    // Since when the program, in its own session, has written nothing on the data port and been
    // handed nothing (from the CONNECTED it was told), and when a DISCONNECT of its was last
    // taken for its inactivity timer and not acted on (ADR-0134)
    let mut program_quiet_since = Instant::now();
    let mut was_connected = false;
    let mut timer_disconnect_held: Option<Instant> = None;

    let say = |writer: &mut &TcpStream, line: &str| -> bool {
        if trace {
            eprintln!("host -> {line}");
        }
        // the published interface terminates every line with a carriage return
        writer.write_all(format!("{line}\r").as_bytes()).is_ok()
    };

    // A host that has just attached is told the queue is empty. VarAC sends nothing on
    // the data port until it has heard how full the modem's buffer is, and a modem that
    // only reported changes never told it — found on the bench, where a ping sat for
    // ninety seconds with both ends waiting for the other
    if !say(&mut writer, &Notification::Buffer(0).line()) {
        return;
    }
    // A modem whose sound card would not open runs on silence and can neither hear nor
    // transmit; VARA tells its host MISSING SOUNDCARD, and a gateway's host acts on it
    let status = handle
        .call(request("status", json!({})))
        .ok()
        .and_then(|reply| reply.result)
        .unwrap_or(serde_json::Value::Null);
    let audio_fault = !status["audio_fault"].is_null();
    // A program attached decides whether the station's own callsigns are answered — not
    // until it says LISTEN ON, VARA's default — until its MYCALL names others (ADR-0106)
    if let Some(own) = status["own_callsigns"]
        .as_array()
        .filter(|own| !own.is_empty())
    {
        let _ = handle.call(request("claim", json!({ "callsigns": own })));
    }
    if audio_fault && !say(&mut writer, &Notification::MissingSoundcard.line()) {
        return;
    }

    // a CQ's beacon asked of the modem, its OK or WRONG still to say
    let mut beacon: Option<BeaconAsk> = None;

    while running.load(Ordering::Relaxed) {
        // ── the modem's answer to a CQ ────────────────────────────────
        // Waited for here, at most a read's wait, and not on the command: what the modem says
        // meanwhile still goes below, so a slow pass holds back no PTT ON (ADR-0106). No other
        // command is read until the CQ is answered, so the replies keep the commands' order.
        if let Some(asked) = beacon.take() {
            match asked.answer(POLL, handle, notes) {
                BeaconAnswer::Waiting(asked) => beacon = Some(asked),
                BeaconAnswer::Said(reply) => {
                    if !say(&mut writer, reply) {
                        return;
                    }
                }
            }
        }

        // ── commands from the host ────────────────────────────────────
        let mut line = Vec::new();
        let read = if beacon.is_some() {
            LineResult::Idle
        } else {
            read_line(&mut reader, &mut line)
        };
        match read {
            LineResult::Closed => return,
            LineResult::Idle => {}
            LineResult::Line => {
                if let Ok(mut at) = said.lock() {
                    *at = Instant::now();
                }
                let text = String::from_utf8_lossy(&line).to_string();
                if trace {
                    eprintln!("host <- {}", text.trim());
                }
                let was_listening = host.listening;
                let outcome = host.command(&text);
                scan.listen(was_listening, host.listening, Instant::now());
                // `CHAT ON` and `IGNOREKISSDCD ON` govern the KISS port while this host is here
                flags.chat.store(host.recorded.chat, Ordering::SeqCst);
                flags
                    .ignore_dcd
                    .store(host.recorded.ignore_kiss_dcd, Ordering::SeqCst);
                flags.cw_id.store(host.cw_id, Ordering::SeqCst);
                // and `LISTEN` whether calls to the callsigns it holds are answered — told, not
                // asked: this thread must not stand a slow pass still while the modem keys, or a
                // program that keys the radio hears its PTT ON late (ADR-0106)
                if host.listening != was_listening {
                    let _ = handle.tell(request("listen", json!({ "enabled": host.listening })));
                }
                for reply in &outcome.replies {
                    if !say(&mut writer, reply) {
                        return;
                    }
                    if reply.starts_with("BUFFER") {
                        buffer_said = Instant::now();
                    }
                }
                // When LISTEN last went on, and a LISTEN OFF ends the PENDING said as it came
                // back (`pending_on_listen`)
                if host.listening && !was_listening {
                    listen_on_at = Some(Instant::now());
                }
                if !host.listening {
                    pending_on_listen = false;
                }
                // A LISTEN OFF after the PENDING of a call whose CONNECTED is not yet said: the
                // program's scan had decided its deaf step before the PENDING arrived. Trimode
                // then holds its scan for the call with LISTEN off, says no LISTEN ON while the
                // call is pending, and ignores the CONNECTED ("Ignoring CONNECTED while
                // LISTEN=FALSE", the Trimode bench, 2026-11-19 19:59:08; the session it was
                // never told of lasted until the caller left). Told CANCELPENDING it restarts its
                // scan and listens again within two seconds (KK4ODA-1, 2026-11-06), and the call
                // is told afresh: PENDING, then CONNECTED (ADR-0100 §4).
                if was_listening && !host.listening && pending_said && pending_connected.is_some() {
                    if trace {
                        eprintln!(
                            "host (CANCELPENDING: LISTEN OFF crossed the PENDING; the call is \
                             told again once the program listens)"
                        );
                    }
                    note(
                        notes,
                        false,
                        "the program turned LISTEN off after the call's PENDING: CANCELPENDING, \
                         and the call is told again once it listens",
                    );
                    if !say(&mut writer, &Notification::CancelPending.line()) {
                        return;
                    }
                    pending_said = false;
                    pending_at = None;
                    held_for_listen = true;
                    untold = true;
                }
                // A LISTEN OFF after the PENDING said for a frame still arriving: the program's
                // scan had decided its deaf step, and a program scanning its channels moves the
                // radio in it. CANCELPENDING restarts its scan; a call in that frame is not
                // answered (`Station::listened_throughout`), and the caller's next try comes
                // (ADR-0138).
                if was_listening && !host.listening && arrival_pending {
                    arrival_pending = false;
                    if pending_connected.is_none() && connected_to.is_none() {
                        // a radio lease's PENDING stays (ADR-0146): LISTEN OFF must not restart
                        // linbpq's scan while RadioPost still holds the dial
                        if !lease_pending {
                            if trace {
                                eprintln!(
                                    "host (CANCELPENDING: LISTEN OFF crossed the PENDING of a \
                                     frame still arriving)"
                                );
                            }
                            if !say(&mut writer, &Notification::CancelPending.line()) {
                                return;
                            }
                            pending_said = false;
                            pending_at = None;
                        }
                    }
                }
                let own = connected_to.is_some() || calling;
                // Winlink Express's P2P inactivity timer (ADR-0134): a DISCONNECT from a program
                // that has written nothing and been handed nothing for `program_idle`, while its
                // own data is still going out, is its timer and not its operator. It is answered
                // OK (already said) and not acted on, and the transfer goes on; a second one
                // within `SECOND_DISCONNECT`, or ABORT, ends the session.
                let timer = outcome.action == HostAction::Disconnect
                    && connected_to.is_some()
                    && !calling
                    && host.buffer > 0
                    && program_quiet_since.elapsed() >= program_idle
                    && timer_disconnect_held.is_none_or(|at| at.elapsed() >= second_disconnect);
                // ... unless what is queued could not go within `HOLD_FINISH_S` at the rate the
                // session has delivered (ADR-0134 §6): then the DISCONNECT is acted on, and the
                // session closes at once without it (ADR-0135)
                let hopeless = if timer { hopeless_queue(handle) } else { None };
                if timer && hopeless.is_none() {
                    timer_disconnect_held = Some(Instant::now());
                    flags.disconnect_held_ms.store(unix_ms(), Ordering::SeqCst);
                    if trace {
                        eprintln!("host (DISCONNECT held: the program's inactivity timer)");
                    }
                    note(
                        notes,
                        false,
                        format!(
                            "the program asked to disconnect {} s after it last wrote or was \
                             handed data, with {} bytes of its own still going: taken for its \
                             inactivity timer and not acted on, so the transfer goes on. A \
                             second DISCONNECT within a minute, or ABORT, ends the session",
                            program_quiet_since.elapsed().as_secs(),
                            host.buffer
                        ),
                    );
                } else {
                    if let Some((finish_s, rate_bps)) = hopeless {
                        if trace {
                            eprintln!("host (DISCONNECT acted on: the transfer could not finish)");
                        }
                        note(
                            notes,
                            false,
                            format!(
                                "the program asked to disconnect {} s after it last wrote or was \
                                 handed data, with {} bytes of its own still going, which at this \
                                 session's {rate_bps:.0} bit/s would take about {:.0} min, more \
                                 than the {:.0} a held DISCONNECT waits for: acted on, and the \
                                 session closes without them",
                                program_quiet_since.elapsed().as_secs(),
                                host.buffer,
                                finish_s / 60.0,
                                HOLD_FINISH_S / 60.0
                            ),
                        );
                    }
                    match apply(&outcome.action, own, handle, &mut host, &mut writer, &say) {
                        Applied::Done => {}
                        // Armed as soon as the modem has taken the call. What the modem said
                        // before then — the `disconnected` of a call just aborted — was sent
                        // before the answer to the command that caused it, and has been read by
                        // now: the daemon publishes what a request sets in motion before its
                        // reply
                        Applied::Calling => calling = true,
                        Applied::Beacon(asked) => beacon = Some(asked),
                        Applied::Closed => return,
                    }
                }
            }
        }

        // ── a connection held for the host's LISTEN to come back ───────
        // The command just read may have been the LISTEN on that lets a scanning host hear the
        // CONNECTED it would otherwise ignore; emit it now that it is listening. A program that
        // heard the call's PENDING holds its scan and sends no LISTEN until the call is
        // connected or cancelled, so after it the CONNECTED waits `PENDING_SETTLE`, no more
        // (ADR-0100). PENDING is said again with it: the first may have reached a program
        // already deaf.
        // It also waits for its acceptance's PTT ON to be told, or `ACCEPTANCE_KEY_WAIT` if the
        // acceptance never keys (ADR-0103).
        // A call taken while the program had LISTEN off: its PENDING once the program has been
        // listening `LISTEN_ON_SETTLE`, before anything more of the call's acceptance. It holds
        // its scan for it, and hears the acceptance's keying after it. Said with the CONNECTED
        // instead, it came after the keying of a station the host keys, which the program hears
        // whether it listens or not: Trimode heard PTT ON, PENDING, CONNECTED, PTT OFF (the
        // Trimode bench, 2026-11-19 16:14:23; ADR-0096, ADR-0103 §5).
        let heard_listening = listening_settled(&host, listen_on_at, Instant::now());
        if heard_listening && pending_connected.is_some() && !pending_said {
            if trace {
                eprintln!("host (PENDING now: the program listens again)");
            }
            if !say(&mut writer, &Notification::Pending.line()) {
                return;
            }
            pending_said = true;
            pending_at = Some(Instant::now());
            pending_on_listen = true;
            untold = false;
        }
        let listening_again = heard_listening && !scan.late(Instant::now());
        let settled = pending_at.is_some_and(|at| at.elapsed() >= PENDING_SETTLE);
        let unkeyed = acceptance
            .as_ref()
            .is_some_and(|a| !a.keyed && a.taken.elapsed() < ACCEPTANCE_KEY_WAIT);
        if pending_connected.is_some() && (listening_again || settled) && !unkeyed {
            let data = pending_connected.take().unwrap_or_default();
            let accepted = acceptance.take();
            if accepted.as_ref().is_some_and(|a| !a.keyed) {
                note(
                    notes,
                    true,
                    format!(
                        "CONNECTED for the call from {} said without PTT ON: its acceptance \
                         did not key within {} s",
                        remote_of(&data),
                        ACCEPTANCE_KEY_WAIT.as_secs()
                    ),
                );
            }
            let held = std::mem::take(&mut held_for_listen);
            if held {
                note(
                    notes,
                    false,
                    format!(
                        "CONNECTED for the call from {} said: {}",
                        remote_of(&data),
                        if listening_again {
                            "the program is listening"
                        } else {
                            "the program holds its scan for the PENDING"
                        }
                    ),
                );
            }
            // PENDING again with a CONNECTED held for LISTEN, or the first time if the program
            // had LISTEN off when the call was taken: either way before the acceptance's keying.
            // Not again if it went as the program listened again and LISTEN has stayed on.
            if (!pending_said || (held && !pending_on_listen))
                && !say(&mut writer, &Notification::Pending.line())
            {
                return;
            }
            pending_on_listen = false;
            // That keying, told now if the program had LISTEN off while it went: a program told
            // CONNECTED with no PTT for minutes takes the link for hung, whichever moment the call
            // landed in its scan (ADR-0103 §2.3). It has just said LISTEN ON and heard PENDING, so
            // it holds its scan for the call and the PTT ON holds back no LISTEN of its scan's.
            if let Some(a) = accepted
                && a.keyed
                && !a.told
            {
                if trace {
                    eprintln!("host (the acceptance's keying, told now: LISTEN was off)");
                }
                if !say(&mut writer, &Notification::Ptt(true).line()) {
                    return;
                }
                ptt_told = true;
                // still keyed, its PTT OFF is told when it comes; over, it is told now
                if !keyed_now {
                    if !say(&mut writer, &Notification::Ptt(false).line()) {
                        return;
                    }
                    ptt_told = false;
                }
            }
            pending_said = false;
            pending_at = None;
            if !report_state(
                &data,
                &host,
                mine,
                &mut connected_to,
                &mut calling,
                true,
                &mut writer,
                &say,
            ) {
                return;
            }
            untold = connected_to.is_none();
        }

        // ── payload the host wrote on the data port ───────────────────
        // What the program wrote goes into its own session: written with none up, it waits
        // in the pipe for the next — never into a session the panel started, whose other end
        // is not the program's correspondent (and the modem refused it before any session,
        // which lost it).
        // The program's quiet time starts again with each session it is told of (ADR-0134)
        if connected_to.is_some() != was_connected {
            was_connected = connected_to.is_some();
            program_quiet_since = Instant::now();
            timer_disconnect_held = None;
            flags.disconnect_held_ms.store(0, Ordering::SeqCst);
        }
        let outbound = if connected_to.is_some() {
            pipe.lock()
                .map(|mut pipe| std::mem::take(&mut pipe.to_radio))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        if !outbound.is_empty() {
            program_quiet_since = Instant::now();
            let _ = handle.call(request("send", json!({ "data": to_base64(&outbound) })));
        }

        // ── what the modem has to say ─────────────────────────────────
        for event in events.try_iter() {
            match event.event.as_str() {
                "ptt" => {
                    // A program that keys the radio hears every keying. One that does not
                    // hears its own business only, as from a VARA, which transmits for nothing
                    // else: RMS Trimode sends no command while it believes the transmitter is
                    // keyed, and a PTT ON for the acceptance of a call it had not been told of
                    // held back its scan's LISTEN OFF for the whole floor frame. The command
                    // timed out, the CONNECTED that followed was ignored "in scan state Deaf",
                    // and Trimode restarted its VARA program (KK4ODA-1, 2026-10-25). A call it
                    // heard the PENDING of is its business: holding its scan for it, it has no
                    // LISTEN to send, and the acceptance's keying is told before the CONNECTED
                    // (ADR-0103).
                    let on = event.data["on"].as_bool().unwrap_or(false);
                    let host_keys = event.data["host_keys"].as_bool().unwrap_or(true);
                    keyed_now = on;
                    let tell = host_keys || if on { !untold } else { ptt_told };
                    if on && let Some(a) = acceptance.as_mut() {
                        a.keyed = true;
                        a.told = tell;
                    }
                    if tell {
                        ptt_told = on;
                        if !say(&mut writer, &Notification::Ptt(on).line()) {
                            return;
                        }
                    }
                }
                // A frame that may be a call began to arrive while the program listened, or the
                // frames came to nothing (ADR-0138). The station tells only a program that scans,
                // once it has listened long enough to take a line and when it is not about to
                // step (`Station::advance_call_arriving`); it hears PENDING and holds its scan:
                // KK4ODA-1's
                // RMS Trimode moved its radio between 80 and 40 m every 4.4 s, and a call decoded
                // from the part of a tone try heard on 80 m was answered on 40 m once the PENDING
                // that went with its acceptance came after the move (2026-11-25). Nothing came of
                // it: CANCELPENDING, and the program scans on.
                "arriving" => {
                    let on = event.data["on"].as_bool().unwrap_or(false);
                    let quiet = connected_to.is_none() && !calling && pending_connected.is_none();
                    if on && quiet && !pending_said && host.listening {
                        if trace {
                            eprintln!("host (PENDING: a frame that may be a call is arriving)");
                        }
                        if !say(&mut writer, &Notification::Pending.line()) {
                            return;
                        }
                        pending_said = true;
                        pending_at = Some(Instant::now());
                        arrival_pending = true;
                    }
                    if !on && arrival_pending {
                        arrival_pending = false;
                        if pending_connected.is_none() {
                            if connected_to.is_none() && !calling && !lease_pending {
                                if trace {
                                    eprintln!("host (CANCELPENDING: no call came of the frame)");
                                }
                                if !say(&mut writer, &Notification::CancelPending.line()) {
                                    return;
                                }
                            }
                            if !lease_pending {
                                pending_said = false;
                                pending_at = None;
                            }
                        }
                    }
                }
                // A control-API radio lease: PENDING while held, CANCELPENDING on release
                // (ADR-0146). LISTEN OFF does not clear it — see above. No need for the
                // program to be listening: linbpq parks its scan on PENDING mid-LISTEN-OFF too.
                "radio_hold" => {
                    let on = event.data["on"].as_bool().unwrap_or(false);
                    let quiet = connected_to.is_none() && !calling && pending_connected.is_none();
                    if on && quiet && !lease_pending {
                        if trace {
                            eprintln!("host (PENDING: a control client holds the radio)");
                        }
                        if !say(&mut writer, &Notification::Pending.line()) {
                            return;
                        }
                        lease_pending = true;
                        // so a frame arriving under the lease does not say PENDING again
                        pending_said = true;
                        pending_at = Some(Instant::now());
                    }
                    if !on && lease_pending {
                        lease_pending = false;
                        if quiet {
                            if trace {
                                eprintln!("host (CANCELPENDING: the radio lease ended)");
                            }
                            if !say(&mut writer, &Notification::CancelPending.line()) {
                                return;
                            }
                            if !arrival_pending {
                                pending_said = false;
                                pending_at = None;
                            }
                        }
                    }
                }
                // the program hears the payload of its own sessions only
                "data" if connected_to.is_some() => {
                    program_quiet_since = Instant::now();
                    if let Some(text) = event.data["data"].as_str() {
                        if let Some(bytes) = from_base64(text)
                            && let Ok(mut pipe) = pipe.lock()
                        {
                            pipe.to_host.extend_from_slice(&bytes);
                        }
                    }
                }
                "state" => {
                    let name = event.data["name"].as_str().unwrap_or("");
                    // A call the station answered while the host was not listening: hold its
                    // CONNECTED until LISTEN comes back rather than have it ignored. Only the
                    // called station (the slave, ADR-0069) is gated by LISTEN — a call this host
                    // placed is never held, LISTEN or no.
                    let detail = event.data["detail"].as_str().unwrap_or("");
                    let called = detail.split_whitespace().nth(1) == Some("(slave)");
                    // a call to a callsign another program holds, or the station's own, is not
                    // this program's: it hears it as a busy channel (ADR-0106)
                    let owned = event.data["owner"].as_u64() == Some(mine);
                    // PENDING at once, before the station keys its acceptance, as VARA says it
                    // on hearing the call: heard while it listens, a scanning Trimode stops its
                    // scan ("Holding scanner for 120 seconds") and takes the CONNECTED
                    // whenever it comes. It had come with the CONNECTED, held past the end of
                    // the listening window the call was answered in (ADR-0096). A CONNECTED held
                    // behind it waits `PENDING_SETTLE`, not for a LISTEN the holding program
                    // will not send (ADR-0100).
                    if name == "connected" && called && owned {
                        // a PENDING said while the call arrived is the call's now
                        arrival_pending = false;
                        // a DISCONNECTED still held for the last session's identifier first
                        if disconnect_held.take().is_some()
                            && !say(&mut writer, &Notification::Disconnected.line())
                        {
                            return;
                        }
                        let heard_listening =
                            listening_settled(&host, listen_on_at, Instant::now());
                        if heard_listening && !pending_said {
                            if !say(&mut writer, &Notification::Pending.line()) {
                                return;
                            }
                            pending_said = true;
                            pending_at = Some(Instant::now());
                        }
                        // held for LISTEN: off, or at the end of a window; a program that has
                        // only just turned it on hears the PENDING `LISTEN_ON_SETTLE` after
                        if !host.listening || scan.late(Instant::now()) {
                            if trace {
                                eprintln!("host (held CONNECTED until LISTEN on)");
                            }
                            note(
                                notes,
                                false,
                                format!(
                                    "CONNECTED for the call from {} held: the program {}",
                                    remote_of(&event.data),
                                    if host.listening {
                                        "is at the end of a listening window (it scans)"
                                    } else {
                                        "has LISTEN off"
                                    }
                                ),
                            );
                            held_for_listen = true;
                        }
                        // The CONNECTED comes after the acceptance's PTT ON (ADR-0103). A
                        // program that heard the PENDING is told the keying as it goes; one that
                        // had LISTEN off hears no PTT while it is off (ADR-0096), and is told the
                        // keying with the PENDING once it listens.
                        if trace {
                            eprintln!("host (CONNECTED waits for the acceptance's PTT ON)");
                        }
                        acceptance = Some(Acceptance {
                            taken: Instant::now(),
                            keyed: keyed_now,
                            told: keyed_now && ptt_told,
                        });
                        pending_connected = Some(event.data.clone());
                        untold = !pending_said;
                        continue;
                    }
                    // A disconnection cancels a connection still held for LISTEN: the host was
                    // never told of it, so it is told of neither — only that the call PENDING
                    // announced came to nothing. An untold session's closing identifier is
                    // still not the program's.
                    if name == "disconnected" {
                        let cancelled = pending_connected.take().is_some();
                        if cancelled && pending_said {
                            note(
                                notes,
                                false,
                                "the call ended before the program was told CONNECTED: \
                                 CANCELPENDING",
                            );
                            if !say(&mut writer, &Notification::CancelPending.line()) {
                                return;
                            }
                        }
                        pending_said = false;
                        pending_at = None;
                        pending_on_listen = false;
                        acceptance = None;
                        held_for_listen = false;
                        // the closing identifier of a call that came to nothing is not the
                        // program's: back to its scan, a PTT ON would hold its LISTEN OFF
                        untold = (untold || cancelled)
                            && event.data["identifier_pending"].as_bool() == Some(true);
                    }
                    // The program's own session ended: it hears DISCONNECTED once the station's
                    // closing identifier has gone out — the last thing the station sends for
                    // the session, which a host keying the radio keys too (ADR-0075)
                    if name == "identified" {
                        untold = false;
                        if disconnect_held.take().is_some()
                            && !say(&mut writer, &Notification::Disconnected.line())
                        {
                            return;
                        }
                        continue;
                    }
                    if name == "disconnected"
                        && event.data["identifier_pending"].as_bool() == Some(true)
                        && (connected_to.is_some() || calling)
                    {
                        if trace {
                            eprintln!("host (DISCONNECTED held for the closing identifier)");
                        }
                        connected_to = None;
                        calling = false;
                        disconnect_held = Some(Instant::now());
                        continue;
                    }
                    if name == "connected"
                        && disconnect_held.take().is_some()
                        && !say(&mut writer, &Notification::Disconnected.line())
                    {
                        return;
                    }
                    // a called session went to the hold above: what is left is a call the
                    // program placed, or the panel's
                    if !report_state(
                        &event.data,
                        &host,
                        mine,
                        &mut connected_to,
                        &mut calling,
                        false,
                        &mut writer,
                        &say,
                    ) {
                        return;
                    }
                    if name == "connected" {
                        untold = connected_to.is_none();
                    }
                }
                // the other station's frames, as they arrive: the SNR each was received
                // at is what a host builds its signal reports from
                // every decoded frame, as a modem that reports what it hears: the SNR of
                // the call that brings a session up arrives before CONNECTED, which is
                // when VarAC builds its opening signal report
                "frame" => {
                    if event.data["decoded"].as_bool() == Some(true)
                        && let Some(snr) = event.data["snr_db"].as_f64()
                        && !say(&mut writer, &Notification::SignalToNoise(snr).line())
                    {
                        return;
                    }
                    // A beacon heard is a CQ frame to a VARA host, which lists who is on from
                    // these lines — VarAC's heard list of beacons and CQs — after the SN line
                    // that gives its strength: the name as the sender's host gave it, and the
                    // bandwidth the beacon says its sender runs (ADR-0024), this station's for
                    // a beacon from before that.
                    if event.data["decoded"].as_bool() == Some(true)
                        && event.data["kind"] == "beacon"
                        && let Some(source) = event.data["from"].as_str()
                        && !say(
                            &mut writer,
                            &Notification::CqFrame {
                                source: source.to_owned(),
                                bandwidth_hz: event.data["bandwidth_hz"]
                                    .as_u64()
                                    .and_then(|hz| u32::try_from(hz).ok())
                                    .unwrap_or(host.bandwidth_hz),
                            }
                            .line(),
                        )
                    {
                        return;
                    }
                }
                // the sound card went (ADR-0137): VARA's word for it, as at attach; a gateway's
                // host acts on it. Its return has no word in VARA's command set
                "audio" if !event.data["fault"].is_null() => {
                    if !say(&mut writer, &Notification::MissingSoundcard.line()) {
                        return;
                    }
                }
                // the station moved to the other bandwidth (ADR-0026): CONNECTED says the one
                // it runs, and BITRATE reads the new ladder's rates
                "bandwidth" => {
                    if let Some(hz) = event.data["bandwidth_hz"]
                        .as_u64()
                        .and_then(|hz| u32::try_from(hz).ok())
                    {
                        host.bandwidth_hz = hz;
                    }
                    if let Some(capabilities) = handle
                        .call(request("capabilities", json!({})))
                        .ok()
                        .and_then(|response| response.result)
                    {
                        bit_rates = bit_rates_of(&capabilities);
                    }
                }
                "metrics" => {
                    // the link speed, as a host displays it: the mode the sender is using
                    if let Some(mode) = event.data["mode"].as_u64().map(|m| m as usize)
                        && connected_to.is_some()
                        && last_mode != Some(mode)
                    {
                        last_mode = Some(mode);
                        let bps = bit_rates.get(mode).copied().unwrap_or(0);
                        if !say(&mut writer, &Notification::BitRate { mode, bps }.line()) {
                            return;
                        }
                    }
                    if let Some(queued) = event.data["queued_bytes"].as_u64()
                        && connected_to.is_some()
                    {
                        let queued = queued as usize;
                        if queued != host.buffer {
                            host.buffer = queued;
                            buffer_said = Instant::now();
                            if !say(&mut writer, &Notification::Buffer(queued).line()) {
                                return;
                            }
                        }
                    }
                    // During a session the channel is the session's: the detector marks
                    // it busy at every frame of the other station, and a host that honours
                    // DCD (VarAC with Ignore DCD off, which holds "busy" for ten seconds
                    // after each) would never find a moment to hand its data over. The
                    // modem does the turn-taking, so a session reads as a clear channel.
                    // A session the program did not start — the panel's — reads busy for
                    // its whole length: the channel is taken, and a program that waits for a
                    // clear one to beacon or call waits for the session to end rather than
                    // finding the gaps between its frames.
                    let others = connected_to.is_none() && !event.data["link"].is_null();
                    let now_busy = others
                        || (connected_to.is_none()
                            && event.data["channel_busy"].as_bool().unwrap_or(false));
                    if now_busy != busy.swap(now_busy, Ordering::Relaxed)
                        && !say(&mut writer, &Notification::Busy(now_busy).line())
                    {
                        return;
                    }
                }
                _ => {}
            }
        }

        // ── a DISCONNECTED held too long ──────────────────────────────
        if disconnect_held.is_some_and(|since| since.elapsed() >= CLOSING_ID_WAIT) {
            disconnect_held = None;
            if !say(&mut writer, &Notification::Disconnected.line()) {
                return;
            }
        }

        // ── a count that has stood still ──────────────────────────────
        // In the program's own session, bytes still to send are said again when no BUFFER line
        // has gone for `buffer_repeat`: Pat waits on BUFFER lines alone and gives up after a
        // minute, while a burst can wait unacknowledged for longer (ADR-0109). Only a count
        // above zero: a program waiting for none waits for nothing.
        if connected_to.is_some() && host.buffer > 0 && buffer_said.elapsed() >= buffer_repeat {
            buffer_said = Instant::now();
            if !say(&mut writer, &Notification::Buffer(host.buffer).line()) {
                return;
            }
        }

        // ── keep-alive ────────────────────────────────────────────────
        if last_keepalive.elapsed() >= KEEPALIVE {
            last_keepalive = std::time::Instant::now();
            if !say(&mut writer, &Notification::IAmAlive.line()) {
                return;
            }
        }
    }
}

/// The net bit rate of each rung of the ladder the modem runs, from its `capabilities`: what
/// the BITRATE line a host shows as the link speed says.
fn bit_rates_of(capabilities: &serde_json::Value) -> Vec<u64> {
    capabilities["modes"]
        .as_array()
        .map(|modes| {
            modes
                .iter()
                .map(|mode| mode["net_bit_rate"].as_f64().unwrap_or(0.0).round() as u64)
                .collect()
        })
        .unwrap_or_default()
}

/// The other station of a `state` event: the first word of its detail, `"<call> (role)"`.
fn remote_of(data: &serde_json::Value) -> &str {
    data["detail"]
        .as_str()
        .and_then(|detail| detail.split_whitespace().next())
        .unwrap_or("?")
}

/// Turn a state event into the lines the published interface uses.
///
/// `mine` is the program's connection, which owns its sessions (ADR-0106); `connected_to` is
/// the session the host was told of with `CONNECTED`; `calling`, a call it placed that has not
/// come up; `pending_said`, that the host has heard the `PENDING` of this one already.
#[allow(clippy::too_many_arguments)]
fn report_state(
    data: &serde_json::Value,
    host: &HostState,
    mine: u64,
    connected_to: &mut Option<String>,
    calling: &mut bool,
    pending_said: bool,
    writer: &mut &TcpStream,
    say: &impl Fn(&mut &TcpStream, &str) -> bool,
) -> bool {
    let name = data["name"].as_str().unwrap_or("");
    let detail = data["detail"].as_str().unwrap_or("");
    match name {
        "connected" => {
            // the detail is "<call> (role)"; the callsign is what the host wants, and the
            // role decides the order of the two: the published form is CONNECTED <caller>
            // <called>, so a station that was called puts the caller first. Pat ignores a
            // CONNECTED whose second callsign is not its own — found with Pat itself over
            // the simulated channel, when the called side never learned it had been called.
            let mut words = detail.split_whitespace();
            let remote = words.next().unwrap_or("").to_owned();
            let called = words.next() == Some("(slave)");
            // A session that is not this program's — the panel's call or Test, or a call to a
            // callsign another program holds — is not told it (ADR-0106). Told of the panel's
            // Test, VarAC opened it as its own, and its idle timer ended it (ND1J, 2026-09-26).
            // The program keeps keying the radio for it (PTT ON/OFF) and hears the channel
            // busy, and nothing else.
            if data["owner"].as_u64() != Some(mine) {
                return true;
            }
            *connected_to = Some(remote.clone());
            // whatever the host was calling, what it hears now is a session
            *calling = false;
            // the modem says which of the station's callsigns the session runs under; a host
            // that never said MYCALL is told the modem's own name
            let mine = data["callsign"]
                .as_str()
                .filter(|call| !call.is_empty())
                .or(host.my_call())
                .unwrap_or("")
                .to_owned();
            let (caller, callee) = if called {
                (remote, mine.clone())
            } else {
                (mine.clone(), remote)
            };
            // the called side hears PENDING first, as it would from any modem — said already
            // when the station took the call, unless the program was not listening then
            (!called || pending_said || say(writer, &Notification::Pending.line()))
                // a client that thinks the modem is speed-limited warns its user about it;
                // this one is free software and has no such limit, so say so before the
                // session
                && say(writer, &Notification::Registered(mine).line())
                && say(
                    writer,
                    &Notification::Connected {
                        caller,
                        called: callee,
                        bandwidth_hz: host.bandwidth_hz,
                    }
                    .line(),
                )
                // what VARA says of a link once it is up, and true here
                && say(writer, &Notification::EncryptionDisabled.line())
                // and that the station at the other end is not speed-limited: nobody is
                && say(writer, &Notification::LinkRegistered.line())
        }
        // A session the host was told about, or a call it placed that ended without one: no
        // answer, `ABORT`, `DISCONNECT` while calling, the rules. Anything else — a call the
        // panel placed — is not this host's business.
        "disconnected" => {
            let told = connected_to.take().is_some();
            let placed = std::mem::take(calling);
            if told || placed {
                say(writer, &Notification::Disconnected.line())
            } else {
                true
            }
        }
        _ => true,
    }
}

/// What carrying out a command came to.
#[derive(Debug)]
enum Applied {
    /// Done, with nothing to remember.
    Done,
    /// The modem took a call: how it ends — a session, or none — is the host's to hear.
    Calling,
    /// A `CQFRAME`'s beacon is asked of the modem, and the program's reply waits for its answer.
    Beacon(BeaconAsk),
    /// A line could not be written: the host has gone.
    Closed,
}

/// A `CQFRAME`'s beacon, asked of the modem and not answered yet. The program is told `OK` once
/// the modem has taken it and `WRONG` when it refused, never `OK` for a CQ that does not go:
/// `VarAC` at KK4ODA-1 showed two CQs as sent that a station under automatic control had
/// refused (2026-11-19). No later command is read while the answer is awaited, so the replies
/// keep the commands' order; what the modem says meanwhile is passed on as ever, so a slow pass
/// holds back no `PTT ON` (ADR-0106).
#[derive(Debug)]
struct BeaconAsk {
    /// Where the modem's answer comes.
    reply: std::sync::mpsc::Receiver<Response>,
    /// The beacon asked for is under the name the host gave it: refused as not this station's,
    /// the plain beacon is asked for (ADR-0024).
    named: bool,
    /// The command as the program sent it, for the log.
    command: String,
}

/// Where a `CQFRAME` stands.
#[derive(Debug)]
enum BeaconAnswer {
    /// Still waiting for the modem: no answer yet, or the name was refused and the plain
    /// beacon is asked for now.
    Waiting(BeaconAsk),
    /// The line to tell the program: `OK` or `WRONG`.
    Said(&'static str),
}

impl BeaconAsk {
    /// Ask for the beacon `params` describe; `None` when the modem has stopped.
    fn new(handle: &ControlHandle, params: serde_json::Value, command: String) -> Option<Self> {
        let named = params.get("callsign").is_some();
        handle
            .ask(request("beacon", params))
            .ok()
            .map(|reply| Self {
                reply,
                named,
                command,
            })
    }

    /// The modem's answer, waiting at most `wait` for it. A refusal is said in the log with the
    /// modem's reason, which the panel shows: the operator is looking at the program, which
    /// hears only `WRONG`.
    fn answer(self, wait: Duration, handle: &ControlHandle, notes: &Notes) -> BeaconAnswer {
        use std::sync::mpsc::RecvTimeoutError;
        let response = match self.reply.recv_timeout(wait) {
            Ok(response) => response,
            Err(RecvTimeoutError::Timeout) => return BeaconAnswer::Waiting(self),
            Err(RecvTimeoutError::Disconnected) => {
                self.refused(notes, "the modem has stopped");
                return BeaconAnswer::Said("WRONG");
            }
        };
        if response.ok {
            return BeaconAnswer::Said("OK");
        }
        let why = response
            .error
            .unwrap_or_else(|| ApiError::new("refused", "the modem gave no reason", false));
        // a name that is not this station's leaves the plain beacon, which is what the published
        // command asks for (ADR-0024)
        if self.named && why.code == "bad_params" {
            if let Some(plain) = Self::new(handle, json!({}), self.command.clone()) {
                return BeaconAnswer::Waiting(plain);
            }
            self.refused(notes, "the modem has stopped");
            return BeaconAnswer::Said("WRONG");
        }
        self.refused(notes, &why.message);
        BeaconAnswer::Said("WRONG")
    }

    fn refused(&self, notes: &Notes, why: &str) {
        note(
            notes,
            true,
            format!(
                "the program's CQ ({}) was not sent, and it was told WRONG: {why}",
                self.command
            ),
        );
    }
}

impl From<bool> for Applied {
    /// Whatever had to be said was: done, or the host has gone.
    fn from(said: bool) -> Self {
        if said { Self::Done } else { Self::Closed }
    }
}

/// Carry out what a command asked for, through the modem's own control API. `own` is
/// whether the program has a session or a call of its own going.
fn apply(
    action: &HostAction,
    own: bool,
    handle: &ControlHandle,
    host: &mut HostState,
    writer: &mut &TcpStream,
    say: &impl Fn(&mut &TcpStream, &str) -> bool,
) -> Applied {
    match action {
        // `DISCONNECT` and `ABORT` end the program's own session or call, and nothing else: a
        // session the panel started is not the program's to end — and a program that resets
        // its modem with them on attaching would end whatever the operator had running
        HostAction::Disconnect | HostAction::Abort if !own => Applied::Done,
        // VARA's BW commands set the modem's mode: the station moves between sessions and
        // this is OK once it runs what was asked — 2750 is 2300 here, a narrower signal being
        // inside what was asked — or WRONG when it could not move and runs something else
        // (ADR-0026)
        HostAction::Bandwidth(hz) => {
            let running = handle
                .call(request("bandwidth.set", json!({ "hz": hz })))
                .ok()
                .filter(|reply| reply.ok)
                .and_then(|reply| reply.result)
                .and_then(|result| result["bandwidth_hz"].as_u64())
                .and_then(|running| u32::try_from(running).ok());
            if let Some(running) = running {
                host.bandwidth_hz = running;
            }
            let satisfied = |running: u32| running == *hz || (*hz == 2750 && running == 2300);
            let ok = running.map_or(satisfied(host.bandwidth_hz), satisfied);
            host.bandwidth_asked = Some(*hz);
            say(writer, if ok { "OK" } else { "WRONG" }).into()
        }
        HostAction::None | HostAction::Listen(_) => Applied::Done,
        HostAction::Callsigns(calls) => {
            // MYCALL is the program's claim (ADR-0106): the callsigns it answers for and calls
            // as, replacing the station's own it held from its attach. The reply already said
            // OK, as VARA does; a callsign another program holds is refused by the modem, which
            // says so in its log, and the rest are taken. Given during a session, the engine
            // takes the list as that session ends.
            let _ = handle.call(request("claim", json!({ "callsigns": calls })));
            Applied::Done
        }
        HostAction::Connect { from, to } => {
            // CONNECT names the calling station; when it is one the host registered, the
            // session runs under it, which is how a station with a club or tactical call
            // besides its own chooses between them
            let mut params = json!({ "remote": to });
            if host.answers_to(from) {
                params["callsign"] = json!(from);
            }
            // a program that said BW chose the bandwidth its call goes in (ADR-0102)
            if host.bandwidth_asked.is_some() {
                params["keep_bandwidth"] = json!(true);
            }
            // a program that said RETRIES chose how many tries its call makes (ADR-0126 §12)
            if let Some(tries) = host.tries {
                params["tries"] = json!(tries);
            }
            let response = handle.call(request("connect", params));
            match response {
                Ok(reply) if reply.ok => Applied::Calling,
                // the modem refused: the host has to hear that the call did not happen
                _ => say(writer, &Notification::Disconnected.line()).into(),
            }
        }
        HostAction::Disconnect => {
            // A host that says DISCONNECT while its call is going out means "stop calling",
            // as a VARA host does; the modem's own `disconnect` keeps calling and closes the
            // session once it is up. Nothing of a call is there to close in order, so it is
            // abandoned, as the panel's Stop calling does — and the host hears DISCONNECTED
            // for it.
            let calling = handle
                .call(request("status", json!({})))
                .ok()
                .and_then(|reply| reply.result)
                .is_some_and(|status| status["state"] == "connecting");
            let method = if calling { "abort" } else { "disconnect" };
            let _ = handle.call(request(method, json!({})));
            Applied::Done
        }
        HostAction::Abort => {
            let _ = handle.call(request("abort", json!({})));
            Applied::Done
        }
        HostAction::CqFrame(source) => {
            // the beacon goes under the name the host gave it when that is this station's
            // (ADR-0024); the program hears OK or WRONG once the modem has answered, the loop
            // passing on what the modem says meanwhile (`BeaconAsk`)
            let (params, command) = source.as_ref().map_or_else(
                || (json!({}), "CQFRAME".to_owned()),
                |call| (json!({ "callsign": call }), format!("CQFRAME {call}")),
            );
            match BeaconAsk::new(handle, params, command) {
                Some(asked) => Applied::Beacon(asked),
                None => say(writer, "WRONG").into(),
            }
        }
        // VarAC's TUNE button: the tone for as long as the modem plays one, which `TUNE OFF`
        // cuts short. Its keying reaches the program as `PTT ON`/`PTT OFF`, as any other does,
        // so a program that keys the radio keys it for the tone. The reply already said OK,
        // the command being understood; a tone the modem refuses (a session, a busy channel)
        // is said in its log.
        HostAction::Tune(on) => {
            let seconds = if *on { TUNE_S } else { 0.0 };
            let _ = handle.call(request("tune", json!({ "duration_s": seconds })));
            Applied::Done
        }
        // the transmit level as decibels below full scale, the one scale a sine amplitude
        // has an honest reading on
        HostAction::TuneLevel => {
            let level = handle
                .call(request("config.get", json!({})))
                .ok()
                .filter(|reply| reply.ok)
                .and_then(|reply| reply.result)
                .and_then(|result| result["config"]["audio"]["tx_level"].as_f64())
                .filter(|level: &f64| *level > 0.0);
            match level {
                Some(level) => say(
                    writer,
                    &format!("TUNE {}", (20.0 * f64::log10(level)).round() as i64),
                ),
                None => say(writer, "WRONG"),
            }
            .into()
        }
    }
}

fn request(method: &str, params: serde_json::Value) -> Request {
    Request {
        id: None,
        method: method.to_owned(),
        params,
        connection: None,
    }
}

enum LineResult {
    Line,
    Idle,
    Closed,
}

/// Read one command, which the published interface terminates with a carriage return.
fn read_line(reader: &mut BufReader<PolledStream>, out: &mut Vec<u8>) -> LineResult {
    match reader.read_until(b'\r', out) {
        Ok(0) => LineResult::Closed,
        Ok(_) => {
            while out.last().is_some_and(|&c| c == b'\r' || c == b'\n') {
                out.pop();
            }
            LineResult::Line
        }
        Err(error)
            if error.kind() == std::io::ErrorKind::WouldBlock
                || error.kind() == std::io::ErrorKind::TimedOut =>
        {
            LineResult::Idle
        }
        Err(_) => LineResult::Closed,
    }
}

/// The base64 the control API uses, in reverse.
fn from_base64(text: &str) -> Option<Vec<u8>> {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut bits: u32 = 0;
    let mut held = 0;
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    for character in text.bytes() {
        if character == b'=' || character.is_ascii_whitespace() {
            continue;
        }
        let value = ALPHABET.iter().position(|&c| c == character)? as u32;
        bits = (bits << 6) | value;
        held += 6;
        if held >= 8 {
            held -= 8;
            out.push(((bits >> held) & 0xFF) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::{
        Event, channel,
        protocol::{ControlChannel, Response},
    };

    /// What the stub modem was asked, in order: method and params.
    type Seen = Arc<Mutex<Vec<(String, serde_json::Value)>>>;

    /// A stub modem: answers every request, remembers it, and can publish events on demand.
    fn stub_modem(control: ControlChannel) -> (std::thread::JoinHandle<()>, Arc<AtomicBool>, Seen) {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        let worker = std::thread::spawn(move || {
            let mut seen_connect = false;
            // the program's connection, which owns the call it places (ADR-0106)
            let mut program = None;
            while !flag.load(Ordering::Relaxed) {
                for command in control.drain() {
                    if command.request.method == "connect" {
                        seen_connect = true;
                        program = command.request.connection.map(|c| c.id);
                    }
                    if let Ok(mut log) = log.lock() {
                        log.push((
                            command.request.method.clone(),
                            command.request.params.clone(),
                        ));
                    }
                    // the one request the adapter reads a value from: the transmit level
                    let result = if command.request.method == "config.get" {
                        json!({ "config": { "audio": { "tx_level": 0.25 } } })
                    } else {
                        json!({})
                    };
                    let _ = command
                        .reply
                        .send(Response::ok(command.request.id.clone(), result));
                }
                if seen_connect {
                    seen_connect = false;
                    control.publish(&Event::new(
                        "state",
                        json!({"name": "connected", "detail": "KK4XYZ (master)", "callsign": "W4ODA",
                               "owner": program}),
                    ));
                    // the peer's answer, then a third station's beacon, then one of the
                    // peer's frames that did not decode: one SN line among the three
                    // the other station's frame marks the channel busy: not reported while
                    // the session is up
                    control.publish(&Event::new(
                        "metrics",
                        json!({"queued_bytes": 0, "channel_busy": true, "mode": 0}),
                    ));
                    for frame in [
                        json!({"kind": "answer", "decoded": true, "from": "KK4XYZ", "to": "W4ODA", "snr_db": 12.4}),
                        json!({"kind": "beacon", "decoded": true, "from": "N0CALL", "snr_db": 3.0}),
                        json!({"kind": "data", "decoded": false, "from": "KK4XYZ", "snr_db": -1.0}),
                    ] {
                        control.publish(&Event::new("frame", frame));
                    }
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        (worker, stop, seen)
    }

    struct Client {
        command: TcpStream,
        reader: BufReader<TcpStream>,
    }

    impl Client {
        fn connect(server: &HostServer) -> Self {
            let command = TcpStream::connect(server.command_address).expect("command port");
            command
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("timeout");
            let reader = BufReader::new(command.try_clone().expect("clone"));
            Self { command, reader }
        }

        fn send(&mut self, line: &str) {
            self.command
                .write_all(format!("{line}\r").as_bytes())
                .expect("write");
        }

        fn line(&mut self) -> String {
            let mut out = Vec::new();
            self.reader.read_until(b'\r', &mut out).expect("read");
            String::from_utf8_lossy(&out).trim().to_owned()
        }

        /// Read until a line satisfies the predicate, so a keep-alive cannot fail a test.
        fn expect(&mut self, want: impl Fn(&str) -> bool) -> String {
            for _ in 0..20 {
                let line = self.line();
                if want(&line) {
                    return line;
                }
            }
            panic!("the modem never said what was expected");
        }
    }

    fn server() -> (
        HostServer,
        std::thread::JoinHandle<()>,
        Arc<AtomicBool>,
        Seen,
    ) {
        let (handle, control) = channel();
        let (worker, stop, seen) = stub_modem(control);
        let server = HostServer::start(
            &HostConfig {
                enabled: true,
                bind: "127.0.0.1:0".to_owned(),
                trace: false,
                buffer_repeat: BUFFER_REPEAT,
                program_idle: PROGRAM_IDLE,
                second_disconnect: SECOND_DISCONNECT,
            },
            handle,
            crate::kiss::HostFlags::default(),
        )
        .expect("start");
        (server, worker, stop, seen)
    }

    #[test]
    fn the_data_port_is_the_command_port_plus_one() {
        // every client of the published interface assumes it; a modem that put it elsewhere
        // would connect and then hang with no data
        let (server, worker, stop, _) = server();
        assert_eq!(
            server.data_address.port(),
            server.command_address.port() + 1
        );
        stop.store(true, Ordering::Relaxed);
        worker.join().expect("worker");
    }

    #[test]
    fn a_host_can_set_up_and_call() {
        let (server, worker, stop, seen) = server();
        let mut client = Client::connect(&server);
        // the first thing a host hears is that the queue is empty; VarAC waits for it
        assert_eq!(client.expect(|l| l.starts_with("BUFFER")), "BUFFER 0");

        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        client.send("BW2300");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        client.send("LISTEN ON");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        client.send("VERSION");
        let version = client.expect(|l| l.starts_with("VERSION"));
        assert!(version.contains("Aether"), "{version}");
        // VarAC asks the transmit level after every connection: a sine amplitude of 0.25
        // is 12 dB below full scale
        client.send("TUNE ?");
        assert_eq!(client.expect(|l| l.starts_with("TUNE")), "TUNE -12");

        client.send("CONNECT W4ODA KK4XYZ");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        let connected = client.expect(|l| l.starts_with("CONNECTED"));
        assert_eq!(connected, "CONNECTED W4ODA KK4XYZ 2300");
        // and, as VARA says of a registered peer, that the other end is not speed-limited
        assert_eq!(client.expect(|l| l.starts_with("LINK")), "LINK REGISTERED");
        // every decoded frame arrives as an SN line — whole decibels — and an undecoded
        // one does not: VarAC's signal reports, and its ping, are built from them
        assert_eq!(client.expect(|l| l.starts_with("SN")), "SN 12");
        assert_eq!(client.expect(|l| l.starts_with("SN")), "SN 3");
        // the third station's beacon is a CQ frame to a VARA host, after the SN line that
        // gives its strength — how VarAC lists the beacons and CQs it hears
        assert_eq!(
            client.expect(|l| l.starts_with("CQFRAME")),
            "CQFRAME N0CALL 2300"
        );
        std::thread::sleep(Duration::from_millis(100));
        client.send("BUFFER");
        let next = client
            .expect(|l| l.starts_with("SN") || l.starts_with("BUFFER") || l.starts_with("BUSY"));
        assert_eq!(
            next, "BUFFER 0",
            "an undecoded frame, or the session's own busy channel, was reported"
        );

        stop.store(true, Ordering::Relaxed);
        worker.join().expect("worker");

        // Winlink Express at both ends of the simulated channel: each end's MYCALL went to
        // the adapter and no further, so the modems kept the callsigns in their
        // configuration files, and the call to KK4ODA-2 was never answered. The host owns
        // the operator's callsign, so MYCALL has to reach the modem, and CONNECT has to say
        // which of them the session runs under.
        let seen = seen.lock().expect("seen");
        assert!(
            seen.iter().any(
                |(method, params)| method == "claim" && params["callsigns"] == json!(["W4ODA"])
            ),
            "{seen:?}"
        );
        // and a program that said BW2300 chose the bandwidth its call goes in (ADR-0102)
        assert!(
            seen.iter().any(|(method, params)| method == "connect"
                && params["remote"] == "KK4XYZ"
                && params["callsign"] == "W4ODA"
                && params["keep_bandwidth"] == true),
            "{seen:?}"
        );
    }

    #[test]
    fn a_program_that_said_retries_chooses_its_calls_tries() {
        // ADR-0126 §12: linbpq's `RETRIES 20` is the program's count, capped at 15; a program
        // that said none leaves its call's tries to Setup (the test above's call has none)
        let (server, worker, stop, seen) = server();
        let mut client = Client::connect(&server);
        assert_eq!(client.expect(|l| l.starts_with("BUFFER")), "BUFFER 0");
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        client.send("RETRIES 20");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        client.send("CONNECT W4ODA KK4XYZ");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        std::thread::sleep(Duration::from_millis(200));
        stop.store(true, Ordering::Relaxed);
        worker.join().expect("worker");
        let seen = seen.lock().expect("seen");
        let (_, call) = seen
            .iter()
            .find(|(method, _)| method == "connect")
            .expect("the call reached the modem");
        assert_eq!(call["tries"], 15, "{call}");
        drop(server);
    }

    #[test]
    fn a_program_that_said_no_bw_leaves_the_bandwidth_of_its_call_to_the_station() {
        // ADR-0102: only a program's BW is a choice of bandwidth. One that said none calls as
        // the panel does, in the bandwidth the station remembers for the station called
        let (server, worker, stop, seen) = server();
        let mut client = Client::connect(&server);
        assert_eq!(client.expect(|l| l.starts_with("BUFFER")), "BUFFER 0");
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        client.send("CONNECT W4ODA KK4XYZ");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        // the OK is said before the call goes to the modem
        std::thread::sleep(Duration::from_millis(200));
        stop.store(true, Ordering::Relaxed);
        worker.join().expect("worker");
        let seen = seen.lock().expect("seen");
        let (_, call) = seen
            .iter()
            .find(|(method, _)| method == "connect")
            .expect("the call reached the modem");
        assert!(call.get("keep_bandwidth").is_none(), "{call}");
        assert!(call.get("tries").is_none(), "{call}");
        drop(server);
    }

    #[test]
    fn a_station_that_was_called_puts_the_caller_first() {
        // Pat over the simulated channel: the called side's Pat never learned it had been
        // called, because CONNECTED named this station first and a host ignores a CONNECTED
        // whose second callsign is not its own. The published form is <caller> <called>.
        let (handle, control) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let worker = std::thread::spawn(move || {
            let mut announced = false;
            // the program's connection, which holds the callsign called (ADR-0106)
            let mut program = None;
            while !flag.load(Ordering::Relaxed) {
                for command in control.drain() {
                    if let Some(connection) = command.request.connection {
                        program = Some(connection.id);
                    }
                    let _ = command
                        .reply
                        .send(Response::ok(command.request.id.clone(), json!({})));
                }
                if !announced && control.subscriber_count() > 0 && program.is_some() {
                    announced = true;
                    // somebody called us: the modem reports the peer and our role
                    control.publish(&Event::new(
                        "state",
                        json!({"name": "connected", "detail": "KK4XYZ (slave)", "owner": program}),
                    ));
                    // and keys its acceptance
                    control.publish(&Event::new("ptt", json!({"on": true, "host_keys": false})));
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        let server = HostServer::start(
            &HostConfig {
                enabled: true,
                bind: "127.0.0.1:0".to_owned(),
                trace: false,
                buffer_repeat: BUFFER_REPEAT,
                program_idle: PROGRAM_IDLE,
                second_disconnect: SECOND_DISCONNECT,
            },
            handle,
            crate::kiss::HostFlags::default(),
        )
        .expect("start");
        let mut client = Client::connect(&server);
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        client.send("LISTEN ON");
        // the call comes whenever it comes: before or after LISTEN ON is answered
        let pending = client.expect(|l| l == "PENDING" || l.starts_with("CONNECTED"));
        assert_eq!(pending, "PENDING", "the called side hears PENDING first");
        let connected = client.expect(|l| l.starts_with("CONNECTED"));
        assert_eq!(connected, "CONNECTED KK4XYZ W4ODA 2300");
        stop.store(true, Ordering::Relaxed);
        worker.join().expect("worker");
    }

    #[test]
    fn a_scanning_hosts_beat_keeps_the_end_of_its_window_clear() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut scan = Scan::default();
        // a host that has not scanned is never late
        scan.listen(false, true, at(0));
        assert!(!scan.late(at(2900)));
        // Trimode's beat: three seconds listening, half a second deaf
        scan.listen(true, false, at(3000));
        scan.listen(false, true, at(3500));
        assert!(!scan.late(at(6400)), "one window is not a beat");
        scan.listen(true, false, at(6500));
        scan.listen(false, true, at(7000));
        // early in the window: written at once
        assert!(!scan.late(at(7100)));
        assert!(!scan.late(at(9200)));
        // the last quarter of it: held for the next LISTEN on
        assert!(scan.late(at(9300)));
        assert!(scan.late(at(9990)));
        // a window run well past the beat: the host has stopped scanning
        assert!(!scan.late(at(13_100)));
    }

    #[test]
    fn a_connected_waits_for_a_scanning_host_to_be_listening_again() {
        // A scanning RMS (Trimode) toggles LISTEN off for the fraction of a second it is deaf
        // between scan steps, and ignores a CONNECTED that lands then ("Ignoring CONNECTED while
        // LISTEN=FALSE"). The station answered the call during a listening window, but the
        // over-the-air acceptance takes long enough that the CONNECTED can arrive in a later
        // deaf blip. The adapter holds it for the next LISTEN on (ADR-0051, the RMS Trimode
        // bench 2026-10-07).
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut client = Client::connect(&server);
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        client.send("LISTEN ON");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        // the host goes deaf for its scan step
        client.send("LISTEN OFF");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        // the station forms the session for the host while it is not listening, and keys its
        // acceptance
        modem.publish(
            "state",
            json!({"name": "connected", "detail": "KK4XYZ (slave)", "callsign": "W4ODA"}),
        );
        modem.publish("ptt", json!({"on": true, "host_keys": false}));
        modem.publish("ptt", json!({"on": false, "host_keys": false}));
        // nothing of it reaches the host yet: a VERSION asked now is answered before any CONNECTED
        std::thread::sleep(Duration::from_millis(200));
        client.send("VERSION");
        assert!(
            client
                .expect(|l| l.starts_with("VERSION")
                    || l == "PENDING"
                    || l.starts_with("CONNECTED"))
                .starts_with("VERSION"),
            "a CONNECTED must not reach a host that is not listening",
        );
        // the scan comes back round to listening, and now the host hears the session
        client.send("LISTEN ON");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        assert_eq!(
            client.expect(|l| l == "PENDING" || l.starts_with("CONNECTED")),
            "PENDING",
            "the called side hears PENDING first"
        );
        assert_eq!(
            client.expect(|l| l.starts_with("CONNECTED")),
            "CONNECTED KK4XYZ W4ODA 2300"
        );
        drop(client);
        drop(modem);
    }

    /// A host that scans like Trimode, its beat learned by the adapter: windows of `window`
    /// listening, 50 ms deaf; it is left listening, the last window just opened.
    fn scan_like_trimode(client: &mut Client, window: Duration) {
        client.send("LISTEN ON");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        for _ in 0..2 {
            std::thread::sleep(window);
            client.send("LISTEN OFF");
            assert_eq!(client.expect(|l| l == "OK"), "OK");
            std::thread::sleep(Duration::from_millis(50));
            client.send("LISTEN ON");
            assert_eq!(client.expect(|l| l == "OK"), "OK");
        }
    }

    #[test]
    fn pending_goes_at_once_and_a_held_connected_follows_at_the_next_window() {
        // KK4ODA-1, 2026-10-25: a call answered in the last quarter of Trimode's listening
        // window had its PENDING held with the CONNECTED. Trimode went deaf, its LISTEN OFF
        // stuck behind the station's PTT ON, and the block it heard three seconds later was
        // ignored "in scan state Deaf". PENDING now goes as the station takes the call, before
        // it keys: heard while listening, it stops Trimode's scan (ADR-0096).
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut client = Client::connect(&server);
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        // windows long enough that a loaded runner's stretched sleeps keep the beat
        scan_like_trimode(&mut client, Duration::from_secs(1));
        // late in the window: the station takes the call and keys its acceptance
        std::thread::sleep(Duration::from_millis(850));
        modem.publish(
            "state",
            json!({"name": "connected", "detail": "KK4XYZ (slave)", "callsign": "W4ODA"}),
        );
        modem.publish("ptt", json!({"on": true, "host_keys": false}));
        assert_eq!(
            client.expect(|l| l == "PENDING" || l.starts_with("CONNECTED") || l.starts_with("PTT")),
            "PENDING"
        );
        // the acceptance's keying, now that the program knows of the call (ADR-0103)
        assert_eq!(
            client.expect(|l| l.starts_with("CONNECTED") || l.starts_with("PTT")),
            "PTT ON"
        );
        // nothing more yet: no CONNECTED at the end of the window
        std::thread::sleep(Duration::from_millis(100));
        client.send("VERSION");
        let next = client.expect(|l| {
            l.starts_with("VERSION") || l.starts_with("CONNECTED") || l.starts_with("PTT")
        });
        assert!(next.starts_with("VERSION"), "{next}");
        // the scan comes round: LISTEN off, on, and the block follows with PENDING again
        client.send("LISTEN OFF");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        client.send("LISTEN ON");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        assert_eq!(
            client.expect(|l| l == "PENDING" || l.starts_with("CONNECTED")),
            "PENDING"
        );
        assert_eq!(
            client.expect(|l| l.starts_with("CONNECTED")),
            "CONNECTED KK4XYZ W4ODA 2300"
        );
        // and the acceptance's PTT OFF when it ends
        modem.publish("ptt", json!({"on": false, "host_keys": false}));
        assert_eq!(client.expect(|l| l.starts_with("PTT")), "PTT OFF");
        let notes: Vec<String> = server.take_notes().into_iter().map(|n| n.text).collect();
        assert!(notes.iter().any(|n| n.contains("held")), "{notes:?}");
    }

    /// What the program hears of a call's PENDING and CANCELPENDING, or of `VERSION` sent to
    /// mark where nothing else came.
    fn pending_or_version(client: &mut Client) -> String {
        client.expect(|l| {
            l == "PENDING"
                || l == "CANCELPENDING"
                || l.starts_with("CONNECTED")
                || l.starts_with("PTT")
                || l.starts_with("VERSION")
        })
    }

    #[test]
    fn a_scanning_program_hears_pending_while_a_frame_that_may_be_a_call_arrives() {
        // KK4ODA-1, 2026-11-25 22:02:54: RMS Trimode moved its radio between 80 and 40 m every
        // 4.4 s, and a tone try (5.4 s) was decoded from the part heard on 80 m after Trimode
        // had moved to 40 m; the PENDING that went with the call came too late to hold it, and
        // the acceptance went out on 40 m. Now the program hears PENDING as the frame begins to
        // arrive, holds its scan, and hears CANCELPENDING when nothing came of it (ADR-0138).
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut client = Client::connect(&server);
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        scan_like_trimode(&mut client, Duration::from_secs(1));
        // the station tells it once the program can take it (`Station::advance_call_arriving`)
        modem.publish("arriving", json!({"on": true}));
        assert_eq!(pending_or_version(&mut client), "PENDING");
        // more of the call's frames arriving say nothing more
        modem.publish("arriving", json!({"on": true}));
        modem.publish("arriving", json!({"on": false}));
        assert_eq!(pending_or_version(&mut client), "CANCELPENDING");
        client.send("VERSION");
        assert!(pending_or_version(&mut client).starts_with("VERSION"));
        drop(server);
    }

    #[test]
    fn the_pending_of_a_frame_arriving_becomes_the_calls() {
        // ADR-0138: the frame was a call, and the station took it. The program holding its
        // scan for it hears the acceptance's keying and then CONNECTED (ADR-0103), with no
        // second PENDING and no CANCELPENDING when the station's account of the frame ends.
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut client = Client::connect(&server);
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        scan_like_trimode(&mut client, Duration::from_secs(1));
        modem.publish("arriving", json!({"on": true}));
        assert_eq!(pending_or_version(&mut client), "PENDING");
        modem.publish(
            "state",
            json!({"name": "connected", "detail": "KK4XYZ (slave)", "callsign": "W4ODA"}),
        );
        modem.publish("ptt", json!({"on": true, "host_keys": true}));
        assert_eq!(pending_or_version(&mut client), "PTT ON");
        assert_eq!(
            pending_or_version(&mut client),
            "CONNECTED KK4XYZ W4ODA 2300"
        );
        modem.publish("arriving", json!({"on": false}));
        modem.publish("ptt", json!({"on": false, "host_keys": true}));
        assert_eq!(pending_or_version(&mut client), "PTT OFF");
        client.send("VERSION");
        assert!(pending_or_version(&mut client).starts_with("VERSION"));
        drop(server);
    }

    #[test]
    fn a_listen_off_crossing_the_pending_of_a_frame_arriving_cancels_it() {
        // ADR-0138: Trimode's scan had decided its deaf step before the PENDING arrived, and a
        // Trimode scanning channels moves the radio in it. CANCELPENDING restarts its scan; the
        // station does not answer a call in that frame (`Station::listened_throughout`).
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut client = Client::connect(&server);
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        scan_like_trimode(&mut client, Duration::from_secs(1));
        modem.publish("arriving", json!({"on": true}));
        assert_eq!(pending_or_version(&mut client), "PENDING");
        client.send("LISTEN OFF");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        assert_eq!(pending_or_version(&mut client), "CANCELPENDING");
        // the frame's end says nothing more
        modem.publish("arriving", json!({"on": false}));
        client.send("VERSION");
        assert!(pending_or_version(&mut client).starts_with("VERSION"));
        drop(server);
    }

    #[test]
    fn a_frame_arriving_is_not_told_to_a_program_not_listening_or_in_a_session() {
        // ADR-0138: a program with LISTEN off is answered for nothing, and the frames of a
        // session up are not calls
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut client = Client::connect(&server);
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        client.send("LISTEN OFF");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        modem.publish("arriving", json!({"on": true}));
        modem.publish("arriving", json!({"on": false}));
        client.send("VERSION");
        assert!(pending_or_version(&mut client).starts_with("VERSION"));
        // in its session: nothing either
        client.send("LISTEN ON");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        std::thread::sleep(LISTEN_ON_SETTLE + Duration::from_millis(100));
        modem.publish(
            "state",
            json!({"name": "connected", "detail": "KK4XYZ (slave)", "callsign": "W4ODA"}),
        );
        modem.publish("ptt", json!({"on": true, "host_keys": true}));
        assert_eq!(pending_or_version(&mut client), "PENDING");
        assert_eq!(pending_or_version(&mut client), "PTT ON");
        assert!(pending_or_version(&mut client).starts_with("CONNECTED"));
        modem.publish("arriving", json!({"on": true}));
        modem.publish("arriving", json!({"on": false}));
        client.send("VERSION");
        assert!(pending_or_version(&mut client).starts_with("VERSION"));
        drop(server);
    }

    #[test]
    fn a_radio_lease_says_pending_and_cancelpending_even_across_listen_off() {
        // ADR-0146: RadioPost's radio.hold parks linbpq's scan with PENDING; LISTEN OFF must
        // not restart the scan; release says CANCELPENDING.
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut client = Client::connect(&server);
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        client.send("LISTEN OFF");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        modem.publish("radio_hold", json!({"on": true}));
        assert_eq!(pending_or_version(&mut client), "PENDING");
        // mid-scan LISTEN toggle must not cancel the lease
        client.send("LISTEN ON");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        client.send("LISTEN OFF");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        client.send("VERSION");
        assert!(pending_or_version(&mut client).starts_with("VERSION"));
        modem.publish("radio_hold", json!({"on": false}));
        assert_eq!(pending_or_version(&mut client), "CANCELPENDING");
        drop(server);
    }

    #[test]
    fn a_radio_lease_keeps_pending_when_an_arriving_frame_comes_to_nothing() {
        // ADR-0146: CANCELPENDING for a false arrival must not clear a lease that still holds
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut client = Client::connect(&server);
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        scan_like_trimode(&mut client, Duration::from_secs(1));
        modem.publish("radio_hold", json!({"on": true}));
        assert_eq!(pending_or_version(&mut client), "PENDING");
        modem.publish("arriving", json!({"on": true}));
        modem.publish("arriving", json!({"on": false}));
        client.send("VERSION");
        assert!(
            pending_or_version(&mut client).starts_with("VERSION"),
            "no CANCELPENDING while the lease holds"
        );
        modem.publish("radio_hold", json!({"on": false}));
        assert_eq!(pending_or_version(&mut client), "CANCELPENDING");
        drop(server);
    }

    #[test]
    fn a_listen_off_crossing_the_pending_cancels_it_and_the_call_is_told_again() {
        // KK4ODA-1, 2026-11-06 22:41:36, and the Trimode bench, 2026-11-19 19:59:06: a call taken
        // in the last quarter of Trimode's window. PENDING went at once and Trimode's LISTEN OFF,
        // decided before it, crossed it; holding its scan for the pending call ("Request
        // LISTEN=True while … Pending=True") it said no LISTEN ON. ADR-0100 then said CONNECTED
        // 1.5 s after the PENDING, and Trimode ignored it: "Ignore PENDING notification while
        // LISTEN=OFF", "Ignoring CONNECTED while LISTEN=FALSE". Now the crossing LISTEN OFF draws
        // CANCELPENDING — told it, Trimode restarts its scan and listens again (2026-11-06) — and
        // the call is told afresh once it listens: PENDING, then CONNECTED (ADR-0100 §4).
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut client = Client::connect(&server);
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        scan_like_trimode(&mut client, Duration::from_secs(1));
        std::thread::sleep(Duration::from_millis(850));
        modem.publish(
            "state",
            json!({"name": "connected", "detail": "KK4XYZ (slave)", "callsign": "W4ODA"}),
        );
        modem.publish("ptt", json!({"on": true, "host_keys": false}));
        let said = |client: &mut Client| {
            client.expect(|l| {
                l == "PENDING"
                    || l == "CANCELPENDING"
                    || l.starts_with("CONNECTED")
                    || l.starts_with("VERSION")
            })
        };
        assert_eq!(said(&mut client), "PENDING");
        // its scan's LISTEN OFF, sent as the PENDING arrived
        client.send("LISTEN OFF");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        assert_eq!(said(&mut client), "CANCELPENDING");
        // and no CONNECTED into its deafness, however long it holds
        std::thread::sleep(PENDING_SETTLE + Duration::from_millis(500));
        client.send("VERSION");
        assert!(said(&mut client).starts_with("VERSION"));
        // told CANCELPENDING, it restarts its scan: the call is told again once it listens
        client.send("LISTEN ON");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        let listening = Instant::now();
        assert_eq!(said(&mut client), "PENDING");
        assert!(listening.elapsed() + Duration::from_millis(50) >= LISTEN_ON_SETTLE);
        assert_eq!(said(&mut client), "CONNECTED KK4XYZ W4ODA 2300");
        let notes: Vec<String> = server.take_notes().into_iter().map(|n| n.text).collect();
        assert!(
            notes.iter().any(|n| n.contains("CANCELPENDING")),
            "{notes:?}"
        );
        drop(modem);
    }

    #[test]
    fn the_acceptances_keying_is_told_before_connected() {
        // KK4ODA-1's Trimode, 2026-11-07 15:02, and the bench the same afternoon: a connect
        // sixteen minutes after the gateway last keyed drew "No PTT from Vara. Connection appears
        // to be hung" in the second of CONNECTED. The acceptance had keyed first, and its keying
        // was never told: the CONNECTED went during it, before the PTT ON that a program not
        // yet told of the call did not hear. A program that heard the PENDING now hears PENDING,
        // PTT ON, CONNECTED, PTT OFF (ADR-0103).
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut client = Client::connect(&server);
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        client.send("LISTEN ON");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        modem.publish(
            "state",
            json!({"name": "connected", "detail": "KK4XYZ (slave)", "callsign": "W4ODA"}),
        );
        assert_eq!(
            client.expect(|l| l == "PENDING" || l.starts_with("CONNECTED")),
            "PENDING"
        );
        // the CONNECTED waits for the acceptance to key
        std::thread::sleep(Duration::from_millis(300));
        client.send("VERSION");
        let next = client.expect(|l| l.starts_with("VERSION") || l.starts_with("CONNECTED"));
        assert!(next.starts_with("VERSION"), "{next}");
        modem.publish("ptt", json!({"on": true, "host_keys": false}));
        assert_eq!(
            client.expect(|l| l.starts_with("PTT") || l.starts_with("CONNECTED")),
            "PTT ON"
        );
        assert_eq!(
            client.expect(|l| l.starts_with("PTT") || l.starts_with("CONNECTED")),
            "CONNECTED KK4XYZ W4ODA 2300"
        );
        modem.publish("ptt", json!({"on": false, "host_keys": false}));
        assert_eq!(client.expect(|l| l.starts_with("PTT")), "PTT OFF");
        // no line about a hold: waiting for the key is every call's
        let notes: Vec<String> = server.take_notes().into_iter().map(|n| n.text).collect();
        assert!(!notes.iter().any(|n| n.contains("CONNECTED")), "{notes:?}");
        drop(modem);
    }

    #[test]
    fn a_connected_whose_acceptance_never_keys_goes_after_the_wait() {
        // an acceptance the rules or the keying gate refused never keys: the program hears
        // CONNECTED all the same, `ACCEPTANCE_KEY_WAIT` after the call was taken, and the log
        // says so
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut client = Client::connect(&server);
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        client.send("LISTEN ON");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        // listening a while, so the PENDING goes as the call is taken
        std::thread::sleep(LISTEN_ON_SETTLE);
        modem.publish(
            "state",
            json!({"name": "connected", "detail": "KK4XYZ (slave)", "callsign": "W4ODA"}),
        );
        assert_eq!(client.expect(|l| l == "PENDING"), "PENDING");
        let taken = Instant::now();
        std::thread::sleep(ACCEPTANCE_KEY_WAIT.saturating_sub(Duration::from_millis(500)));
        client.send("VERSION");
        let next = client.expect(|l| l.starts_with("VERSION") || l.starts_with("CONNECTED"));
        assert!(next.starts_with("VERSION"), "{next}");
        assert_eq!(
            client.expect(|l| l.starts_with("CONNECTED")),
            "CONNECTED KK4XYZ W4ODA 2300"
        );
        assert!(taken.elapsed() + Duration::from_millis(100) >= ACCEPTANCE_KEY_WAIT);
        let notes = server.take_notes();
        assert!(
            notes
                .iter()
                .any(|n| n.warn && n.text.contains("did not key")),
            "{:?}",
            notes.iter().map(|n| &n.text).collect::<Vec<_>>()
        );
        drop(modem);
    }

    #[test]
    fn a_program_with_listen_off_hears_the_acceptance_keyed_once_it_listens() {
        // the race ADR-0096 left: the call taken while the program listened, LISTEN off by the
        // time the station says so. While it is off it hears nothing of the call — a PTT ON would
        // hold its scan's next command — and once it listens it hears PENDING, the acceptance's
        // keying, then CONNECTED: told CONNECTED with no PTT for minutes, Trimode takes the link
        // for hung, and the harness's Trimode caught a call landing in a deaf blip on a Windows
        // runner (ADR-0103 §2.3)
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut client = Client::connect(&server);
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        client.send("LISTEN ON");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        client.send("LISTEN OFF");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        modem.publish(
            "state",
            json!({"name": "connected", "detail": "KK4XYZ (slave)", "callsign": "W4ODA"}),
        );
        modem.publish("ptt", json!({"on": true, "host_keys": false}));
        std::thread::sleep(Duration::from_millis(200));
        client.send("VERSION");
        let next = client.expect(|l| {
            l.starts_with("VERSION") || l.starts_with("PTT") || l.starts_with("CONNECTED")
        });
        assert!(next.starts_with("VERSION"), "{next}");
        client.send("LISTEN ON");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        let said = |client: &mut Client| {
            client.expect(|l| l == "PENDING" || l.starts_with("PTT") || l.starts_with("CONNECTED"))
        };
        assert_eq!(said(&mut client), "PENDING");
        // still keyed: its PTT ON now, and its PTT OFF when it comes
        assert_eq!(said(&mut client), "PTT ON");
        assert_eq!(said(&mut client), "CONNECTED KK4XYZ W4ODA 2300");
        modem.publish("ptt", json!({"on": false, "host_keys": false}));
        assert_eq!(client.expect(|l| l.starts_with("PTT")), "PTT OFF");
        drop(modem);
    }

    #[test]
    fn a_program_listening_again_before_the_acceptance_keys_hears_pending_first() {
        // The Trimode bench, 2026-11-19 16:14:23: the call taken 58 ms after Trimode's LISTEN
        // OFF, its LISTEN ON half a second later, and the acceptance keyed after that. The
        // station is keyed by the host program, which hears every keying: it heard PTT ON,
        // PENDING, CONNECTED, PTT OFF — a keying for a call it had not been told of. PENDING goes
        // the moment the program listens again, and once only.
        for host_keys in [true, false] {
            let (modem, server) = Modem::start(|_, _| json!({}));
            let mut client = Client::connect(&server);
            client.send("MYCALL W4ODA");
            assert_eq!(client.expect(|l| l == "OK"), "OK");
            client.send("LISTEN ON");
            assert_eq!(client.expect(|l| l == "OK"), "OK");
            client.send("LISTEN OFF");
            assert_eq!(client.expect(|l| l == "OK"), "OK");
            modem.publish(
                "state",
                json!({"name": "connected", "detail": "KK4XYZ (slave)", "callsign": "W4ODA"}),
            );
            std::thread::sleep(Duration::from_millis(200));
            client.send("VERSION");
            let said = |client: &mut Client| {
                client.expect(|l| {
                    l == "PENDING"
                        || l.starts_with("PTT")
                        || l.starts_with("CONNECTED")
                        || l.starts_with("VERSION")
                })
            };
            assert!(said(&mut client).starts_with("VERSION"), "{host_keys}");
            client.send("LISTEN ON");
            assert_eq!(client.expect(|l| l == "OK"), "OK");
            assert_eq!(said(&mut client), "PENDING", "{host_keys}");
            modem.publish("ptt", json!({"on": true, "host_keys": host_keys}));
            assert_eq!(said(&mut client), "PTT ON", "{host_keys}");
            assert_eq!(
                said(&mut client),
                "CONNECTED KK4XYZ W4ODA 2300",
                "{host_keys}"
            );
            modem.publish("ptt", json!({"on": false, "host_keys": host_keys}));
            assert_eq!(said(&mut client), "PTT OFF", "{host_keys}");
            drop(modem);
        }
    }

    #[test]
    fn a_held_call_is_told_a_moment_after_listen_on() {
        // The Trimode bench, 2026-11-19 16:28:45: a call taken in Trimode's deaf half second,
        // its acceptance keyed and told (the host keys the radio), then Trimode's LISTEN ON — and
        // the held PENDING and CONNECTED written 1 ms after the OK were "ignored while
        // LISTEN=OFF": Trimode marks itself listening only once the OK is in. They go
        // `LISTEN_ON_SETTLE` after it.
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut client = Client::connect(&server);
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        client.send("LISTEN ON");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        client.send("LISTEN OFF");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        modem.publish(
            "state",
            json!({"name": "connected", "detail": "KK4XYZ (slave)", "callsign": "W4ODA"}),
        );
        modem.publish("ptt", json!({"on": true, "host_keys": true}));
        let said = |client: &mut Client| {
            client.expect(|l| l == "PENDING" || l.starts_with("PTT") || l.starts_with("CONNECTED"))
        };
        assert_eq!(said(&mut client), "PTT ON");
        modem.publish("ptt", json!({"on": false, "host_keys": true}));
        assert_eq!(said(&mut client), "PTT OFF");
        client.send("LISTEN ON");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        let listening = Instant::now();
        assert_eq!(said(&mut client), "PENDING");
        assert!(
            listening.elapsed() + Duration::from_millis(50) >= LISTEN_ON_SETTLE,
            "{:?}",
            listening.elapsed()
        );
        assert_eq!(said(&mut client), "CONNECTED KK4XYZ W4ODA 2300");
        drop(modem);
    }

    #[test]
    fn an_acceptance_over_before_the_program_listens_is_told_whole() {
        // the same race with the acceptance over by the time the program listens again: it
        // hears the whole keying, ON and OFF, between the PENDING and the CONNECTED
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut client = Client::connect(&server);
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        client.send("LISTEN ON");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        client.send("LISTEN OFF");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        modem.publish(
            "state",
            json!({"name": "connected", "detail": "KK4XYZ (slave)", "callsign": "W4ODA"}),
        );
        modem.publish("ptt", json!({"on": true, "host_keys": false}));
        modem.publish("ptt", json!({"on": false, "host_keys": false}));
        std::thread::sleep(Duration::from_millis(200));
        client.send("LISTEN ON");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        let said = |client: &mut Client| {
            client.expect(|l| l == "PENDING" || l.starts_with("PTT") || l.starts_with("CONNECTED"))
        };
        assert_eq!(said(&mut client), "PENDING");
        assert_eq!(said(&mut client), "PTT ON");
        assert_eq!(said(&mut client), "PTT OFF");
        assert_eq!(said(&mut client), "CONNECTED KK4XYZ W4ODA 2300");
        drop(modem);
    }

    #[test]
    fn the_log_says_when_a_program_opens_and_closes_the_data_port() {
        // whether Trimode closes its data connection after it writes FQ, as its way of asking
        // for the hang-up once that is sent, is for a gateway session to show
        let (_modem, server) = Modem::start(|_, _| json!({}));
        let wait_for = |text: &str, notes: &mut Vec<String>| {
            let deadline = Instant::now() + Duration::from_secs(3);
            while !notes.iter().any(|n| n.contains(text)) && Instant::now() < deadline {
                notes.extend(server.take_notes().into_iter().map(|n| n.text));
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(notes.iter().any(|n| n.contains(text)), "{text}: {notes:?}");
        };
        let mut notes = Vec::new();
        let first = TcpStream::connect(server.data_address).expect("data port");
        wait_for("connection 1 opened by the program", &mut notes);
        drop(first);
        wait_for("connection 1 closed by the program", &mut notes);
        let second = TcpStream::connect(server.data_address).expect("data port");
        wait_for("connection 2 opened", &mut notes);
        let _third = TcpStream::connect(server.data_address).expect("data port");
        wait_for("connection 3 opened", &mut notes);
        wait_for("connection 2 let go for a newer one", &mut notes);
        assert!(
            !notes.iter().any(|n| n.contains("connection 2 closed")),
            "{notes:?}"
        );
        drop(second);
    }

    #[test]
    fn a_call_in_the_middle_of_a_window_hears_pending_and_connected_together() {
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut client = Client::connect(&server);
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        scan_like_trimode(&mut client, Duration::from_secs(1));
        modem.publish(
            "state",
            json!({"name": "connected", "detail": "KK4XYZ (slave)", "callsign": "W4ODA"}),
        );
        modem.publish("ptt", json!({"on": true, "host_keys": false}));
        assert_eq!(
            client.expect(|l| l == "PENDING" || l.starts_with("CONNECTED")),
            "PENDING"
        );
        // one PENDING, the acceptance's keying, then the rest of the block
        assert_eq!(
            client
                .expect(|l| l == "PENDING" || l.starts_with("PTT") || l.starts_with("REGISTERED")),
            "PTT ON"
        );
        assert_eq!(
            client.expect(|l| l == "PENDING" || l.starts_with("REGISTERED")),
            "REGISTERED W4ODA"
        );
        assert!(
            client
                .expect(|l| l.starts_with("CONNECTED"))
                .starts_with("CONNECTED KK4XYZ")
        );
        drop(server);
    }

    #[test]
    fn a_call_that_ends_while_its_connected_is_held_is_cancelled() {
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut client = Client::connect(&server);
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        scan_like_trimode(&mut client, Duration::from_secs(1));
        std::thread::sleep(Duration::from_millis(850));
        modem.publish(
            "state",
            json!({"name": "connected", "detail": "KK4XYZ (slave)", "callsign": "W4ODA"}),
        );
        assert_eq!(client.expect(|l| l == "PENDING"), "PENDING");
        // the caller never heard the acceptance: the session ends before CONNECTED was said
        modem.publish("state", ended("link timed out"));
        assert_eq!(
            client.expect(|l| l == "CANCELPENDING"
                || l.starts_with("CONNECTED")
                || l == "DISCONNECTED"),
            "CANCELPENDING"
        );
        assert!(!told_disconnected_before_version(&mut client));
        drop(server);
    }

    #[test]
    fn a_call_for_another_programs_callsign_is_not_this_programs() {
        // ADR-0106: RMS Trimode and a RadioPost gateway on one station. A call to the
        // gateway's callsign is answered for the gateway, and the session is the gateway's:
        // Trimode, listening, hears no PENDING and no CONNECTED, none of its payload and no
        // PTT for it — only a channel that is busy until it ends.
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut client = Client::connect(&server);
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        client.send("LISTEN ON");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        let mut data = TcpStream::connect(server.data_address).expect("data port");
        data.set_read_timeout(Some(Duration::from_millis(400)))
            .expect("timeout");
        let gateway = 99;
        modem.publish(
            "state",
            json!({"name": "connected", "detail": "KK4XYZ (slave)", "callsign": "W4ODA-10",
                   "owner": gateway}),
        );
        modem.publish("ptt", json!({"on": true, "host_keys": false}));
        modem.publish("ptt", json!({"on": false, "host_keys": false}));
        modem.publish("data", json!({"data": to_base64(b"for the gateway")}));
        modem.publish(
            "metrics",
            json!({"queued_bytes": 0, "channel_busy": false, "mode": 4,
                   "link": {"remote": "KK4XYZ", "seconds": 1.0}}),
        );
        assert_eq!(client.expect(|l| l.starts_with("BUSY")), "BUSY ON");
        client.send("VERSION");
        let next = client.expect(|l| {
            l == "PENDING"
                || l.starts_with("CONNECTED")
                || l.starts_with("PTT")
                || l.starts_with("VERSION")
        });
        assert!(next.starts_with("VERSION"), "the program was told: {next}");
        let mut heard = [0u8; 64];
        assert!(
            std::io::Read::read(&mut data, &mut heard).is_err(),
            "the gateway's payload reached the program"
        );
        // the gateway's session ends: nothing to say to the program
        modem.publish(
            "state",
            json!({"name": "disconnected", "detail": "closed", "state": "Idle",
                   "callsign": "W4ODA-10", "remote": "KK4XYZ", "identifier_pending": false,
                   "owner": gateway}),
        );
        assert!(!told_disconnected_before_version(&mut client));
        // and a call to its own callsign is its own again
        modem.publish(
            "state",
            json!({"name": "connected", "detail": "KK4XYZ (slave)", "callsign": "W4ODA"}),
        );
        modem.publish("ptt", json!({"on": true, "host_keys": false}));
        assert_eq!(client.expect(|l| l == "PENDING"), "PENDING");
        assert_eq!(
            client.expect(|l| l.starts_with("CONNECTED")),
            "CONNECTED KK4XYZ W4ODA 2300"
        );
    }

    #[test]
    fn a_program_that_does_not_key_hears_no_ptt_for_a_session_it_was_not_told_of() {
        // the panel's Test while Trimode scans: Trimode keys nothing, and a PTT ON from the
        // modem would hold back its scan's commands for as long as the transmitter is keyed
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut client = Client::connect(&server);
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        modem.publish(
            "state",
            json!({"name": "connected", "detail": "ND1J (master)", "callsign": "W4ODA",
                   "owner": null}),
        );
        modem.publish("ptt", json!({"on": true, "host_keys": false}));
        modem.publish("ptt", json!({"on": false, "host_keys": false}));
        // its closing identifier is the panel's too
        modem.publish(
            "state",
            json!({"name": "disconnected", "detail": "closed", "state": "Idle",
                   "callsign": "W4ODA", "remote": "ND1J", "identifier_pending": true,
                   "owner": null}),
        );
        modem.publish("ptt", json!({"on": true, "host_keys": false}));
        modem.publish("ptt", json!({"on": false, "host_keys": false}));
        modem.publish("state", json!({"name": "identified", "detail": ""}));
        std::thread::sleep(Duration::from_millis(200));
        client.send("VERSION");
        let next = client.expect(|l| l.starts_with("VERSION") || l.starts_with("PTT"));
        assert!(next.starts_with("VERSION"), "{next}");
        // a keying outside any session — a beacon — is said, as before
        modem.publish("ptt", json!({"on": true, "host_keys": false}));
        assert_eq!(client.expect(|l| l.starts_with("PTT")), "PTT ON");
        modem.publish("ptt", json!({"on": false, "host_keys": false}));
        assert_eq!(client.expect(|l| l.starts_with("PTT")), "PTT OFF");
        drop(server);
    }

    /// A stub modem the test scripts: `answer` gives each request's result, and publishes
    /// what the request set in motion before that — the order the daemon keeps — and the test
    /// publishes events of its own whenever it likes.
    struct Modem {
        control: Arc<Mutex<ControlChannel>>,
        seen: Seen,
        stop: Arc<AtomicBool>,
        worker: Option<std::thread::JoinHandle<()>>,
        /// What the host said that the run loop reads: attached, `CHAT`.
        flags: crate::kiss::HostFlags,
        /// The connection of the program attached last, which owns what a script's state
        /// events do not say is someone else's (ADR-0106).
        program: Arc<Mutex<Option<u64>>>,
    }

    impl Modem {
        fn start(
            answer: impl Fn(&str, &ControlChannel) -> serde_json::Value + Send + 'static,
        ) -> (Self, HostServer) {
            Self::start_repeating(answer, BUFFER_REPEAT)
        }

        /// [`Modem::start`], with `BUFFER` said again after `buffer_repeat` (ADR-0109).
        fn start_repeating(
            answer: impl Fn(&str, &ControlChannel) -> serde_json::Value + Send + 'static,
            buffer_repeat: Duration,
        ) -> (Self, HostServer) {
            Self::start_with(answer, buffer_repeat, PROGRAM_IDLE)
        }

        /// [`Modem::start`], with both of the adapter's timings chosen: `BUFFER` said again
        /// after `buffer_repeat` (ADR-0109), a quiet program's DISCONNECT taken for its timer
        /// after `program_idle` (ADR-0134).
        fn start_with(
            answer: impl Fn(&str, &ControlChannel) -> serde_json::Value + Send + 'static,
            buffer_repeat: Duration,
            program_idle: Duration,
        ) -> (Self, HostServer) {
            let (handle, control) = channel();
            let control = Arc::new(Mutex::new(control));
            let stop = Arc::new(AtomicBool::new(false));
            let seen: Seen = Arc::new(Mutex::new(Vec::new()));
            let program: Arc<Mutex<Option<u64>>> = Arc::new(Mutex::new(None));
            let worker = {
                let (control, stop, seen, program) = (
                    Arc::clone(&control),
                    Arc::clone(&stop),
                    Arc::clone(&seen),
                    Arc::clone(&program),
                );
                std::thread::spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        if let Ok(control) = control.lock() {
                            for command in control.drain() {
                                // a connection that closed: recorded as such, nothing to answer
                                if command.closed {
                                    if let Ok(mut seen) = seen.lock() {
                                        seen.push(("closed".to_owned(), json!(null)));
                                    }
                                    continue;
                                }
                                if let (Some(connection), Ok(mut program)) =
                                    (command.request.connection, program.lock())
                                {
                                    *program = Some(connection.id);
                                }
                                let method = command.request.method.clone();
                                if let Ok(mut seen) = seen.lock() {
                                    seen.push((method.clone(), command.request.params.clone()));
                                }
                                let result = answer(&method, &control);
                                // a script refuses a request by answering {"error": <code>},
                                // and says why with "message" if it likes
                                let reply = match result["error"].as_str() {
                                    Some(code) => Response::failed(
                                        command.request.id.clone(),
                                        crate::control::protocol::ApiError::new(
                                            code,
                                            result["message"]
                                                .as_str()
                                                .unwrap_or("refused by the script"),
                                            false,
                                        ),
                                    ),
                                    None => Response::ok(command.request.id.clone(), result),
                                };
                                let _ = command.reply.send(reply);
                            }
                        }
                        std::thread::sleep(Duration::from_millis(2));
                    }
                })
            };
            let flags = crate::kiss::HostFlags::default();
            let server = HostServer::start(
                &HostConfig {
                    enabled: true,
                    bind: "127.0.0.1:0".to_owned(),
                    trace: false,
                    buffer_repeat,
                    program_idle,
                    // short in the tests, so a timer DISCONNECT after it is held again; four
                    // idle times, since the hold asks the modem's status first
                    second_disconnect: program_idle * 4,
                },
                handle,
                flags.clone(),
            )
            .expect("start");
            let modem = Self {
                control,
                seen,
                stop,
                worker: Some(worker),
                flags,
                program,
            };
            (modem, server)
        }

        /// An event, as the run loop publishes one. A state event that does not say whose it
        /// is is the program's (ADR-0106); one that says `"owner": null` is the station's own.
        fn publish(&self, name: &str, mut data: serde_json::Value) {
            if name == "state"
                && let Some(fields) = data.as_object_mut()
                && !fields.contains_key("owner")
            {
                let program = *self.program.lock().expect("program");
                fields.insert("owner".to_owned(), json!(program));
            }
            self.control
                .lock()
                .expect("control")
                .publish(&Event::new(name, data));
        }

        /// Whether the program's last `listen` turned listening on (ADR-0106).
        fn listening(&self) -> bool {
            self.seen
                .lock()
                .expect("seen")
                .iter()
                .rev()
                .find(|(method, _)| method == "listen" || method == "closed")
                .is_some_and(|(method, params)| method == "listen" && params["enabled"] == true)
        }

        /// Whether listening comes to `expected` within a second: `listen` is told, not asked,
        /// so it reaches the modem a moment after the program hears its `OK`.
        fn listening_comes_to(&self, expected: bool) -> bool {
            let deadline = Instant::now() + Duration::from_secs(1);
            while self.listening() != expected {
                if Instant::now() >= deadline {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            true
        }

        /// The methods the adapter asked for, in order.
        fn methods(&self) -> Vec<String> {
            self.seen
                .lock()
                .expect("seen")
                .iter()
                .map(|(method, _)| method.clone())
                .collect()
        }
    }

    impl Drop for Modem {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
    }

    /// The `state` event the modem publishes when a call or a session ends.
    fn ended(how: &str) -> serde_json::Value {
        json!({"name": "disconnected", "detail": how, "state": "Idle",
               "callsign": "W4ODA", "remote": "KK4XYZ"})
    }

    /// Whether the host hears `DISCONNECTED` before the answer to a `VERSION` asked now —
    /// after a pause long enough for the adapter to have passed on anything already said.
    fn told_disconnected_before_version(client: &mut Client) -> bool {
        std::thread::sleep(Duration::from_millis(200));
        client.send("VERSION");
        client.expect(|l| l == "DISCONNECTED" || l.starts_with("VERSION")) == "DISCONNECTED"
    }

    #[test]
    fn a_call_nobody_answers_ends_in_disconnected() {
        // A host waits for CONNECTED or DISCONNECTED after its CONNECT. A call the modem gave
        // up on ("no answer") produced neither, and a host waiting on it waited for ever.
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut client = Client::connect(&server);
        assert_eq!(client.expect(|l| l.starts_with("BUFFER")), "BUFFER 0");
        // a call this host did not place — the panel's — is none of its business
        modem.publish("state", ended("no answer"));
        assert!(!told_disconnected_before_version(&mut client));

        client.send("CONNECT W4ODA KK4XYZ");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        assert!(!told_disconnected_before_version(&mut client));
        modem.publish("state", ended("no answer"));
        assert_eq!(client.expect(|l| l == "DISCONNECTED"), "DISCONNECTED");
        // and told once
        assert!(!told_disconnected_before_version(&mut client));
    }

    #[test]
    fn a_call_the_host_aborts_ends_in_disconnected() {
        let (_modem, server) = Modem::start(|method, control| {
            if method == "abort" {
                control.publish(&Event::new("state", ended("aborted")));
            }
            json!({})
        });
        let mut client = Client::connect(&server);
        client.send("CONNECT W4ODA KK4XYZ");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        client.send("ABORT");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        assert_eq!(
            client.expect(|l| l == "DISCONNECTED" || l.starts_with("CONNECTED")),
            "DISCONNECTED"
        );
    }

    #[test]
    fn disconnect_while_calling_stops_the_call() {
        // A VARA host's DISCONNECT during a call means "stop calling". The modem's own
        // `disconnect` kept calling and closed the session once it came up, so a host that
        // had given up on a call could find itself in a session it no longer expected.
        let state = Arc::new(Mutex::new("idle"));
        let shared = Arc::clone(&state);
        let (modem, server) = Modem::start(move |method, control| {
            let mut state = shared.lock().expect("state");
            match method {
                "connect" => *state = "connecting",
                "abort" => {
                    *state = "idle";
                    control.publish(&Event::new("state", ended("aborted")));
                }
                _ => {}
            }
            json!({ "state": *state })
        });
        let mut client = Client::connect(&server);
        client.send("CONNECT W4ODA KK4XYZ");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        client.send("DISCONNECT");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        assert_eq!(client.expect(|l| l == "DISCONNECTED"), "DISCONNECTED");
        let methods = modem.methods();
        assert!(
            methods.iter().any(|m| m == "abort") && !methods.iter().any(|m| m == "disconnect"),
            "{methods:?}"
        );

        // in a session of its own it is the orderly close it always was (one the program did
        // not start is not its to close: `a_session_the_panel_started_is_not_the_programs`)
        client.send("CONNECT W4ODA KK4XYZ");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        // the OK is said before the adapter hands the call over: the session comes up once
        // the modem has taken it
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while *state.lock().expect("state") != "connecting" {
            assert!(
                std::time::Instant::now() < deadline,
                "the call never reached the modem"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        *state.lock().expect("state") = "connected";
        modem.publish(
            "state",
            json!({"name": "connected", "detail": "KK4XYZ (master)", "callsign": "W4ODA"}),
        );
        assert!(
            client
                .expect(|l| l.starts_with("CONNECTED"))
                .contains("KK4XYZ")
        );
        client.send("DISCONNECT");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !modem.methods().iter().any(|m| m == "disconnect") {
            assert!(
                std::time::Instant::now() < deadline,
                "{:?}",
                modem.methods()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            modem.methods().iter().filter(|m| *m == "abort").count(),
            1,
            "a session was aborted"
        );
    }

    #[test]
    fn a_call_aborted_and_placed_again_at_once_is_told_apart() {
        // A host that does not wait for the DISCONNECTED of the call it aborted: the first
        // call's end must not be taken for the second's, nor the second go unreported. The
        // modem publishes what the abort set in motion before its answer, which is what
        // lets the adapter tell the two apart.
        let (modem, server) = Modem::start(|method, control| {
            if method == "abort" {
                control.publish(&Event::new("state", ended("aborted")));
            }
            json!({})
        });
        let mut client = Client::connect(&server);
        assert_eq!(client.expect(|l| l.starts_with("BUFFER")), "BUFFER 0");
        client.send("CONNECT W4ODA KK4XYZ\rABORT\rCONNECT W4ODA KK4XYZ");
        assert_eq!(client.expect(|l| l == "DISCONNECTED"), "DISCONNECTED");
        // the second call is still out, and nothing more is said of it
        assert!(!told_disconnected_before_version(&mut client));
        // until it ends
        modem.publish("state", ended("no answer"));
        assert_eq!(client.expect(|l| l == "DISCONNECTED"), "DISCONNECTED");
    }

    #[test]
    fn payload_written_to_the_data_port_reaches_the_modem() {
        let (handle, control) = channel();
        let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let recorder = Arc::clone(&seen);
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let worker = std::thread::spawn(move || {
            while !flag.load(Ordering::Relaxed) {
                for command in control.drain() {
                    if command.request.method == "send"
                        && let Some(data) = command.request.params["data"].as_str()
                        && let Ok(mut seen) = recorder.lock()
                    {
                        seen.push(data.to_owned());
                    }
                    let connect = command.request.method == "connect";
                    let program = command.request.connection.map(|c| c.id);
                    let _ = command.reply.send(Response::ok(None, json!({})));
                    if connect {
                        // the call the program placed comes up, its own (ADR-0106)
                        control.publish(&Event::new(
                            "state",
                            json!({"name": "connected", "detail": "KK4XYZ (master)", "callsign": "W4ODA",
                                   "owner": program}),
                        ));
                    }
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        });

        let server = HostServer::start(
            &HostConfig {
                enabled: true,
                bind: "127.0.0.1:0".to_owned(),
                trace: false,
                buffer_repeat: BUFFER_REPEAT,
                program_idle: PROGRAM_IDLE,
                second_disconnect: SECOND_DISCONNECT,
            },
            handle,
            crate::kiss::HostFlags::default(),
        )
        .expect("start");
        let mut client = Client::connect(&server);
        let mut data = TcpStream::connect(server.data_address).expect("data port");
        // written before a session of the program's own, it waits for one: the modem would
        // refuse it now, and a session the panel starts is not where it belongs
        data.write_all(b"hello over the air").expect("write");
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            seen.lock().expect("seen").is_empty(),
            "sent with no session"
        );
        client.send("MYCALL W4ODA");
        client.expect(|l| l == "OK");
        client.send("CONNECT W4ODA KK4XYZ");
        client.expect(|l| l == "OK");

        // the payload may reach the modem in more than one `send` when the machine is busy
        // (the whole suite at once): wait for all of it, not the first piece
        let wanted = b"hello over the air";
        let decoded_of = |sent: &[String]| -> Vec<u8> {
            sent.iter()
                .flat_map(|t| from_base64(t).unwrap_or_default())
                .collect()
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut decoded = Vec::new();
        while std::time::Instant::now() < deadline {
            if let Ok(seen) = seen.lock() {
                decoded = decoded_of(&seen);
                if decoded.len() >= wanted.len() {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        stop.store(true, Ordering::Relaxed);
        worker.join().expect("worker");

        assert!(!decoded.is_empty(), "nothing reached the modem");
        assert_eq!(decoded, wanted);
    }

    #[test]
    fn payload_written_before_the_command_port_is_taken_is_kept() {
        // A program opens both ports and writes at once; the command port's thread may take
        // the connection after the first bytes are in the pipe. Its reset of the pipe for a
        // newcomer lost them, which made `payload_written_to_the_data_port_reaches_the_modem`
        // fail under load. Here the bytes are certainly in first: the command port is not even
        // opened until they have had time to arrive.
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut data = TcpStream::connect(server.data_address).expect("data port");
        data.write_all(b"written first").expect("write");
        std::thread::sleep(Duration::from_millis(300));
        let mut client = Client::connect(&server);
        assert_eq!(client.expect(|l| l.starts_with("BUFFER")), "BUFFER 0");
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        client.send("CONNECT W4ODA KK4XYZ");
        assert_eq!(client.expect(|l| l == "OK"), "OK");
        modem.publish(
            "state",
            json!({"name": "connected", "detail": "KK4XYZ (master)", "callsign": "W4ODA"}),
        );
        assert!(
            client
                .expect(|l| l.starts_with("CONNECTED"))
                .contains("KK4XYZ")
        );
        let sent: Vec<u8> = params_of(&modem, "send")
            .iter()
            .flat_map(|p| from_base64(p["data"].as_str().unwrap_or_default()).unwrap_or_default())
            .collect();
        assert_eq!(sent, b"written first");
    }

    #[test]
    fn a_program_that_connects_again_replaces_the_one_attached() {
        // RMS Trimode restarts its "VARA program" when a command goes unanswered and opens
        // the ports again without closing the old ones: told WRONG every two minutes, the
        // gateway stayed deaf until Trimode was restarted by hand (KK4ODA-1, 2026-10-25). The
        // newest connection is the program's, as on a VARA started again.
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut first = Client::connect(&server);
        assert_eq!(first.expect(|l| l.starts_with("BUFFER")), "BUFFER 0");
        first.send("LISTEN ON");
        assert_eq!(first.expect(|l| l == "OK"), "OK");
        let mut old_data = TcpStream::connect(server.data_address).expect("data port");
        old_data
            .set_read_timeout(Some(Duration::from_secs(2)))
            .expect("timeout");

        let mut second = Client::connect(&server);
        assert_eq!(second.expect(|l| l.starts_with("BUFFER")), "BUFFER 0");
        // the old connection is closed under the program that left it
        let mut rest = Vec::new();
        let _ = first.reader.read_to_end(&mut rest);
        // and what it said goes with it: the old connection's claim is let go, and the
        // newcomer has not said LISTEN ON
        assert!(modem.listening_comes_to(false));
        second.send("MYCALL W4ODA");
        assert_eq!(second.expect(|l| l == "OK" || l == "WRONG"), "OK");
        assert!(modem.flags.attached.load(Ordering::SeqCst));

        // the data port too: a second connection is served, the first shut
        let mut new_data = TcpStream::connect(server.data_address).expect("data port");
        let mut byte = [0u8; 1];
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match std::io::Read::read(&mut old_data, &mut byte) {
                Ok(0) => break,
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => {}
                other => panic!("the old data connection was not shut: {other:?}"),
            }
        }
        second.send("CONNECT W4ODA KK4XYZ");
        assert_eq!(second.expect(|l| l == "OK" || l == "WRONG"), "OK");
        modem.publish(
            "state",
            json!({"name": "connected", "detail": "KK4XYZ (master)", "callsign": "W4ODA"}),
        );
        assert!(
            second
                .expect(|l| l.starts_with("CONNECTED"))
                .contains("KK4XYZ")
        );
        new_data.write_all(b"from the new one").expect("write");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !modem.methods().iter().any(|m| m == "send") {
            assert!(Instant::now() < deadline, "{:?}", modem.methods());
            std::thread::sleep(Duration::from_millis(10));
        }
        let notes: Vec<String> = server.take_notes().into_iter().map(|n| n.text).collect();
        assert!(
            notes.iter().any(|n| n.contains("it replaces it")),
            "{notes:?}"
        );
    }

    #[test]
    fn asking_for_any_port_still_gets_a_consecutive_pair() {
        // the operating system hands out one ephemeral port at a time and has no notion of a
        // pair, so this is a search rather than a single bind
        for _ in 0..5 {
            let (command, data) = bind_pair("127.0.0.1:0").expect("a free pair");
            let command = command.local_addr().expect("addr");
            let data = data.local_addr().expect("addr");
            assert_eq!(data.port(), command.port() + 1);
        }
    }

    #[test]
    fn a_taken_data_port_is_reported_rather_than_quietly_moved() {
        // a client that found the command port and then could not find the data port would
        // connect and hang; the operator has to be told which port is in the way
        // take a known-free pair and release only the command port: the data port's own
        // listener stays as the squatter. Releasing both and binding the data port again let a
        // test running beside this one take it in between (macOS CI, 2026-10-08); and the
        // command port, released, can be taken the same way, so a pair is tried again until
        // the command port is still free when the bind comes
        let (data_port, message) = (0..20)
            .find_map(|_| {
                let (command, data) = bind_pair("127.0.0.1:0").expect("a free pair");
                let command_port = command.local_addr().expect("addr").port();
                let data_port = data.local_addr().expect("addr").port();
                drop(command);
                let _squatter = data;
                let Err(HostError::Bind(message)) = bind_pair(&format!("127.0.0.1:{command_port}"))
                else {
                    panic!("binding over an occupied data port should fail");
                };
                message
                    .contains("data port")
                    .then_some((data_port, message))
            })
            .expect("a command port that stays free for a moment");
        assert!(
            message.contains("consecutive"),
            "the message does not explain the problem: {message}"
        );
        assert!(
            message.contains(&data_port.to_string()),
            "the message does not say which port is in the way: {message}"
        );
    }

    /// The params of the first request for `method` the adapter made, waiting up to two
    /// seconds for it.
    fn params_of(modem: &Modem, method: &str) -> Vec<serde_json::Value> {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            let found: Vec<serde_json::Value> = modem
                .seen
                .lock()
                .expect("seen")
                .iter()
                .filter(|(m, _)| m == method)
                .map(|(_, params)| params.clone())
                .collect();
            if !found.is_empty() || std::time::Instant::now() > deadline {
                return found;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn cqframe_sends_the_beacon_under_the_name_the_host_gave_it() {
        // VarAC's CQs and beacons are `CQFRAME KK4ODA-9 500`: the suffix means something to
        // the program at the other end, so the beacon carries it (ADR-0024)
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut client = Client::connect(&server);
        assert_eq!(client.expect(|l| l.starts_with("BUFFER")), "BUFFER 0");
        client.send("CQFRAME KK4ODA-9 500");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        let beacons = params_of(&modem, "beacon");
        assert_eq!(beacons.len(), 1, "{beacons:?}");
        assert_eq!(beacons[0]["callsign"], "KK4ODA-9");
    }

    #[test]
    fn a_cq_name_the_modem_refuses_leaves_the_plain_beacon() {
        // a name that is not this station's is refused as such, and the published command
        // still asks for a beacon: the station's own callsign goes
        let tries = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = Arc::clone(&tries);
        let (modem, server) = Modem::start(move |method, _| {
            if method == "beacon" && counter.fetch_add(1, Ordering::Relaxed) == 0 {
                json!({"error": "bad_params"})
            } else {
                json!({})
            }
        });
        let mut client = Client::connect(&server);
        assert_eq!(client.expect(|l| l.starts_with("BUFFER")), "BUFFER 0");
        client.send("CQFRAME K1ABC-9 500");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while params_of(&modem, "beacon").len() < 2 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let beacons = params_of(&modem, "beacon");
        assert_eq!(beacons.len(), 2, "{beacons:?}");
        assert_eq!(beacons[0]["callsign"], "K1ABC-9");
        assert!(beacons[1].get("callsign").is_none(), "{beacons:?}");
    }

    #[test]
    fn a_cq_the_station_refuses_is_wrong_and_its_reason_is_logged() {
        // KK4ODA-1, 2026-11-19: VarAC's Call CQ twice, a station left under automatic control,
        // nothing on the air — and OK both times, so VarAC showed the CQs as sent. The program
        // hears WRONG, and the station's reason goes to the log the panel shows
        const WHY: &str = "Cannot beacon: a station under automatic control sends no beacon \
                           (§97.203(d)). Control is Automatic in Setup step 1";
        let (modem, server) = Modem::start(|method, _| {
            if method == "beacon" {
                json!({"error": "refused", "message": WHY})
            } else {
                json!({})
            }
        });
        let mut client = Client::connect(&server);
        assert_eq!(client.expect(|l| l.starts_with("BUFFER")), "BUFFER 0");
        client.send("CQFRAME KK4ODA 500");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "WRONG");
        // asked once: a refusal that is not of the name leaves no plain beacon to try
        assert_eq!(params_of(&modem, "beacon").len(), 1);
        // the next command is answered as ever
        client.send("VERSION");
        assert!(
            client
                .expect(|l| l.starts_with("VERSION"))
                .contains("Aether")
        );
        let notes = server.take_notes();
        let refused = notes
            .iter()
            .find(|note| note.text.contains("CQFRAME KK4ODA"))
            .expect("the refusal is logged");
        assert!(refused.warn, "{refused:?}");
        assert!(refused.text.contains("WRONG"), "{refused:?}");
        assert!(refused.text.contains(WHY), "{refused:?}");
    }

    #[test]
    fn a_cq_the_station_takes_is_ok_and_keys_as_before() {
        // a station under local control takes the CQ: OK, then its keying, which a program
        // that keys the radio keys on
        let (modem, server) = Modem::start(|method, control| {
            if method == "beacon" {
                control.publish(&Event::new("ptt", json!({"on": true, "host_keys": true})));
            }
            json!({})
        });
        let mut client = Client::connect(&server);
        assert_eq!(client.expect(|l| l.starts_with("BUFFER")), "BUFFER 0");
        client.send("CQFRAME KK4ODA-9 500");
        let mut heard = Vec::new();
        while heard.len() < 2 {
            heard.push(client.expect(|l| l == "OK" || l == "WRONG" || l.starts_with("PTT")));
        }
        assert!(heard.contains(&"OK".to_owned()), "{heard:?}");
        assert!(heard.contains(&"PTT ON".to_owned()), "{heard:?}");
        assert_eq!(params_of(&modem, "beacon")[0]["callsign"], "KK4ODA-9");
        assert!(server.take_notes().iter().all(|note| !note.warn));
    }

    #[test]
    fn a_ptt_on_is_not_held_behind_a_cqs_answer() {
        // The CQ's OK waits for the modem's answer, and a slow pass delays that answer. A
        // program that keys the radio keys on PTT ON, which must not wait behind it (ADR-0106):
        // here the station keys, then takes most of a second to answer the beacon
        let (_modem, server) = Modem::start(|method, control| {
            if method == "beacon" {
                control.publish(&Event::new("ptt", json!({"on": true, "host_keys": true})));
                std::thread::sleep(Duration::from_millis(800));
            }
            json!({})
        });
        let mut client = Client::connect(&server);
        assert_eq!(client.expect(|l| l.starts_with("BUFFER")), "BUFFER 0");
        client.send("CQFRAME KK4ODA 500");
        let sent = Instant::now();
        assert_eq!(
            client.expect(|l| l == "OK" || l == "WRONG" || l.starts_with("PTT")),
            "PTT ON"
        );
        assert!(
            sent.elapsed() < Duration::from_millis(600),
            "PTT ON after {:?}",
            sent.elapsed()
        );
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
    }

    #[test]
    fn varacs_tune_button_keys_the_tone_and_tune_off_releases_it() {
        // VarAC 16.1.8 keying the radio itself (KK4ODA-2, 2026-11-19): after every connection
        // it asks the level and sets its drive; its TUNE button then sends that level back to
        // start the tone and TUNE OFF to stop it. The level was read as seconds and refused —
        // three presses, three WRONGs, nothing keyed.
        let keyed = Arc::new(AtomicBool::new(false));
        let key = Arc::clone(&keyed);
        let (modem, server) = Modem::start(move |method, control| match method {
            "config.get" => json!({ "config": { "audio": { "tx_level": 0.158 } } }),
            "tune" => {
                // the tone keys the station and its stop releases it: a station keyed by the
                // program publishes that it keys (`host_keys`), before the reply, as the
                // daemon does
                let on = !key.fetch_xor(true, Ordering::Relaxed);
                control.publish(&Event::new("ptt", json!({"on": on, "host_keys": true})));
                json!({})
            }
            _ => json!({}),
        });
        let mut client = Client::connect(&server);
        assert_eq!(client.expect(|l| l.starts_with("BUFFER")), "BUFFER 0");
        client.send("TUNE ?");
        assert_eq!(client.expect(|l| l.starts_with("TUNE")), "TUNE -16");
        client.send("DRIVELEVEL -6");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");

        client.send("TUNE -16");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        assert_eq!(client.expect(|l| l.starts_with("PTT")), "PTT ON");
        client.send("TUNE OFF");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        assert_eq!(client.expect(|l| l.starts_with("PTT")), "PTT OFF");

        // the modem's longest tone, then its stop; the operator's drive left alone
        assert_eq!(
            params_of(&modem, "tune"),
            vec![json!({"duration_s": 10.0}), json!({"duration_s": 0.0})]
        );
        let methods = modem.methods();
        assert!(
            !methods
                .iter()
                .any(|m| m == "config.set" || m == "drive.set"),
            "{methods:?}"
        );
    }

    #[test]
    fn a_heard_beacon_reports_the_bandwidth_its_sender_runs() {
        // a beacon says which bandwidth its sender runs (ADR-0024), and the CQ frame a VARA
        // host is told of carries it — a 500 Hz station heard by a 2300 Hz one says 500
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut client = Client::connect(&server);
        assert_eq!(client.expect(|l| l.starts_with("BUFFER")), "BUFFER 0");
        modem.publish(
            "frame",
            json!({"kind": "beacon", "decoded": true, "from": "N0CALL-9", "snr_db": 4.0,
                   "bandwidth_hz": 500}),
        );
        assert_eq!(client.expect(|l| l.starts_with("SN")), "SN 4");
        assert_eq!(
            client.expect(|l| l.starts_with("CQFRAME")),
            "CQFRAME N0CALL-9 500"
        );
    }

    #[test]
    fn a_host_attaching_to_a_modem_without_its_sound_card_hears_missing_soundcard() {
        // VARA's word for a sound card that has gone; a gateway's host acts on it
        let (_modem, server) = Modem::start(|method, _| {
            if method == "status" {
                json!({"state": "idle", "audio_fault": "the device is not there"})
            } else {
                json!({})
            }
        });
        let mut client = Client::connect(&server);
        assert_eq!(client.expect(|l| l.starts_with("BUFFER")), "BUFFER 0");
        assert_eq!(
            client.expect(|l| l.starts_with("MISSING")),
            "MISSING SOUNDCARD"
        );
    }

    #[test]
    fn a_host_hears_missing_soundcard_when_the_card_goes_mid_run() {
        // ADR-0137: a card unplugged while the program is attached is said as at attach
        let (modem, server) = Modem::start(|method, _| {
            if method == "status" {
                json!({"state": "idle", "audio_fault": null})
            } else {
                json!({})
            }
        });
        let mut client = Client::connect(&server);
        assert_eq!(client.expect(|l| l.starts_with("BUFFER")), "BUFFER 0");
        // the card comes back: nothing to say
        modem.publish("audio", json!({"fault": null, "card": {}}));
        modem.publish(
            "audio",
            json!({"fault": "the playback device went away", "card": {}}),
        );
        assert_eq!(
            client.expect(|l| l.starts_with("MISSING")),
            "MISSING SOUNDCARD"
        );
    }

    #[test]
    fn a_host_attaching_to_a_healthy_modem_hears_no_missing_soundcard() {
        let (_modem, server) = Modem::start(|method, _| {
            if method == "status" {
                json!({"state": "idle", "audio_fault": null})
            } else {
                json!({})
            }
        });
        let mut client = Client::connect(&server);
        assert_eq!(client.expect(|l| l.starts_with("BUFFER")), "BUFFER 0");
        client.send("VERSION");
        assert!(
            client
                .expect(|l| l.starts_with("VERSION") || l.starts_with("MISSING"))
                .starts_with("VERSION"),
            "a healthy modem was reported without its sound card"
        );
    }

    #[test]
    fn a_bandwidth_command_moves_the_station_and_connected_says_the_new_one() {
        // VARA's BW commands set the modem's mode (ADR-0026): OK once the station runs what
        // was asked; the move is news, and CONNECTED says the bandwidth the station runs
        let (modem, server) = Modem::start(|method, control| match method {
            "capabilities" => json!({"bandwidth_hz": 2300, "modes": []}),
            "bandwidth.set" => {
                control.publish(&Event::new(
                    "bandwidth",
                    json!({"bandwidth_hz": 500, "home_hz": 2300, "why": "host"}),
                ));
                json!({"bandwidth_hz": 500, "home_hz": 2300, "why": "host"})
            }
            _ => json!({}),
        });
        let mut client = Client::connect(&server);
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        // a station that answers a call is listening, so the CONNECTED is delivered at once
        client.send("LISTEN ON");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        client.send("BW500");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        assert_eq!(params_of(&modem, "bandwidth.set"), vec![json!({"hz": 500})]);
        modem.publish(
            "state",
            json!({"name": "connected", "detail": "KK4XYZ (slave)", "callsign": "W4ODA"}),
        );
        modem.publish("ptt", json!({"on": true, "host_keys": false}));
        assert_eq!(
            client.expect(|l| l.starts_with("CONNECTED")),
            "CONNECTED KK4XYZ W4ODA 500"
        );
    }

    #[test]
    fn a_bandwidth_the_station_cannot_move_to_now_is_wrong_unless_it_runs_it_already() {
        // in a session, or with a call going out, the station stays: a host told OK for 500 Hz
        // that went on transmitting 2300 would be outside what its operator chose — but a
        // request the station already satisfies is OK, 2750 on a 2300 Hz station included
        let (_modem, server) = Modem::start(|method, _| match method {
            "capabilities" => json!({"bandwidth_hz": 2300, "modes": []}),
            "bandwidth.set" => json!({"error": "refused"}),
            _ => json!({}),
        });
        let mut client = Client::connect(&server);
        for (line, said) in [("BW500", "WRONG"), ("BW2300", "OK"), ("BW2750", "OK")] {
            client.send(line);
            assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), said, "{line}");
        }
    }

    #[test]
    fn what_a_host_says_about_answering_calls_reaches_the_station_and_goes_with_it() {
        // VARA's LISTEN is off until the program says otherwise; CHAT ON includes LISTEN ON
        let (modem, server) = Modem::start(|method, _| match method {
            "status" => json!({"own_callsigns": ["W4ODA"]}),
            _ => json!({}),
        });
        let listening = |expected| modem.listening_comes_to(expected);
        let attached = || modem.flags.attached.load(Ordering::SeqCst);
        let mut client = Client::connect(&server);
        client.send("VERSION");
        client.expect(|l| l.starts_with("VERSION"));
        assert!(attached() && listening(false));
        client.send("LISTEN ON");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        assert!(listening(true));
        client.send("LISTEN OFF");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        assert!(listening(false));
        client.send("CHAT ON");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        assert!(listening(true));
        drop(client);
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while attached() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!attached() && listening(false));
        // ADR-0106: the program claimed the station's own callsign at its attach, its LISTEN
        // was that claim's, and its connection's close let the claim go
        let seen = modem.seen.lock().expect("seen");
        assert!(
            seen.iter().any(
                |(method, params)| method == "claim" && params["callsigns"] == json!(["W4ODA"])
            ),
            "{seen:?}"
        );
        assert_eq!(
            seen.last().map(|(method, _)| method.as_str()),
            Some("closed")
        );
    }

    /// A program in its own session with `queued` bytes of its data going, on a modem whose
    /// adapter takes a quiet program's DISCONNECT for its timer after `idle` (ADR-0134).
    fn session_with_data_going(idle: Duration, queued: u64) -> (Modem, HostServer, Client) {
        session_answering(idle, queued, |_, _| json!({}))
    }

    /// [`session_with_data_going`] with the modem answering requests as `answer` does: a
    /// `status` that says how long the queue would take (ADR-0134 §6).
    fn session_answering(
        idle: Duration,
        queued: u64,
        answer: impl Fn(&str, &ControlChannel) -> serde_json::Value + Send + 'static,
    ) -> (Modem, HostServer, Client) {
        let (modem, server) = Modem::start_with(answer, BUFFER_REPEAT, idle);
        let mut client = Client::connect(&server);
        assert_eq!(client.expect(|l| l.starts_with("BUFFER")), "BUFFER 0");
        client.send("MYCALL WD5EMA");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        client.send("CONNECT WD5EMA KK4ODA");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !modem.methods().iter().any(|m| m == "connect") {
            assert!(
                std::time::Instant::now() < deadline,
                "{:?}",
                modem.methods()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        modem.publish(
            "state",
            json!({"name": "connected", "detail": "KK4ODA (master)", "callsign": "WD5EMA"}),
        );
        assert!(
            client
                .expect(|l| l.starts_with("CONNECTED") || l.starts_with("BUFFER"))
                .starts_with("CONNECTED")
        );
        if queued > 0 {
            modem.publish(
                "metrics",
                json!({"queued_bytes": queued, "channel_busy": false, "mode": 9,
                       "link": {"remote": "KK4ODA", "seconds": 3.0}}),
            );
            assert_eq!(
                client.expect(|l| l.starts_with("BUFFER")),
                format!("BUFFER {queued}")
            );
        }
        (modem, server, client)
    }

    /// Whether the modem was asked to `method` within `wait`.
    fn asked_within(modem: &Modem, method: &str, wait: Duration) -> bool {
        let deadline = std::time::Instant::now() + wait;
        while std::time::Instant::now() < deadline {
            if modem.methods().iter().any(|m| m == method) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    #[test]
    fn a_quiet_programs_disconnect_while_its_data_goes_is_its_timer() {
        // Winlink Express 1.8.6.0 sends DISCONNECT 300 s after its last write in a P2P session
        // ("P2P session inactivity timeout"), whatever the modem says meanwhile; WD5EMA's 50 kB
        // file needed 31 minutes and was cut off at five (2026-11-24). Here 300 ms stands in for
        // the 240 s after which a quiet program's DISCONNECT is taken for its timer (ADR-0134).
        let (modem, server, mut client) =
            session_with_data_going(Duration::from_millis(300), 43_665);
        std::thread::sleep(Duration::from_millis(400));
        client.send("DISCONNECT");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        assert!(
            !asked_within(&modem, "disconnect", Duration::from_millis(400)),
            "the timer's DISCONNECT ended the session: {:?}",
            modem.methods()
        );
        // the operator means it: a second DISCONNECT within the minute goes through
        client.send("DISCONNECT");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        assert!(
            asked_within(&modem, "disconnect", Duration::from_secs(2)),
            "a second DISCONNECT was held too: {:?}",
            modem.methods()
        );
        drop(client);
        drop(server);
    }

    #[test]
    fn the_timers_disconnect_is_held_each_time_it_fires() {
        // Winlink Express says its timeout again every 300 s while it waits (23:40:27 and
        // 23:45:27 on 2026-11-24): each is the timer, not the operator. Here 300 ms stands in for
        // the 240 s of quiet, and 1.2 s for the minute within which a second DISCONNECT goes
        // through.
        let (modem, server, mut client) =
            session_with_data_going(Duration::from_millis(300), 158_812);
        std::thread::sleep(Duration::from_millis(400));
        client.send("DISCONNECT");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while modem.flags.disconnect_held_ms.load(Ordering::SeqCst) == 0 {
            assert!(std::time::Instant::now() < deadline, "not said as held");
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(1400));
        client.send("DISCONNECT");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        assert!(
            !asked_within(&modem, "disconnect", Duration::from_millis(400)),
            "the timer's second DISCONNECT ended the session: {:?}",
            modem.methods()
        );
        // the operator's ABORT ends it, held or not
        client.send("ABORT");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        assert!(
            asked_within(&modem, "abort", Duration::from_secs(2)),
            "{:?}",
            modem.methods()
        );
        // and the panel's banner goes with the session
        modem.publish(
            "state",
            json!({"name": "disconnected", "detail": "aborted"}),
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while modem.flags.disconnect_held_ms.load(Ordering::SeqCst) != 0 {
            assert!(
                std::time::Instant::now() < deadline,
                "still said as held after the session"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(client);
        drop(server);
    }

    #[test]
    fn the_timers_disconnect_is_acted_on_when_the_transfer_could_not_finish() {
        // The 161 kB file of 2026-11-24 went at 67 bit/s: about five hours. Past
        // `HOLD_FINISH_S` at the session's rate the DISCONNECT is acted on (ADR-0134 §6), and the
        // drain closes at once without the rest (ADR-0135).
        let (modem, server, mut client) = session_answering(
            Duration::from_millis(300),
            158_812,
            |method, _| match method {
                "status" => json!({"queue_finish_s": 18_960.0, "session_rate_bps": 67.0}),
                _ => json!({}),
            },
        );
        std::thread::sleep(Duration::from_millis(400));
        client.send("DISCONNECT");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        assert!(
            asked_within(&modem, "disconnect", Duration::from_secs(2)),
            "a transfer that could not finish was held: {:?}",
            modem.methods()
        );
        assert_eq!(modem.flags.disconnect_held_ms.load(Ordering::SeqCst), 0);
        drop(client);
        drop(server);
    }

    #[test]
    fn the_timers_disconnect_is_held_when_the_transfer_would_finish_in_time() {
        // ten minutes to go at the session's rate: held, as ADR-0134 has it
        let (modem, server, mut client) = session_answering(
            Duration::from_millis(300),
            20_000,
            |method, _| match method {
                "status" => json!({"queue_finish_s": 600.0, "session_rate_bps": 267.0}),
                _ => json!({}),
            },
        );
        std::thread::sleep(Duration::from_millis(400));
        client.send("DISCONNECT");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        assert!(
            !asked_within(&modem, "disconnect", Duration::from_millis(400)),
            "{:?}",
            modem.methods()
        );
        drop(client);
        drop(server);
    }

    #[test]
    fn a_disconnect_soon_after_the_programs_last_write_goes_through() {
        // A real end comes seconds after the program's last write (its FQ): a program that has
        // just written is not idle, whatever is queued
        let (modem, server, mut client) = session_with_data_going(Duration::from_millis(300), 3);
        std::thread::sleep(Duration::from_millis(400));
        let mut data = TcpStream::connect(server.data_address).expect("data port");
        data.write_all(b"FQ\r").expect("write");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !modem.methods().iter().any(|m| m == "send") {
            assert!(
                std::time::Instant::now() < deadline,
                "{:?}",
                modem.methods()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        client.send("DISCONNECT");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        assert!(
            asked_within(&modem, "disconnect", Duration::from_secs(2)),
            "{:?}",
            modem.methods()
        );
        drop(data);
        drop(client);
    }

    #[test]
    fn a_quiet_programs_disconnect_with_nothing_going_goes_through() {
        // all of its data acknowledged: nothing is cut off, and the program may mean it
        let (modem, server, mut client) = session_with_data_going(Duration::from_millis(300), 0);
        std::thread::sleep(Duration::from_millis(400));
        client.send("DISCONNECT");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        assert!(
            asked_within(&modem, "disconnect", Duration::from_secs(2)),
            "{:?}",
            modem.methods()
        );
        drop(client);
        drop(server);
    }

    #[test]
    fn a_count_that_stands_still_is_said_again() {
        // Pat waits for room in the buffer, and for its last bytes to go, on BUFFER lines alone,
        // and gives up after a minute with none: "write: buffer timeout" (Pat-Vara 1.2.0,
        // `vara/conn.go`). The count stands still while a burst goes unacknowledged, which on
        // the tone floor lasts longer than that (ADR-0109). Here 300 ms stands in for the 50 s.
        let (modem, server) = Modem::start_repeating(|_, _| json!({}), Duration::from_millis(300));
        let mut client = Client::connect(&server);
        assert_eq!(client.expect(|l| l.starts_with("BUFFER")), "BUFFER 0");
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        client.send("CONNECT W4ODA KK4XYZ");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !modem.methods().iter().any(|m| m == "connect") {
            assert!(
                std::time::Instant::now() < deadline,
                "{:?}",
                modem.methods()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        modem.publish(
            "state",
            json!({"name": "connected", "detail": "KK4XYZ (master)", "callsign": "W4ODA"}),
        );
        assert!(
            client
                .expect(|l| l.starts_with("CONNECTED") || l.starts_with("BUFFER"))
                .starts_with("CONNECTED")
        );
        let metrics = |queued: u64| {
            json!({"queued_bytes": queued, "channel_busy": false, "mode": 4,
                   "link": {"remote": "KK4XYZ", "seconds": 3.0}})
        };
        modem.publish("metrics", metrics(512));
        assert_eq!(client.expect(|l| l.starts_with("BUFFER")), "BUFFER 512");
        // the burst waits for its acknowledgement: the same count, said again and again
        let since = std::time::Instant::now();
        assert_eq!(client.expect(|l| l.starts_with("BUFFER")), "BUFFER 512");
        assert_eq!(client.expect(|l| l.starts_with("BUFFER")), "BUFFER 512");
        assert!(
            since.elapsed() >= Duration::from_millis(500),
            "said again sooner than the interval: {:?}",
            since.elapsed()
        );
        // a count that moves is said as it moves, and restarts the interval
        modem.publish("metrics", metrics(200));
        assert_eq!(client.expect(|l| l.starts_with("BUFFER")), "BUFFER 200");
        // all of it acknowledged: BUFFER 0 once, and a count of none is not said again
        modem.publish("metrics", metrics(0));
        assert_eq!(client.expect(|l| l.starts_with("BUFFER")), "BUFFER 0");
        std::thread::sleep(Duration::from_millis(800));
        client.send("VERSION");
        let next = client.expect(|l| l.starts_with("BUFFER") || l.starts_with("VERSION"));
        assert!(
            next.starts_with("VERSION"),
            "a count of none was said again: {next}"
        );
        drop(client);
        drop(modem);
    }

    #[test]
    fn a_session_the_panel_started_is_not_the_programs() {
        // a Test or a call from the Session tab while VarAC is attached: VarAC keys the radio
        // for it, and is told nothing else — no CONNECTED, none of its payload — so its idle
        // timer cannot end it, and its DISCONNECT and ABORT leave it alone (ND1J, 2026-09-26)
        let (modem, server) = Modem::start(|_, _| json!({}));
        let mut client = Client::connect(&server);
        client.send("MYCALL W4ODA");
        assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        let mut data = TcpStream::connect(server.data_address).expect("data port");
        data.set_read_timeout(Some(Duration::from_millis(400)))
            .expect("timeout");
        // the panel's session comes up, carries payload both ways, and the channel is keyed
        modem.publish(
            "state",
            json!({"name": "connected", "detail": "ND1J (master)", "callsign": "W4ODA",
                   "owner": null}),
        );
        modem.publish("data", json!({"data": to_base64(b"the panel's traffic")}));
        modem.publish(
            "metrics",
            json!({"queued_bytes": 512, "channel_busy": false, "mode": 4,
                   "link": {"remote": "ND1J", "seconds": 3.0}}),
        );
        modem.publish("ptt", json!({"on": true, "host_keys": true}));
        // the channel is taken for the whole session, between the frames too: a program that
        // waits for a clear channel to beacon waits for the session to end
        assert_eq!(client.expect(|l| l.starts_with("BUSY")), "BUSY ON");
        assert_eq!(client.expect(|l| l.starts_with("PTT")), "PTT ON");
        client.send("VERSION");
        let next = client.expect(|l| {
            l.starts_with("CONNECTED") || l.starts_with("VERSION") || l.starts_with("BUFFER 512")
        });
        assert!(next.starts_with("VERSION"), "the program was told: {next}");
        let mut heard = [0u8; 64];
        assert!(
            std::io::Read::read(&mut data, &mut heard).is_err(),
            "the panel's payload reached the program"
        );
        // what the program writes waits for a session of its own
        data.write_all(b"not for this session").expect("write");
        // and its DISCONNECT and ABORT end nothing of the panel's
        for line in ["DISCONNECT", "ABORT"] {
            client.send(line);
            assert_eq!(client.expect(|l| l == "OK" || l == "WRONG"), "OK");
        }
        std::thread::sleep(Duration::from_millis(300));
        let methods = modem.methods();
        for method in ["disconnect", "abort", "send"] {
            assert!(
                !methods.iter().any(|m| m == method),
                "{method} reached the modem: {methods:?}"
            );
        }
        // the panel's session ends: nothing to say to the program either, and the channel is
        // the busy detector's again
        modem.publish("state", ended("closed"));
        assert!(!told_disconnected_before_version(&mut client));
        modem.publish(
            "metrics",
            json!({"queued_bytes": 0, "channel_busy": false, "mode": 4, "link": null}),
        );
        assert_eq!(client.expect(|l| l.starts_with("BUSY")), "BUSY OFF");
    }

    #[test]
    fn base64_matches_what_the_control_api_produces() {
        for length in 0..40usize {
            let bytes: Vec<u8> = (0..length).map(|i| (i * 53 % 256) as u8).collect();
            let text = to_base64(&bytes);
            assert_eq!(
                from_base64(&text).as_deref(),
                Some(bytes.as_slice()),
                "{length}"
            );
        }
    }
}
