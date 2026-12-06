//! The Aether HF station daemon.
//!
//! Reads a configuration file, opens a sound card and a keying interface, and runs the modem,
//! with the control API and the VARA-compatible host interface listening beside it.
//!
//! # The loop
//!
//! One thread, driven by audio. Captured samples go into the station, which advances its
//! clock by exactly the audio it has heard, and playback is topped up to a small backlog so
//! the sound card never runs dry mid-burst. There is deliberately no wall clock anywhere: a
//! station that thinks a second has passed while its sound card delivered half a second will
//! answer bursts into the middle of them.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use aether_link::GrantConfig;
use aetherd::{
    audio::{AudioIo, DEVICE_LATENCY_S, Loopback, list_devices},
    config::{Config, EXAMPLE, PttConfig},
    control::{
        ControlServer, channel,
        methods::{DaemonState, HostStatus, dispatch_with, frame_json, is_mutating, metrics},
        protocol::Event,
    },
    host::HostServer,
    log::{Level, Log},
    ptt::{NullPtt, Ptt, PttError, RigctldPtt, SerialPtt, list_serial_ports},
    station::{Station, StationConfig},
};
use serde_json::json;

/// A pass of the run loop slower than this is logged with what it was doing. It is the
/// quarter second the card used to be kept ahead by: a pass this slow would have starved
/// it, and still says the modem is not keeping up with its own audio.
const LOOP_STALL_MS: f64 = 250.0;
/// How often at most a slow pass is logged, so a slow machine does not fill its own log.
const LOOP_STALL_LOG_INTERVAL: Duration = Duration::from_secs(10);
/// How far the capture's small pieces (under the skip threshold, net) must move before a
/// recording is told: 5 ms, a quarter of the smallest skip that has cost a frame (report 19 §6).
const SMALL_SAID_S: f64 = 0.005;
/// How long the [`Heartbeat`] sleeps at a time.
const HEARTBEAT: Duration = Duration::from_millis(20);

/// A thread that only sleeps and notes how late it wakes: what the machine is doing to every
/// thread, not what the modem is doing on its own. A slow pass of the run loop with the
/// heartbeat on time is the modem's own work; one with the heartbeat as late is the machine —
/// another program, power saving, a stalled driver. KE4QCM's station (2026-10-09) took 0.3–4 s
/// a pass while idle and 27 s once, where the receiver costs a hundredth of a second for the
/// same audio on the bench, and its files could not say which of the two it was.
struct Heartbeat {
    /// The latest the heartbeat woke since it was last asked, in microseconds.
    worst_us: Arc<AtomicU64>,
}

impl Heartbeat {
    fn start() -> Self {
        let worst_us = Arc::new(AtomicU64::new(0));
        let shared = Arc::clone(&worst_us);
        let spawned = std::thread::Builder::new()
            .name("heartbeat".into())
            .spawn(move || {
                loop {
                    let began = std::time::Instant::now();
                    std::thread::sleep(HEARTBEAT);
                    let late = began.elapsed().saturating_sub(HEARTBEAT);
                    let late_us = u64::try_from(late.as_micros()).unwrap_or(u64::MAX);
                    shared.fetch_max(late_us, Ordering::Relaxed);
                }
            });
        if spawned.is_err() {
            // no heartbeat: a slow pass is logged without it, as before
            worst_us.store(u64::MAX, Ordering::Relaxed);
        }
        Self { worst_us }
    }

    /// How late the heartbeat woke at worst since the last call, in milliseconds; `None`
    /// when there is no heartbeat.
    fn take_ms(&self) -> Option<f64> {
        let us = self.worst_us.swap(0, Ordering::Relaxed);
        if us == u64::MAX {
            self.worst_us.store(u64::MAX, Ordering::Relaxed);
            return None;
        }
        Some(us as f64 / 1000.0)
    }
}

/// How long to wait when there is nothing to do. Short enough that a burst is never late by
/// an audible amount; long enough that an idle station does not spin a core.
const IDLE_SLEEP: Duration = Duration::from_millis(5);
/// How often to push link metrics to a listening client. Often enough to watch a transfer,
/// rare enough that a client that only wants state changes is not flooded.
const METRICS_INTERVAL: Duration = Duration::from_millis(500);
/// How long a changed list of stations heard waits before it is written. A burst
/// of frames is one write, not one per frame.
const HEARD_SAVE_DELAY: Duration = Duration::from_secs(5);
/// If the sound card delivers no audio for this long while the radio is keyed, the card has
/// stopped under a keyed transmitter — a dropped USB device, a sample-rate change. The key
/// is released against the card's own clock, which is now frozen, so nothing else would ever
/// bring it up: the loop forces it up on the wall clock instead. Comfortably longer than the
/// slowest loop pass, and well inside the key-time watchdog's own limit.
const AUDIO_STALL_RELEASE: Duration = Duration::from_secs(2);
/// The most a stopping daemon waits for the replies still on their way to its clients —
/// above all the one to the `shutdown` that stopped it. Writing one takes a millisecond; this
/// is for a machine too loaded to schedule the thread that writes it, and it bounds a client
/// that has stopped reading.
const REPLY_GRACE: Duration = Duration::from_secs(2);

/// The exit status that asks a supervisor to start the daemon again.
///
/// A setting that needs a restart — the sound card, the keying port, the callsign's
/// section — should not need the operator to know that: the panel asks the daemon to stop
/// this way, and the desktop shell or systemd (`RestartForceExitStatus=`) starts it again on
/// the file it just wrote. 75 is `EX_TEMPFAIL` in `sysexits.h`, "try again later", which is
/// exactly the request.
const RESTART_EXIT_CODE: u8 = 75;

fn main() -> std::process::ExitCode {
    match run() {
        Ok(Exit::Done) => std::process::ExitCode::SUCCESS,
        Ok(Exit::Restart) => std::process::ExitCode::from(RESTART_EXIT_CODE),
        Err(message) => {
            eprintln!("aetherd: {message}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// How a run ended: quietly, or asking to be started again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Exit {
    Done,
    Restart,
}

#[derive(Default)]
struct Args {
    config: Option<PathBuf>,
    call: Option<String>,
    dry_run: bool,
    replay: Option<PathBuf>,
    expect: Option<PathBuf>,
    /// The block a replay feeds the receiver in, in milliseconds; the daemon's own 20 by
    /// default. The receiver's cost is per call rather than per sample, so the same
    /// recording at 100 ms tells whether the loop's passes are search-bound.
    block_ms: Option<f64>,
    /// A channel server to take the audio from, in lockstep (ADR-0042): the scenario harness.
    channel: Option<String>,
    /// A recording to run through the busy detector, block by block.
    busy_trace: Option<PathBuf>,
    /// The bandwidth a busy trace runs at, when the sidecar does not say.
    bandwidth: Option<u32>,
    /// How a busy trace's floor answers the radio's gain.
    busy_variant: Option<String>,
}

fn parse_args() -> Result<Option<Args>, String> {
    let mut args = Args::default();
    let mut argv = std::env::args().skip(1);
    while let Some(arg) = argv.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(None);
            }
            "--version" => {
                println!("aetherd {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            "--example-config" => {
                print!("{EXAMPLE}");
                return Ok(None);
            }
            "--list-devices" => {
                let devices =
                    list_devices().map_err(|e| format!("cannot list audio devices: {e}"))?;
                if devices.is_empty() {
                    println!("no audio devices");
                }
                for device in devices {
                    let kind = match (device.input, device.output) {
                        (true, true) => "in/out",
                        (true, false) => "in",
                        (false, true) => "out",
                        (false, false) => "-",
                    };
                    println!("{:<8} {}", kind, device.name);
                }
                return Ok(None);
            }
            "--list-ports" => {
                print_ports();
                return Ok(None);
            }
            "--dry-run" => args.dry_run = true,
            "-c" | "--config" => {
                args.config = Some(PathBuf::from(argv.next().ok_or("--config needs a path")?));
            }
            "--call" => {
                args.call = Some(argv.next().ok_or("--call needs a callsign")?);
            }
            "--replay" => {
                args.replay = Some(PathBuf::from(
                    argv.next().ok_or("--replay needs a WAV file")?,
                ));
            }
            "--expect" => {
                args.expect = Some(PathBuf::from(
                    argv.next().ok_or("--expect needs a session sidecar")?,
                ));
            }
            "--channel" => {
                args.channel = Some(argv.next().ok_or("--channel needs HOST:PORT")?);
            }
            "--busy-trace" => {
                args.busy_trace = Some(PathBuf::from(
                    argv.next().ok_or("--busy-trace needs a WAV file")?,
                ));
            }
            "--busy-variant" => {
                args.busy_variant = Some(argv.next().ok_or("--busy-variant needs a name")?);
            }
            "--bandwidth" => {
                let value = argv.next().ok_or("--bandwidth needs 500 or 2300")?;
                args.bandwidth = Some(
                    value
                        .parse()
                        .map_err(|_| format!("--bandwidth: {value:?} is not 500 or 2300"))?,
                );
            }
            "--block-ms" => {
                let value = argv
                    .next()
                    .ok_or("--block-ms needs a number of milliseconds")?;
                let ms: f64 = value
                    .parse()
                    .map_err(|_| format!("--block-ms: {value:?} is not a number"))?;
                if !(1.0..=1000.0).contains(&ms) {
                    return Err("--block-ms is between 1 and 1000".to_owned());
                }
                args.block_ms = Some(ms);
            }
            other => return Err(format!("unknown argument {other:?}; try --help")),
        }
    }
    Ok(Some(args))
}

/// `--list-ports`: the serial ports and the CM108-class interfaces this machine offers.
fn print_ports() {
    let ports = list_serial_ports();
    if ports.is_empty() {
        println!("no serial ports");
    }
    for port in ports {
        println!("{:<12} {}", port.name, port.description);
    }
    let interfaces = aetherd::ptt::list_gpio_interfaces();
    if !interfaces.is_empty() {
        println!();
        println!("CM108-class interfaces, keyed through a GPIO pin ([ptt] kind = \"cm108\"):");
        for interface in interfaces {
            println!("{}\n    device = {:?}", interface.name, interface.path);
        }
    }
}

const USAGE: &str = "\
aetherd — the Aether HF station daemon

    aetherd --config station.toml [--call W4ODA] [--dry-run]
    aetherd --replay session.wav [--expect session.json]

  -c, --config PATH   the station configuration (required to run)
      --call CALL     call this station once the modem is up
      --dry-run       run the modem against an audio loopback, keying nothing
      --replay WAV    run a recording through the receiver and list what it finds
      --expect JSON   the recording's sidecar: mute where the transmitter was keyed,
                      and fail if fewer frames decode than did on the day
      --block-ms N    feed the replay in blocks of N ms (default 20, the daemon's own);
                      the receiver's cost per block is printed either way
      --busy-trace WAV  run a recording through the busy detector and print every 25 ms
                      block as CSV: its power, why it was or was not taken as noise, the
                      floor, the busy state, the radio's gain, and the audio's power in and
                      out of the channel (with --expect, muted where the station transmitted)
      --bandwidth N   the bandwidth a busy trace runs at when no sidecar says (500 or 2300)
      --busy-variant plain  trace with the floor in dBFS, as before ADR-0078
      --channel HOST:PORT  take the audio from a scenario harness's channel server, in
                      lockstep, keying nothing (tools/session_matrix.py)
      --list-devices  print the audio devices this machine offers
      --list-ports    print the serial ports this machine offers
      --example-config  print a commented configuration to start from
      --version       print the version
  -h, --help          print this
";

/// `--busy-trace`: the busy detector over a recording, block by block, as CSV on stdout.
fn busy_trace(wav: &std::path::Path, args: &Args) -> Result<(), String> {
    let expectation = args
        .expect
        .as_deref()
        .map(aetherd::replay::Expectation::from_sidecar)
        .transpose()?;
    let config = aetherd::busy_trace::variant(args.busy_variant.as_deref().unwrap_or(""))?;
    let rows = aetherd::busy_trace::trace(wav, expectation.as_ref(), args.bandwidth, config)?;
    print!("{}", aetherd::busy_trace::to_csv(&rows));
    Ok(())
}

/// A recording to work through instead of running the modem (`--busy-trace`, `--replay`):
/// `None` when none was asked for.
fn offline(args: &Args) -> Option<Result<(), String>> {
    if let Some(wav) = &args.busy_trace {
        return Some(busy_trace(wav, args));
    }
    let wav = args.replay.as_ref()?;
    let block_s = args
        .block_ms
        .map_or(aetherd::replay::BLOCK_S, |ms| ms / 1000.0);
    Some(replay(wav, args.expect.as_deref(), block_s))
}

fn run() -> Result<Exit, String> {
    let Some(args) = parse_args()? else {
        return Ok(Exit::Done);
    };
    if let Some(done) = offline(&args) {
        return done.map(|()| Exit::Done);
    }
    let path = args
        .config
        .ok_or("no configuration; try --example-config, then --config <path>")?;
    let (config, config_note) = Config::load_noting(&path).map_err(|e| e.to_string())?;
    // Canonicalise so `config.set` writes where the operator thinks it does even when the
    // daemon was started with a relative path — but strip Windows' extended-length prefix,
    // which is correct and unreadable and would be shown to a human.
    let path = path.canonicalize().map_or(path.clone(), |full| {
        let text = full.display().to_string();
        // the prefix is a literal backslash-backslash-question-backslash
        text.strip_prefix("\\\\?\\")
            .map_or_else(|| full.clone(), std::path::PathBuf::from)
    });

    // The log comes up before anything that can fail loudly, so that what fails is on record.
    let log = open_log(&config, &path)?;
    let mut daemon = DaemonState::new(config.clone(), path, log);
    if let Some(note) = config_note {
        // a version gone back to, finding the file a newer one wrote: on record, and on the
        // panel for the life of this run
        daemon.log.record(Level::Warn, "config", &note, "Idle");
        daemon.config_note = Some(note);
    }
    // the devices are listed off the run loop from the start, and kept: listing on it held the
    // modem still for seconds at every profile switch (`aetherd::devices`)
    daemon.refresh_devices();
    adopt_profile(&mut daemon);

    // A dry run keys nothing, whatever the file says. Somebody checking their configuration
    // must not put a carrier on the air to find out that they had the wrong serial port.
    // Neither does a simulated channel: there is no radio on the other end of a socket.
    let sim = config.sim_config();
    // a harness's channel server is a simulated channel too (ADR-0042)
    let simulated = sim.is_some() || args.channel.is_some();
    daemon.simulated = simulated || args.dry_run;
    let (ptt, harness) = radio_and_harness(
        args.channel.as_deref(),
        args.dry_run,
        &config,
        simulated,
        &mut daemon,
    )?;
    let mut station = Station::new(
        station_config(&config, &daemon.path, simulated),
        ptt,
        seed_from_callsign(&config.callsign),
    );
    seed_from_heard(&mut station, &daemon.heard);
    if !daemon.simulated {
        // a simulated channel carries audio whether anything is keyed or not
        station.watch_keyed_audio();
    }
    daemon.log.record(
        Level::Info,
        "ptt",
        &format!(
            "{} keying via {}",
            config.callsign,
            station.ptt_description()
        ),
        "Idle",
    );

    say_debug_mode(&config, &station, &mut daemon);

    let mut audio: Box<dyn AudioIo> = match harness {
        Some(link) => Box::new(link),
        None => sound(&config, args.dry_run, sim.as_ref(), &mut daemon)?,
    };
    daemon
        .log
        .record(Level::Info, "audio", &daemon.audio, "Idle");

    // A gateway is stopped by its service manager sending a signal. Whatever else happens on
    // the way out, the transmitter has to be released: a station killed mid-burst would
    // otherwise sit there keyed until somebody noticed, which on an unattended station could
    // be a very long time.
    let stopping = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let restarting = std::sync::atomic::AtomicBool::new(false);
    let flag = std::sync::Arc::clone(&stopping);
    if let Err(error) = ctrlc::set_handler(move || {
        flag.store(true, std::sync::atomic::Ordering::SeqCst);
    }) {
        daemon.log.record(
            Level::Error,
            "daemon",
            &format!("cannot catch a stop signal ({error}); the radio may stay keyed on exit"),
            "Idle",
        );
    }

    let (handle, control) = channel();
    daemon.control_handle = Some(handle.clone());
    let _servers = start_servers(&config, handle, &mut daemon)?;
    sync_kiss(&mut station, &mut daemon);

    if let Some(call) = &args.call {
        station.connect(call).map_err(str::to_owned)?;
        daemon.log.record(
            Level::Info,
            "connect",
            &format!("calling {call}"),
            "Connecting",
        );
    }

    serve(
        &config,
        &mut station,
        audio.as_mut(),
        &control,
        &mut daemon,
        &stopping,
        &restarting,
    )?;
    Ok(if restarting.load(std::sync::atomic::Ordering::SeqCst) {
        Exit::Restart
    } else {
        Exit::Done
    })
}

/// `--replay`: the receiver over a recording, held to its sidecar if one is given.
fn replay(wav: &Path, expect: Option<&Path>, block_s: f64) -> Result<(), String> {
    use aetherd::replay::{Expectation, compare, describe};
    // the sidecar beside the WAV is the expectation unless told otherwise
    let beside = wav.with_extension("json");
    let expectation = match expect {
        Some(path) => Some(Expectation::from_sidecar(path)?),
        None if beside.is_file() => Some(Expectation::from_sidecar(&beside)?),
        None => None,
    };
    // as the sidecar says the station ran: its waveform, its keyed spans, its moves between
    // bandwidths (ADR-0026) — or the wide waveform throughout, with no sidecar to say
    let (found, timing) = match &expectation {
        Some(expectation) => aetherd::replay::replay_expecting(wav, expectation, block_s)?,
        None => aetherd::replay::replay_timed(wav, &[], 2300, block_s)?,
    };
    for frame in &found {
        println!("{}", describe(frame));
    }
    // The daemon's loop is single-threaded, so what the receiver costs per block is what
    // every pass of the loop costs, and used to be what put holes in transmissions when it
    // exceeded the quarter second kept queued at the sound card (ADR-0010). The replay is
    // where that cost can be measured without a radio.
    let block_ms = block_s * 1000.0;
    let audio_ms = timing.blocks as f64 * block_ms;
    println!(
        "receiver: {} blocks of {block_ms:.0} ms in {:.1} s ({:.2}x real time); slowest block \
         {:.0} ms at {:.2} s; {} over 100 ms, {} over the daemon's 250 ms playback backlog",
        timing.blocks,
        timing.total_ms / 1000.0,
        timing.total_ms / audio_ms.max(1.0),
        timing.max_ms,
        timing.max_at_s,
        timing.over_100_ms,
        timing.over_250_ms
    );
    let Some(expectation) = expectation else {
        println!(
            "{} frames found, {} decoded (no sidecar to compare with)",
            found.len(),
            found.iter().filter(|f| f.decoded).count()
        );
        return Ok(());
    };
    let verdict = compare(&expectation.frames, &found);
    println!(
        "recorded {} decoded frames; replay found {} and decoded {}",
        verdict.recorded, verdict.found, verdict.replayed
    );
    if verdict.holds() {
        Ok(())
    } else {
        Err(format!(
            "the replay decoded {} frames where the recording decoded {}: the receiver \
             has lost something it once had",
            verdict.replayed, verdict.recorded
        ))
    }
}

/// The first start with profiles: the running configuration becomes the *Default* profile,
/// so an upgrade changes nothing the operator can see and the Setup tab has a name to show.
/// Done once; a store that has been touched is left alone.
fn adopt_profile(daemon: &mut DaemonState) {
    if !daemon.profiles.will_adopt() {
        return;
    }
    let inventory = aetherd::profile::Inventory::from_json(&daemon.inventory());
    let adopted = daemon.profiles.adopt(
        &daemon.config,
        daemon.memories.entries(),
        Some(&inventory),
        &aetherd::profile::now(),
    );
    match adopted {
        Ok(Some(entry)) => daemon.log.record(
            Level::Info,
            "profile",
            &format!(
                "the running settings were saved as the profile {:?} ({})",
                entry.name, entry.path
            ),
            "Idle",
        ),
        Ok(None) => {}
        Err(error) => daemon.log.record(
            Level::Warn,
            "profile",
            &format!("the running settings could not be saved as a profile: {error}"),
            "Idle",
        ),
    }
}

/// The log, on standard output and — if asked — in a file beside the configuration.
fn open_log(config: &Config, path: &std::path::Path) -> Result<Log, String> {
    let mut log = Log::to_stdout(config.log.format, config.log.keep);
    if let Some(file) = &config.log.file {
        // relative to the configuration file, which is the one place the operator knows
        let file = if file.is_relative() {
            path.parent().map_or(file.clone(), |dir| dir.join(file))
        } else {
            file.clone()
        };
        log.also_to_file(&file)
            .map_err(|e| format!("cannot open the log file {}: {e}", file.display()))?;
    }
    log.record(
        Level::Info,
        "daemon",
        &format!(
            "aetherd {} starting from {}",
            env!("CARGO_PKG_VERSION"),
            path.display()
        ),
        "Idle",
    );
    Ok(log)
}

/// What the station is told from the configuration file.
fn station_config(
    config: &Config,
    config_path: &std::path::Path,
    simulated: bool,
) -> StationConfig {
    // recordings live beside the configuration unless told otherwise, and a relative
    // directory is relative to it — the one place the operator already knows
    let beside = config_path
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let record_dir = match &config.record.dir {
        Some(dir) if dir.is_absolute() => dir.clone(),
        Some(dir) => beside.join(dir),
        None => beside.join("recordings"),
    };
    StationConfig {
        // validated: the bandwidth names a waveform this version has
        params: config
            .radio
            .params()
            .unwrap_or(aether_phy::waveform::WIDE_2300),
        answer_only: config.radio.answer_only,
        record_dir: Some(record_dir),
        record_auto: config.record.auto,
        record_program_sessions: config.record.send_to_project,
        record_notes: config.record.notes.clone(),
        record_tx_audio: config.record.tx_audio,
        playback_lead_s: DEVICE_LATENCY_S,
        callsign: config.callsign.clone(),
        link: GrantConfig {
            max_mode: config.radio.fastest_mode(),
            call_tries: config.radio.call_tries as usize,
            ..GrantConfig::default()
        },
        // as set: it indexes the ladder of whichever bandwidth runs (ADR-0026)
        max_mode_setting: Some(config.radio.max_mode),
        busy: config.busy_config(),
        tx_level: config.audio.tx_level,
        max_key_s: config.radio.max_key_s,
        wait_for_clear: config.radio.wait_for_clear,
        answer_gap_s: f64::from(config.radio.answer_gap_ms) / 1000.0,
        turnaround_s: f64::from(config.radio.turnaround_ms) / 1000.0,
        compress: config.radio.compress,
        cw_id: config.radio.cw_id.then(|| aetherd::cwid::CwId {
            wpm: config.radio.cw_id_wpm,
            ..aetherd::cwid::CwId::default()
        }),
        // a US callsign identifies whatever the setting says, at this speed (ADR-0075)
        cw_id_wpm: config.radio.cw_id_wpm,
        identify_by: config.radio.identify_by.link(),
        keyed_by_host: matches!(config.ptt, PttConfig::Host { .. }),
        external_port: config.external_port(),
        program_scans: config.host.scans,
        rig_mode: config.radio.rig_mode,
        operator: config.operator.clone(),
        regulatory: regulatory_settings(config, simulated),
        // a host program keys the radio when it hears PTT ON, and the audio waits for it
        key_lead_s: match config.ptt {
            PttConfig::Host { lead_ms } => f64::from(lead_ms) / 1000.0,
            _ => StationConfig::default().key_lead_s,
        },
        ..StationConfig::default()
    }
}

/// The regulatory settings the station runs with (ADR-0018): the file's, as they act
/// ([`Config::regulatory_in_force`]: none while the host program keys) — except that a daemon
/// on a simulated channel, which keys no transmitter, is not judged unless its file chooses a
/// profile, so a bench pair needs no dial and no license class.
fn regulatory_settings(config: &Config, simulated: bool) -> aetherd::regulatory::Settings {
    let simulated = simulated || config.sim.listen.is_some() || config.sim.connect.is_some();
    let host_keys = matches!(config.ptt, PttConfig::Host { .. });
    if simulated && config.regulatory.profile.is_empty() && !host_keys {
        aetherd::regulatory::Settings::unchecked()
    } else {
        config.regulatory_in_force()
    }
}

/// The control API and, if asked for, the VARA-compatible host interface. Held for as long
/// as the daemon runs: dropping them closes the ports.
fn start_servers(
    config: &Config,
    handle: aetherd::control::ControlHandle,
    daemon: &mut DaemonState,
) -> Result<(Option<ControlServer>, Option<HostServer>), String> {
    let control = if config.control.enabled {
        let server = ControlServer::start(&config.control_config(), handle.clone())
            .map_err(|e| e.to_string())?;
        daemon.log.record(
            Level::Info,
            "control",
            &format!("listening on ws://{}/v1", server.address),
            "Idle",
        );
        Some(server)
    } else {
        daemon
            .log
            .record(Level::Info, "control", "disabled", "Idle");
        None
    };

    let host = if config.host.enabled {
        let server = HostServer::start(&config.host_config(), handle, daemon.host_flags.clone())
            .map_err(|e| e.to_string())?;
        daemon.host = Some(HostStatus {
            command_address: server.command_address.to_string(),
            data_address: server.data_address.to_string(),
            connected: std::sync::Arc::clone(&server.connected),
            notes: std::sync::Arc::clone(&server.notes),
        });
        daemon.log.record(
            Level::Info,
            "host",
            &format!(
                "listening on {} (data {}), reporting itself as {}",
                server.command_address,
                server.data_address,
                aetherd::host::vara::version_string()
            ),
            "Idle",
        );
        Some(server)
    } else {
        None
    };
    Ok((control, host))
}

/// The host adapter's lines (ADR-0096): a program attaching, leaving or replaced, a
/// `CONNECTED` held for a scanning one, and a CQ the station refused. The warnings go to the
/// panel's Log too: the operator is looking at the program, which hears only `WRONG`, and a
/// CQ refused had been said in the log file alone (KK4ODA-1's `VarAC`, 2026-11-19).
fn log_host_notes(
    station: &Station<Box<dyn Ptt>>,
    control: &aetherd::control::ControlChannel,
    daemon: &mut DaemonState,
) {
    let Some(host) = &daemon.host else { return };
    let notes = host
        .notes
        .lock()
        .map(|mut notes| std::mem::take(&mut *notes))
        .unwrap_or_default();
    if notes.is_empty() {
        return;
    }
    let state = format!("{:?}", station.state());
    for note in notes {
        let level = if note.warn { Level::Warn } else { Level::Info };
        daemon.log.record(level, "host", &note.text, &state);
        if note.warn {
            control.publish(&Event::new(
                "log",
                json!({ "name": "host", "detail": note.text, "level": "warn", "state": state }),
            ));
        }
    }
}

/// Keep the KISS port as the configuration says (ADR-0019): started, stopped, or started
/// again in place when its settings change — without restarting the daemon, so a host
/// program or a panel attached meanwhile is not interrupted. A port that would not bind is
/// tried again every `KISS_RETRY`, its error logged once. The port's own notes go to the log
/// here.
fn sync_kiss(station: &mut Station<Box<dyn Ptt>>, daemon: &mut DaemonState) {
    let state = format!("{:?}", station.state());
    if let Some(server) = &daemon.kiss {
        for note in server.take_notes() {
            let level = if note.warn { Level::Warn } else { Level::Info };
            daemon.log.record(level, "kiss", &note.text, &state);
        }
    }
    let wanted = daemon.config.kiss_config();
    let desired = wanted.enabled.then_some(wanted);
    let changed = desired != daemon.kiss_tried;
    let retry = !changed
        && daemon.kiss.is_none()
        && desired.is_some()
        && daemon
            .kiss_retry_at
            .is_some_and(|at| std::time::Instant::now() >= at);
    if !changed && !retry {
        return;
    }
    // a new rung or channel access is not a new port: the programs connected stay connected
    if changed
        && let (Some(server), Some(wanted)) = (&daemon.kiss, &desired)
        && server.retune(wanted)
    {
        for note in server.take_notes() {
            let level = if note.warn { Level::Warn } else { Level::Info };
            daemon.log.record(level, "kiss", &note.text, &state);
        }
        daemon.kiss_tried.clone_from(&desired);
        return;
    }
    daemon.kiss_tried.clone_from(&desired);
    if daemon.kiss.take().is_some() {
        daemon
            .log
            .record(Level::Info, "kiss", "the KISS port is closed", &state);
    }
    // the same failure again is not news: said once, and shown on the panel meanwhile
    let previous = daemon.kiss_error.take();
    daemon.kiss_retry_at = None;
    let Some(config) = desired else {
        station.clear_datagrams("the KISS port was switched off");
        return;
    };
    let Some(handle) = daemon.control_handle.clone() else {
        return;
    };
    match aetherd::kiss::KissServer::start(&config, handle, daemon.host_flags.clone()) {
        Ok(server) => {
            for note in server.take_notes() {
                let level = if note.warn { Level::Warn } else { Level::Info };
                daemon.log.record(level, "kiss", &note.text, &state);
            }
            daemon.kiss = Some(server);
        }
        Err(error) => {
            if previous.as_deref() != Some(error.as_str()) {
                daemon.log.record(Level::Error, "kiss", &error, &state);
            }
            daemon.kiss_error = Some(error);
            daemon.kiss_retry_at = Some(std::time::Instant::now() + KISS_RETRY);
        }
    }
}

/// How often a KISS port that would not open is tried again.
const KISS_RETRY: std::time::Duration = std::time::Duration::from_secs(10);

/// Rebuild the keying backend after a live `config.set` of `ptt.*` (ADR-0147).
fn sync_ptt(station: &mut Station<Box<dyn Ptt>>, daemon: &mut DaemonState) {
    if !daemon.take_ptt_rebuild() {
        return;
    }
    if station.transmitting() {
        // try again next pass: do not drop a keyed burst
        daemon.ptt_rebuild = true;
        return;
    }
    match open_ptt(&daemon.config.ptt) {
        Ok(ptt) => station.replace_ptt(ptt),
        Err(error) => {
            let state = format!("{:?}", station.state());
            daemon.log.record(
                Level::Error,
                "ptt",
                &format!("cannot open the new keying interface: {error}"),
                &state,
            );
            // leave the old interface; the operator can fix and set again
        }
    }
}

/// What the log says on the way out: a stop, or a stop that asked for a start.
fn stop_reason(restarting: &std::sync::atomic::AtomicBool) -> &'static str {
    if restarting.load(std::sync::atomic::Ordering::SeqCst) {
        "stopping to be started again"
    } else {
        "stopping"
    }
}

/// Answer what clients have asked since the last audio block.
///
/// Control requests are answered from the modem's thread, between blocks. The modem is
/// single-threaded because its clock is the audio it has heard, and a connection reaching
/// in from another thread would be able to change the state mid-frame.
fn answer_commands(
    station: &mut Station<Box<dyn Ptt>>,
    control: &aetherd::control::ControlChannel,
    daemon: &mut DaemonState,
    stopping: &std::sync::atomic::AtomicBool,
    restarting: &std::sync::atomic::AtomicBool,
) {
    for command in control.drain() {
        // A connection closed: what it claimed goes with it (ADR-0106) — a program that
        // crashed stops being answered for. Nothing to answer: nobody waits.
        if command.closed {
            if let Some(connection) = command.request.connection {
                // why it ended, when it was not the program's own close: said with the claim
                // it held, or on its own line when it held nothing (a panel's, a script's)
                let why = command.request.params["why"].as_str();
                let held =
                    station.claim_of(connection).is_some() || station.owner() == Some(connection);
                if let Some(why) = why
                    && !held
                {
                    daemon.log.record(
                        Level::Info,
                        "control",
                        &format!("a {} connection ended: {why}", connection.kind.name()),
                        &state_name(station),
                    );
                }
                station.connection_closed_because(connection, why);
                note_sessions(station, Some(control), daemon);
                publish_station(station, control, daemon);
            }
            continue;
        }
        // `shutdown` is the daemon's to answer, not the station's: it runs the same path a
        // stop signal does, so a supervisor that cannot send a signal — the desktop shell
        // on Windows — still gets the transmitter released properly. `restart: true` is the
        // same stop with a different exit status, for a supervisor to act on.
        let response = if command.request.method == "shutdown" {
            let restart = command.request.params["restart"].as_bool().unwrap_or(false);
            stopping.store(true, std::sync::atomic::Ordering::SeqCst);
            if restart {
                restarting.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            aetherd::control::protocol::Response::ok(
                command.request.id.clone(),
                json!({ "stopping": true, "restart": restart, "supervised": daemon.supervised }),
            )
        } else {
            dispatch_with(station, Some(daemon), &command.request)
        };
        // What a client asked for, and whether it got it, is most of what a bug report
        // needs. Reads are not logged: a panel polls, and the ring would hold nothing else.
        // Nor is a host program's LISTEN: a scanning Trimode turns it off and on every three
        // and a half seconds, and the station says what answering comes to, at most once a
        // minute (`Station::say_answering`).
        let from_host = command
            .request
            .connection
            .is_some_and(|c| c.kind == aetherd::control::protocol::ConnectionKind::Host);
        if is_mutating(&command.request.method)
            && !(from_host && command.request.method == "listen")
        {
            daemon.log.record(
                if response.ok {
                    Level::Info
                } else {
                    Level::Warn
                },
                "control",
                &describe(&command.request, &response),
                &state_name(station),
            );
        }
        // What the request set in motion goes out before its answer, in the order the end of
        // a pass gives it — the history, then the station's events — so a client holding the
        // reply to `abort` has been sent the `disconnected` it caused, and cannot take it for
        // the end of whatever it asks for next. The VARA adapter relies on this: a host that
        // aborts a call and at once places another hears DISCONNECTED for the first alone.
        note_sessions(station, Some(control), daemon);
        publish_station(station, control, daemon);
        let _ = command.reply.send(response);
    }
    // a change to the settings, the dials or the profiles moves the station on or off
    // its profile: every panel is told, so the mark by the profile's name is never stale
    if daemon.take_profiles_changed() {
        control.publish(&Event::new(
            "profile",
            aetherd::control::profiles::status_json(daemon),
        ));
    }
    // a listing of the devices that finished off the loop with something new — a device
    // plugged in or taken away since the panel last asked
    if let Some(devices) = daemon.take_new_devices() {
        control.publish(&Event::new("devices", devices));
    }
    // a find of Winlink's programs, begun by `hostapps.find`, finished off the loop
    if daemon.hostapps.take_news() {
        control.publish(&Event::new(
            "hostapps",
            aetherd::control::hostapps::answer(daemon),
        ));
    }
}

/// A request and its answer, in one line, with the payload of a `send` left out.
fn describe(
    request: &aetherd::control::Request,
    response: &aetherd::control::protocol::Response,
) -> String {
    let params = if request.method == "send" {
        // the bytes are the operator's traffic, and they do not belong in a bug report
        request
            .params
            .get("data")
            .and_then(|d| d.as_str())
            .map_or_else(String::new, |data| {
                format!("{{\"data\": <{} base64 chars>}}", data.len())
            })
    } else {
        request.params.to_string()
    };
    match &response.error {
        None => format!("{} {params}: ok", request.method),
        Some(error) => format!(
            "{} {params}: {} ({})",
            request.method, error.message, error.code
        ),
    }
}

/// The modem's state, as the log records it.
fn state_name(station: &Station<Box<dyn Ptt>>) -> String {
    format!("{:?}", station.state())
}

/// What the sound card has lost so far, as last reported, so each loss is logged once.
#[derive(Debug, Default, Clone, Copy)]
struct AudioLosses {
    dropped: usize,
    starved: usize,
    skips: aetherd::audio::CaptureSkips,
    /// The capture skips as the log last said them, and when: a backend whose timestamps
    /// jitter past the threshold would otherwise write a line every pass.
    skips_said: aetherd::audio::CaptureSkips,
    skips_said_at: Option<std::time::Instant>,
    /// The small pieces' net and the time covered as the recording was last told them: a
    /// `capture_small` event goes in each time the net has moved `SMALL_SAID_S` since.
    small_said: (f64, f64),
    /// The playback skips inside transmissions, as last reported and as the log last said them.
    played: aetherd::audio::PlaybackSkips,
    played_said: aetherd::audio::PlaybackSkips,
    played_said_at: Option<std::time::Instant>,
}

/// Report what the sound card lost since the last pass: captured audio the modem could not
/// keep up with, and — the one that matters on the air — silence the card had to play
/// inside a transmission because the next samples had not reached it. Both go to the log
/// and to the diagnostic bundle, never nowhere.
fn note_audio_losses(
    daemon: &mut DaemonState,
    audio: &dyn AudioIo,
    sample_rate: u32,
    station: &mut Station<Box<dyn Ptt>>,
    reported: &mut AudioLosses,
) {
    let dropped = audio.dropped();
    if dropped > reported.dropped {
        daemon.log.record(
            Level::Warn,
            "audio",
            &format!(
                "dropped {} captured samples: the modem is behind",
                dropped - reported.dropped
            ),
            &state_name(station),
        );
        reported.dropped = dropped;
        daemon.dropped_audio = dropped as u64;
    }
    let starved = audio.starved();
    if starved > reported.starved {
        let ms = (starved - reported.starved) as f64 * 1000.0 / f64::from(sample_rate);
        daemon.log.record(
            Level::Warn,
            "audio",
            &format!(
                "the sound card ran dry for {ms:.0} ms inside a transmission: a hole on the \
                 air (the modem loop stalled; see `loop` in diagnostics)"
            ),
            &state_name(station),
        );
        reported.starved = starved;
        daemon.starved_audio = starved as u64;
    }
    // what the capture stream's own timestamps say it skipped: the capture callback put it back
    // as silence where it was lost (ADR-0089), and a frame one falls inside is not trusted
    // (ADR-0076). Every one goes to the recording, where it is placed; the log says them at most
    // every `LOOP_STALL_LOG_INTERVAL`
    let skips = audio.capture_skips();
    if skips.lost > reported.skips.lost {
        let lost = skips.lost_s - reported.skips.lost_s;
        let padded = skips.padded_s - reported.skips.padded_s;
        station.note_capture_skip(lost, padded);
    }
    if skips.repeated > reported.skips.repeated {
        let repeated = skips.repeated_s - reported.skips.repeated_s;
        station.record_event("capture_skip", &format!("repeated {repeated:.3}"));
    }
    // the pieces under the skip threshold, net (report 19 §6): to the recording each time they
    // have added up to `SMALL_SAID_S` either way, with the time they built up over
    let (small_said, span_said) = reported.small_said;
    if (skips.small_s - small_said).abs() >= SMALL_SAID_S {
        let net_ms = (skips.small_s - small_said) * 1000.0;
        let over_s = skips.span_s - span_said;
        station.record_event(
            "capture_small",
            &format!("net {net_ms:+.1} ms over {over_s:.1} s"),
        );
        reported.small_said = (skips.small_s, skips.span_s);
    }
    reported.skips = skips;
    daemon.capture_skips = skips;
    note_playback_skips(daemon, audio, station, reported);
    let said = reported.skips_said;
    let due = reported
        .skips_said_at
        .is_none_or(|at| at.elapsed() >= LOOP_STALL_LOG_INTERVAL);
    if (skips.lost, skips.repeated) == (said.lost, said.repeated) || !due {
        return;
    }
    reported.skips_said = skips;
    reported.skips_said_at = Some(std::time::Instant::now());
    if skips.lost > said.lost {
        let ms = (skips.lost_s - said.lost_s) * 1000.0;
        let kept_out = ms - (skips.padded_s - said.padded_s) * 1000.0;
        let put_back = if kept_out < 0.5 {
            "the receiver heard silence in its place".to_owned()
        } else {
            format!(
                "the receiver heard silence in its place, but for {kept_out:.0} ms in jumps over \
                 {:.0} ms, which may be the clock and were not put back",
                aetherd::audio::PAD_MAX_S * 1000.0
            )
        };
        daemon.log.record(
            Level::Warn,
            "audio",
            &format!(
                "the sound card's capture skipped {ms:.0} ms of audio, by its own timestamps: \
                 {put_back}, and a frame across it may still be lost ({} such skips so far, the \
                 largest {:.0} ms)",
                skips.lost,
                skips.largest_s * 1000.0
            ),
            &state_name(station),
        );
    }
    if skips.repeated > said.repeated {
        let ms = (skips.repeated_s - said.repeated_s) * 1000.0;
        daemon.log.record(
            Level::Warn,
            "audio",
            &format!(
                "the sound card's capture timestamps went back {ms:.0} ms: audio delivered twice, \
                 or a clock that stepped ({} so far)",
                skips.repeated
            ),
            &state_name(station),
        );
    }
}

/// What the playback stream's own timestamps say it skipped inside a transmission: each one
/// to the recording, where it is placed, and to the log at most every
/// `LOOP_STALL_LOG_INTERVAL`. A report only: what went on the air cannot be taken back, but the
/// other station's lost frame then has a reason on this side.
fn note_playback_skips(
    daemon: &mut DaemonState,
    audio: &dyn AudioIo,
    station: &mut Station<Box<dyn Ptt>>,
    reported: &mut AudioLosses,
) {
    let played = audio.playback_skips();
    if played.skipped > reported.played.skipped {
        let skipped = played.skipped_s - reported.played.skipped_s;
        station.record_event("playback_skip", &format!("skipped {skipped:.3}"));
    }
    if played.repeated > reported.played.repeated {
        let repeated = played.repeated_s - reported.played.repeated_s;
        station.record_event("playback_skip", &format!("repeated {repeated:.3}"));
    }
    reported.played = played;
    daemon.playback_skips = played;
    let said = reported.played_said;
    let due = reported
        .played_said_at
        .is_none_or(|at| at.elapsed() >= LOOP_STALL_LOG_INTERVAL);
    if played == said || !due {
        return;
    }
    reported.played_said = played;
    reported.played_said_at = Some(std::time::Instant::now());
    if played.skipped > said.skipped {
        let ms = (played.skipped_s - said.skipped_s) * 1000.0;
        daemon.log.record(
            Level::Warn,
            "audio",
            &format!(
                "the sound card's playback skipped {ms:.0} ms inside a transmission, by its own \
                 timestamps: a hole or a slip on the air, and the other station may lose the \
                 frame across it ({} such skips so far, the largest {:.0} ms)",
                played.skipped,
                played.largest_s * 1000.0
            ),
            &state_name(station),
        );
    }
    if played.repeated > said.repeated {
        let ms = (played.repeated_s - said.repeated_s) * 1000.0;
        daemon.log.record(
            Level::Warn,
            "audio",
            &format!(
                "the sound card's playback timestamps went back {ms:.0} ms inside a \
                 transmission ({} so far)",
                played.repeated
            ),
            &state_name(station),
        );
    }
}

/// What the stations heard were last heard to run, so a call to one known to run 500 Hz is
/// made at 500 Hz from the first minute (ADR-0035), and the answer gap each has shown it needs
/// (ADR-0054); oldest first, so the newest wins.
fn seed_from_heard(station: &mut Station<Box<dyn Ptt>>, heard: &aetherd::heard::HeardList) {
    for heard in heard.stations().iter().rev() {
        if let Some(hz) = heard.bandwidth_hz {
            station.learn_bandwidth(&heard.callsign, hz as usize);
        }
        if let Some(ms) = heard.answer_gap_ms {
            station.remember_gap(&heard.callsign, f64::from(ms) / 1000.0);
        }
    }
}

/// Account for one pass of the run loop: keep the slowest on record for the diagnostic
/// bundle, and log a pass slower than [`LOOP_STALL_MS`] with where the time went — the
/// receiver's decode, a command, or the playback render — rate-limited so a slow machine
/// says so once in a while rather than in every line.
///
/// A pass in which a scan started the receiver again after a move (`restarted`) is counted
/// apart, with its own slowest: the restart feeds the new receiver the longest tone frame of
/// silence, about 0.4 s of work on KK4ODA-1's 4-core mini PC, at every move. Counted as slow,
/// those were 1 556 of the gateway's "slow" passes in three hours and every warning in its log
/// (report 19 §8).
fn note_pass(
    daemon: &mut DaemonState,
    last_logged: &mut Option<std::time::Instant>,
    station: &Station<Box<dyn Ptt>>,
    [commands_ms, capture_ms, playback_ms]: [f64; 3],
    machine_late_ms: Option<f64>,
    restarted: bool,
) {
    // what the pass waited on outside the modem: taken every pass, said when it was slow
    let [radio_ms, recording_ms, card_ms] = aetherd::waits::take();
    let total_ms = commands_ms + capture_ms + playback_ms;
    if restarted {
        daemon.loop_scan_restarts += 1;
        daemon.loop_scan_restart_slowest_ms = daemon.loop_scan_restart_slowest_ms.max(total_ms);
        return;
    }
    let phase = if capture_ms >= commands_ms && capture_ms >= playback_ms {
        "capture"
    } else if playback_ms >= commands_ms {
        "playback"
    } else {
        "commands"
    };
    if total_ms > daemon.loop_slowest_ms {
        daemon.loop_slowest_ms = total_ms;
        phase.clone_into(&mut daemon.loop_slowest_phase);
    }
    if total_ms <= LOOP_STALL_MS {
        return;
    }
    daemon.loop_stalls += 1;
    if let Some(late) = machine_late_ms {
        daemon.loop_machine_late_ms = daemon.loop_machine_late_ms.max(late);
    }
    let due = last_logged.is_none_or(|at| at.elapsed() >= LOOP_STALL_LOG_INTERVAL);
    if !due {
        return;
    }
    *last_logged = Some(std::time::Instant::now());
    daemon.log.record(
        Level::Warn,
        "loop",
        &format!(
            "a pass took {total_ms:.0} ms (commands {commands_ms:.0}, capture {capture_ms:.0}, \
             playback {playback_ms:.0}){}{}{}; {} such passes so far",
            if station.transmitting() {
                " while transmitting"
            } else {
                ""
            },
            waited_on(radio_ms, recording_ms, card_ms, total_ms),
            machine_late_ms.map_or(String::new(), |late| format!(
                "; meanwhile a thread that only sleeps woke {late:.0} ms late ({})",
                if late * 2.0 >= total_ms {
                    "the machine is slow, not the modem"
                } else {
                    "the modem's own work"
                }
            )),
            daemon.loop_stalls
        ),
        &state_name(station),
    );
}

/// What a slow pass waited on outside the modem, when that was most of it: the radio's keying
/// interface (CAT, a serial line, `rigctld`, `FLRig`), the recording on disk, or the sound card —
/// the rest is the modem's own work. Empty when nothing outside took a tenth of the pass.
fn waited_on(radio_ms: f64, recording_ms: f64, card_ms: f64, total_ms: f64) -> String {
    let named = [
        ("the radio's keying interface", radio_ms),
        ("writing the recording", recording_ms),
        ("the sound card", card_ms),
    ];
    let parts: Vec<String> = named
        .iter()
        .filter(|(_, ms)| *ms >= 0.1 * total_ms && *ms >= 20.0)
        .map(|(what, ms)| format!("{what} {ms:.0} ms"))
        .collect();
    if parts.is_empty() {
        String::new()
    } else {
        format!("; it waited on {}", parts.join(", "))
    }
}

/// Hand the sound card everything the station has rendered, up to the backlog, tell the
/// station where the card will have played the last of it, and tell the card whether any
/// of the burst is still to come. A whole burst goes over at once so nothing the loop does
/// afterwards can put a hole in it; a keying failure is logged and the burst abandoned
/// rather than taking the daemon down and stranding the key.
/// Tell the station where the sound card's clock stands and what it reports of its latency —
/// and of a transmission it dropped unplayed because its first radiating sample would have
/// left past its slot ([`AudioIo::guard_onset`]): the key comes down at once.
fn read_card(
    station: &mut Station<Box<dyn Ptt>>,
    audio: &mut dyn AudioIo,
    daemon: &mut DaemonState,
    last_ptt_fault: &mut Option<std::time::Instant>,
) {
    station.device_played(audio.played());
    station.device_latency(audio.output_latency_s());
    if let Some(late) = audio.take_onset_drop() {
        if let Err(error) = station.card_dropped_late(late) {
            note_ptt_failure(daemon, station, &error, last_ptt_fault);
        }
    }
}

fn fill_card(
    station: &mut Station<Box<dyn Ptt>>,
    audio: &mut dyn AudioIo,
    backlog: usize,
    block: usize,
    daemon: &mut DaemonState,
    last_ptt_fault: &mut Option<std::time::Instant>,
) {
    let mut buffer = vec![0.0f32; block];
    // Render first, reading the card's clock either side: what the render took, the air took
    // with it, so the keying gate judges the start on a fresh reading and the engine learns
    // how long renders take (`station/latency.rs`). A harness whose clock stands still while
    // the daemon works reads none.
    let before = audio.played();
    if station.render_pending() {
        let after = audio.played();
        station.render_took(after.saturating_sub(before));
        station.device_played(after);
    }
    while audio.queued() < backlog {
        let count = match station.playback(&mut buffer) {
            Ok(count) => count,
            Err(error) => {
                note_ptt_failure(daemon, station, &error, last_ptt_fault);
                break;
            }
        };
        if count == 0 {
            break;
        }
        // the account of a transmission keyed by this call goes ahead of its first samples
        for tag in station.take_tags() {
            audio.annotate(&tag);
        }
        audio.playback(&buffer[..count]);
    }
    // The key is released, and the station's deafness ends, when the card's clock reaches
    // this: not the clock read before the fill plus what was handed over, because the burst
    // was rendered and the radio keyed in between while the card played silence and counted
    // it (ADR-0010 §7).
    station.device_drains_at(audio.drains_at());
    // and a transmission just keyed is held to its slot where its first radiating sample
    // leaves the card, which is the last the station can see of it (report 12, change 6)
    if let Some(guard) = station.take_onset_guard() {
        audio.guard_onset(guard);
    }
    // Silence played for want of samples the station still holds is a hole in the burst.
    // Once it has handed over the last of them, a card that runs dry has reached the burst's
    // end, and the silence until the next pass brings the key up is no hole.
    audio.set_playing(station.handing_over());
}

/// The sound card stopped delivering audio while the radio was keyed. The key is released
/// against the card's own clock, which is frozen now, so nothing else would ever bring it
/// up — and the audio clock the session's timers ride is frozen too, so this is also the
/// only way the daemon notices a dead card at all. Force the key up before the transmitter
/// sits there keyed.
fn release_on_stall(daemon: &mut DaemonState, station: &mut Station<Box<dyn Ptt>>) {
    daemon.log.record(
        Level::Error,
        "audio",
        "the sound card stopped delivering audio while transmitting; releasing the key",
        &state_name(station),
    );
    if let Err(error) = station.abandon_tx() {
        daemon.log.record(
            Level::Error,
            "ptt",
            &format!("the radio would not release after the card stalled: {error}"),
            &state_name(station),
        );
    }
}

/// A keying failure in the run loop: log it, rate-limited so a dead rig does not fill the
/// log, and abandon the transmission in progress so the loop keeps receiving instead of
/// spinning on a burst it cannot key. The session is left to the engine's own timers, which
/// retry or end it — a keying hiccup should cost a burst, not the daemon and not the key.
fn note_ptt_failure(
    daemon: &mut DaemonState,
    station: &mut Station<Box<dyn Ptt>>,
    error: &PttError,
    last_logged: &mut Option<std::time::Instant>,
) {
    if last_logged.is_none_or(|at| at.elapsed() >= LOOP_STALL_LOG_INTERVAL) {
        *last_logged = Some(std::time::Instant::now());
        daemon.log.record(
            Level::Error,
            "ptt",
            &format!(
                "the radio would not key or release ({error}); the modem is receiving only \
                 until the keying interface recovers"
            ),
            &state_name(station),
        );
    }
    // best effort: drop the burst and bring the key up; a further error here is already
    // covered by the line above
    let _ = station.abandon_tx();
}

/// How much a station event matters, from its name.
fn level_of(name: &str) -> Level {
    match name {
        "error" => Level::Error,
        "watchdog" | "timeout" | "failed" | "mismatch" | "disconnect" | "keyed" | "release"
        | "power" => Level::Warn,
        _ => Level::Info,
    }
}

/// The run loop: audio in, audio out, control requests answered between blocks.
///
/// Never returns; the daemon is stopped from outside.
fn serve(
    config: &Config,
    station: &mut Station<Box<dyn Ptt>>,
    audio: &mut dyn AudioIo,
    control: &aetherd::control::ControlChannel,
    daemon: &mut DaemonState,
    stopping: &std::sync::atomic::AtomicBool,
    restarting: &std::sync::atomic::AtomicBool,
) -> Result<(), String> {
    let block = (0.02 * f64::from(config.audio.sample_rate)) as usize;
    // the card's queue holds a whole transmission, and the loop hands everything the
    // station has rendered to it at once — see the notes in `audio.rs`
    let backlog = ((config.radio.max_key_s + 1.0) * f64::from(config.audio.sample_rate)) as usize;
    let mut reported = AudioLosses::default();
    let mut last_metrics = std::time::Instant::now();
    let mut last_keyed = false;
    let mut last_dial: Option<u64> = None;
    let mut last_stall_logged: Option<std::time::Instant> = None;
    let heartbeat = Heartbeat::start();
    let mut last_ptt_fault: Option<std::time::Instant> = None;
    let mut heard_changed_at: Option<std::time::Instant> = None;
    let mut last_audio = std::time::Instant::now();
    let mut wind_down: Option<std::time::Instant> = None;

    loop {
        if stopping.load(std::sync::atomic::Ordering::SeqCst)
            && wound_down(station, daemon, &mut wind_down)
        {
            stop(station, control, daemon, restarting);
            return Ok(());
        }

        let pass_began = std::time::Instant::now();
        answer_commands(station, control, daemon, stopping, restarting);
        sync_kiss(station, daemon);
        sync_ptt(station, daemon);
        log_host_notes(station, control, daemon);
        // what the host program attached says about answering calls; one that has gone takes
        // its bandwidth with it (ADR-0026)
        station.set_host(host_presence(daemon));
        let commands_ms = pass_began.elapsed().as_secs_f64() * 1000.0;

        // the card's clock goes in ahead of the block, so a block that outlasts this
        // station's own transmission is muted only up to where the transmission ended
        read_card(station, audio, daemon, &mut last_ptt_fault);
        let captured = aetherd::waits::timed(aetherd::waits::Wait::Card, || audio.capture());
        // audio the card's queue lost ahead of this block: the station's clock moves past it,
        // or every slot after a stall would be answered that much late
        let gap = audio.capture_gap();
        if gap > 0 {
            station.skip_captured(gap);
        }
        watch_card(station, audio, control, daemon, &mut last_ptt_fault);
        let idle = captured.is_empty();
        if !idle {
            last_audio = std::time::Instant::now();
            if let Err(error) = station.capture(&captured) {
                note_ptt_failure(daemon, station, &error, &mut last_ptt_fault);
            }
        } else if station.transmitting() && last_audio.elapsed() >= AUDIO_STALL_RELEASE {
            // The card has stopped delivering audio while the radio is keyed: nothing else
            // will bring the key up (see `release_on_stall`), so force it on the wall clock.
            release_on_stall(daemon, station);
            last_audio = std::time::Instant::now();
        }
        let capture_ms = pass_began.elapsed().as_secs_f64() * 1000.0 - commands_ms;

        // A transmission cut short leaves the rest of it in the card's queue: drop it.
        if station.take_device_flush() {
            audio.clear();
        }
        // Hand the card everything the station has rendered. A burst goes over whole, the
        // moment it is rendered, so nothing this loop does afterwards — a decode, a slow
        // disk, the scheduler — can put a hole in it; the station releases the key against
        // the card's own clock, when the last sample has really left — where `fill_card`,
        // having queued it, says the card drains.
        read_card(station, audio, daemon, &mut last_ptt_fault);
        fill_card(station, audio, backlog, block, daemon, &mut last_ptt_fault);
        let playback_ms = pass_began.elapsed().as_secs_f64() * 1000.0 - commands_ms - capture_ms;
        let restarted = station.take_receiver_restart();
        note_pass(
            daemon,
            &mut last_stall_logged,
            station,
            [commands_ms, capture_ms, playback_ms],
            heartbeat.take_ms(),
            restarted,
        );

        // frames before the state they produced: a host learns the SNR of the frame that
        // brought a session up (SN) before it hears CONNECTED, which is the order a modem
        // that reports frames as it decodes them gives, and what VarAC builds its
        // opening signal report from
        report_frames(station, control, daemon, &mut heard_changed_at);
        publish_station(station, control, daemon);

        // metrics are the operator's window into the link, so they go out while it runs
        if control.subscriber_count() > 0 && last_metrics.elapsed() >= METRICS_INTERVAL {
            last_metrics = std::time::Instant::now();
            control.publish(&Event::new("metrics", metrics(station)));
            station.reset_busy_peak();
        }
        // the radio's dial, the moment a reading differs: a knob turned at the radio shows on
        // the panel within a second, with the rules' verdict on the new dial, not at its next
        // five-second poll
        let dial = station.dial_read();
        if dial != last_dial {
            last_dial = dial;
            if dial.is_some() {
                control.publish(&Event::new("dial", json!({ "frequency_hz": dial })));
            }
        }
        // `ptt` reports the transmitter, not the session: a host uses it to know when the
        // radio is keyed, and a state change is a different thing entirely
        let keyed = station.transmitting();
        if keyed != last_keyed {
            last_keyed = keyed;
            daemon.log.record(
                Level::Info,
                "ptt",
                if keyed { "keyed" } else { "released" },
                &state_name(station),
            );
            // and whether the host program keys it: one that does not hears the keyings of its
            // own business only (ADR-0096)
            control.publish(&Event::new(
                "ptt",
                json!({ "on": keyed, "host_keys": station.config().keyed_by_host }),
            ));
        }

        note_audio_losses(
            daemon,
            audio,
            config.audio.sample_rate,
            station,
            &mut reported,
        );

        if idle {
            std::thread::sleep(IDLE_SLEEP);
        }
    }
}

/// What the host program attached now said, as the host interface's own thread left it in
/// the flags it shares with the run loop.
fn host_presence(daemon: &DaemonState) -> aetherd::station::HostPresence {
    let flags = &daemon.host_flags;
    aetherd::station::HostPresence {
        attached: flags.attached.load(std::sync::atomic::Ordering::SeqCst),
        chat: flags.chat.load(std::sync::atomic::Ordering::SeqCst),
        cw_id: flags.cw_id.load(std::sync::atomic::Ordering::SeqCst),
    }
}

/// The longest a stop waits for a session's end to leave the air (ADR-0075): this station's
/// DISC on the floor (3.2 s), the other station's `DISC_ACK` (3.2 s) with its identifier behind
/// it, then this station's own — a callsign in Morse at 20 wpm is about six seconds.
const WIND_DOWN: std::time::Duration = std::time::Duration::from_secs(22);

/// Whether a daemon asked to stop may go now. A session is ended on the air first: its DISC,
/// so the other station is not left to time out, and — when this one identifies — the
/// identifier that ends the communication. Closing the desktop application in a session
/// used to leave the peer transmitting into nothing (ND1J, 2026-09-25). Bounded by
/// [`WIND_DOWN`]: a stop is a stop.
fn wound_down(
    station: &mut Station<Box<dyn Ptt>>,
    daemon: &mut DaemonState,
    wind_down: &mut Option<std::time::Instant>,
) -> bool {
    // a call that arrives while the session's end leaves the air would start a session the
    // stop then cuts short
    station.stop_answering();
    if wind_down.is_none() && !station.quiescent() {
        daemon.log.record(
            Level::Info,
            "daemon",
            "ending the session on the air before stopping",
            &state_name(station),
        );
        station.abort();
        *wind_down = Some(std::time::Instant::now());
    }
    let Some(since) = *wind_down else {
        return true;
    };
    if station.quiescent() {
        return true;
    }
    if since.elapsed() < WIND_DOWN {
        return false;
    }
    daemon.log.record(
        Level::Warn,
        "daemon",
        "stopping before the session's end was all on the air: the other station may time \
         out, and the closing identifier may not have gone",
        &state_name(station),
    );
    true
}

/// The way out: the log says why, the stations heard and the sessions are written, the
/// radio is released, and every reply still on its way to a client is written.
fn stop(
    station: &mut Station<Box<dyn Ptt>>,
    control: &aetherd::control::ControlChannel,
    daemon: &mut DaemonState,
    restarting: &std::sync::atomic::AtomicBool,
) {
    daemon.log.record(
        Level::Info,
        "daemon",
        stop_reason(restarting),
        &state_name(station),
    );
    if let Err(error) = daemon.heard.save() {
        daemon.log.record(
            Level::Warn,
            "heard",
            &format!("the stations heard were not saved: {error}"),
            &state_name(station),
        );
    }
    // a session the wind-down ended is history too, and debug mode's queue is kept for the
    // next run with it
    note_sessions(station, None, daemon);
    save_debug_queue(daemon, &state_name(station));
    // Report the failure but do not return on it: there is nothing left to try, and
    // exiting quietly would hide a radio that is still keyed.
    if let Err(error) = station.shut_down() {
        daemon.log.record(
            Level::Error,
            "ptt",
            &format!("the radio would not release: {error}"),
            &state_name(station),
        );
        eprintln!("aetherd: the radio would not release: {error}");
    }
    // `shutdown` was answered on the pass before and its connection may not have written the
    // answer yet: exiting now would close the socket with nothing on it, and a restart the
    // panel or the desktop shell asked for would look to it like a crash
    if !control.settle(REPLY_GRACE) {
        daemon.log.record(
            Level::Warn,
            "control",
            "stopping with a reply still unwritten: a client stopped reading",
            &state_name(station),
        );
    }
}

/// What the station has to say goes to the log and the clients: its events (the session's
/// comings and goings as `state`, the rest as `log`), what became of each message sent with
/// a reference (`sent`), and the payload received (`data`).
fn publish_station(
    station: &mut Station<Box<dyn Ptt>>,
    control: &aetherd::control::ControlChannel,
    daemon: &mut DaemonState,
) {
    for event in station.take_events() {
        let (name, detail) = event.split_once(':').unwrap_or(("log", event.as_str()));
        daemon
            .log
            .record(level_of(name), name, detail, &state_name(station));
        // a move to the other bandwidth (ADR-0026) is news of its own too: a host program
        // says the bandwidth in CONNECTED, and a panel shows it
        if name == "bandwidth" {
            control.publish(&Event::new("bandwidth", station.bandwidth_status()));
        }
        // a scan started, changed or ended (ADR-0129): its owner learns why it ended
        if name == "scan" {
            control.publish(&Event::new("scan", station.scan_event()));
        }
        // a radio lease taken or released (ADR-0147): panels follow without waiting for news
        if name == "radio" {
            control.publish(&Event::new("radio", station.radio_hold_status()));
        }
        // a call or probe to this station in a bandwidth whose calls it does not answer
        // (ADR-0035): the panel puts it where the operator is looking, with the fix
        if name == "mismatch"
            && let Some(mismatch) = station.mismatch()
        {
            control.publish(&Event::new(
                "mismatch",
                serde_json::to_value(mismatch).unwrap_or(serde_json::Value::Null),
            ));
        }
        // a session's end is news to a host program once nothing more of it goes on the air:
        // `identified` says its closing identifier has gone out, and `disconnected` whether
        // one is still to come (ADR-0075)
        let comings_and_goings = ["connected", "disconnected", "role", "identified"];
        control.publish(&Event::new(
            if comings_and_goings.contains(&name) {
                "state"
            } else {
                "log"
            },
            json!({
                "name": name,
                "detail": detail,
                "state": format!("{:?}", station.state()),
                // the callsign a session runs under is whichever of the station's the
                // caller asked for, so a host cannot know it without being told
                "callsign": station.engine().my_call,
                "remote": station.engine().remote_call,
                // whose call or session it is: a program's claim (its connection's id), or
                // null for the station's own (ADR-0106) — how a program knows its own
                "owner": station.owner().map(|owner| owner.id),
                "identifier_pending": station.closing_identifier_pending(),
            }),
        ));
    }
    // a frame that may be a call arriving, and its coming to nothing: the host adapter's
    // `PENDING` and `CANCELPENDING` for a program that scans (ADR-0138). Not logged: on a busy
    // band they come every few seconds, and the program's own log says what it did
    for on in station.take_arrival_news() {
        control.publish(&Event::new("arriving", json!({ "on": on })));
    }
    // a control-API radio lease: host PENDING / CANCELPENDING, and a `radio` event for panels
    // (ADR-0147)
    for on in station.take_radio_hold_news() {
        control.publish(&Event::new("radio_hold", json!({ "on": on })));
        control.publish(&Event::new("radio", station.radio_hold_status()));
    }
    for delivery in station.take_deliveries() {
        // how much, and whether it arrived: never the text itself
        let said = if delivery.delivered {
            format!("{} bytes of text delivered", delivery.bytes)
        } else {
            format!(
                "{} bytes of text not delivered: {}",
                delivery.bytes,
                delivery.reason.as_deref().unwrap_or("the session ended")
            )
        };
        daemon
            .log
            .record(Level::Info, "sent", &said, &state_name(station));
        control.publish(&Event::new(
            "sent",
            serde_json::to_value(&delivery).unwrap_or(serde_json::Value::Null),
        ));
    }
    for decision in station.take_regulatory_reports() {
        report_regulatory(station, control, daemon, &decision);
    }
    publish_datagrams(station, control, daemon);
    publish_beacons(station, control, daemon);
    let received = station.take_received();
    if !received.is_empty() {
        // The payload reaches panels through this event and host programs through the
        // host interface. It never goes to standard output: that is a log sink, and a
        // binary or compressed stream printed there is the garbage that filled the log
        // of the first radio-to-radio test.
        control.publish(&Event::new(
            "data",
            json!({"data": aetherd::control::methods::to_base64(&received)}),
        ));
    }
}

/// KISS clients' datagrams (ADR-0019): each one heard goes to the clients as a `datagram`
/// event — the frame, its type and who sent it — and what became of each one sent with a
/// reference as a `datagram-sent`, which is how a KISS ACKMODE client learns its frame left.
/// The log says a datagram came or went and how long it was; never what it said.
fn publish_datagrams(
    station: &mut Station<Box<dyn Ptt>>,
    control: &aetherd::control::ControlChannel,
    daemon: &mut DaemonState,
) {
    for heard in station.take_received_datagrams() {
        daemon.log.record(
            Level::Info,
            "kiss",
            &format!(
                "datagram from {}: {} bytes, type {}, at {:.1} dB",
                heard.source,
                heard.frame.len(),
                heard.frame_type,
                heard.snr_db
            ),
            &state_name(station),
        );
        control.publish(&Event::new(
            "datagram",
            json!({
                "source": heard.source,
                "frame_type": heard.frame_type,
                "data": aetherd::control::methods::to_base64(&heard.frame),
                "bytes": heard.frame.len(),
                "snr_db": heard.snr_db,
                "rung": heard.rung,
                "dial_hz": heard.dial_hz,
            }),
        ));
    }
    for report in station.take_datagram_reports() {
        if !report.sent {
            daemon.log.record(
                Level::Warn,
                "kiss",
                &format!(
                    "a datagram did not go out: {}",
                    report.reason.as_deref().unwrap_or("no reason given")
                ),
                &state_name(station),
            );
        }
        control.publish(&Event::new(
            "datagram-sent",
            json!({ "ref": report.reference, "sent": report.sent, "reason": report.reason }),
        ));
    }
}

/// What became of each beacon (ADR-0139): a `beacon-sent` event, so that a program that asked
/// for one reads whether and where it went without reading the log. A beacon that did not go
/// is said in the log with its reason.
fn publish_beacons(
    station: &mut Station<Box<dyn Ptt>>,
    control: &aetherd::control::ControlChannel,
    daemon: &mut DaemonState,
) {
    for report in station.take_beacon_reports() {
        if !report.sent {
            daemon.log.record(
                Level::Info,
                "beacon",
                &format!(
                    "the beacon as {} did not go out: {}",
                    report.callsign,
                    report.reason.as_deref().unwrap_or("no reason given")
                ),
                &state_name(station),
            );
        }
        let mut event = json!({
            "ref": report.reference,
            "callsign": report.callsign,
            "sent": report.sent,
            "dial_hz": report.dial_hz,
            "reason": report.reason,
        });
        // how it went: the rung, its kind and the width it took on the air
        if let (Some(form), Some(fields)) = (&report.form, event.as_object_mut()) {
            if let Some(more) = form.json().as_object() {
                fields.extend(more.clone());
            }
        }
        control.publish(&Event::new("beacon-sent", event));
    }
}

/// A regulatory decision, logged as one structured line — everything an on-air test needs
/// to show why the modem did what it did — and published whole as a `regulatory` event.
fn report_regulatory(
    station: &Station<Box<dyn Ptt>>,
    control: &aetherd::control::ControlChannel,
    daemon: &mut DaemonState,
    d: &aetherd::regulatory::Decision,
) {
    use aetherd::regulatory::Verdict;
    let verdict = match d.verdict {
        Verdict::Legal => "permitted",
        Verdict::Warning => "permitted-with-warning",
        Verdict::Blocked => "blocked",
    };
    let rf = match (d.rf_low_hz, d.rf_high_hz) {
        (Some(lo), Some(hi)) => format!("{lo:.1}-{hi:.1}"),
        _ => "unknown".to_owned(),
    };
    let word = |w: Option<&'static str>| w.unwrap_or("unset");
    let line = format!(
        "decision={verdict} rule=\"{}\" code={} callsign={} dial_hz={} dial_source={} \
         sideband={} rf_hz={rf} bandwidth_hz={:.0} mode=\"{}\" emission={} control={} \
         direction={} session={} license={} reason=\"{}\"",
        d.rule,
        d.code,
        station.engine().my_call,
        d.dial_hz
            .map_or_else(|| "unknown".to_owned(), |hz| format!("{hz:.0}")),
        d.dial_source.map_or("none", |s| match s {
            aetherd::regulatory::DialSource::Radio => "radio",
            aetherd::regulatory::DialSource::Declared => "declared",
        }),
        word(d.sideband.map(aetherd::regulatory::Sideband::name)),
        d.bandwidth_hz,
        d.what,
        d.kind.name(),
        word(d.control.map(aetherd::regulatory::ControlMode::name)),
        serde_json::to_value(d.direction)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default(),
        state_name(station),
        word(d.license.map(aetherd::regulatory::LicenseClass::name)),
        d.summary,
    );
    let level = if d.allowed() {
        Level::Info
    } else {
        Level::Warn
    };
    daemon
        .log
        .record(level, "regulatory", &line, &state_name(station));
    let mut event = serde_json::to_value(d).unwrap_or(serde_json::Value::Null);
    if let Some(map) = event.as_object_mut() {
        map.insert("callsign".into(), json!(station.engine().my_call));
        map.insert("session".into(), json!(state_name(station)));
    }
    control.publish(&Event::new("regulatory", event));
}

/// Every frame the physical layer found goes out as it is, decoded or not: a display
/// plots them, and the ones with a callsign in them join the stations heard — which is
/// written a few seconds after it last changed, so a burst of frames is one write.
fn report_frames(
    station: &mut Station<Box<dyn Ptt>>,
    control: &aetherd::control::ControlChannel,
    daemon: &mut DaemonState,
    heard_changed_at: &mut Option<std::time::Instant>,
) {
    let frames = station.take_frame_reports();
    if !frames.is_empty() {
        let frequency_hz = station.frequency_hz();
        let at_ms = unix_ms_now();
        for frame in &frames {
            control.publish(&Event::new("frame", frame_json(frame)));
            if let Some(sighting) = sighting_of(frame, at_ms, frequency_hz) {
                let entry = daemon.heard.note(sighting);
                heard_changed_at.get_or_insert_with(std::time::Instant::now);
                control.publish(&Event::new(
                    "heard",
                    serde_json::to_value(&entry).unwrap_or(serde_json::Value::Null),
                ));
            }
        }
    }
    // the answer gaps learned (ADR-0054) are kept with the stations heard
    for learned in station.take_gap_changes() {
        let gap_ms = (learned.gap_s > 0.0).then(|| (learned.gap_s * 1000.0).round() as u32);
        if daemon.heard.set_answer_gap(&learned.callsign, gap_ms) {
            heard_changed_at.get_or_insert_with(std::time::Instant::now);
        }
    }
    if heard_changed_at.is_some_and(|at| at.elapsed() >= HEARD_SAVE_DELAY) {
        *heard_changed_at = None;
        if let Err(error) = daemon.heard.save() {
            daemon.log.record(
                Level::Warn,
                "heard",
                &format!("the stations heard were not saved: {error}"),
                &state_name(station),
            );
        }
    }
    note_sessions(station, Some(control), daemon);
    debug_uploads(station, control, daemon);
    // what the sessions that ended and the upload changed, kept for a restart
    save_debug_queue(daemon, &state_name(station));
}

/// Debug mode is on by default (ADR-0050): a gateway with no panel says so in its log at
/// every start, as the panel's dialog does on screen, and until the operator has answered it
/// says how (§7: nothing goes before an answer); and what an earlier run left to go.
fn say_debug_mode(config: &Config, station: &Station<Box<dyn Ptt>>, daemon: &mut DaemonState) {
    restore_debug_queue(station, daemon);
    if config.record.send_to_project && daemon.simulated {
        daemon.log.record(
            Level::Info,
            "debug",
            "debug mode is on, but this station's audio is simulated (or a dry run): its sessions \
             are a bench's and are not sent to the Aether project",
            "Idle",
        );
    } else if config.record.send_to_project && !daemon.debug.answered {
        daemon.log.record(
            Level::Info,
            "debug",
            "debug mode is on and waits for an answer: every session a program runs is \
             recorded, and nothing goes to the Aether project until the panel's notice is \
             answered — with no panel, POST /v1/debug.answer {\"send\": true} to send the \
             sessions (the recording with its audio, the logs, the settings without their \
             secrets) or {\"send\": false} to turn it off",
            "Idle",
        );
    } else if config.record.send_to_project {
        daemon.log.record(
            Level::Info,
            "debug",
            "debug mode is on: every session a program runs is recorded, and its files — \
             the recording with its audio, the logs, the settings without their secrets — go to \
             the Aether project a minute after it ends ([record] send_to_project)",
            "Idle",
        );
    }
}

/// What an earlier run left waiting to go to the Aether project: kept while its recording is
/// still on this computer, and said in the log (`debug::QUEUE_FILE`).
fn restore_debug_queue(station: &Station<Box<dyn Ptt>>, daemon: &mut DaemonState) {
    if daemon.debug.waiting.is_empty() {
        return;
    }
    if !daemon.config.record.send_to_project {
        // turned off while the daemon was stopped: the recordings stay, nothing goes
        daemon.debug.clear();
        return;
    }
    let recordings = station.record_dir().map(std::path::Path::to_path_buf);
    let gone = daemon.debug.keep(|pending| {
        recordings
            .as_ref()
            .is_some_and(|dir| dir.join(format!("{}.json", pending.recording)).is_file())
    });
    let left = daemon.debug.waiting.len();
    if left > 0 {
        daemon.log.record(
            Level::Info,
            "debug",
            &format!(
                "{left} session{} from before the restart still to go to the Aether project{}",
                if left == 1 { "" } else { "s" },
                if gone > 0 {
                    format!(" ({gone} more whose recording is no longer here are let go)")
                } else {
                    String::new()
                }
            ),
            "Idle",
        );
    }
}

/// What the log says when debug mode's upload could not reach the script, once a spell.
fn offline_sentence(error: &str) -> String {
    format!(
        "not sent to the Aether project: {error} What waits goes once there is a connection \
         (tried every {} minutes), and is kept if Aether restarts.",
        aetherd::debug::OFFLINE_RETRY_MS / 60_000
    )
}

/// Write the debug queue's file when it changed; a failure is said once.
fn save_debug_queue(daemon: &mut DaemonState, state: &str) {
    if let Err(error) = daemon.debug.save_if_changed()
        && daemon.debug.first_save_failure()
    {
        daemon.log.record(
            Level::Warn,
            "debug",
            &format!(
                "the sessions waiting to go to the Aether project could not be kept for a \
                 restart: {error}"
            ),
            state,
        );
    }
}

/// Debug mode (ADR-0050): the programs' sessions that ended go to the Aether project,
/// one zip at a time, while the station is idle. What happened is said in the log, to the
/// clients too: an operator should see their files go.
fn debug_uploads(
    station: &mut Station<Box<dyn Ptt>>,
    control: &aetherd::control::ControlChannel,
    daemon: &mut DaemonState,
) {
    let now = unix_ms_now();
    let state = state_name(station);
    let say = |daemon: &mut DaemonState, level: Level, detail: &str| {
        daemon.log.record(level, "debug", detail, &state);
        control.publish(&Event::new(
            "log",
            json!({ "name": "debug", "detail": detail, "state": state }),
        ));
    };
    if !daemon.config.record.send_to_project && !daemon.debug.waiting.is_empty() {
        let kept = daemon.debug.waiting.len();
        daemon.debug.clear();
        say(
            daemon,
            Level::Info,
            &format!(
                "debug mode turned off: {kept} session{} kept on this computer",
                if kept == 1 { "" } else { "s" }
            ),
        );
    }
    if daemon.debug.sending() {
        let progress = daemon.upload.progress();
        match progress.state {
            "done" => {
                let n = daemon.debug.sending.len();
                daemon.debug.finished(None, now);
                say(
                    daemon,
                    Level::Info,
                    &format!(
                        "sent {} ({} bytes, {n} session{}) to the Aether project",
                        progress.name.unwrap_or_default(),
                        progress.total,
                        if n == 1 { "" } else { "s" }
                    ),
                );
            }
            "failed" if progress.unreached => {
                // no Internet: no try is counted, and the log says so once a spell
                let error = progress.error.unwrap_or_else(|| "no connection".into());
                if daemon.debug.unreached(error.clone(), now) {
                    say(daemon, Level::Warn, &offline_sentence(&error));
                }
            }
            "failed" => {
                let error = progress.error.unwrap_or_else(|| "it failed".into());
                let left = daemon.debug.finished(Some(error.clone()), now);
                let detail = if left.is_empty() {
                    format!("not sent to the Aether project: {error} It is tried again later.")
                } else {
                    format!(
                        "not sent to the Aether project after {} tries: {error} The files of \
                         the session{} with {} stay in the recordings folder.",
                        aetherd::debug::MAX_TRIES,
                        if left.len() == 1 { "" } else { "s" },
                        left.iter()
                            .map(|p| p.remote.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                };
                say(daemon, Level::Warn, &detail);
            }
            _ => {}
        }
        return;
    }
    let idle = station.state() == aether_link::State::Idle && !station.transmitting();
    if !daemon.config.record.send_to_project || !daemon.debug.due(now, idle, daemon.upload.busy()) {
        return;
    }
    let pending = daemon.debug.take();
    match aetherd::control::methods::start_debug_upload(station, daemon, &pending) {
        Ok(name) => {
            let with: Vec<&str> = pending.iter().map(|p| p.remote.as_str()).collect();
            say(
                daemon,
                Level::Info,
                &format!(
                    "sending the session{} with {} to the Aether project as {name}",
                    if pending.len() == 1 { "" } else { "s" },
                    with.join(", ")
                ),
            );
        }
        Err(error) => {
            daemon.debug.finished(Some(error.clone()), now);
            say(
                daemon,
                Level::Warn,
                &format!("not sent to the Aether project: {error}"),
            );
        }
    }
}

/// A session that ended joins the history, which is written at once — sessions end rarely
/// — and the clients are told.
fn note_sessions(
    station: &mut Station<Box<dyn Ptt>>,
    control: Option<&aetherd::control::ControlChannel>,
    daemon: &mut DaemonState,
) {
    let finished = station.take_finished_sessions();
    if finished.is_empty() {
        return;
    }
    let now_ms = unix_ms_now();
    for session in finished {
        let session = session.ended_at(now_ms);
        if let Some(control) = control {
            control.publish(&Event::new(
                "session",
                serde_json::to_value(&session).unwrap_or(serde_json::Value::Null),
            ));
        }
        // debug mode (ADR-0050): a program's session, recorded, goes to the project
        if daemon.config.record.send_to_project
            && !daemon.simulated
            && session.program
            && !session.test
            && let Some(recording) = session.recording.clone()
        {
            let pending = aetherd::debug::Pending {
                recording,
                remote: session.remote.clone(),
                started_ms: session.started_ms,
            };
            if !daemon.debug.answered {
                daemon.log.record(
                    Level::Info,
                    "debug",
                    &format!(
                        "the session with {} is kept on this computer until debug mode's notice \
                         is answered: nothing goes to the Aether project before then",
                        session.remote
                    ),
                    &state_name(station),
                );
            }
            if let Some(dropped) = daemon.debug.session_ended(pending, now_ms) {
                daemon.log.record(
                    Level::Warn,
                    "debug",
                    &format!(
                        "too many sessions waiting to go to the Aether project: the one with {} \
                         stays in the recordings folder",
                        dropped.remote
                    ),
                    &state_name(station),
                );
            }
        }
        daemon.sessions.add(session);
    }
    if let Err(error) = daemon.sessions.save() {
        daemon.log.record(
            Level::Warn,
            "sessions",
            &format!("the session history was not saved: {error}"),
            &state_name(station),
        );
    }
}

/// Milliseconds since the Unix epoch, now.
fn unix_ms_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// What a frame says about who sent it, for the stations-heard list.
///
/// A frame with a callsign in it — a beacon, a connect request, an answer, a probe — names its
/// sender outright. A data or control frame names nobody, but during a session one
/// with the session's id is the other station's, which the station attributes on the
/// way here. Anything else is heard and not counted: a frame from nobody is not a
/// station.
fn sighting_of(
    frame: &aetherd::station::FrameReport,
    at_ms: u64,
    frequency_hz: Option<u64>,
) -> Option<aetherd::heard::Sighting> {
    use aetherd::heard::{Activity, Sighting};
    let callsign = frame.from.clone()?;
    let (activity, detail) = match frame.kind {
        "beacon" => (Activity::Beacon, None),
        "connect" => (Activity::Calling, frame.to.clone()),
        "answer" | "probe-answer" => (Activity::Answering, frame.to.clone()),
        "probe" => (Activity::Probing, frame.to.clone()),
        "datagram" => (Activity::Datagram, None),
        "ident" => (Activity::Identified, None),
        _ => (Activity::Connected, None),
    };
    Some(Sighting {
        callsign,
        at_ms,
        snr_db: frame.snr_db,
        mode: (frame.kind != "control").then_some(frame.mode),
        frequency_hz,
        activity,
        detail,
        bandwidth_hz: frame.bandwidth_hz,
        answering: frame.answering,
        position: frame
            .position
            .as_ref()
            .and_then(aetherd::heard::HeardPosition::of),
    })
}

/// The keying interface to run with — or one that says why there is none.
///
/// A serial port that is not there is a setting to correct, not a reason to refuse to run:
/// the Setup screen naming the port is served by this daemon, so a station that dies over a
/// bad port hides the only comfortable way to fix it. It starts receive-only instead, with
/// the reason on the panel, and puts nothing on the air until the setting is right.
fn keying(config: &Config, keys_nothing: bool, daemon: &mut DaemonState) -> Box<dyn Ptt> {
    // A dry run keys nothing, whatever the file says. Somebody checking their configuration
    // must not put a carrier on the air to find out that they had the wrong serial port.
    // Neither does a simulated channel: there is no radio on the other end of a socket.
    if keys_nothing {
        return Box::new(NullPtt::default());
    }
    match open_ptt(&config.ptt) {
        Ok(ptt) => ptt,
        Err(error) => {
            let reason = error.to_string();
            daemon.log.record(
                Level::Error,
                "ptt",
                &format!(
                    "{reason} — the modem is running receive-only and will not transmit; \
                     set the radio interface in Setup"
                ),
                "Idle",
            );
            Box::new(aetherd::ptt::BrokenPtt::new(reason))
        }
    }
}

/// The radio, and a harness's channel server when the daemon runs on one: opened first, since
/// its radio has a dial, which the server joins stations by (ADR-0129).
///
/// # Errors
/// If the channel server cannot be reached.
fn radio_and_harness(
    channel: Option<&str>,
    dry_run: bool,
    config: &Config,
    simulated: bool,
    daemon: &mut DaemonState,
) -> Result<(Box<dyn Ptt>, Option<aetherd::channel_link::ChannelLink>), String> {
    let harness = match channel {
        Some(address) => Some(harness_channel(address, config, daemon)?),
        None => None,
    };
    let ptt: Box<dyn Ptt> = match &harness {
        Some(link) if !dry_run => Box::new(link.rig()),
        _ => keying(config, dry_run || simulated, daemon),
    };
    Ok((ptt, harness))
}

/// A scenario harness's channel server, in place of a sound card (ADR-0042).
///
/// # Errors
/// If the server cannot be reached.
fn harness_channel(
    address: &str,
    config: &Config,
    daemon: &mut DaemonState,
) -> Result<aetherd::channel_link::ChannelLink, String> {
    let link = aetherd::channel_link::ChannelLink::open(
        address,
        &config.callsign,
        config.audio.sample_rate,
    )
    .map_err(|e| format!("cannot reach the channel server at {address}: {e}"))?;
    daemon.audio.clone_from(&link.description);
    Ok(link)
}

/// The audio to run on — or silence that says why there is none.
///
/// Same reasoning as [`keying`]: the Setup screen naming the sound card is served by this
/// daemon, so dying over a card that is not plugged in hides the way to correct it. Silence
/// is paced by the clock, so the modem runs quietly rather than freezing.
///
/// # Errors
/// Only for a simulated channel that will not open, which is a developer's own doing.
fn sound(
    config: &Config,
    dry_run: bool,
    sim: Option<&aetherd::sim::SimConfig>,
    daemon: &mut DaemonState,
) -> Result<Box<dyn AudioIo>, String> {
    if dry_run {
        "dry run: audio loops back and nothing is keyed".clone_into(&mut daemon.audio);
        return Ok(Box::new(Loopback::new()));
    }
    if let Some(sim) = sim {
        let link = aetherd::sim::SimLink::open(sim)
            .map_err(|e| format!("cannot open the simulated channel: {e}"))?;
        daemon.audio.clone_from(&link.description);
        return Ok(Box::new(link));
    }
    // a card that is missing, at the wrong rate or unplugged later is tried again until it
    // opens, and a codec in another USB port is found under its new name (ADR-0137)
    let card = aetherd::card::ResilientCard::system(config.audio_config());
    let state = card.state().clone();
    apply_card_state(daemon, &state);
    Ok(Box::new(card))
}

/// A card that went or came back (ADR-0137): the daemon, the station and the clients told.
/// Nothing is keyed while it is gone — from the first pass for a card that did not open at
/// start.
fn watch_card(
    station: &mut Station<Box<dyn Ptt>>,
    audio: &dyn AudioIo,
    control: &aetherd::control::ControlChannel,
    daemon: &mut DaemonState,
    last_ptt_fault: &mut Option<std::time::Instant>,
) {
    let changed = audio
        .card_state()
        .is_some_and(|state| apply_card_state(daemon, &state));
    if changed || station.audio_down() != daemon.audio_fault.as_deref() {
        if let Err(error) = station.set_audio_down(daemon.audio_fault.clone()) {
            note_ptt_failure(daemon, station, &error, last_ptt_fault);
        }
    }
    if changed {
        control.publish(&Event::new("audio", audio_event(daemon)));
    }
}

/// The `audio` event: the card's state as `status` has it.
fn audio_event(daemon: &DaemonState) -> serde_json::Value {
    json!({ "fault": daemon.audio_fault, "card": daemon.audio_card })
}

/// Take a sound card's new state into the daemon, and say what changed.
///
/// Returns whether anything did: the run loop then tells the station and the clients.
fn apply_card_state(daemon: &mut DaemonState, state: &aetherd::card::CardState) -> bool {
    if daemon
        .audio_card
        .as_ref()
        .is_some_and(|seen| seen.generation == state.generation)
    {
        return false;
    }
    let was_down = daemon.audio_fault.is_some();
    if let Some(reason) = &state.fault {
        let message = if daemon.audio_card.is_some() && !was_down {
            format!(
                "{reason} — the modem is running without audio and will not transmit; \
                     it opens the card again when it comes back"
            )
        } else {
            format!(
                "{reason} — the modem is running without audio and can neither hear nor \
                     transmit; it tries the card again every few seconds, and Setup, step 2, \
                     names the devices"
            )
        };
        daemon.log.record(Level::Error, "audio", &message, "Idle");
        daemon.audio = format!("unavailable — {reason}");
        daemon.audio_fault = Some(reason.clone());
    } else {
        if was_down {
            daemon.log.record(
                Level::Info,
                "audio",
                &format!("the sound card is back: {}", state.description),
                "Idle",
            );
        }
        for moved in &state.moved {
            daemon.log.record(
                Level::Warn,
                "audio",
                &format!(
                    "{:?} is not on this computer; using {:?}, the same device under \
                         another number (Windows names a codec again in another USB port). \
                         Check its level and format in Windows' Sound settings, and save it in \
                         Setup, step 2, to keep it",
                    moved.configured, moved.found
                ),
                "Idle",
            );
        }
        daemon.audio.clone_from(&state.description);
        daemon.audio_fault = None;
    }
    daemon.audio_card = Some(state.clone());
    true
}

fn open_ptt(config: &PttConfig) -> Result<Box<dyn Ptt>, PttError> {
    Ok(match config {
        PttConfig::None => Box::new(NullPtt::default()),
        PttConfig::Serial { port, line } => Box::new(SerialPtt::open(port, (*line).into())?),
        // on the keying thread as CAT is: a rig-control server that stops answering must not
        // stop the modem either, and the S-meter a recording keeps is read there in the
        // background, between keying commands
        PttConfig::Rigctld { address } => Box::new(aetherd::ptt::ThreadedPtt::spawn(
            RigctldPtt::new(address, Duration::from_millis(500)),
        )),
        PttConfig::Flrig { address } => Box::new(aetherd::ptt::ThreadedPtt::spawn(
            aetherd::ptt::FlrigPtt::new(address, Duration::from_millis(500)),
        )),
        PttConfig::FlrigDial { address } => Box::new(aetherd::ptt::ThreadedPtt::spawn(
            aetherd::ptt::FlrigDialPtt::new(address, Duration::from_millis(500)),
        )),
        PttConfig::Cat {
            port,
            protocol,
            baud,
            civ_address,
            // a Kenwood's keying command chooses the input it transmits; a Yaesu's and an
            // Icom's mode does, and they ignore it (see `ptt::CatProtocol`)
            source,
        } => {
            let input = match source {
                aetherd::config::CatSource::Data => aetherd::ptt::CatInput::Data,
                aetherd::config::CatSource::Mic => aetherd::ptt::CatInput::Mic,
            };
            let protocol = match protocol {
                aetherd::config::CatProtocol::Yaesu => aetherd::ptt::CatProtocol::Yaesu,
                aetherd::config::CatProtocol::Kenwood => aetherd::ptt::CatProtocol::Kenwood,
                aetherd::config::CatProtocol::Icom => aetherd::ptt::CatProtocol::Icom {
                    // validated to be present when the protocol is Icom
                    address: civ_address.unwrap_or(0x00),
                },
            };
            // on a thread of its own: a USB serial port that stops answering under RFI must
            // not stop the modem (2026-10-10)
            Box::new(aetherd::ptt::ThreadedPtt::spawn(
                aetherd::ptt::CatPtt::open(port, *baud, protocol, input)?,
            ))
        }
        PttConfig::Cm108 { device, gpio } => {
            Box::new(aetherd::ptt::GpioPtt::open(device.as_deref(), *gpio)?)
        }
        // the host program keys the radio when it hears PTT ON (ADR-0025): no port here
        PttConfig::Host { .. } => Box::new(aetherd::ptt::HostKeyed::default()),
    })
}

/// A seed for the backoff generator, derived from the callsign.
///
/// Two stations calling each other at the same instant have to desynchronise, and a fixed
/// seed would have them back off by exactly the same amount every time. The callsign is
/// something the two are guaranteed to differ in.
fn seed_from_callsign(call: &str) -> u64 {
    call.bytes().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x1000_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_heartbeat_says_how_late_the_machine_lets_a_sleeper_wake() {
        let heartbeat = Heartbeat::start();
        std::thread::sleep(Duration::from_millis(120));
        let late = heartbeat.take_ms().expect("a heartbeat thread");
        assert!(late.is_finite() && late >= 0.0, "{late}");
        // what was reported is gone: the next reading covers only the time since
        let again = heartbeat.take_ms().expect("a heartbeat thread");
        assert!(again <= late.max(1000.0), "{again}");
    }

    #[test]
    fn different_callsigns_get_different_backoff_seeds() {
        // two stations that back off identically collide on every retry
        let a = seed_from_callsign("W4ODA");
        let b = seed_from_callsign("KK4XYZ");
        assert_ne!(a, b);
        assert_ne!(seed_from_callsign("W4ODA"), seed_from_callsign("W4ODB"));
        assert_eq!(
            a,
            seed_from_callsign("W4ODA"),
            "and the same call is stable"
        );
    }

    /// A sound card as the run loop meets it: a queue, and a clock that counts every sample
    /// it plays, silence included, with the callback's count of starvation. What is queued
    /// onto an empty queue arrives `render` samples after the loop read the clock: the
    /// station rendered the burst and keyed the radio in between, and the card played on.
    #[derive(Default)]
    struct Card {
        played: u64,
        queued: usize,
        render: u64,
        playing: bool,
        starved: usize,
    }

    impl Card {
        /// Play `samples`: what is queued, then silence.
        fn play(&mut self, samples: u64) {
            let from_queue = samples.min(self.queued as u64);
            self.queued -= from_queue as usize;
            if self.playing {
                self.starved += (samples - from_queue) as usize;
            }
            self.played += samples;
        }
    }

    impl AudioIo for Card {
        fn capture(&mut self) -> Vec<f32> {
            Vec::new()
        }

        fn playback(&mut self, samples: &[f32]) {
            if self.queued == 0 {
                let render = std::mem::take(&mut self.render);
                self.play(render);
            }
            self.queued += samples.len();
        }

        fn queued(&self) -> usize {
            self.queued
        }

        fn dropped(&self) -> usize {
            0
        }

        fn played(&self) -> u64 {
            self.played
        }

        fn set_playing(&mut self, playing: bool) {
            self.playing = playing;
        }

        fn starved(&self) -> usize {
            self.starved
        }

        fn clear(&mut self) {
            self.queued = 0;
        }
    }

    #[test]
    fn the_run_loop_keeps_the_key_down_until_the_card_has_played_the_burst() {
        // The burst is rendered and the radio keyed after the loop has read the card's clock
        // and before the first block is queued, and the card plays on meanwhile: the key
        // waits for where the card drains, as `fill_card` reads it once the burst is queued
        // (ADR-0010 §7). And the card counts no hole for running dry after the last of the
        // burst, while the key waits for the next pass: that is the burst's end.
        let rate = 48_000u64;
        let block = 960; // 20 ms
        let mut station: Station<Box<dyn Ptt>> = Station::new(
            StationConfig {
                callsign: "W4ODA".to_owned(),
                wait_for_clear: false,
                ..StationConfig::default()
            },
            Box::new(NullPtt::default()),
            1,
        );
        let mut daemon = DaemonState::new(
            Config::parse(EXAMPLE).expect("example"),
            PathBuf::from("station.toml"),
            Log::memory(10),
        );
        let mut fault = None;
        let backlog = (31 * rate) as usize;
        // the playback half of a pass of the run loop: the clock goes in, then the fill
        let mut pass = |station: &mut Station<Box<dyn Ptt>>, card: &mut Card| {
            station.device_played(card.played());
            fill_card(station, card, backlog, block, &mut daemon, &mut fault);
        };
        let mut card = Card {
            render: rate * 3 / 10, // 0.3 s to render the call and key the radio
            ..Card::default()
        };
        card.play(10 * rate); // it has been running a while
        station.connect("KK4XYZ").expect("idle");

        // the pass that keys: the fill renders, keys and hands over
        pass(&mut station, &mut card);
        assert!(
            station.transmitting() && card.queued > 0,
            "the call is with the card"
        );
        let leaves = card.played + card.queued as u64;

        // the passes after it: the card plays on between them
        let mut released = None;
        while released.is_none() && card.played < leaves + rate {
            card.play(block as u64);
            pass(&mut station, &mut card);
            if !station.transmitting() {
                released = Some(card.played);
            }
        }
        let released = released.expect("the key was never released");
        let ms = |samples: u64| samples as f64 * 1000.0 / rate as f64;
        assert!(
            released >= leaves,
            "the key came up {:.0} ms before the last sample had left the card",
            ms(leaves - released)
        );
        assert!(
            released < leaves + block as u64,
            "the key stayed down {:.0} ms after the burst had left",
            ms(released - leaves)
        );
        assert_eq!(
            card.starved, 0,
            "the card's silence after the burst counted as a hole in it"
        );
    }

    #[test]
    fn the_usage_text_mentions_every_flag_the_parser_takes() {
        for flag in [
            "--config",
            "--call",
            "--channel",
            "--dry-run",
            "--list-devices",
            "--list-ports",
            "--example-config",
            "--version",
            "--help",
        ] {
            assert!(USAGE.contains(flag), "usage does not mention {flag}");
        }
    }
}
