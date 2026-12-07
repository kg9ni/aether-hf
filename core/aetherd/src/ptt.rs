//! Keying the transmitter, and the watchdog that will not let it stay keyed.
//!
//! A [`Ptt`] is anything that can put a radio into transmit and take it out again. The
//! backends differ only in how they say it: a serial line's RTS or DTR, the radio's own CAT
//! command, a CM108-class sound-card interface's GPIO pin, a rig-control daemon over TCP,
//! or nothing at all when the operator is using VOX.
//!
//! # The watchdog is not optional
//!
//! Software that keys a transmitter can fail while it is keyed — a panic, a deadlock, a
//! dropped USB device, an operating system that stops scheduling the audio thread. What is
//! on the air then is a carrier, on a shared band, for as long as nobody notices. Amateur
//! transmitters are also not rated for continuous duty at full power, so a stuck key can
//! destroy a finals stage as well as a band.
//!
//! [`PttWatchdog`] therefore wraps every backend and enforces a maximum key time in one
//! place, and a trip **latches**: after it fires, keying is refused until something calls
//! [`unkey`](PttWatchdog::unkey). A runaway loop that keeps asking to transmit is exactly the
//! failure this exists to contain, so it must not be able to re-key by asking again. Nothing
//! here depends on a backend behaving; the latch is enforced on this side of the trait.

use crate::regulatory::Sideband;

/// Anything that went wrong keying a radio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PttError {
    /// The backend failed, the device is gone, or the radio — or the program in front of it —
    /// did not answer in time. Nothing is known of what was asked: a tune may have gone through.
    Backend(String),
    /// The radio, or the program in front of it, answered and said no. For a tune: the radio
    /// reads another dial after it (a locked VFO, a band it has not got), an Icom answered NG,
    /// rigctld returned one of Hamlib's soft errors, or `FLRig` answered with a fault. A scan
    /// leaves such a dial out at once, where a [`Self::Backend`] error says nothing about the
    /// dial (ADR-0129 §13).
    Refused(String),
    /// The watchdog has tripped and has not been cleared.
    WatchdogTripped,
}

impl core::fmt::Display for PttError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Backend(message) | Self::Refused(message) => write!(f, "keying: {message}"),
            Self::WatchdogTripped => {
                write!(
                    f,
                    "the key-time watchdog tripped and the transmitter was released; it stays \
                     released until the software asks again from a clean state"
                )
            }
        }
    }
}

impl core::error::Error for PttError {}

/// Something that can key a transmitter.
pub trait Ptt: Send {
    /// Put the radio into transmit.
    ///
    /// # Errors
    /// If the backend refuses or the device is gone.
    fn key(&mut self) -> Result<(), PttError>;

    /// Take the radio out of transmit.
    ///
    /// # Errors
    /// If the backend refuses or the device is gone.
    fn unkey(&mut self) -> Result<(), PttError>;

    /// What this backend is, for a log line or a status display.
    fn describe(&self) -> String;

    /// The radio's frequency in hertz, when this backend has a way to ask.
    ///
    /// A recording that says what frequency it was made on is worth far more to the field
    /// log than one that does not, and an operator who left the station running all day
    /// is not there to write it down. A keying line cannot ask; `rigctld` can.
    fn frequency_hz(&mut self) -> Option<u64> {
        None
    }

    /// Why this interface cannot key, when it cannot. `None` for one that works.
    ///
    /// A station holding a faulted interface still runs and still receives; it simply
    /// cannot transmit, and says why rather than pretending the radio is there.
    fn fault(&self) -> Option<String> {
        None
    }

    /// Whether `set_frequency_hz` has a way to ask: CAT and `rigctld` do.
    fn can_tune(&self) -> bool {
        false
    }

    /// Tune the radio to `hz`, when this backend has a way to ask.
    ///
    /// # Errors
    /// If it has none — a keying line, a GPIO pin, nothing at all — or the radio refused.
    fn set_frequency_hz(&mut self, _hz: u64) -> Result<(), PttError> {
        Err(PttError::Backend(
            "the keying interface has no way to ask; tuning takes CAT on the radio's own port, \
             or rigctld"
                .into(),
        ))
    }

    /// The radio's S-meter, when this backend has a way to ask: Yaesu's and Kenwood's `SM0;`,
    /// Icom's CI-V `15 02`, rigctld's `STRENGTH`, `FLRig`'s `rig.get_smeter`.
    ///
    /// The meter follows the radio's AGC itself, which the audio can only suggest (the busy
    /// detector's investigation, `docs/research/busy-detection/`).
    fn s_meter(&mut self) -> Option<SMeter> {
        None
    }

    /// Whether [`Self::s_meter`] has a way to ask.
    fn reads_meter(&self) -> bool {
        false
    }

    /// The radio's settings that decide what its audio holds — its AGC, mode, filter width, RF
    /// gain, attenuator and preamp — by name, when this backend can ask: a Yaesu over CAT.
    fn settings(&mut self) -> Vec<(&'static str, String)> {
        Vec::new()
    }

    /// Whether the radio is transmitting now, by its own word, when this backend has a way to
    /// ask: Yaesu's `TX;`, Kenwood's `IF;`, Icom's CI-V `1C 00`, rigctld's `t`, `FLRig`'s
    /// `rig.get_ptt` (ADR-0141). A station asks before a transmission it starts by itself, so
    /// that a beacon does not key over its own operator on the microphone.
    fn radio_transmitting(&mut self) -> Option<bool> {
        None
    }

    /// Whether [`Self::radio_transmitting`] has a way to ask.
    fn reads_transmit(&self) -> bool {
        false
    }

    /// The radio's power setting in watts, when this backend has a way to ask: Kenwood's and
    /// Yaesu's `PC;` (ADR-0143). What the radio is set to deliver, not what it puts out.
    fn power_w(&mut self) -> Option<f64> {
        None
    }

    /// Whether [`Self::power_w`] has a way to ask.
    fn reads_power(&self) -> bool {
        false
    }

    /// What the backend has to say for the log since it was last asked, oldest first: a
    /// release the radio did not take at the first command, or one that took only when tried
    /// again later (ADR-0143).
    fn take_notes(&mut self) -> Vec<String> {
        Vec::new()
    }

    /// The command that releases the radio, as the log names it: `RX;`, `TX0;`.
    fn release_command(&self) -> String {
        "the release".to_owned()
    }

    /// Why the radio is still transmitting after the station released it, while it is: it
    /// said so after [`RELEASE_TRIES`] releases, and the release goes again every
    /// [`RELEASE_AGAIN`] until the radio says it receives (ADR-0143).
    fn stuck_transmitting(&self) -> Option<String> {
        None
    }

    /// The radio's operating mode, when this backend has a way to ask: Yaesu's `MD0;`, a
    /// Kenwood's `MD;` (`OM0;` on a TS-890S or TS-990S), Icom's CI-V `04` and `1A 06`,
    /// rigctld's `m`, `FLRig`'s `rig.get_mode`. `None` for no answer, or a mode whose sideband
    /// the radio's name for it does not say (an Elecraft's DATA).
    ///
    /// A radio left in LSB after a phone contact puts the modem's audio below the dial,
    /// mirrored, and hears a station on USB not at all: on 2026-12-02 the home station sat in
    /// LSB and a session from the mobile failed with nothing to say why.
    fn rig_mode(&mut self) -> Option<RigMode> {
        None
    }

    /// Whether [`Self::rig_mode`] has a way to ask.
    fn reads_mode(&self) -> bool {
        false
    }

    /// Put the radio in `want`'s sideband, its data variant when asked for and the radio has
    /// one, and read the mode back.
    ///
    /// # Errors
    /// When this backend has no way to ask, or the radio refused or did not answer.
    fn set_rig_mode(&mut self, _want: ModeWant) -> Result<RigMode, PttError> {
        Err(PttError::Backend(
            "the keying interface has no way to set the radio's mode".into(),
        ))
    }

    /// Ask for what `asked` names in the background; the answers come from
    /// [`Self::take_readings`]. A backend on the run loop's own thread has no background and
    /// ignores it: only one on a thread of its own ([`ThreadedPtt`]) reads the radio this way.
    fn request_readings(&mut self, _asked: Asked) {}

    /// The background readings that have come back since the last call, oldest first.
    fn take_readings(&mut self) -> Vec<Readings> {
        Vec::new()
    }
}

/// One reading of the radio's S-meter, on the scale of whatever gave it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SMeter {
    /// The reading.
    pub value: f64,
    /// What the number is on: every radio and program has its own, and none is decibels of
    /// signal without a calibration.
    pub scale: &'static str,
}

/// A radio's operating mode, by its own name, and what that means for the modem's audio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RigMode {
    /// The radio's own name for it, or its interface's: `DATA-U`, `USB-D`, `PKTUSB`, `LSB`.
    pub name: String,
    /// The side of the dial the audio goes out on. `None` for a mode that does not send the
    /// audio as a sideband: CW (a Yaesu keyed in CW sends a carrier), AM, FM, FSK, RTTY.
    pub sideband: Option<Sideband>,
    /// Whether it is the radio's data variant of the sideband (DATA-U, USB-D, PKTUSB). `None`
    /// where the radio has none, and on a Kenwood, whose keying command picks the input.
    pub data: Option<bool>,
}

impl RigMode {
    /// Whether the radio sends the modem's audio on `sideband`.
    #[must_use]
    pub fn carries(&self, sideband: Sideband) -> bool {
        self.sideband == Some(sideband)
    }

    /// Whether it is the mode `want` names: its sideband, and data or plain where the radio
    /// has both.
    #[must_use]
    pub fn is(&self, want: ModeWant) -> bool {
        self.carries(want.sideband) && self.data.is_none_or(|data| data == want.data)
    }
}

/// The mode a station keeps the radio in: the sideband it declares, data or plain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModeWant {
    /// The sideband.
    pub sideband: Sideband,
    /// The data variant (DATA-U, USB-D, PKTUSB), where the radio has one.
    pub data: bool,
}

/// What a background reading of the radio asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a question put to the radio or not"
)]
pub struct Asked {
    /// The S-meter.
    pub meter: bool,
    /// The dial.
    pub dial: bool,
    /// The settings.
    pub settings: bool,
    /// Whether the radio is transmitting (ADR-0141).
    pub transmit: bool,
    /// The radio's power setting (ADR-0143).
    pub power: bool,
    /// The operating mode.
    pub mode: bool,
    /// Put the radio in this mode, then read it.
    pub set_mode: Option<ModeWant>,
}

impl Asked {
    /// Whether it asks for anything.
    #[must_use]
    pub fn any(self) -> bool {
        self.meter
            || self.dial
            || self.settings
            || self.transmit
            || self.power
            || self.mode
            || self.set_mode.is_some()
    }
}

/// What a background reading found, and when it was read.
#[derive(Debug, Clone, PartialEq)]
pub struct Readings {
    /// When the radio was asked.
    pub at: std::time::Instant,
    /// What was asked: a reading asked for and not had is a `None` here.
    pub asked: Asked,
    /// The S-meter.
    pub meter: Option<SMeter>,
    /// The dial, hertz.
    pub dial_hz: Option<u64>,
    /// The settings, by name.
    pub settings: Vec<(&'static str, String)>,
    /// Whether the radio was transmitting, by its own word.
    pub transmitting: Option<bool>,
    /// The radio's power setting, watts.
    pub power_w: Option<f64>,
    /// The operating mode, asked for or read back after it was set.
    pub mode: Option<RigMode>,
    /// What came of setting the mode, when it was asked: why not, when it failed.
    pub mode_set: Option<Result<(), String>>,
}

impl Readings {
    /// Read what `asked` names from `radio`, the settings stopping at the first question
    /// unanswered: a radio that did not answer one will not answer the next, and each costs
    /// the port a second while the key may be waiting behind it.
    fn take(radio: &mut impl Ptt, asked: Asked) -> Self {
        let at = std::time::Instant::now();
        // first, since a transmission waits on it and the others are for a recording
        let transmitting = if asked.transmit {
            radio.radio_transmitting()
        } else {
            None
        };
        // the mode next: nothing the station sends goes on the air in a wrong one
        let (mode, mode_set) = match asked.set_mode {
            Some(want) => match radio.set_rig_mode(want) {
                Ok(mode) => (Some(mode), Some(Ok(()))),
                Err(e) => (radio.rig_mode(), Some(Err(e.to_string()))),
            },
            None if asked.mode => (radio.rig_mode(), None),
            None => (None, None),
        };
        let meter = if asked.meter { radio.s_meter() } else { None };
        let dial_hz = if asked.dial {
            radio.frequency_hz()
        } else {
            None
        };
        let settings = if asked.settings {
            radio.settings()
        } else {
            Vec::new()
        };
        let power_w = if asked.power { radio.power_w() } else { None };
        Self {
            at,
            asked,
            meter,
            dial_hz,
            settings,
            transmitting,
            power_w,
            mode,
            mode_set,
        }
    }

    /// Nothing read, because the radio was keyed: no question was put, so none goes unanswered.
    #[must_use]
    pub fn none() -> Self {
        Self {
            at: std::time::Instant::now(),
            asked: Asked::default(),
            meter: None,
            dial_hz: None,
            settings: Vec::new(),
            transmitting: None,
            power_w: None,
            mode: None,
            mode_set: None,
        }
    }
}

impl<P: Ptt + ?Sized> Ptt for Box<P> {
    fn key(&mut self) -> Result<(), PttError> {
        (**self).key()
    }

    fn unkey(&mut self) -> Result<(), PttError> {
        (**self).unkey()
    }

    fn frequency_hz(&mut self) -> Option<u64> {
        (**self).frequency_hz()
    }

    fn fault(&self) -> Option<String> {
        (**self).fault()
    }

    fn can_tune(&self) -> bool {
        (**self).can_tune()
    }

    fn set_frequency_hz(&mut self, hz: u64) -> Result<(), PttError> {
        (**self).set_frequency_hz(hz)
    }

    fn s_meter(&mut self) -> Option<SMeter> {
        (**self).s_meter()
    }

    fn reads_meter(&self) -> bool {
        (**self).reads_meter()
    }

    fn settings(&mut self) -> Vec<(&'static str, String)> {
        (**self).settings()
    }

    fn radio_transmitting(&mut self) -> Option<bool> {
        (**self).radio_transmitting()
    }

    fn reads_transmit(&self) -> bool {
        (**self).reads_transmit()
    }

    fn power_w(&mut self) -> Option<f64> {
        (**self).power_w()
    }

    fn reads_power(&self) -> bool {
        (**self).reads_power()
    }

    fn take_notes(&mut self) -> Vec<String> {
        (**self).take_notes()
    }

    fn stuck_transmitting(&self) -> Option<String> {
        (**self).stuck_transmitting()
    }

    fn release_command(&self) -> String {
        (**self).release_command()
    }

    fn rig_mode(&mut self) -> Option<RigMode> {
        (**self).rig_mode()
    }

    fn reads_mode(&self) -> bool {
        (**self).reads_mode()
    }

    fn set_rig_mode(&mut self, want: ModeWant) -> Result<RigMode, PttError> {
        (**self).set_rig_mode(want)
    }

    fn request_readings(&mut self, asked: Asked) {
        (**self).request_readings(asked);
    }

    fn take_readings(&mut self) -> Vec<Readings> {
        (**self).take_readings()
    }

    fn describe(&self) -> String {
        (**self).describe()
    }
}

/// How long the run loop waits for the radio to take a keying command.
const KEY_BOUND: std::time::Duration = std::time::Duration::from_millis(1200);
/// How long the run loop waits for a dial reading before it goes on with the last one.
const READ_BOUND: std::time::Duration = std::time::Duration::from_millis(300);
/// How long the run loop waits for the radio to be tuned and read back.
const TUNE_BOUND: std::time::Duration = std::time::Duration::from_millis(2500);
/// How long `rigctld` is given to answer a change of frequency, its other commands keeping the
/// wait the station opens it with (ADR-0129 §20). Hamlib answers `F` only once the rig has taken
/// it: through rigctld at 127.0.0.1:4532, KK4ODA-1's FTDX10 answered none of 147 scan moves
/// within 500 ms on 2026-12-06, while the dial read a fifth of a second later showed every one
/// taken. Under [`TUNE_BOUND`], so the keying thread's answer still reaches the run loop.
pub const RIGCTLD_TUNE_WAIT: std::time::Duration = std::time::Duration::from_millis(1500);
const _: () = assert!(RIGCTLD_TUNE_WAIT.as_millis() < TUNE_BOUND.as_millis());
/// How often the keying thread, with nothing of the run loop's to do, looks for a background
/// reading to take: the reading waits at most this long, a key not at all.
const READINGS_LOOK: std::time::Duration = std::time::Duration::from_millis(20);
/// How often the keying thread tries again, on its own, a release that failed or that the
/// radio did not take (ADR-0143): a radio left transmitting is the one failure not to leave as
/// it is.
pub const RELEASE_AGAIN: std::time::Duration = std::time::Duration::from_secs(2);
/// How long a radio is given to leave transmit after a release before it is asked whether it
/// did (ADR-0143): one just out of transmit can miss a question asked at once (an FTDX10, 5 ms
/// after its release, ADR-0129 §13).
pub const RELEASE_SETTLE: std::time::Duration = std::time::Duration::from_millis(50);
/// The releases sent, a settle apart, before a radio that still says it is transmitting is
/// reported and the release goes every [`RELEASE_AGAIN`] instead (ADR-0143).
pub const RELEASE_TRIES: u32 = 3;

/// A release being checked on the keying thread (ADR-0143). A Kenwood and a Yaesu answer
/// nothing to their release (`RX;`, `TX0;`), so a command lost on the way — RF in the CAT
/// cable garbles it — left the radio transmitting while the station believed it released
/// (KK4ODA-2's TS-480 at 200 W, 2026-11-28: 8 of 51 releases). The radio is asked, the
/// release sent again while it says it is transmitting or gives no answer, [`RELEASE_TRIES`]
/// in all a settle apart, then every [`RELEASE_AGAIN`] while it still says so. Sans clock:
/// the keying thread hands it the time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReleaseCheck {
    /// When the first release was sent.
    first: std::time::Instant,
    /// When to ask next.
    next: std::time::Instant,
    /// The releases sent so far.
    sent: u32,
    /// The releases to send a settle apart: [`RELEASE_TRIES`], or one for a radio that has
    /// not yet answered the question in this run.
    tries: u32,
    /// Whether the radio has said it was transmitting since the first.
    said_transmitting: bool,
    /// Whether it was reported still transmitting after the tries.
    stuck: bool,
}

/// What a [`ReleaseCheck`] says to do with the radio's answer.
#[derive(Debug, Clone, PartialEq)]
pub enum ReleaseStep {
    /// The release took, or the radio never said otherwise: the check is over. With a note
    /// for the log when it took only when sent again.
    Done(Option<String>),
    /// Send the release again; ask after [`ReleaseCheck::due`]. With a note for the log the
    /// first time the radio is reported still transmitting.
    Again(Option<String>),
}

impl ReleaseCheck {
    /// A release just sent at `now`; `answers` says whether the radio has answered the
    /// question in this run, so that one that never does costs one question a release.
    #[must_use]
    pub fn new(now: std::time::Instant, answers: bool) -> Self {
        Self {
            first: now,
            next: now + RELEASE_SETTLE,
            sent: 1,
            tries: if answers { RELEASE_TRIES } else { 1 },
            said_transmitting: false,
            stuck: false,
        }
    }

    /// When the radio is to be asked.
    #[must_use]
    pub fn due(&self) -> std::time::Instant {
        self.next
    }

    /// Whether it was reported still transmitting and the release goes every
    /// [`RELEASE_AGAIN`].
    #[must_use]
    pub fn stuck(&self) -> bool {
        self.stuck
    }

    /// The radio's answer, asked at `now`: whether it is transmitting, or `None` for no
    /// answer. `release` names the command, for the notes.
    pub fn answer(
        &mut self,
        now: std::time::Instant,
        transmitting: Option<bool>,
        release: &str,
    ) -> ReleaseStep {
        let after = now.saturating_duration_since(self.first).as_secs_f64();
        if transmitting == Some(false) {
            let note = (self.sent > 1).then(|| {
                if self.stuck {
                    format!(
                        "the radio left transmit at last, {after:.0} s after it was released, \
                         at the {} release ({release})",
                        ordinal(self.sent)
                    )
                } else {
                    format!(
                        "the radio was still transmitting after the release ({release}), and \
                         left transmit when it was sent again ({} sent): RF in the CAT cable \
                         garbles a command",
                        self.sent
                    )
                }
            });
            return ReleaseStep::Done(note);
        }
        self.said_transmitting |= transmitting == Some(true);
        if transmitting.is_some() {
            // it answers: it gets every try, whatever was known of it before
            self.tries = RELEASE_TRIES;
        }
        if self.sent < self.tries {
            self.sent += 1;
            self.next = now + RELEASE_SETTLE;
            return ReleaseStep::Again(None);
        }
        if !self.said_transmitting {
            // no answer to any of them: nothing is known, as before the check
            return ReleaseStep::Done(None);
        }
        self.sent += 1;
        self.next = now + RELEASE_AGAIN;
        let note = (!self.stuck).then(|| {
            format!(
                "the radio still says it is transmitting after {} releases ({release}): the \
                 release goes again every {:.0} s until it receives. RF in the CAT cable, a PTT \
                 line or VOX can hold a radio in transmit",
                self.sent - 1,
                RELEASE_AGAIN.as_secs_f64()
            )
        });
        self.stuck = true;
        ReleaseStep::Again(note)
    }
}

/// `2nd`, `3rd`, `11th`: a count in words for the log.
fn ordinal(n: u32) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

#[derive(Clone, Copy)]
enum Request {
    Key,
    Unkey,
    Read,
    Tune(u64),
}

enum Reply {
    Done(Result<(), PttError>),
    Read(Option<u64>),
}

/// A keying interface on a thread of its own, the run loop waiting for each answer no longer
/// than a bound: [`KEY_BOUND`] to key or release, [`READ_BOUND`] for the dial (the last reading
/// after that), [`TUNE_BOUND`] to tune.
///
/// The CAT port is a USB serial device on the radio's own cable, and on 2026-10-10 a pass of
/// KK4ODA-1's run loop took 17.5 s during broadband RFI on 80 m — the receiver was cheap on the
/// same audio, and the station keyed the moment the pass ended. Called on the loop, an
/// interface that stops answering stops the modem: no audio is read, 15 s of it is dropped, and
/// no frame is heard. Here it costs a key that is refused (the burst goes later) or a dial
/// reading a few seconds old. A release is always queued, whatever is stuck before it: the key
/// comes up as soon as the port answers again.
///
/// Background readings — the S-meter, the dial and the settings a recording keeps — go on a
/// queue of their own that the thread serves only when the run loop has asked for nothing:
/// a key never waits behind a reading still queued, only behind one already on the wire (one
/// CAT round trip). None is taken while the radio is keyed. The run loop never waits for one.
#[allow(
    clippy::struct_excessive_bools,
    reason = "what the interface can do, each its own, and whether a reading is out"
)]
pub struct ThreadedPtt {
    /// What the interface says it is, kept current by the keying thread: a Kenwood says which
    /// radio and command once it has answered.
    describe: std::sync::Arc<std::sync::Mutex<String>>,
    can_tune: bool,
    reads_meter: bool,
    reads_transmit: bool,
    reads_power: bool,
    /// What the backend had to say for the log, gathered by the keying thread (ADR-0143).
    notes: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    /// Why the radio is still transmitting after its release, while it is (ADR-0143).
    stuck_transmitting: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    reads_mode: bool,
    requests: std::sync::mpsc::Sender<Request>,
    replies: std::sync::mpsc::Receiver<Reply>,
    /// Requests sent whose replies have not been taken.
    pending: usize,
    /// The last dial reading the worker returned.
    dial: Option<u64>,
    /// What the port is doing wrong, while it is.
    stuck: Option<String>,
    /// Background readings asked for, and their answers.
    questions: std::sync::mpsc::Sender<Asked>,
    answers: std::sync::mpsc::Receiver<Readings>,
    /// Whether a background reading is out: one at a time, so they never pile up.
    asking: bool,
}

impl std::fmt::Debug for ThreadedPtt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ThreadedPtt")
            .field("describe", &self.describe)
            .field("pending", &self.pending)
            .finish_non_exhaustive()
    }
}

/// The keying thread's side: the backend, and what it has to do between the run loop's requests.
struct Keyer<P: Ptt> {
    inner: P,
    /// Whether the radio is keyed, or may be: no background reading is taken then.
    keyed: bool,
    /// A release that failed, tried again every [`RELEASE_AGAIN`] while the run loop asks for
    /// nothing: when next, and how many tries so far.
    owed: Option<(std::time::Instant, u32)>,
    /// A release that went out, the radio asked whether it took (ADR-0143).
    check: Option<ReleaseCheck>,
    /// Whether the radio has answered the question in this run.
    answers: bool,
    said: std::sync::Arc<std::sync::Mutex<String>>,
    noted: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    held: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    /// The release's command, for the notes.
    release_said: String,
}

impl<P: Ptt> Keyer<P> {
    /// A request of the run loop's, carried out.
    fn serve(&mut self, request: Request) -> Reply {
        let reply = match request {
            Request::Key => {
                let done = self.inner.key();
                self.keyed = self.keyed || done.is_ok();
                if done.is_ok() {
                    // keyed again: this transmission's own release follows
                    self.owed = None;
                    self.check = None;
                    ThreadedPtt::hold(&self.held, None);
                }
                Reply::Done(done)
            }
            Request::Unkey => {
                let done = self.inner.unkey();
                // a release that failed may have left the radio keyed: it is tried again on
                // this thread until one takes; one that went out is checked, when the radio can
                // be asked (ADR-0143)
                self.keyed = done.is_err();
                let now = std::time::Instant::now();
                self.owed = self.keyed.then(|| (now + RELEASE_AGAIN, 1));
                self.check = (done.is_ok() && self.inner.reads_transmit())
                    .then(|| ReleaseCheck::new(now, self.answers));
                Reply::Done(done)
            }
            Request::Read => Reply::Read(self.inner.frequency_hz()),
            Request::Tune(hz) => Reply::Done(self.inner.set_frequency_hz(hz)),
        };
        self.tell();
        reply
    }

    /// A release owed or being checked, when one is due: whether there was one.
    fn release_step(&mut self) -> bool {
        let now = std::time::Instant::now();
        if let Some((due, tries)) = self.owed {
            if now >= due {
                self.owed = ThreadedPtt::release_again(&mut self.inner, tries, &self.noted);
                self.keyed = self.owed.is_some();
                self.tell();
                return true;
            }
        }
        if let Some(mut watch) = self.check {
            if now >= watch.due() {
                let on_air = self.inner.radio_transmitting();
                self.answers |= on_air.is_some();
                self.check = ThreadedPtt::checked(
                    &mut self.inner,
                    &mut watch,
                    on_air,
                    &self.release_said,
                    &self.noted,
                    &self.held,
                );
                // a radio still transmitting is read for nothing else
                self.keyed = self.check.is_some_and(|c| c.stuck());
                self.tell();
                return true;
            }
        }
        false
    }

    /// A background reading, or none while the radio is keyed.
    fn read(&mut self, question: Asked) -> Readings {
        let readings = if self.keyed {
            Readings::none()
        } else {
            Readings::take(&mut self.inner, question)
        };
        self.answers |= readings.transmitting.is_some();
        self.tell();
        readings
    }

    fn tell(&mut self) {
        ThreadedPtt::tell(&self.said, &self.noted, &mut self.inner);
    }
}

impl ThreadedPtt {
    /// Move `inner` to a thread of its own.
    #[must_use]
    pub fn spawn<P: Ptt + 'static>(inner: P) -> Self {
        use std::sync::mpsc::{RecvTimeoutError, TryRecvError};

        let describe = std::sync::Arc::new(std::sync::Mutex::new(inner.describe()));
        let said = std::sync::Arc::clone(&describe);
        let can_tune = inner.can_tune();
        let reads_meter = inner.reads_meter();
        let reads_transmit = inner.reads_transmit();
        let reads_power = inner.reads_power();
        let notes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let noted = std::sync::Arc::clone(&notes);
        let stuck_transmitting = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
        let held = std::sync::Arc::clone(&stuck_transmitting);
        let release_said = inner.release_command();
        let reads_mode = inner.reads_mode();
        let (requests, work) = std::sync::mpsc::channel::<Request>();
        let (answer, replies) = std::sync::mpsc::channel::<Reply>();
        let (questions, asked) = std::sync::mpsc::channel::<Asked>();
        let (answered, answers) = std::sync::mpsc::channel::<Readings>();
        let mut keyer = Keyer {
            inner,
            keyed: false,
            owed: None,
            check: None,
            answers: false,
            said,
            noted,
            held,
            release_said,
        };
        let spawned = std::thread::Builder::new()
            .name("keying".into())
            .spawn(move || {
                loop {
                    // the run loop's requests first; then a release owed or being checked;
                    // a background reading only when there is none, and none while keyed —
                    // the meter reads the transmitter then, and a release must not wait behind
                    // a question
                    let request = match work.try_recv() {
                        Ok(request) => request,
                        Err(TryRecvError::Disconnected) => break,
                        Err(TryRecvError::Empty) => {
                            if keyer.release_step() {
                                continue;
                            }
                            if let Ok(question) = asked.try_recv() {
                                if answered.send(keyer.read(question)).is_err() {
                                    break;
                                }
                                continue;
                            }
                            match work.recv_timeout(READINGS_LOOK) {
                                Ok(request) => request,
                                Err(RecvTimeoutError::Timeout) => continue,
                                Err(RecvTimeoutError::Disconnected) => break,
                            }
                        }
                    };
                    if answer.send(keyer.serve(request)).is_err() {
                        break;
                    }
                }
            });
        let stuck = spawned
            .err()
            .map(|e| format!("cannot start the keying thread: {e}"));
        Self {
            describe,
            can_tune,
            reads_meter,
            reads_transmit,
            reads_power,
            notes,
            stuck_transmitting,
            reads_mode,
            requests,
            replies,
            pending: 0,
            dial: None,
            stuck,
            questions,
            answers,
            asking: false,
        }
    }

    /// Keep `said` to what `inner` says it is now, and `noted` to what it had to say.
    fn tell<P: Ptt>(
        said: &std::sync::Mutex<String>,
        noted: &std::sync::Mutex<Vec<String>>,
        inner: &mut P,
    ) {
        let now = inner.describe();
        let mut shown = said
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *shown != now {
            *shown = now;
        }
        drop(shown);
        let notes = inner.take_notes();
        if !notes.is_empty() {
            noted
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .extend(notes);
        }
    }

    /// The radio's answer to a release check: the check that goes on, if any, the release sent
    /// again when it says so, and what it said for the log and the station's status.
    fn checked<P: Ptt>(
        inner: &mut P,
        watch: &mut ReleaseCheck,
        on_air: Option<bool>,
        release: &str,
        noted: &std::sync::Mutex<Vec<String>>,
        held: &std::sync::Mutex<Option<String>>,
    ) -> Option<ReleaseCheck> {
        let note = |text: String| {
            noted
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(text);
        };
        match watch.answer(std::time::Instant::now(), on_air, release) {
            ReleaseStep::Done(said) => {
                if let Some(text) = said {
                    note(text);
                }
                Self::hold(held, None);
                None
            }
            ReleaseStep::Again(said) => {
                if let Some(text) = said {
                    note(text.clone());
                    Self::hold(held, Some(text));
                }
                // a release that could not even be sent is the port failing: tried again all
                // the same, as a failed one is
                let _ = inner.unkey();
                Some(*watch)
            }
        }
    }

    /// Say, or stop saying, that the radio is still transmitting after its release.
    fn hold(held: &std::sync::Mutex<Option<String>>, why: Option<String>) {
        *held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = why;
    }

    /// Try again a release that failed `tries` times: `None` once it takes, said in the log;
    /// else when to try next.
    fn release_again<P: Ptt>(
        inner: &mut P,
        tries: u32,
        noted: &std::sync::Mutex<Vec<String>>,
    ) -> Option<(std::time::Instant, u32)> {
        if inner.unkey().is_err() {
            return Some((std::time::Instant::now() + RELEASE_AGAIN, tries + 1));
        }
        noted
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(format!(
                "the radio released at last, at the keying thread's try {} after the release \
                 failed, {:.0} s later",
                tries + 1,
                RELEASE_AGAIN.as_secs_f64() * f64::from(tries)
            ));
        None
    }

    /// Take a reply that has arrived; the dial from a late reading is kept.
    fn take(&mut self, reply: Reply) -> Reply {
        self.pending = self.pending.saturating_sub(1);
        if self.pending == 0 {
            self.stuck = None;
        }
        if let Reply::Read(Some(hz)) = reply {
            self.dial = Some(hz);
        }
        reply
    }

    /// Take the replies to requests that outlived their bound.
    fn drain(&mut self) {
        while self.pending > 0 {
            match self.replies.try_recv() {
                Ok(reply) => {
                    let _ = self.take(reply);
                }
                Err(_) => break,
            }
        }
    }

    /// Send `request` and wait for its reply up to `bound`. `None` when the reply did not come,
    /// or the port is still busy with an earlier request (then nothing is sent, unless `always`).
    fn exchange(
        &mut self,
        request: Request,
        bound: std::time::Duration,
        always: bool,
    ) -> Option<Reply> {
        self.drain();
        if self.pending > 0 && !always {
            return None;
        }
        if self.requests.send(request).is_err() {
            self.stuck = Some("the keying thread has stopped".into());
            return None;
        }
        self.pending += 1;
        // replies come in order: everything still owed before this one is taken first
        let deadline = std::time::Instant::now() + bound;
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            let Ok(reply) = self.replies.recv_timeout(left) else {
                self.stuck = Some(format!(
                    "{} has not answered for {:.1} s",
                    self.describe(),
                    bound.as_secs_f64()
                ));
                return None;
            };
            let last = self.pending == 1;
            let reply = self.take(reply);
            if last {
                return Some(reply);
            }
        }
    }

    fn done(reply: Option<Reply>, what: &str, stuck: Option<&String>) -> Result<(), PttError> {
        match reply {
            Some(Reply::Done(result)) => result,
            Some(Reply::Read(_)) => Ok(()),
            None => Err(PttError::Backend(stuck.cloned().unwrap_or_else(|| {
                format!("the radio did not answer the {what} in time")
            }))),
        }
    }
}

impl Ptt for ThreadedPtt {
    fn key(&mut self) -> Result<(), PttError> {
        let reply = crate::waits::timed(crate::waits::Wait::Radio, || {
            self.exchange(Request::Key, KEY_BOUND, false)
        });
        Self::done(reply, "keying command", self.stuck.as_ref())
    }

    fn unkey(&mut self) -> Result<(), PttError> {
        // queued whatever is stuck before it: the key must come up when the port answers
        let reply = crate::waits::timed(crate::waits::Wait::Radio, || {
            self.exchange(Request::Unkey, KEY_BOUND, true)
        });
        Self::done(reply, "release", self.stuck.as_ref())
    }

    fn describe(&self) -> String {
        self.describe
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn frequency_hz(&mut self) -> Option<u64> {
        let reply = crate::waits::timed(crate::waits::Wait::Radio, || {
            self.exchange(Request::Read, READ_BOUND, false)
        });
        match reply {
            Some(Reply::Read(hz)) => hz,
            _ => self.dial,
        }
    }

    fn fault(&self) -> Option<String> {
        self.stuck.clone()
    }

    fn can_tune(&self) -> bool {
        self.can_tune
    }

    fn set_frequency_hz(&mut self, hz: u64) -> Result<(), PttError> {
        let reply = crate::waits::timed(crate::waits::Wait::Radio, || {
            self.exchange(Request::Tune(hz), TUNE_BOUND, false)
        });
        Self::done(reply, "tuning command", self.stuck.as_ref())
    }

    fn reads_meter(&self) -> bool {
        self.reads_meter
    }

    // asked only in the background: the run loop never waits for the answer
    fn reads_transmit(&self) -> bool {
        self.reads_transmit
    }

    // asked only in the background, as the transmit state is
    fn reads_power(&self) -> bool {
        self.reads_power
    }

    fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(
            &mut *self
                .notes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    fn stuck_transmitting(&self) -> Option<String> {
        self.stuck_transmitting
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    // read and set only in the background, as the transmit state is
    fn reads_mode(&self) -> bool {
        self.reads_mode
    }

    fn request_readings(&mut self, asked: Asked) {
        if !self.asking && asked.any() && self.questions.send(asked).is_ok() {
            self.asking = true;
        }
    }

    fn take_readings(&mut self) -> Vec<Readings> {
        let came: Vec<Readings> = self.answers.try_iter().collect();
        if !came.is_empty() {
            self.asking = false;
        }
        if let Some(hz) = came.iter().rev().find_map(|r| r.dial_hz) {
            self.dial = Some(hz);
        }
        came
    }
}

/// No keying at all: for VOX, for a receive-only station, and for tests.
#[derive(Debug, Default, Clone, Copy)]
pub struct NullPtt {
    /// Whether `key` was the last thing called.
    pub keyed: bool,
}

impl Ptt for NullPtt {
    fn key(&mut self) -> Result<(), PttError> {
        self.keyed = true;
        Ok(())
    }

    fn unkey(&mut self) -> Result<(), PttError> {
        self.keyed = false;
        Ok(())
    }

    fn describe(&self) -> String {
        "none (vox or receive only)".to_owned()
    }
}

/// The host program keys the radio (ADR-0025): VARA's way with `VarAC` and similar programs,
/// which own the radio's CAT port and key it on the `PTT ON` the host interface sends when
/// this station keys. Nothing is opened here; the key's state is the station's own record.
#[derive(Debug, Default, Clone, Copy)]
pub struct HostKeyed {
    /// Whether `key` was the last thing called.
    pub keyed: bool,
}

impl Ptt for HostKeyed {
    fn key(&mut self) -> Result<(), PttError> {
        self.keyed = true;
        Ok(())
    }

    fn unkey(&mut self) -> Result<(), PttError> {
        self.keyed = false;
        Ok(())
    }

    fn describe(&self) -> String {
        "the host program (it keys the radio on PTT ON)".to_owned()
    }
}

/// A keying interface that could not be opened, kept so the daemon can start anyway.
///
/// Refusing to start over a serial port that is not there traps the operator: the Setup
/// screen that names the port is served by this very daemon, so the one comfortable way
/// to correct the setting is behind the thing the setting stops. The daemon therefore
/// starts with this instead, and the panel comes up with the reason on it.
///
/// Nothing reaches the air. `key` fails with the original reason, and the station copies
/// no audio to the sound card until keying has succeeded, so a faulted station is deaf
/// to nothing and mute to everything.
#[derive(Debug, Clone)]
pub struct BrokenPtt {
    reason: String,
}

impl BrokenPtt {
    /// A faulted interface that will explain itself every time it is asked.
    #[must_use]
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }
}

impl Ptt for BrokenPtt {
    fn key(&mut self) -> Result<(), PttError> {
        Err(PttError::Backend(self.reason.clone()))
    }

    /// Releasing something that was never keyed is not a failure, and must not be one:
    /// the run loop unkeys on paths where an error would be noise about nothing.
    fn unkey(&mut self) -> Result<(), PttError> {
        Ok(())
    }

    fn describe(&self) -> String {
        format!("unavailable — {}", self.reason)
    }

    fn fault(&self) -> Option<String> {
        Some(self.reason.clone())
    }
}

/// Keying through `rigctld`, Hamlib's rig-control daemon, over TCP.
///
/// The protocol is a line at a time: `T 1` to key, `T 0` to release, and a reply of
/// `RPRT <code>` where zero means it worked. Using the daemon rather than linking Hamlib
/// keeps this crate free of a C dependency and lets the operator point at a rig control
/// program they already have running and already trust with their radio.
#[derive(Debug)]
pub struct RigctldPtt {
    address: String,
    timeout: std::time::Duration,
    /// How long a change of frequency is waited for: [`RIGCTLD_TUNE_WAIT`], or `timeout` when
    /// that is longer.
    tune_wait: std::time::Duration,
    stream: Option<std::net::TcpStream>,
    /// The rig refused `PKTUSB`: its plain sideband is its mode.
    no_data_mode: bool,
}

impl RigctldPtt {
    /// Point at a running `rigctld`, conventionally `127.0.0.1:4532`. `timeout` bounds each
    /// exchange but a change of frequency, which waits [`RIGCTLD_TUNE_WAIT`] at least.
    #[must_use]
    pub fn new(address: &str, timeout: std::time::Duration) -> Self {
        Self {
            address: address.to_owned(),
            timeout,
            tune_wait: timeout.max(RIGCTLD_TUNE_WAIT),
            stream: None,
            no_data_mode: false,
        }
    }

    fn connect(&mut self) -> Result<&mut std::net::TcpStream, PttError> {
        if self.stream.is_none() {
            let address: std::net::SocketAddr = self
                .address
                .parse()
                .map_err(|e| PttError::Backend(format!("bad address {}: {e}", self.address)))?;
            let stream =
                std::net::TcpStream::connect_timeout(&address, self.timeout).map_err(|e| {
                    PttError::Backend(format!(
                        "cannot reach rigctld at {} ({e}). Is it running, and is [ptt] address \
                         the address it listens on?",
                        self.address
                    ))
                })?;
            stream
                .set_read_timeout(Some(self.timeout))
                .and_then(|()| stream.set_write_timeout(Some(self.timeout)))
                .map_err(|e| PttError::Backend(format!("timeouts: {e}")))?;
            self.stream = Some(stream);
        }
        Ok(self.stream.as_mut().expect("just connected"))
    }

    /// Ask a question and take the one-line answer, or nothing.
    fn query(&mut self, line: &str) -> Option<String> {
        self.query_lines(line, 1)?.pop()
    }

    /// Ask a question and take its answer of `lines` lines, or nothing: `m` answers the mode
    /// and the passband, a line each, and a line left unread would be the next question's
    /// answer.
    fn query_lines(&mut self, line: &str, lines: usize) -> Option<Vec<String>> {
        use std::io::{BufRead, BufReader, Write};

        let result = (|| -> Result<Vec<String>, PttError> {
            let stream = self.connect()?;
            stream
                .write_all(line.as_bytes())
                .map_err(|e| PttError::Backend(format!("write: {e}")))?;
            let mut reader = BufReader::new(
                stream
                    .try_clone()
                    .map_err(|e| PttError::Backend(format!("clone: {e}")))?,
            );
            let mut answer = Vec::with_capacity(lines);
            for _ in 0..lines {
                let mut reply = String::new();
                reader
                    .read_line(&mut reply)
                    .map_err(|e| PttError::Backend(format!("read: {e}")))?;
                if reply.trim().starts_with("RPRT") {
                    return Err(PttError::Backend(format!("rigctld said {}", reply.trim())));
                }
                answer.push(reply);
            }
            Ok(answer)
        })();
        if result.is_err() {
            self.stream = None;
        }
        result.ok()
    }

    fn command(&mut self, line: &str) -> Result<(), PttError> {
        self.command_within(line, self.timeout)
    }

    /// Send a command and take its `RPRT`, waiting up to `wait` for it. The connection's own
    /// wait is put back after, so only this answer is given longer.
    fn command_within(&mut self, line: &str, wait: std::time::Duration) -> Result<(), PttError> {
        use std::io::{BufRead, BufReader, Write};

        let timeout = self.timeout;
        let result = (|| -> Result<(), PttError> {
            let stream = self.connect()?;
            stream
                .write_all(line.as_bytes())
                .map_err(|e| PttError::Backend(format!("write: {e}")))?;
            let longer = wait != timeout;
            if longer {
                stream
                    .set_read_timeout(Some(wait))
                    .map_err(|e| PttError::Backend(format!("timeouts: {e}")))?;
            }
            let mut reply = String::new();
            let mut reader = BufReader::new(
                stream
                    .try_clone()
                    .map_err(|e| PttError::Backend(format!("clone: {e}")))?,
            );
            reader
                .read_line(&mut reply)
                .map_err(|e| PttError::Backend(format!("read: {e}")))?;
            if longer {
                stream
                    .set_read_timeout(Some(timeout))
                    .map_err(|e| PttError::Backend(format!("timeouts: {e}")))?;
            }
            // `RPRT 0` is success; a soft error is the rig or the daemon answering no, the rest
            // the exchange failing on the way (a timeout, the bus)
            match reply.trim().strip_prefix("RPRT ") {
                Some("0") => Ok(()),
                Some(code) if hamlib_refusal(code) => {
                    Err(PttError::Refused(format!("rigctld returned {code}")))
                }
                Some(code) => Err(PttError::Backend(format!("rigctld returned {code}"))),
                None => Err(PttError::Backend(format!(
                    "unexpected reply {:?}",
                    reply.trim()
                ))),
            }
        })();
        if result.is_err() {
            self.stream = None; // drop it so the next attempt reconnects
        }
        result
    }
}

/// Hamlib's error codes that say the rig, or `rigctld`, answered and refused what was asked:
/// `RIG_IS_SOFT_ERRCODE` in Hamlib's `rig.h` — invalid parameter (1), not implemented (4),
/// rejected by the rig (9), not available (11), VFO not targetable (12), invalid VFO (16), out
/// of the function's domain (17), deprecated (18), security (19), rig not powered on (20) — less
/// `RIG_ETRUNC` (10), a command performed with its argument truncated. The rest, a timeout (5),
/// an I/O or bus error, a protocol error, are the exchange failing: they say nothing of the
/// request. `rigctld` answers `RPRT` and the code negated.
fn hamlib_refusal(code: &str) -> bool {
    code.trim()
        .parse::<i32>()
        .is_ok_and(|code| matches!(code.unsigned_abs(), 1 | 4 | 9 | 11 | 12 | 16..=20))
}

impl Ptt for RigctldPtt {
    fn key(&mut self) -> Result<(), PttError> {
        self.command("T 1\n")
    }

    fn unkey(&mut self) -> Result<(), PttError> {
        self.command("T 0\n")
    }

    fn describe(&self) -> String {
        format!("rigctld at {}", self.address)
    }

    fn frequency_hz(&mut self) -> Option<u64> {
        // `f` is get_freq: one line holding the frequency in hertz, or `RPRT <n>` when the
        // rig cannot say. Best effort: a recording without a frequency is still a recording.
        self.query("f\n").and_then(|line| line.trim().parse().ok())
    }

    fn can_tune(&self) -> bool {
        true
    }

    fn set_frequency_hz(&mut self, hz: u64) -> Result<(), PttError> {
        // `F` is set_freq; the daemon answers `RPRT 0` when the rig took it, which can take
        // longer than a key (ADR-0129 §20)
        let wait = self.tune_wait;
        self.command_within(&format!("F {hz}\n"), wait)
    }

    fn s_meter(&mut self) -> Option<SMeter> {
        // `l STRENGTH` is get_level: Hamlib's calibrated signal strength, in dB over S9
        let value: f64 = self.query("l STRENGTH\n")?.trim().parse().ok()?;
        value.is_finite().then_some(SMeter {
            value,
            scale: "Hamlib STRENGTH, dB over S9",
        })
    }

    fn reads_meter(&self) -> bool {
        true
    }

    fn radio_transmitting(&mut self) -> Option<bool> {
        // `t` is get_ptt: `0` receiving, anything else one kind of transmitting or another
        let value: u32 = self.query("t\n")?.trim().parse().ok()?;
        Some(value != 0)
    }

    fn reads_transmit(&self) -> bool {
        true
    }

    fn rig_mode(&mut self) -> Option<RigMode> {
        // `m` is get_mode: Hamlib's name for the mode (`USB`, `PKTUSB`, `LSB`), then the
        // passband in hertz
        let lines = self.query_lines("m\n", 2)?;
        let mut mode = mode_from_name(lines.first()?)?;
        if self.no_data_mode && mode.sideband.is_some() {
            mode.data = None;
        }
        Some(mode)
    }

    fn reads_mode(&self) -> bool {
        true
    }

    fn set_rig_mode(&mut self, want: ModeWant) -> Result<RigMode, PttError> {
        // `M` is set_mode, with a passband of 0: the rig's normal one for the mode
        let name = |data: bool| match (want.sideband, data) {
            (Sideband::Usb, true) => "PKTUSB",
            (Sideband::Usb, false) => "USB",
            (Sideband::Lsb, true) => "PKTLSB",
            (Sideband::Lsb, false) => "LSB",
        };
        if want.data && !self.no_data_mode {
            match self.command(&format!("M {} 0\n", name(true))) {
                Ok(()) => {}
                // a rig whose backend has no data mode refuses it: the plain sideband then
                Err(PttError::Refused(_)) => {
                    self.no_data_mode = true;
                    self.command(&format!("M {} 0\n", name(false)))?;
                }
                Err(e) => return Err(e),
            }
        } else {
            self.command(&format!("M {} 0\n", name(false)))?;
        }
        self.rig_mode().ok_or_else(|| {
            PttError::Backend(format!(
                "rigctld at {} did not say the mode after it was set",
                self.address
            ))
        })
    }
}

/// Keying and tuning through `FLRig`'s XML-RPC server, conventionally at `127.0.0.1:12345`.
///
/// `FLRig` (W1HKJ) holds the radio's CAT port and serves several programs at once — fldigi,
/// WSJT-X, `VarAC` — so a host program can tune the radio through `FLRig` while Aether keys it
/// there and reads the dial, which keeps the rules check working with the host program in
/// charge of the frequency. The methods are `FLRig`'s published ones: `rig.set_ptt` (an int,
/// 1 or 0), `rig.get_vfo` (the dial in hertz, as a string) and `rig.set_vfo` (a double, in
/// hertz). Each call is one HTTP POST on its own connection: `FLRig` answers in milliseconds
/// on the same machine, and a connection that is never kept cannot go stale.
#[derive(Debug)]
pub struct FlrigPtt {
    address: String,
    timeout: std::time::Duration,
    /// The radio's modes, by `FLRig`'s names for them (`rig.get_modes`), once asked.
    modes: Option<Vec<String>>,
}

impl FlrigPtt {
    /// Point at a running `FLRig`'s XML-RPC server.
    #[must_use]
    pub fn new(address: &str, timeout: std::time::Duration) -> Self {
        Self {
            address: address.to_owned(),
            timeout,
            modes: None,
        }
    }

    /// The radio's modes by `FLRig`'s names, asked once (`rig.get_modes`); empty when it did
    /// not say.
    fn modes(&mut self) -> &[String] {
        if self.modes.is_none() {
            let said = self
                .call_raw("rig.get_modes", None)
                .map(|xml| xml_strings(&xml))
                .unwrap_or_default();
            if said.is_empty() {
                return &[];
            }
            self.modes = Some(said);
        }
        self.modes.as_deref().unwrap_or_default()
    }

    /// The name among the radio's modes that is `sideband`, data or plain, if it has one.
    fn mode_named(&mut self, sideband: Sideband, data: bool) -> Option<String> {
        self.modes()
            .iter()
            .find(|name| {
                mode_from_name(name)
                    .is_some_and(|m| m.sideband == Some(sideband) && m.data == Some(data))
            })
            .cloned()
    }

    /// One XML-RPC call with at most one parameter, given as the inside of its `<value>`;
    /// the text of the value returned, its type tag taken off.
    fn call(&self, method: &str, param: Option<&str>) -> Result<String, PttError> {
        self.call_raw(method, param)
            .map(|reply| xml_value(&reply).unwrap_or_default())
    }

    /// One XML-RPC call, the whole answer: an array's values are [`xml_strings`]'.
    fn call_raw(&self, method: &str, param: Option<&str>) -> Result<String, PttError> {
        use std::io::Write;

        let address: std::net::SocketAddr = self
            .address
            .parse()
            .map_err(|e| PttError::Backend(format!("bad address {}: {e}", self.address)))?;
        let mut stream =
            std::net::TcpStream::connect_timeout(&address, self.timeout).map_err(|e| {
                PttError::Backend(format!(
                    "cannot reach FLRig at {} ({e}). Is it running, and is [ptt] address the \
                     address its XML-RPC server listens on?",
                    self.address
                ))
            })?;
        stream
            .set_read_timeout(Some(self.timeout))
            .and_then(|()| stream.set_write_timeout(Some(self.timeout)))
            .map_err(|e| PttError::Backend(format!("timeouts: {e}")))?;
        let params = param.map_or_else(String::new, |value| {
            format!("<params><param><value>{value}</value></param></params>")
        });
        let body = format!(
            "<?xml version=\"1.0\"?><methodCall><methodName>{method}</methodName>{params}\
             </methodCall>"
        );
        let request = format!(
            "POST /RPC2 HTTP/1.1\r\nHost: {}\r\nContent-Type: text/xml\r\nContent-Length: {}\r\n\
             Connection: close\r\n\r\n{body}",
            self.address,
            body.len()
        );
        stream
            .write_all(request.as_bytes())
            .map_err(|e| PttError::Backend(format!("write: {e}")))?;
        let reply = read_http_body(&mut stream)
            .map_err(|e| PttError::Backend(format!("FLRig's answer to {method}: {e}")))?;
        if reply.contains("<fault>") {
            let said = xml_text(&reply, "string").unwrap_or_else(|| reply.trim().to_owned());
            return Err(PttError::Refused(format!("FLRig refused {method}: {said}")));
        }
        Ok(reply)
    }
}

/// The body of an HTTP response, by its `Content-Length`, or to the end of the connection
/// when it has none.
fn read_http_body(stream: &mut std::net::TcpStream) -> Result<String, String> {
    use std::io::Read;

    let mut raw = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        if let Some(end) = find(&raw, b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&raw[..end]).to_string();
            let status = head.lines().next().unwrap_or_default();
            if status.split_whitespace().nth(1) != Some("200") {
                return Err(format!("HTTP {status}"));
            }
            let length = head.lines().find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.trim()
                    .eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())
                    .flatten()
            });
            let body_start = end + 4;
            while length.is_none_or(|n| raw.len() - body_start < n) {
                match stream.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => raw.extend_from_slice(&chunk[..n]),
                    Err(e) => return Err(e.to_string()),
                }
            }
            let body_end = length.map_or(raw.len(), |n| (body_start + n).min(raw.len()));
            return Ok(String::from_utf8_lossy(&raw[body_start..body_end]).to_string());
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Err("the connection closed before an answer".into()),
            Ok(n) => raw.extend_from_slice(&chunk[..n]),
            Err(e) => return Err(e.to_string()),
        }
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// The text inside the first `<tag>…</tag>`.
fn xml_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = start + xml[start..].find(&close)?;
    Some(xml[start..end].trim().to_owned())
}

/// The strings of an XML-RPC answer's values, in order: an array's (`rig.get_modes`), each
/// `<value>NAME</value>` or `<value><string>NAME</string></value>`.
fn xml_strings(xml: &str) -> Vec<String> {
    xml.split("<value>")
        .skip(1)
        .filter_map(|rest| {
            let rest = rest.strip_prefix("<string>").unwrap_or(rest);
            if rest.starts_with('<') {
                // an array or another type: its own values follow
                return None;
            }
            let text = rest[..rest.find('<')?].trim();
            (!text.is_empty()).then(|| text.to_owned())
        })
        .collect()
}

/// The first `<value>` of an XML-RPC answer, its type tag — `<string>`, `<i4>`, `<int>`,
/// `<double>` — taken off; an untyped value is a string.
fn xml_value(xml: &str) -> Option<String> {
    let value = xml_text(xml, "value")?;
    for tag in ["string", "i4", "int", "double", "boolean"] {
        if let Some(inner) = xml_text(&value, tag) {
            return Some(inner);
        }
    }
    Some(value)
}

impl Ptt for FlrigPtt {
    fn key(&mut self) -> Result<(), PttError> {
        self.call("rig.set_ptt", Some("<i4>1</i4>")).map(|_| ())
    }

    fn unkey(&mut self) -> Result<(), PttError> {
        self.call("rig.set_ptt", Some("<i4>0</i4>")).map(|_| ())
    }

    fn describe(&self) -> String {
        format!("FLRig at {}", self.address)
    }

    fn frequency_hz(&mut self) -> Option<u64> {
        // the dial in hertz, as a string; best effort, as rigctld's is
        let hz: f64 = self.call("rig.get_vfo", None).ok()?.trim().parse().ok()?;
        (hz.is_finite() && hz > 0.0).then(|| hz.round() as u64)
    }

    fn can_tune(&self) -> bool {
        true
    }

    fn set_frequency_hz(&mut self, hz: u64) -> Result<(), PttError> {
        self.call("rig.set_vfo", Some(&format!("<double>{hz}</double>")))
            .map(|_| ())
    }

    fn s_meter(&mut self) -> Option<SMeter> {
        // the radio's meter on FLRig's own 0–100 scale, S9 at 50 and S9 + 60 dB at 100 (its
        // `rig.get_DBM` and `rig.get_Sunits` are drawn from the same number)
        let value: f64 = self
            .call("rig.get_smeter", None)
            .ok()?
            .trim()
            .parse()
            .ok()?;
        value.is_finite().then_some(SMeter {
            value,
            scale: "FLRig 0-100, S9 at 50",
        })
    }

    fn reads_meter(&self) -> bool {
        true
    }

    fn radio_transmitting(&mut self) -> Option<bool> {
        // `rig.get_ptt`: 1 while the radio transmits, whoever keyed it
        let value: f64 = self.call("rig.get_ptt", None).ok()?.trim().parse().ok()?;
        value.is_finite().then_some(value != 0.0)
    }

    fn reads_transmit(&self) -> bool {
        true
    }

    fn rig_mode(&mut self) -> Option<RigMode> {
        // `rig.get_mode`: the radio's own name for its mode, as FLRig lists them
        let name = self.call("rig.get_mode", None).ok()?;
        let mut mode = mode_from_name(&name)?;
        if let Some(sideband) = mode.sideband {
            // a radio whose list has no data variant of the sideband has only the plain one
            if self.mode_named(sideband, true).is_none() {
                mode.data = None;
            }
        }
        Some(mode)
    }

    fn reads_mode(&self) -> bool {
        true
    }

    fn set_rig_mode(&mut self, want: ModeWant) -> Result<RigMode, PttError> {
        let name = want
            .data
            .then(|| self.mode_named(want.sideband, true))
            .flatten()
            .or_else(|| self.mode_named(want.sideband, false))
            .unwrap_or_else(|| want.sideband.name().to_uppercase());
        self.call("rig.set_mode", Some(&format!("<string>{name}</string>")))?;
        self.rig_mode().ok_or_else(|| {
            PttError::Backend(format!(
                "FLRig at {} did not say the mode after it was set",
                self.address
            ))
        })
    }
}

/// `FLRig` for the dial only: VOX keys from audio (ADR-0147).
///
/// Same XML-RPC dial and meter path as [`FlrigPtt`], but `key` / `unkey` are no-ops so Aether
/// never calls `rig.set_ptt` against linbpq's `PTT FLRIG`.
#[derive(Debug)]
pub struct FlrigDialPtt {
    inner: FlrigPtt,
}

impl FlrigDialPtt {
    /// Point at a running `FLRig`'s XML-RPC server.
    #[must_use]
    pub fn new(address: &str, timeout: std::time::Duration) -> Self {
        Self {
            inner: FlrigPtt::new(address, timeout),
        }
    }
}

impl Ptt for FlrigDialPtt {
    fn key(&mut self) -> Result<(), PttError> {
        Ok(())
    }

    fn unkey(&mut self) -> Result<(), PttError> {
        Ok(())
    }

    fn describe(&self) -> String {
        format!("FLRig dial at {} (VOX keys)", self.inner.address)
    }

    fn frequency_hz(&mut self) -> Option<u64> {
        self.inner.frequency_hz()
    }

    fn can_tune(&self) -> bool {
        true
    }

    fn set_frequency_hz(&mut self, hz: u64) -> Result<(), PttError> {
        self.inner.set_frequency_hz(hz)
    }

    fn s_meter(&mut self) -> Option<SMeter> {
        self.inner.s_meter()
    }

    fn reads_meter(&self) -> bool {
        true
    }

    fn radio_transmitting(&mut self) -> Option<bool> {
        self.inner.radio_transmitting()
    }

    fn reads_transmit(&self) -> bool {
        true
    }

    fn rig_mode(&mut self) -> Option<RigMode> {
        self.inner.rig_mode()
    }

    fn reads_mode(&self) -> bool {
        true
    }

    fn set_rig_mode(&mut self, want: ModeWant) -> Result<RigMode, PttError> {
        self.inner.set_rig_mode(want)
    }
}

/// What a watchdog poll found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchdogState {
    /// Not transmitting.
    Idle,
    /// Transmitting, within the limit.
    Keyed,
    /// The limit was exceeded just now and the key was released.
    Tripped,
}

/// A maximum key time, enforced over any backend.
///
/// A trip latches: keying is refused until [`unkey`](Self::unkey) is called. See the module
/// documentation for why that is the safe behaviour rather than an inconvenient one.
#[derive(Debug)]
pub struct PttWatchdog<P: Ptt> {
    inner: P,
    /// Longest a single transmission may last, in seconds.
    pub max_key_s: f64,
    keyed_since: Option<f64>,
    tripped: bool,
    /// How many times the watchdog has fired since the daemon started.
    pub trips: usize,
}

impl<P: Ptt> PttWatchdog<P> {
    /// Wrap a backend with a maximum key time.
    ///
    /// # Panics
    /// If `max_key_s` is not positive. A watchdog that can never fire is not a watchdog, and
    /// a configuration that asks for one is a mistake worth refusing loudly.
    #[must_use]
    pub fn new(inner: P, max_key_s: f64) -> Self {
        assert!(max_key_s > 0.0, "the maximum key time must be positive");
        Self {
            inner,
            max_key_s,
            keyed_since: None,
            tripped: false,
            trips: 0,
        }
    }

    /// Whether the transmitter is keyed.
    #[must_use]
    pub fn is_keyed(&self) -> bool {
        self.keyed_since.is_some()
    }

    /// Whether the watchdog has fired and not yet been cleared.
    #[must_use]
    pub fn is_tripped(&self) -> bool {
        self.tripped
    }

    /// How long the current transmission has been running.
    #[must_use]
    pub fn keyed_for(&self, now: f64) -> f64 {
        self.keyed_since.map_or(0.0, |since| (now - since).max(0.0))
    }

    /// What the backend is.
    pub fn describe(&self) -> String {
        self.inner.describe()
    }

    /// Why the backend cannot key, when it cannot.
    #[must_use]
    pub fn fault(&self) -> Option<String> {
        self.inner.fault()
    }

    /// Whether the backend can tune the radio.
    pub fn can_tune(&self) -> bool {
        self.inner.can_tune()
    }

    /// Key the transmitter.
    ///
    /// Keying while already keyed does not restart the clock — a burst that is transmitted as
    /// several calls is still one transmission as far as the radio is concerned, and letting
    /// each call reset the limit would defeat the whole thing.
    ///
    /// # Errors
    /// If the watchdog has tripped and not been cleared, or the backend refuses.
    pub fn key(&mut self, now: f64) -> Result<(), PttError> {
        if self.tripped {
            return Err(PttError::WatchdogTripped);
        }
        if self.keyed_since.is_some() {
            return Ok(());
        }
        self.inner.key()?;
        self.keyed_since = Some(now);
        Ok(())
    }

    /// Release the transmitter, and clear a trip.
    ///
    /// # Errors
    /// If the backend refuses. The watchdog state is cleared either way: a backend that
    /// cannot be told to stop is a reason to report loudly, not a reason to stay latched into
    /// believing the radio is still ours to key.
    pub fn unkey(&mut self, _now: f64) -> Result<(), PttError> {
        let result = self.inner.unkey();
        self.keyed_since = None;
        self.tripped = false;
        result
    }

    /// Check the clock; release the key if the limit has been passed.
    ///
    /// The run loop calls this every time round, whatever else it is doing.
    ///
    /// # Errors
    /// If the key had to be released and the backend refused.
    pub fn poll(&mut self, now: f64) -> Result<WatchdogState, PttError> {
        let Some(since) = self.keyed_since else {
            return Ok(WatchdogState::Idle);
        };
        if now - since < self.max_key_s {
            return Ok(WatchdogState::Keyed);
        }
        let result = self.inner.unkey();
        self.keyed_since = None;
        self.tripped = true;
        self.trips += 1;
        result.map(|()| WatchdogState::Tripped)
    }

    /// The backend, for a caller that needs to look at it.
    pub fn inner(&self) -> &P {
        &self.inner
    }

    /// The backend, for a caller that needs to ask it something.
    pub fn inner_mut(&mut self) -> &mut P {
        &mut self.inner
    }
}

#[cfg(test)]
mod tests {
    /// A radio that answers at once, or after `hang` while told to.
    struct Slow {
        hang: std::sync::Arc<std::sync::Mutex<std::time::Duration>>,
        keyed: std::sync::Arc<std::sync::atomic::AtomicBool>,
    }

    impl Slow {
        fn wait(&self) {
            let hang = *self.hang.lock().expect("lock");
            std::thread::sleep(hang);
        }
    }

    impl Ptt for Slow {
        fn key(&mut self) -> Result<(), PttError> {
            self.wait();
            self.keyed.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }
        fn unkey(&mut self) -> Result<(), PttError> {
            self.wait();
            self.keyed.store(false, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }
        fn describe(&self) -> String {
            "a slow radio".into()
        }
        fn frequency_hz(&mut self) -> Option<u64> {
            self.wait();
            Some(3_590_000)
        }
        fn can_tune(&self) -> bool {
            true
        }
    }

    #[test]
    fn a_keying_interface_that_stops_answering_does_not_stop_the_loop() {
        // 2026-10-10: a 17.5 s pass during broadband RFI, the CAT port on the radio's USB
        // cable the likely culprit. The loop waits a bound for each answer, goes on with the
        // last dial reading, refuses the key, and queues the release
        let hang = std::sync::Arc::new(std::sync::Mutex::new(std::time::Duration::ZERO));
        let keyed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut ptt = ThreadedPtt::spawn(Slow {
            hang: hang.clone(),
            keyed: keyed.clone(),
        });
        assert_eq!(ptt.frequency_hz(), Some(3_590_000));
        ptt.key().expect("answers at once");
        assert!(keyed.load(std::sync::atomic::Ordering::SeqCst));
        *hang.lock().expect("lock") = std::time::Duration::from_secs(3);
        let began = std::time::Instant::now();
        assert!(
            ptt.unkey().is_err(),
            "the release was not confirmed in time"
        );
        assert_eq!(
            ptt.frequency_hz(),
            Some(3_590_000),
            "the last reading, at once"
        );
        assert!(ptt.key().is_err(), "no key while the port is stuck");
        assert!(ptt.fault().is_some());
        assert!(
            began.elapsed() < std::time::Duration::from_secs(2),
            "the loop waited {:?}",
            began.elapsed()
        );
        // the port answers again: the queued release went through, and keying works
        *hang.lock().expect("lock") = std::time::Duration::ZERO;
        std::thread::sleep(std::time::Duration::from_millis(3500));
        assert!(!keyed.load(std::sync::atomic::Ordering::SeqCst), "released");
        ptt.key().expect("answers again");
        assert!(ptt.fault().is_none());
    }

    use super::*;

    #[test]
    fn cat_commands_are_the_published_ones() {
        // TX1 and only TX1: TX2 is what the radio *reports* when its mic or data jack
        // keyed it, and as a command an FTDX10 ignores it (Hamlib and flrig both send TX1)
        let yaesu = CatProtocol::Yaesu;
        assert_eq!(yaesu.keying(true), b"TX1;");
        assert_eq!(yaesu.keying(false), b"TX0;");
        assert_ne!(
            yaesu.keying(true),
            b"TX2;",
            "a status code is not a command"
        );
        assert_eq!(CatProtocol::Kenwood.keying(true), b"TX;");
        assert_eq!(CatProtocol::Kenwood.keying(false), b"RX;");
        let icom = CatProtocol::Icom { address: 0x94 };
        assert_eq!(
            icom.keying(true),
            [0xFE, 0xFE, 0x94, 0xE0, 0x1C, 0x00, 0x01, 0xFD]
        );
        assert_eq!(
            icom.keying(false),
            [0xFE, 0xFE, 0x94, 0xE0, 0x1C, 0x00, 0x00, 0xFD]
        );
        assert_eq!(icom.frequency_query(), [0xFE, 0xFE, 0x94, 0xE0, 0x03, 0xFD]);
        assert!(!icom.keying_accepted(&[0xFE, 0xFE, 0xE0, 0x94, 0xFA, 0xFD]));
        assert!(icom.keying_accepted(&[0xFE, 0xFE, 0xE0, 0x94, 0xFB, 0xFD]));
    }

    #[test]
    fn a_kenwood_is_keyed_to_transmit_its_data_input_where_its_reference_says_how() {
        // Kenwood's references: TX0 is SEND (the microphone), TX1 DATA SEND (ACC2, the DATA
        // connector or USB), a plain TX is TX0 — on the TS-480 (ID 020), TS-590S (021),
        // TS-990S (022), TS-590SG (023) and TS-890S (024). A TS-480 behind a Digirig keyed
        // with TX; transmitted its silent microphone and tuned nothing (2026-11-21)
        for id in [20, 21, 22, 23, 24] {
            assert_eq!(kenwood_keying(Some(id), CatInput::Data), b"TX1;", "ID {id}");
            assert_eq!(kenwood_keying(Some(id), CatInput::Mic), b"TX0;", "ID {id}");
        }
        assert_eq!(kenwood_radio(20), Some("TS-480"));
        assert_eq!(kenwood_radio(23), Some("TS-590SG"));
        // a TS-2000's TX1 transmits on the sub-receiver's band, an Elecraft's TX takes no
        // parameter (it answers ID017), and a radio that has not said what it is may be either
        for id in [Some(17), Some(19), Some(42), None] {
            for input in [CatInput::Data, CatInput::Mic] {
                assert_eq!(kenwood_keying(id, input), b"TX;", "{id:?} {input:?}");
            }
        }
        assert_eq!(kenwood_radio(19), Some("TS-2000"));
        assert_eq!(kenwood_radio(17), Some("Elecraft"));
        assert_eq!(kenwood_radio(42), None);
        // the release is the same on every one of them
        assert_eq!(CatProtocol::Kenwood.keying(false), b"RX;");
    }

    #[test]
    fn a_kenwood_is_asked_what_it_is() {
        let kenwood = CatProtocol::Kenwood;
        assert_eq!(kenwood.identity_query().as_deref(), Some(&b"ID;"[..]));
        assert_eq!(kenwood.parse_identity(b"ID020;"), Some(20));
        assert_eq!(kenwood.parse_identity(b"ID017;"), Some(17));
        // a radio in auto-information mode may say something else first
        assert_eq!(kenwood.parse_identity(b"FA00007101000;ID023;"), Some(23));
        assert!(kenwood.reply_complete(b"ID;", b"ID020;"));
        assert!(!kenwood.reply_complete(b"ID;", b"ID02"), "still arriving");
        assert_eq!(kenwood.parse_identity(b"?;"), None);
        assert_eq!(kenwood.parse_identity(b"ID02"), None, "no terminator yet");
        assert_eq!(kenwood.parse_identity(b"IDxyz;"), None);
        // what keys a Yaesu or an Icom does not depend on the model
        assert_eq!(CatProtocol::Yaesu.identity_query(), None);
        assert_eq!(CatProtocol::Icom { address: 0x94 }.identity_query(), None);
        assert_eq!(CatProtocol::Yaesu.parse_identity(b"ID0761;"), None);
    }

    #[test]
    fn a_kenwood_says_what_keys_it() {
        let said = |identity, input| describe_kenwood(identity, input);
        assert_eq!(
            said(Identity::Known(20), CatInput::Data),
            "TS-480, keyed with TX1; (DATA SEND: the data input)"
        );
        assert_eq!(
            said(Identity::Known(24), CatInput::Mic),
            "TS-890S, keyed with TX0; (SEND: the microphone)"
        );
        assert_eq!(
            said(Identity::Known(19), CatInput::Data),
            "TS-2000, keyed with TX;"
        );
        assert_eq!(
            said(Identity::Known(42), CatInput::Data),
            "radio ID 042, keyed with TX;"
        );
        assert_eq!(
            said(Identity::Silent(1), CatInput::Data),
            "no answer from the radio, keyed with TX; (SEND: the microphone, on most Kenwoods)"
        );
        assert_eq!(
            said(Identity::Unsaid, CatInput::Data),
            "the radio does not say what it is, keyed with TX;"
        );
    }

    #[test]
    fn a_kenwood_error_ends_the_wait_for_its_answer() {
        // Kenwood's references: `?;` a command it could not read, `E;` a garbled one, `O;` one
        // it could not finish. Each is the whole answer: waiting on costs the port a second
        let kenwood = CatProtocol::Kenwood;
        for error in [&b"?;"[..], b"E;", b"O;"] {
            assert!(kenwood.reply_complete(b"FA;", error), "{error:?}");
        }
        assert!(kenwood.reply_complete(b"FA;", b"IF00007101000;E;"));
        // a letter that ends an answer is not an error, nor is one still arriving
        assert!(!kenwood.reply_complete(b"ID;", b"XE;"));
        assert!(!kenwood.reply_complete(b"ID;", b"E"));
        // a Yaesu's only error is `?;`
        let yaesu = CatProtocol::Yaesu;
        assert!(yaesu.reply_complete(b"FA;", b"?;"));
        assert!(!yaesu.reply_complete(b"FA;", b"E;"));
    }

    #[test]
    fn a_kenwood_at_4800_baud_takes_two_stop_bits() {
        // the TS-480's reference: "4800 bps must be configured as 2 stop bits"
        use serialport::StopBits;
        assert_eq!(CatProtocol::Kenwood.stop_bits(4800), StopBits::Two);
        for baud in [9600, 19_200, 38_400, 57_600, 115_200] {
            assert_eq!(CatProtocol::Kenwood.stop_bits(baud), StopBits::One);
        }
        assert_eq!(CatProtocol::Yaesu.stop_bits(4800), StopBits::One);
        assert_eq!(
            CatProtocol::Icom { address: 0x94 }.stop_bits(4800),
            StopBits::One
        );
    }

    #[test]
    fn the_tuning_command_is_the_published_one_in_each_dialect() {
        let yaesu = CatProtocol::Yaesu;
        assert_eq!(yaesu.frequency_set(14_107_000), b"FA014107000;");
        assert_eq!(
            CatProtocol::Kenwood.frequency_set(7_101_000),
            b"FA00007101000;"
        );
        let icom = CatProtocol::Icom { address: 0x94 };
        let command = icom.frequency_set(14_107_000);
        assert_eq!(
            command,
            [
                0xFE, 0xFE, 0x94, 0xE0, 0x05, 0x00, 0x70, 0x10, 0x14, 0x00, 0xFD
            ]
        );
        // the same five bytes read back as the frequency: one layout both ways
        let mut answer = vec![0xFE, 0xFE, 0xE0, 0x94, 0x03];
        answer.extend_from_slice(&command[5..10]);
        answer.push(0xFD);
        assert_eq!(icom.parse_frequency(&answer), Some(14_107_000));
    }

    #[test]
    fn a_frequency_answer_is_read_in_each_dialect() {
        let yaesu = CatProtocol::Yaesu;
        assert_eq!(yaesu.parse_frequency(b"FA014107000;"), Some(14_107_000));
        assert_eq!(
            CatProtocol::Kenwood.parse_frequency(b"FA00007101000;"),
            Some(7_101_000)
        );
        assert_eq!(yaesu.parse_frequency(b"?;"), None);
        // 14.107000 MHz as CI-V BCD, least significant byte first: 00 70 10 14 00
        let icom = CatProtocol::Icom { address: 0x94 };
        assert_eq!(
            icom.parse_frequency(&[
                0xFE, 0xFE, 0xE0, 0x94, 0x03, 0x00, 0x70, 0x10, 0x14, 0x00, 0xFD
            ]),
            Some(14_107_000)
        );
        assert_eq!(
            icom.parse_frequency(&[0xFE, 0xFE, 0xE0, 0x94, 0xFA, 0xFD]),
            None
        );
    }

    #[test]
    fn an_icom_answer_is_the_frame_addressed_to_this_controller() {
        // an IC-7300 with CI-V USB Echo Back on sends each command back first, and with CI-V
        // transceive on (its default) announces its dial to address 00: neither is the answer
        let icom = CatProtocol::Icom { address: 0x94 };
        let key = icom.keying(true);
        let echo = key.clone();
        let broadcast = [
            0xFE, 0xFE, 0x00, 0x94, 0x00, 0x00, 0x70, 0x10, 0x14, 0x00, 0xFD,
        ];
        let done = [0xFE, 0xFE, 0xE0, 0x94, 0xFB, 0xFD];
        assert!(!icom.reply_complete(&key, &echo));
        assert!(!icom.reply_complete(&key, &broadcast));
        assert!(!icom.reply_complete(&key, &done[..5]), "not until its FD");
        let all = [echo.as_slice(), &broadcast, &done].concat();
        assert!(icom.reply_complete(&key, &all));
        assert!(icom.keying_accepted(&all));
        // a refusal is an answer too, and says no
        let refused = [0xFE, 0xFE, 0xE0, 0x94, 0xFA, 0xFD];
        assert!(icom.reply_complete(&key, &refused));
        assert!(!icom.keying_accepted(&refused));
    }

    #[test]
    fn a_yaesu_answer_is_the_one_to_the_query() {
        // a radio another program left in auto-information mode reports on its own
        let yaesu = CatProtocol::Yaesu;
        let query = yaesu.frequency_query();
        assert!(!yaesu.reply_complete(&query, b"MD0C;"));
        assert!(!yaesu.reply_complete(&query, b"MD0C;FA0141"));
        assert!(yaesu.reply_complete(&query, b"MD0C;FA014107000;"));
        assert_eq!(
            yaesu.parse_frequency(b"MD0C;FA014107000;"),
            Some(14_107_000)
        );
        assert!(
            yaesu.reply_complete(&query, b"?;"),
            "a refusal ends the wait"
        );
    }

    #[test]
    fn the_reply_is_read_past_what_arrives_before_it() {
        // before: reading stopped at the first FD, which was the echo's or a broadcast's, so
        // an IC-7300 that keyed was reported as refusing and the burst was dropped
        let icom = CatProtocol::Icom { address: 0x94 };
        let key = icom.keying(true);
        let broadcast = vec![
            0xFE, 0xFE, 0x00, 0x94, 0x00, 0x00, 0x70, 0x10, 0x14, 0x00, 0xFD,
        ];
        let done = vec![0xFE, 0xFE, 0xE0, 0x94, 0xFB, 0xFD];
        let late = vec![0xFE, 0xFE, 0x00, 0x94, 0x01, 0x01, 0x01, 0xFD];
        let mut chunks = vec![key.clone(), broadcast, done, late].into_iter();
        let mut reads = 0;
        let got = collect_reply(
            |buffer| {
                reads += 1;
                let chunk = chunks.next().unwrap_or_default();
                buffer[..chunk.len()].copy_from_slice(&chunk);
                Ok(chunk.len())
            },
            |got| icom.reply_complete(&key, got),
            std::time::Instant::now() + std::time::Duration::from_secs(5),
        )
        .expect("read");
        assert!(icom.keying_accepted(&got));
        assert_eq!(reads, 3, "it read on past the answer");
        // a radio that says nothing: the first timeout ends the wait, with nothing
        let got = collect_reply(
            |_| Err(std::io::ErrorKind::TimedOut.into()),
            |got| icom.reply_complete(&key, got),
            std::time::Instant::now() + std::time::Duration::from_secs(5),
        )
        .expect("a timeout is not an error");
        assert!(got.is_empty(), "{got:?}");
    }

    /// A backend that counts what it was asked to do, and can be told to refuse.
    #[derive(Debug, Default)]
    struct FakePtt {
        keyed: bool,
        keys: usize,
        unkeys: usize,
        refuse: bool,
    }

    impl Ptt for FakePtt {
        fn key(&mut self) -> Result<(), PttError> {
            if self.refuse {
                return Err(PttError::Backend("refused".into()));
            }
            self.keys += 1;
            self.keyed = true;
            Ok(())
        }

        fn unkey(&mut self) -> Result<(), PttError> {
            if self.refuse {
                return Err(PttError::Backend("refused".into()));
            }
            self.unkeys += 1;
            self.keyed = false;
            Ok(())
        }

        fn describe(&self) -> String {
            "fake".to_owned()
        }
    }

    #[test]
    fn a_normal_transmission_is_left_alone() {
        let mut ptt = PttWatchdog::new(FakePtt::default(), 30.0);
        ptt.key(0.0).expect("key");
        assert_eq!(ptt.poll(10.0), Ok(WatchdogState::Keyed));
        ptt.unkey(12.0).expect("unkey");
        assert_eq!(ptt.poll(60.0), Ok(WatchdogState::Idle));
        assert!(!ptt.inner().keyed);
        assert_eq!(ptt.trips, 0);
    }

    #[test]
    fn the_key_is_released_when_the_limit_passes() {
        let mut ptt = PttWatchdog::new(FakePtt::default(), 30.0);
        ptt.key(0.0).expect("key");
        assert_eq!(ptt.poll(29.9), Ok(WatchdogState::Keyed));
        assert_eq!(ptt.poll(30.1), Ok(WatchdogState::Tripped));
        assert!(!ptt.inner().keyed, "the radio is still transmitting");
        assert!(!ptt.is_keyed());
        assert_eq!(ptt.trips, 1);
    }

    #[test]
    fn a_trip_latches_until_the_key_is_released() {
        // the failure this exists to contain is a loop that keeps asking to transmit, so
        // asking again must not be enough to get back on the air
        let mut ptt = PttWatchdog::new(FakePtt::default(), 10.0);
        ptt.key(0.0).expect("key");
        assert_eq!(ptt.poll(11.0), Ok(WatchdogState::Tripped));
        assert_eq!(ptt.key(11.1), Err(PttError::WatchdogTripped));
        assert_eq!(ptt.key(20.0), Err(PttError::WatchdogTripped));
        assert!(!ptt.inner().keyed);
        assert_eq!(ptt.inner().keys, 1, "it keyed again behind the latch");

        ptt.unkey(21.0).expect("release");
        ptt.key(21.1).expect("and now it may transmit");
        assert!(ptt.inner().keyed);
    }

    #[test]
    fn keying_again_does_not_restart_the_clock() {
        // a burst sent as several calls is one transmission to the radio; if each call reset
        // the limit, a steady stream of them would never trip it
        let mut ptt = PttWatchdog::new(FakePtt::default(), 10.0);
        ptt.key(0.0).expect("key");
        for t in [2.0, 4.0, 6.0, 8.0] {
            ptt.key(t).expect("still keyed");
        }
        assert_eq!(ptt.inner().keys, 1, "it keyed the radio more than once");
        assert_eq!(ptt.poll(10.5), Ok(WatchdogState::Tripped));
    }

    #[test]
    fn a_backend_that_will_not_release_still_clears_the_state() {
        // if the device is gone there is nothing more this side can do about the carrier;
        // what it must not do is keep believing the radio is still ours to key
        let mut ptt = PttWatchdog::new(FakePtt::default(), 5.0);
        ptt.key(0.0).expect("key");
        ptt.inner.refuse = true;
        let result = ptt.unkey(1.0);
        assert!(matches!(result, Err(PttError::Backend(_))));
        assert!(!ptt.is_keyed());
        assert!(!ptt.is_tripped());
    }

    #[test]
    fn a_failed_key_leaves_the_watchdog_idle() {
        let mut ptt = PttWatchdog::new(
            FakePtt {
                refuse: true,
                ..FakePtt::default()
            },
            5.0,
        );
        assert!(ptt.key(0.0).is_err());
        assert!(!ptt.is_keyed(), "a refused key must not start the clock");
        assert_eq!(ptt.poll(100.0), Ok(WatchdogState::Idle));
    }

    /// A stand-in for `rigctld`: one client, Hamlib's one-line answers, and a record of
    /// every line it was sent.
    fn fake_rigctld() -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{BufRead, BufReader, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("address").to_string();
        let received = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = received.clone();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            let mut writer = stream.try_clone().expect("clone");
            let mut dial: u64 = 14_107_000;
            for line in BufReader::new(stream).lines() {
                let Ok(line) = line else { break };
                seen.lock().expect("lock").push(line.clone());
                let answer = match line.as_str() {
                    "f" => format!("{dial}\n"),
                    // Hamlib's calibrated strength: S9 less 12 dB
                    "l STRENGTH" => "-12\n".to_owned(),
                    // the radio is transmitting: its operator is on the microphone
                    "t" => "1\n".to_owned(),
                    other => {
                        if let Some(hz) = other.strip_prefix("F ") {
                            dial = hz.trim().parse().expect("hertz");
                        }
                        "RPRT 0\n".to_owned()
                    }
                };
                writer.write_all(answer.as_bytes()).expect("write");
            }
        });
        (address, received)
    }

    /// A stand-in for `FLRig`'s XML-RPC server: every request's body is kept, and each is
    /// answered from `reply`, given the method's name — an XML-RPC `methodResponse` body, or
    /// `None` for an HTTP error.
    fn fake_flrig(
        reply: impl Fn(&str) -> Option<String> + Send + 'static,
    ) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("address").to_string();
        let received = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = std::sync::Arc::clone(&received);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                // the whole request: headers, then the body by its Content-Length
                let mut raw = Vec::new();
                let mut chunk = [0u8; 1024];
                let body = loop {
                    let Ok(n) = stream.read(&mut chunk) else {
                        break None;
                    };
                    if n == 0 {
                        break None;
                    }
                    raw.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&raw).to_string();
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let length: usize = head
                            .lines()
                            .find_map(|l| l.strip_prefix("Content-Length: "))
                            .and_then(|n| n.trim().parse().ok())
                            .unwrap_or(0);
                        if body.len() >= length {
                            break Some((head.to_owned(), body.to_owned()));
                        }
                    }
                };
                let Some((head, body)) = body else { continue };
                assert!(head.starts_with("POST /RPC2 HTTP/1.1"), "{head}");
                assert!(head.contains("Content-Type: text/xml"), "{head}");
                let method = body
                    .split_once("<methodName>")
                    .and_then(|(_, rest)| rest.split_once("</methodName>"))
                    .map(|(name, _)| name.to_owned())
                    .unwrap_or_default();
                log.lock().expect("log").push(body.clone());
                let answer = match reply(&method) {
                    Some(xml) => format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/xml\r\nContent-Length: {}\r\n\r\n{xml}",
                        xml.len()
                    ),
                    None => {
                        "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\n\r\n".into()
                    }
                };
                let _ = stream.write_all(answer.as_bytes());
            }
        });
        (address, received)
    }

    fn flrig_value(value: &str) -> String {
        format!(
            "<?xml version=\"1.0\"?><methodResponse><params><param><value>{value}</value>\
             </param></params></methodResponse>"
        )
    }

    #[test]
    fn flrig_keys_the_radio_and_is_asked_for_the_dial_and_told_a_new_one() {
        // FLRig's published methods: rig.set_ptt (an int), rig.get_vfo (the dial in hertz, a
        // string — untyped, or typed), rig.set_vfo (a double, in hertz)
        let (address, received) = fake_flrig(|method| match method {
            "rig.get_vfo" => Some(flrig_value("14070000")),
            "rig.set_vfo" => Some(flrig_value("<double>7078000</double>")),
            _ => Some(flrig_value("<i4>0</i4>")),
        });
        let mut flrig = FlrigPtt::new(&address, std::time::Duration::from_secs(2));
        assert_eq!(flrig.describe(), format!("FLRig at {address}"));
        assert!(flrig.can_tune());
        flrig.key().expect("keyed");
        flrig.unkey().expect("released");
        assert_eq!(flrig.frequency_hz(), Some(14_070_000));
        flrig.set_frequency_hz(7_078_000).expect("tuned");
        let bodies = received.lock().expect("log").clone();
        assert_eq!(bodies.len(), 4, "{bodies:?}");
        assert!(bodies[0].contains("<methodName>rig.set_ptt</methodName>"));
        assert!(
            bodies[0].contains("<value><i4>1</i4></value>"),
            "{}",
            bodies[0]
        );
        assert!(
            bodies[1].contains("<value><i4>0</i4></value>"),
            "{}",
            bodies[1]
        );
        assert!(bodies[2].contains("<methodName>rig.get_vfo</methodName>"));
        assert!(
            !bodies[2].contains("<params>"),
            "a getter takes no parameter"
        );
        assert!(bodies[3].contains("<methodName>rig.set_vfo</methodName>"));
        assert!(
            bodies[3].contains("<value><double>7078000</double></value>"),
            "{}",
            bodies[3]
        );
        // a typed answer reads as well as an untyped one
        let (typed, _) = fake_flrig(|_| Some(flrig_value("<string>7078000</string>")));
        assert_eq!(
            FlrigPtt::new(&typed, std::time::Duration::from_secs(2)).frequency_hz(),
            Some(7_078_000)
        );
    }

    #[test]
    fn flrig_saying_no_is_an_error_that_says_why() {
        let (address, _) = fake_flrig(|method| match method {
            "rig.set_ptt" => Some(
                "<?xml version=\"1.0\"?><methodResponse><fault><value><struct><member>\
                 <name>faultCode</name><value><i4>-1</i4></value></member><member>\
                 <name>faultString</name><value><string>no transceiver</string></value>\
                 </member></struct></value></fault></methodResponse>"
                    .to_owned(),
            ),
            _ => None,
        });
        let mut flrig = FlrigPtt::new(&address, std::time::Duration::from_secs(2));
        let refused = flrig.key().expect_err("a fault");
        assert!(refused.to_string().contains("no transceiver"), "{refused}");
        assert!(matches!(refused, PttError::Refused(_)), "FLRig answered no");
        // an HTTP error is an error that says nothing of the request, and no dial is a dial
        // unknown, not a zero
        assert!(matches!(
            flrig.set_frequency_hz(7_078_000),
            Err(PttError::Backend(_))
        ));
        assert_eq!(flrig.frequency_hz(), None);
        // nobody there: the error names FLRig and the setting to check
        let nobody = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let gone = nobody.local_addr().expect("address").to_string();
        drop(nobody);
        let mut absent = FlrigPtt::new(&gone, std::time::Duration::from_millis(300));
        let unreachable = absent.key().expect_err("nobody listening");
        assert!(
            unreachable.to_string().contains("cannot reach FLRig"),
            "{unreachable}"
        );
    }

    #[test]
    fn rigctld_is_asked_for_the_dial_and_told_a_new_one() {
        let (address, received) = fake_rigctld();
        let mut rig = RigctldPtt::new(&address, std::time::Duration::from_secs(2));
        assert!(rig.can_tune());
        assert_eq!(rig.frequency_hz(), Some(14_107_000));
        rig.set_frequency_hz(7_101_000).expect("tuned");
        assert_eq!(rig.frequency_hz(), Some(7_101_000));
        assert_eq!(
            *received.lock().expect("lock"),
            vec!["f".to_owned(), "F 7101000".to_owned(), "f".to_owned()]
        );
        let mut none = NullPtt::default();
        assert!(!none.can_tune());
        assert!(none.set_frequency_hz(7_101_000).is_err());
    }

    /// A stand-in for `rigctld` that answers `F` by the frequency, a client at a time: the rig
    /// rejected 7.050 MHz (`RPRT -9`), timed out on 3.590 MHz (`RPRT -5`), found 14.100 MHz an
    /// invalid parameter (`RPRT -1`), and took any other.
    fn rigctld_tuning() -> String {
        use std::io::{BufRead, BufReader, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("address").to_string();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let mut writer = stream.try_clone().expect("clone");
                for line in BufReader::new(stream).lines() {
                    let Ok(line) = line else { break };
                    let answer = match line.as_str() {
                        "F 7050000" => "RPRT -9\n",
                        "F 3590000" => "RPRT -5\n",
                        "F 14100000" => "RPRT -1\n",
                        _ => "RPRT 0\n",
                    };
                    if writer.write_all(answer.as_bytes()).is_err() {
                        break;
                    }
                }
            }
        });
        address
    }

    /// A stand-in for `rigctld` whose rig is slow: every command is answered `RPRT 0` after
    /// `delay`, on one connection after another.
    fn rigctld_slow(delay: std::time::Duration) -> String {
        use std::io::{BufRead, BufReader, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("address").to_string();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let mut writer = stream.try_clone().expect("clone");
                for line in BufReader::new(stream).lines() {
                    if line.is_err() {
                        break;
                    }
                    std::thread::sleep(delay);
                    if writer.write_all(b"RPRT 0\n").is_err() {
                        break;
                    }
                }
            }
        });
        address
    }

    /// A change of frequency waits longer for rigctld than a key does (ADR-0129 §20): KK4ODA-1's
    /// FTDX10 through rigctld answered none of 147 scan moves within the 500 ms a key is given,
    /// though it took every one. The longer wait is that answer's alone: a key on the same
    /// connection after it is still given up on at 500 ms.
    #[test]
    fn rigctld_is_given_longer_to_answer_a_change_of_frequency() {
        let wait = std::time::Duration::from_millis(500);
        let mut rig = RigctldPtt::new(&rigctld_slow(std::time::Duration::from_millis(900)), wait);
        rig.set_frequency_hz(3_590_000)
            .expect("taken, answered in 0.9 s");
        let asked = std::time::Instant::now();
        assert!(matches!(rig.key(), Err(PttError::Backend(_))));
        let waited = asked.elapsed();
        assert!(
            waited < std::time::Duration::from_millis(800),
            "the key waited {waited:?}"
        );
        assert_eq!(
            RigctldPtt::new("127.0.0.1:4532", wait).tune_wait,
            RIGCTLD_TUNE_WAIT
        );
        assert_eq!(
            RigctldPtt::new("127.0.0.1:4532", std::time::Duration::from_secs(2)).tune_wait,
            std::time::Duration::from_secs(2)
        );
    }

    /// A tune the radio refused is told from one it did not answer: a scan leaves the first dial
    /// out at once and asks for the second again (ADR-0129 §13), by the error's type alone.
    #[test]
    fn a_tune_refused_is_told_from_one_not_answered() {
        // a Yaesu or Kenwood, read back: the dial asked for, another, or nothing
        assert_eq!(read_back("COM6", 3_590_000, Some(3_590_010)), Ok(()));
        assert!(matches!(
            read_back("COM6", 3_590_000, Some(7_101_000)),
            Err(PttError::Refused(_))
        ));
        let missed = read_back("COM6", 3_590_000, None).expect_err("no answer");
        assert!(matches!(missed, PttError::Backend(_)));
        assert_eq!(
            missed.to_string(),
            "keying: COM6: the radio did not answer after the frequency was set"
        );
        // an Icom: FB taken, NG refused; nothing, or only the command's echo, is no answer
        let icom = CatProtocol::Icom { address: 0x94 };
        assert_eq!(
            icom.tune_answer("COM3", &[0xFE, 0xFE, 0xE0, 0x94, 0xFB, 0xFD]),
            Ok(())
        );
        assert!(matches!(
            icom.tune_answer("COM3", &[0xFE, 0xFE, 0xE0, 0x94, 0xFA, 0xFD]),
            Err(PttError::Refused(_))
        ));
        assert!(matches!(
            icom.tune_answer("COM3", &[]),
            Err(PttError::Backend(_))
        ));
        assert!(matches!(
            icom.tune_answer("COM3", &icom.frequency_set(3_590_000)),
            Err(PttError::Backend(_))
        ));
        // rigctld: Hamlib's soft errors are the rig answering no; a timeout is not
        let mut rig = RigctldPtt::new(&rigctld_tuning(), std::time::Duration::from_secs(2));
        rig.set_frequency_hz(7_101_000).expect("taken");
        assert!(matches!(
            rig.set_frequency_hz(7_050_000),
            Err(PttError::Refused(_))
        ));
        assert!(matches!(
            rig.set_frequency_hz(14_100_000),
            Err(PttError::Refused(_))
        ));
        assert!(matches!(
            rig.set_frequency_hz(3_590_000),
            Err(PttError::Backend(_))
        ));
        assert!(hamlib_refusal("-20") && !hamlib_refusal("-10") && !hamlib_refusal("-13"));
        // rigctld not there at all says nothing of the dial either
        let nobody = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let gone = nobody.local_addr().expect("address").to_string();
        drop(nobody);
        assert!(matches!(
            RigctldPtt::new(&gone, std::time::Duration::from_millis(300))
                .set_frequency_hz(7_101_000),
            Err(PttError::Backend(_))
        ));
        // FLRig's fault on rig.set_vfo is a refusal
        let (address, _) = fake_flrig(|_| {
            Some(
                "<?xml version=\"1.0\"?><methodResponse><fault><value><struct><member>\
                 <name>faultString</name><value><string>out of range</string></value>\
                 </member></struct></value></fault></methodResponse>"
                    .to_owned(),
            )
        });
        assert!(matches!(
            FlrigPtt::new(&address, std::time::Duration::from_secs(2)).set_frequency_hz(1),
            Err(PttError::Refused(_))
        ));
        // the keying thread passes a refusal through, and a reply that did not come in time
        // is no answer
        let passed = ThreadedPtt::done(
            Some(Reply::Done(Err(PttError::Refused("no".into())))),
            "tuning command",
            None,
        );
        assert_eq!(passed, Err(PttError::Refused("no".into())));
        assert!(matches!(
            ThreadedPtt::done(None, "tuning command", None),
            Err(PttError::Backend(_))
        ));
    }

    #[test]
    fn the_s_meter_is_asked_and_read_in_each_dialect() {
        // the FTDX10 CAT manual: `SM0;` answers `SM0` and 000–255; Kenwood's `SM0;` four
        // digits; Icom's 15 02 two BCD bytes, most significant first, 0120 being S9
        let yaesu = CatProtocol::Yaesu;
        assert_eq!(yaesu.s_meter_query(), b"SM0;");
        assert_eq!(yaesu.parse_s_meter(b"SM0123;"), Some(123.0));
        assert!(yaesu.reply_complete(b"SM0;", b"SM0123;"));
        assert_eq!(yaesu.parse_s_meter(b"?;"), None);
        assert_eq!(CatProtocol::Kenwood.parse_s_meter(b"SM00015;"), Some(15.0));
        let icom = CatProtocol::Icom { address: 0x94 };
        assert_eq!(
            icom.s_meter_query(),
            [0xFE, 0xFE, 0x94, 0xE0, 0x15, 0x02, 0xFD]
        );
        // the radio's echo of the command first, then its answer
        let reply = [
            0xFE, 0xFE, 0x94, 0xE0, 0x15, 0x02, 0xFD, 0xFE, 0xFE, 0xE0, 0x94, 0x15, 0x02, 0x01,
            0x20, 0xFD,
        ];
        assert!(icom.reply_complete(&icom.s_meter_query(), &reply));
        assert_eq!(icom.parse_s_meter(&reply), Some(120.0));
        assert_eq!(
            icom.parse_s_meter(&[0xFE, 0xFE, 0xE0, 0x94, 0x15, 0x02, 0x0A, 0x20, 0xFD]),
            None,
            "not BCD"
        );
    }

    #[test]
    fn the_radios_own_transmitting_is_asked_and_read_in_each_dialect() {
        // ADR-0141. The FTDX10 CAT manual: `TX;` answers TX0 (receiving), TX1 (transmitting on
        // CAT's key) or TX2 (transmitting on anything else: the microphone, MOX). Kenwood's
        // `IF;` carries the transmit digit, P7, ten characters before its end. Icom's 1C 00
        // answers 00 or 01
        let yaesu = CatProtocol::Yaesu;
        assert_eq!(yaesu.transmit_query(), b"TX;");
        assert!(yaesu.reply_complete(b"TX;", b"TX2;"));
        assert_eq!(yaesu.parse_transmit(b"TX0;"), Some(false));
        assert_eq!(yaesu.parse_transmit(b"TX1;"), Some(true));
        assert_eq!(yaesu.parse_transmit(b"TX2;"), Some(true));
        assert_eq!(yaesu.parse_transmit(b"?;"), None);
        assert_eq!(yaesu.parse_transmit(b"TX9;"), None);
        let kenwood = CatProtocol::Kenwood;
        assert_eq!(kenwood.transmit_query(), b"IF;");
        // a TS-480 on 7.101 MHz, USB: P1 the dial, P2 five spaces, P3 the RIT offset, P4 and
        // P5 RIT and XIT off, P6 the memory channel, P7 the transmit digit, then P8 to P15
        let receiving = b"IF00007101000     +000000000200000000;";
        assert_eq!(receiving.len(), 2 + 35 + 1, "the 35 characters after IF");
        assert!(kenwood.reply_complete(b"IF;", receiving));
        assert_eq!(kenwood.parse_transmit(receiving), Some(false));
        let mut transmitting = receiving.to_vec();
        transmitting[2 + 25] = b'1';
        assert_eq!(kenwood.parse_transmit(&transmitting), Some(true));
        assert_eq!(kenwood.parse_transmit(b"IF00007101000;"), None, "cut short");
        assert_eq!(kenwood.parse_transmit(b"?;"), None);
        let icom = CatProtocol::Icom { address: 0x94 };
        assert_eq!(
            icom.transmit_query(),
            [0xFE, 0xFE, 0x94, 0xE0, 0x1C, 0x00, 0xFD]
        );
        let reply = [
            0xFE, 0xFE, 0x94, 0xE0, 0x1C, 0x00, 0xFD, 0xFE, 0xFE, 0xE0, 0x94, 0x1C, 0x00, 0x01,
            0xFD,
        ];
        assert!(icom.reply_complete(&icom.transmit_query(), &reply));
        assert_eq!(icom.parse_transmit(&reply), Some(true));
        assert_eq!(
            icom.parse_transmit(&[0xFE, 0xFE, 0xE0, 0x94, 0x1C, 0x00, 0x00, 0xFD]),
            Some(false)
        );
        assert_eq!(
            icom.parse_transmit(&[0xFE, 0xFE, 0xE0, 0x94, 0xFA, 0xFD]),
            None,
            "NG"
        );
    }

    #[test]
    fn rigctld_and_flrig_say_whether_the_radio_transmits() {
        let (address, received) = fake_rigctld();
        let mut rig = RigctldPtt::new(&address, std::time::Duration::from_secs(2));
        assert!(rig.reads_transmit());
        assert_eq!(rig.radio_transmitting(), Some(true));
        assert_eq!(*received.lock().expect("lock"), vec!["t".to_owned()]);
        let (address, _) =
            fake_flrig(|method| (method == "rig.get_ptt").then(|| flrig_value("<i4>0</i4>")));
        let mut rig = FlrigPtt::new(&address, std::time::Duration::from_secs(2));
        assert!(rig.reads_transmit());
        assert_eq!(rig.radio_transmitting(), Some(false));
        // a keying line has no way to ask
        let mut none = NullPtt::default();
        assert!(!none.reads_transmit());
        assert_eq!(none.radio_transmitting(), None);
    }

    fn mode(name: &str, sideband: Option<Sideband>, data: Option<bool>) -> RigMode {
        RigMode {
            name: name.to_owned(),
            sideband,
            data,
        }
    }

    const UPPER_DATA: ModeWant = ModeWant {
        sideband: Sideband::Usb,
        data: true,
    };
    const UPPER: ModeWant = ModeWant {
        sideband: Sideband::Usb,
        data: false,
    };

    #[test]
    fn a_yaesu_says_its_mode_and_is_told_the_data_mode_or_usb() {
        // the FTDX10 CAT manual's MD0: the mode's hex digit, C DATA-U, 2 USB, 1 LSB
        let yaesu = CatProtocol::Yaesu;
        assert_eq!(yaesu.mode_query(None), b"MD0;");
        assert!(yaesu.reply_complete(b"MD0;", b"MD0C;"));
        let usb = Some(Sideband::Usb);
        let lsb = Some(Sideband::Lsb);
        assert_eq!(
            yaesu.parse_mode(None, b"MD0C;"),
            Some(mode("DATA-U", usb, Some(true)))
        );
        assert_eq!(
            yaesu.parse_mode(None, b"MD02;"),
            Some(mode("USB", usb, Some(false)))
        );
        assert_eq!(
            yaesu.parse_mode(None, b"MD01;"),
            Some(mode("LSB", lsb, Some(false)))
        );
        assert_eq!(
            yaesu.parse_mode(None, b"MD08;"),
            Some(mode("DATA-L", lsb, Some(true)))
        );
        // a carrier when keyed, not the modem's audio
        assert_eq!(
            yaesu.parse_mode(None, b"MD03;"),
            Some(mode("CW-U", None, None))
        );
        assert_eq!(
            yaesu.parse_mode(None, b"MD09;"),
            Some(mode("RTTY-U", None, None))
        );
        assert_eq!(
            yaesu.parse_mode(None, b"MD04;"),
            Some(mode("FM", None, None))
        );
        assert_eq!(yaesu.parse_mode(None, b"?;"), None);
        assert_eq!(yaesu.parse_mode(None, b"MD0C"), None, "cut short");
        assert_eq!(yaesu.mode_set(None, UPPER_DATA, None), b"MD0C;");
        assert_eq!(yaesu.mode_set(None, UPPER, None), b"MD02;");
        let lower = ModeWant {
            sideband: Sideband::Lsb,
            data: true,
        };
        assert_eq!(yaesu.mode_set(None, lower, None), b"MD08;");
        assert_eq!(yaesu.data_mode_query(), None);
    }

    #[test]
    fn a_kenwood_says_its_mode_by_md_or_om_and_is_told_usb() {
        // MD on the TS-480, TS-590S and TS-2000 (1 LSB, 2 USB, 6 FSK), OM0 on the TS-890S and
        // TS-990S (D USB-D); an Elecraft's MD6 is DATA, whose sideband MD does not say
        let kenwood = CatProtocol::Kenwood;
        let usb = Some(Sideband::Usb);
        assert_eq!(kenwood.mode_query(Some(20)), b"MD;");
        assert_eq!(kenwood.mode_query(Some(24)), b"OM0;");
        assert!(kenwood.reply_complete(b"MD;", b"MD1;"));
        assert_eq!(
            kenwood.parse_mode(Some(20), b"MD2;"),
            Some(mode("USB", usb, None))
        );
        assert_eq!(
            kenwood.parse_mode(Some(20), b"MD1;"),
            Some(mode("LSB", Some(Sideband::Lsb), None))
        );
        assert_eq!(
            kenwood.parse_mode(Some(20), b"MD6;"),
            Some(mode("FSK", None, None))
        );
        assert_eq!(
            kenwood.parse_mode(Some(17), b"MD6;"),
            None,
            "an Elecraft's DATA"
        );
        assert_eq!(
            kenwood.parse_mode(None, b"MD9;"),
            None,
            "a radio that has not said"
        );
        assert_eq!(
            kenwood.parse_mode(None, b"MD3;"),
            Some(mode("CW", None, None))
        );
        assert_eq!(
            kenwood.parse_mode(Some(24), b"OM0D;"),
            Some(mode("USB-D", usb, None))
        );
        assert_eq!(
            kenwood.parse_mode(Some(24), b"OM0C;"),
            Some(mode("LSB-D", Some(Sideband::Lsb), None))
        );
        // USB whatever is asked: DATA SEND (`TX1;`) picks the data input
        assert_eq!(kenwood.mode_set(Some(20), UPPER_DATA, None), b"MD2;");
        let lsb_d = kenwood.parse_mode(Some(24), b"OM0C;");
        assert_eq!(
            kenwood.mode_set(Some(24), UPPER_DATA, lsb_d.as_ref()),
            b"OM0D;"
        );
        let lsb = kenwood.parse_mode(Some(24), b"OM01;");
        assert_eq!(
            kenwood.mode_set(Some(24), UPPER_DATA, lsb.as_ref()),
            b"OM02;"
        );
    }

    #[test]
    fn an_icom_says_its_mode_and_data_mode_and_is_told_both() {
        // CI-V 04 answers the mode and the filter; 1A 06 the data mode (00 off, 01-03 D1-D3)
        let icom = CatProtocol::Icom { address: 0x94 };
        assert_eq!(icom.mode_query(None), [0xFE, 0xFE, 0x94, 0xE0, 0x04, 0xFD]);
        // the command's echo, a transceive broadcast of another mode to 00, then the answer
        let reply = [
            0xFE, 0xFE, 0x94, 0xE0, 0x04, 0xFD, 0xFE, 0xFE, 0x00, 0x94, 0x01, 0x01, 0x02, 0xFD,
            0xFE, 0xFE, 0xE0, 0x94, 0x04, 0x00, 0x01, 0xFD,
        ];
        assert!(icom.reply_complete(&icom.mode_query(None), &reply));
        assert_eq!(
            icom.parse_mode(None, &reply),
            Some(mode("LSB", Some(Sideband::Lsb), None))
        );
        assert_eq!(
            icom.parse_mode(None, &[0xFE, 0xFE, 0xE0, 0x94, 0x04, 0x03, 0x01, 0xFD]),
            Some(mode("CW", None, None))
        );
        assert_eq!(
            icom.parse_mode(None, &[0xFE, 0xFE, 0xE0, 0x94, 0xFA, 0xFD]),
            None,
            "NG"
        );
        assert_eq!(
            icom.data_mode_query(),
            Some(vec![0xFE, 0xFE, 0x94, 0xE0, 0x1A, 0x06, 0xFD])
        );
        assert_eq!(
            icom.parse_data_mode(&[0xFE, 0xFE, 0xE0, 0x94, 0x1A, 0x06, 0x01, 0x01, 0xFD]),
            Some(true)
        );
        assert_eq!(
            icom.parse_data_mode(&[0xFE, 0xFE, 0xE0, 0x94, 0x1A, 0x06, 0x00, 0x00, 0xFD]),
            Some(false)
        );
        assert_eq!(
            icom.parse_data_mode(&[0xFE, 0xFE, 0xE0, 0x94, 0xFA, 0xFD]),
            None,
            "a radio without a data mode"
        );
        assert_eq!(
            icom.mode_set(None, UPPER_DATA, None),
            [0xFE, 0xFE, 0x94, 0xE0, 0x06, 0x01, 0xFD]
        );
        assert_eq!(
            icom.data_mode_set(true),
            Some(vec![0xFE, 0xFE, 0x94, 0xE0, 0x1A, 0x06, 0x01, 0x01, 0xFD])
        );
        assert_eq!(
            icom.data_mode_set(false),
            Some(vec![0xFE, 0xFE, 0x94, 0xE0, 0x1A, 0x06, 0x00, 0x00, 0xFD])
        );
    }

    #[test]
    fn a_modes_name_says_its_sideband_and_whether_it_is_data() {
        let usb = Some(Sideband::Usb);
        let lsb = Some(Sideband::Lsb);
        let cases = [
            // Hamlib's names, then FLRig's, which are the radio's own
            ("USB", usb, Some(false)),
            ("PKTUSB", usb, Some(true)),
            ("LSB", lsb, Some(false)),
            ("PKTLSB", lsb, Some(true)),
            ("USBD1", usb, Some(true)),
            ("DATA-U", usb, Some(true)),
            ("USB-D", usb, Some(true)),
            ("PKT-U", usb, Some(true)),
            ("DIGU", usb, Some(true)),
            ("USER-U", usb, Some(true)),
            ("DATA-L", lsb, Some(true)),
            ("LSB-D", lsb, Some(true)),
            // no sideband of the modem's audio
            ("CW", None, None),
            ("CW-U", None, None),
            ("RTTY-U", None, None),
            ("PKTFM", None, None),
            ("DATA-FM", None, None),
            ("AM", None, None),
            ("FM-N", None, None),
            ("ECSSUSB", None, None),
        ];
        for (name, sideband, data) in cases {
            assert_eq!(
                mode_from_name(name),
                Some(mode(name, sideband, data)),
                "{name}"
            );
        }
        // a name that does not say its sideband is not judged
        for name in ["DATA", "DIG", "PKT", "DATA-R", "IQ", ""] {
            assert_eq!(mode_from_name(name), None, "{name}");
        }
        let lsb_mode = mode_from_name("LSB").expect("LSB");
        assert!(!lsb_mode.carries(Sideband::Usb));
        let plain = mode_from_name("USB").expect("USB");
        assert!(plain.carries(Sideband::Usb));
        assert!(plain.is(UPPER) && !plain.is(UPPER_DATA));
    }

    /// A stand-in for `rigctld` that keeps a mode: `m` answers it and a passband, `M` sets it
    /// when it is one of `modes`, and refuses it (`RPRT -1`, an invalid parameter) otherwise.
    fn rigctld_modes(modes: &'static [&'static str]) -> std::sync::Arc<std::sync::Mutex<String>> {
        use std::io::{BufRead, BufReader, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("address").to_string();
        let state = std::sync::Arc::new(std::sync::Mutex::new(address));
        let mode = std::sync::Arc::clone(&state);
        std::thread::spawn(move || {
            let mut now = "LSB".to_owned();
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let mut writer = stream.try_clone().expect("clone");
                for line in BufReader::new(stream).lines() {
                    let Ok(line) = line else { break };
                    let answer = if line == "m" {
                        format!("{now}\n2400\n")
                    } else if let Some(rest) = line.strip_prefix("M ") {
                        let asked = rest.split_whitespace().next().unwrap_or_default();
                        if modes.contains(&asked) {
                            asked.clone_into(&mut now);
                            *mode.lock().expect("mode") = now.clone();
                            "RPRT 0\n".to_owned()
                        } else {
                            "RPRT -1\n".to_owned()
                        }
                    } else {
                        "RPRT 0\n".to_owned()
                    };
                    if writer.write_all(answer.as_bytes()).is_err() {
                        break;
                    }
                }
            }
        });
        state
    }

    #[test]
    fn rigctld_reads_the_mode_and_sets_pktusb_or_usb() {
        let state = rigctld_modes(&["USB", "LSB", "PKTUSB", "PKTLSB"]);
        let address = state.lock().expect("address").clone();
        let mut rig = RigctldPtt::new(&address, std::time::Duration::from_secs(2));
        assert!(rig.reads_mode());
        assert_eq!(
            rig.rig_mode(),
            Some(mode("LSB", Some(Sideband::Lsb), Some(false)))
        );
        // both lines of the answer are read: the next question gets its own
        assert_eq!(rig.rig_mode().map(|m| m.name), Some("LSB".to_owned()));
        let set = rig.set_rig_mode(UPPER_DATA).expect("set");
        assert_eq!(set, mode("PKTUSB", Some(Sideband::Usb), Some(true)));
        assert_eq!(*state.lock().expect("mode"), "PKTUSB");

        // a rig without a data mode refuses PKTUSB, and takes USB, which is then all it has
        let state = rigctld_modes(&["USB", "LSB"]);
        let address = state.lock().expect("address").clone();
        let mut rig = RigctldPtt::new(&address, std::time::Duration::from_secs(2));
        let set = rig.set_rig_mode(UPPER_DATA).expect("set");
        assert_eq!(set, mode("USB", Some(Sideband::Usb), None));
        assert!(set.is(UPPER_DATA), "the plain sideband is the best it has");
    }

    #[test]
    fn flrig_reads_the_mode_and_sets_the_radios_own_data_mode() {
        let set = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let was_set = std::sync::Arc::clone(&set);
        let (address, received) = fake_flrig(move |method| match method {
            // an FTDX10's, as FLRig names them
            "rig.get_modes" => Some(flrig_value(
                "<array><data><value>LSB</value><value>USB</value><value>CW-U</value>\
                 <value>DATA-L</value><value>DATA-U</value><value>FM</value></data></array>",
            )),
            "rig.get_mode" => Some(flrig_value(
                if was_set.load(std::sync::atomic::Ordering::SeqCst) {
                    "DATA-U"
                } else {
                    "LSB"
                },
            )),
            "rig.set_mode" => {
                was_set.store(true, std::sync::atomic::Ordering::SeqCst);
                Some(flrig_value("<i4>0</i4>"))
            }
            _ => None,
        });
        let mut rig = FlrigPtt::new(&address, std::time::Duration::from_secs(2));
        assert!(rig.reads_mode());
        assert_eq!(
            rig.rig_mode(),
            Some(mode("LSB", Some(Sideband::Lsb), Some(false)))
        );
        let now = rig.set_rig_mode(UPPER_DATA).expect("set");
        assert_eq!(now, mode("DATA-U", Some(Sideband::Usb), Some(true)));
        assert!(set.load(std::sync::atomic::Ordering::SeqCst));
        let bodies = received.lock().expect("log").clone();
        assert!(
            bodies
                .iter()
                .any(|b| b.contains("rig.set_mode") && b.contains("<string>DATA-U</string>")),
            "{bodies:?}"
        );
        // a keying line has no way to ask
        let mut none = NullPtt::default();
        assert!(!none.reads_mode());
        assert!(none.set_rig_mode(UPPER).is_err());
    }

    #[test]
    fn a_yaesu_says_its_agc_mode_filter_and_gains() {
        // the FTDX10 CAT manual's GT, MD, SH, RG, RA and PA: GT's answer is the AGC as it
        // runs, AUTO's choice included
        let yaesu = CatProtocol::Yaesu;
        let asked: Vec<(&str, String)> = yaesu
            .settings_queries()
            .into_iter()
            .map(|(name, query)| (name, String::from_utf8(query).expect("ASCII")))
            .collect();
        let want = [
            ("agc", "GT0;"),
            ("mode", "MD0;"),
            ("width", "SH0;"),
            ("rf_gain", "RG0;"),
            ("attenuator", "RA0;"),
            ("preamp", "PA0;"),
        ];
        assert_eq!(asked.len(), want.len());
        for ((name, query), (want_name, want_query)) in asked.iter().zip(want) {
            assert_eq!((*name, query.as_str()), (want_name, want_query));
        }
        let read = |name: &str, reply: &[u8]| yaesu.parse_setting(name, reply);
        assert_eq!(read("agc", b"GT05;").as_deref(), Some("AUTO-MID"));
        assert_eq!(read("agc", b"GT03;").as_deref(), Some("SLOW"));
        assert_eq!(read("mode", b"MD0C;").as_deref(), Some("DATA-U"));
        assert_eq!(read("mode", b"MD02;").as_deref(), Some("USB"));
        assert_eq!(read("width", b"SH0018;").as_deref(), Some("18"));
        assert_eq!(read("rf_gain", b"RG0255;").as_deref(), Some("255"));
        assert_eq!(read("attenuator", b"RA02;").as_deref(), Some("12 dB"));
        assert_eq!(read("preamp", b"PA00;").as_deref(), Some("IPO"));
        assert_eq!(read("agc", b"?;"), None);
        assert_eq!(read("agc", b"GT09;"), None, "no such setting");
        assert_eq!(
            CatProtocol::Kenwood.settings_queries(),
            Vec::<(&str, Vec<u8>)>::new()
        );
        assert_eq!(CatProtocol::Kenwood.parse_setting("agc", b"GT05;"), None);
    }

    /// A radio that says something new each time its dial is read, as a Kenwood switched on
    /// after the modem started says what it is at its first reading.
    struct Waking {
        reads: u32,
    }

    impl Ptt for Waking {
        fn key(&mut self) -> Result<(), PttError> {
            Ok(())
        }
        fn unkey(&mut self) -> Result<(), PttError> {
            Ok(())
        }
        fn describe(&self) -> String {
            format!("read {} times", self.reads)
        }
        fn frequency_hz(&mut self) -> Option<u64> {
            self.reads += 1;
            Some(7_101_000)
        }
    }

    #[test]
    fn the_keying_thread_keeps_what_the_interface_says_it_is_current() {
        // the panel's footer, Help and the diagnostic bundle read it: a radio identified after
        // start would otherwise be shown as not answering for the life of the daemon
        let mut ptt = ThreadedPtt::spawn(Waking { reads: 0 });
        assert_eq!(ptt.describe(), "read 0 times");
        assert_eq!(ptt.frequency_hz(), Some(7_101_000));
        assert_eq!(ptt.describe(), "read 1 times");
        ptt.request_readings(Asked {
            dial: true,
            ..Asked::default()
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while ptt.take_readings().is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(ptt.describe(), "read 2 times", "a background reading too");
    }

    /// A radio whose S-meter takes `meter` to answer, counting the times it is read.
    struct Metered {
        meter: std::time::Duration,
        reads: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Ptt for Metered {
        fn key(&mut self) -> Result<(), PttError> {
            Ok(())
        }
        fn unkey(&mut self) -> Result<(), PttError> {
            Ok(())
        }
        fn describe(&self) -> String {
            "a radio with a meter".into()
        }
        fn frequency_hz(&mut self) -> Option<u64> {
            Some(7_082_000)
        }
        fn can_tune(&self) -> bool {
            true
        }
        fn s_meter(&mut self) -> Option<SMeter> {
            std::thread::sleep(self.meter);
            let n = self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Some(SMeter {
                value: n as f64,
                scale: "test",
            })
        }
        fn reads_meter(&self) -> bool {
            true
        }
        fn settings(&mut self) -> Vec<(&'static str, String)> {
            vec![("agc", "AUTO-MID".to_owned())]
        }
    }

    /// The readings the keying thread has returned, waited for up to a second.
    fn readings_within_a_second(ptt: &mut ThreadedPtt) -> Vec<Readings> {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(1);
        loop {
            let came = ptt.take_readings();
            if !came.is_empty() || std::time::Instant::now() > until {
                return came;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn the_radio_is_read_in_the_background_and_never_while_keyed() {
        // the S-meter, the dial and the settings a recording keeps: asked without waiting, one
        // question out at a time, and none put to a radio that is keyed
        let reads = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut ptt = ThreadedPtt::spawn(Metered {
            meter: std::time::Duration::from_millis(30),
            reads: reads.clone(),
        });
        assert!(ptt.reads_meter());
        let all = Asked {
            meter: true,
            dial: true,
            settings: true,
            ..Asked::default()
        };
        let began = std::time::Instant::now();
        ptt.request_readings(all);
        ptt.request_readings(all);
        assert!(
            began.elapsed() < std::time::Duration::from_millis(10),
            "the run loop waited {:?} to ask",
            began.elapsed()
        );
        let came = readings_within_a_second(&mut ptt);
        assert_eq!(came.len(), 1, "one question out at a time");
        let reading = &came[0];
        assert_eq!(reading.asked, all);
        assert_eq!(reading.meter.map(|m| m.scale), Some("test"));
        assert_eq!(reading.dial_hz, Some(7_082_000));
        assert_eq!(reading.settings, vec![("agc", "AUTO-MID".to_owned())]);
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(
            ptt.take_readings().is_empty(),
            "the second ask was not sent"
        );

        ptt.key().expect("keyed");
        ptt.request_readings(all);
        let came = readings_within_a_second(&mut ptt);
        assert_eq!(came.len(), 1);
        assert_eq!(
            came[0].asked,
            Asked::default(),
            "nothing asked of a keyed radio"
        );
        assert!(came[0].meter.is_none());
        assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 1);

        ptt.unkey().expect("released");
        ptt.request_readings(Asked {
            meter: true,
            ..Asked::default()
        });
        // a key asked for while a reading is on the wire waits for that one reading at most
        let began = std::time::Instant::now();
        ptt.key().expect("keyed behind one reading");
        assert!(
            began.elapsed() < std::time::Duration::from_millis(500),
            "the key waited {:?}",
            began.elapsed()
        );
        ptt.unkey().expect("released");
        assert!(ptt.fault().is_none(), "a reading is no stuck port");
    }

    #[test]
    fn rigctld_and_flrig_say_the_s_meter_on_their_own_scales() {
        let (address, received) = fake_rigctld();
        let mut rig = RigctldPtt::new(&address, std::time::Duration::from_secs(2));
        assert!(rig.reads_meter());
        let meter = rig.s_meter().expect("a reading");
        assert!((meter.value + 12.0).abs() < 1e-9, "{meter:?}");
        assert_eq!(meter.scale, "Hamlib STRENGTH, dB over S9");
        assert_eq!(
            *received.lock().expect("lock"),
            vec!["l STRENGTH".to_owned()]
        );
        let (address, _) = fake_flrig(|method| {
            (method == "rig.get_smeter").then(|| flrig_value("<string>37</string>"))
        });
        let mut rig = FlrigPtt::new(&address, std::time::Duration::from_secs(2));
        assert!(rig.reads_meter());
        let meter = rig.s_meter().expect("a reading");
        assert!((meter.value - 37.0).abs() < 1e-9, "{meter:?}");
        assert_eq!(meter.scale, "FLRig 0-100, S9 at 50");
        let mut none = NullPtt::default();
        assert!(!none.reads_meter());
        assert!(none.s_meter().is_none());
    }

    #[test]
    fn a_keying_interface_that_would_not_open_refuses_every_key_and_says_why() {
        let mut broken = BrokenPtt::new("cannot open the serial port COM9");
        // it explains itself rather than pretending the radio is there
        assert_eq!(
            broken.fault().as_deref(),
            Some("cannot open the serial port COM9")
        );
        assert!(broken.describe().contains("COM9"));
        // and it never keys: the station copies no audio to the card until keying succeeds,
        // so a station holding one cannot put a signal on the air
        let refused = broken.key().expect_err("it must not key");
        assert_eq!(
            refused,
            PttError::Backend("cannot open the serial port COM9".to_owned())
        );
        // releasing what was never keyed is not an error worth raising
        broken.unkey().expect("unkey is a no-op");
        // a working interface has no fault to report
        assert_eq!(NullPtt::default().fault(), None);
    }

    #[test]
    fn the_null_backend_keys_nothing() {
        let mut ptt = NullPtt::default();
        ptt.key().expect("key");
        assert!(ptt.keyed);
        ptt.unkey().expect("unkey");
        assert!(!ptt.keyed);
    }

    #[test]
    #[should_panic(expected = "the maximum key time must be positive")]
    fn a_watchdog_that_can_never_fire_is_refused() {
        let _ = PttWatchdog::new(NullPtt::default(), 0.0);
    }
}

/// Which control line on a serial port keys the radio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SerialLine {
    /// Request To Send. What most home-made and commercial interfaces use.
    #[default]
    Rts,
    /// Data Terminal Ready. The other common choice.
    Dtr,
    /// Both together, for interfaces that wire them in parallel.
    Both,
}

/// A radio's command set, as bytes on the wire: the published CAT protocols.
///
/// Pure functions, so what goes down the port is tested without a port. The commands are
/// the manufacturers' own: Yaesu's ASCII CAT (`TX1;` keys, `TX0;` releases; `FA;` asks the
/// VFO-A frequency), Kenwood's (`TX;`, `RX;`, `FA;`), and Icom's CI-V frames
/// (`FE FE <rig> <controller> 1C 00 <01|00> FD` to key, `03` to ask the frequency, which
/// comes back as little-endian BCD).
///
/// On a Yaesu the keying command is `TX1;` and only that. The protocol's `TX2` is a
/// *status* the radio reports when something other than CAT keyed it — the microphone,
/// the data jack, a key — and sending it as a command does nothing: an FTDX10 tuned
/// happily over CAT and never keyed, until it was found that Hamlib's `newcat_set_ptt` and
/// flrig's `FTdx10::set_PTT_control` both send `TX1;` for every kind of keying and never
/// `TX2;`. Which input the radio transmits is its mode's business (DATA-U transmits the
/// DATA/USB input), not the keying command's, so there is nothing to choose here.
///
/// On a Kenwood it is the keying command's business. Kenwood's PC control command references
/// for the TS-480, TS-590S/SG, TS-890S and TS-990S agree: `TX0;` is SEND, which transmits the
/// **microphone** input, `TX1;` is DATA SEND, which transmits the data input (ACC2, the DATA
/// connector or USB, as the radio's menu sets), and a plain `TX;` is `TX0;`. A modem's audio
/// arrives on the data input, so `TX;` keyed a TS-480 behind a Digirig with a silent
/// microphone: the radio went to transmit and put out nothing, and the tuner tone tuned
/// nothing (KK4ODA-2, 2026-11-21). `TX1;` is not universal, though: on a TS-2000 it transmits
/// on the sub-receiver's band, and an Elecraft's `TX` takes no parameter. So a Kenwood is
/// asked what it is (`ID;`) and keyed by [`kenwood_keying`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatProtocol {
    /// Yaesu ASCII CAT.
    Yaesu,
    /// Kenwood's ASCII protocol, which Elecraft speaks too.
    Kenwood,
    /// Icom CI-V, addressed to one radio.
    Icom {
        /// The radio's CI-V address.
        address: u8,
    },
}

/// The controller's own CI-V address; `E0` is what every rig-control program uses.
const CIV_CONTROLLER: u8 = 0xE0;

/// Which input a radio keyed over CAT transmits, where its keying command chooses: a Kenwood's
/// DATA SEND (`TX1;`) or SEND (`TX0;`). `[ptt] source`; a Yaesu's and an Icom's mode chooses
/// instead, and they ignore it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CatInput {
    /// The data input: ACC2, the DATA connector or USB, as the radio's menu sets. Where a
    /// modem's audio arrives.
    #[default]
    Data,
    /// The microphone.
    Mic,
}

/// The radios that speak Kenwood's commands, by the number each answers to `ID;`, with its name
/// and whether its `TX1;` is DATA SEND, all as their makers publish them: Kenwood's PC control
/// command references for the TS-480 (020), TS-590S (021), TS-990S (022), TS-590SG (023) and
/// TS-890S (024), whose `TX1;` transmits the data input; the TS-2000's (019), whose `TX1;`
/// transmits on the sub-receiver's band; and Elecraft's programmer's references for the K3,
/// KX3, KX2 and K4, which answer `ID017;` and whose `TX;` takes no parameter.
const KENWOOD_RADIOS: [(u16, &str, bool); 7] = [
    (17, "Elecraft", false),
    (19, "TS-2000", false),
    (20, "TS-480", true),
    (21, "TS-590S", true),
    (22, "TS-990S", true),
    (23, "TS-590SG", true),
    (24, "TS-890S", true),
];

/// The name of the radio that answered `ID;` with `id`, when its maker publishes it.
#[must_use]
pub fn kenwood_radio(id: u16) -> Option<&'static str> {
    KENWOOD_RADIOS
        .iter()
        .find(|(n, _, _)| *n == id)
        .map(|&(_, name, _)| name)
}

/// The command that keys a radio speaking Kenwood's commands, from its answer to `ID;` (`None`
/// when it has not answered) and the input asked for.
///
/// `TX1;` (DATA SEND) or `TX0;` (SEND) only where the radio's reference says `TX1;` is DATA
/// SEND; everywhere else the plain `TX;`, as every radio on this protocol was keyed before:
/// one that has not said what it is might be a TS-2000, whose `TX1;` would transmit on
/// another band.
#[must_use]
pub fn kenwood_keying(id: Option<u16>, input: CatInput) -> &'static [u8] {
    let data_send = id.is_some_and(|id| KENWOOD_RADIOS.iter().any(|&(n, _, data)| n == id && data));
    match (data_send, input) {
        (true, CatInput::Data) => b"TX1;",
        (true, CatInput::Mic) => b"TX0;",
        (false, _) => b"TX;",
    }
}

impl CatProtocol {
    /// The bytes that put the radio into transmit, or take it out. A Kenwood's are the plain
    /// `TX;` and `RX;` here: what keys one that has said what it is, is [`kenwood_keying`]'s.
    #[must_use]
    pub fn keying(self, keyed: bool) -> Vec<u8> {
        match self {
            Self::Yaesu => {
                if keyed {
                    b"TX1;".to_vec()
                } else {
                    b"TX0;".to_vec()
                }
            }
            Self::Kenwood => {
                if keyed {
                    b"TX;".to_vec()
                } else {
                    b"RX;".to_vec()
                }
            }
            Self::Icom { address } => vec![
                0xFE,
                0xFE,
                address,
                CIV_CONTROLLER,
                0x1C,
                0x00,
                u8::from(keyed),
                0xFD,
            ],
        }
    }

    /// The bytes that ask for the operating frequency.
    #[must_use]
    pub fn frequency_query(self) -> Vec<u8> {
        match self {
            Self::Yaesu | Self::Kenwood => b"FA;".to_vec(),
            Self::Icom { address } => vec![0xFE, 0xFE, address, CIV_CONTROLLER, 0x03, 0xFD],
        }
    }

    /// The bytes that ask the radio what it is: Kenwood's `ID;`, which Elecraft answers too.
    /// None for the others: what keys them does not depend on the model.
    #[must_use]
    pub fn identity_query(self) -> Option<Vec<u8>> {
        (self == Self::Kenwood).then(|| b"ID;".to_vec())
    }

    /// The number in a Kenwood's answer to `ID;`: `ID020;` is 20. Nothing for `?;` or for
    /// what a radio in auto-information mode said on its own.
    #[must_use]
    pub fn parse_identity(self, reply: &[u8]) -> Option<u16> {
        if self != Self::Kenwood {
            return None;
        }
        let text = std::str::from_utf8(reply).ok()?;
        let rest = &text[text.find("ID")? + 2..];
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if digits.is_empty() || !rest[digits.len()..].starts_with(';') {
            return None;
        }
        digits.parse().ok()
    }

    /// The stop bits the radio's port runs with at `baud`: two at 4800 on a Kenwood, one
    /// otherwise. The TS-480's reference: "4800 bps must be configured as 2 stop bits"; the
    /// TS-890S's allows two only at 4800. A radio expecting one takes two as a longer pause.
    #[must_use]
    pub fn stop_bits(self, baud: u32) -> serialport::StopBits {
        if self == Self::Kenwood && baud == 4800 {
            serialport::StopBits::Two
        } else {
            serialport::StopBits::One
        }
    }

    /// The command that tunes VFO A to `hz`: nine digits on a Yaesu, eleven on a
    /// Kenwood, and CI-V command 05 with the frequency as five BCD bytes, least
    /// significant first, on an Icom — the same layout its frequency answer uses.
    #[must_use]
    pub fn frequency_set(self, hz: u64) -> Vec<u8> {
        match self {
            Self::Yaesu => format!("FA{hz:09};").into_bytes(),
            Self::Kenwood => format!("FA{hz:011};").into_bytes(),
            Self::Icom { address } => {
                let mut bytes = vec![0xFE, 0xFE, address, CIV_CONTROLLER, 0x05];
                let mut rest = hz;
                for _ in 0..5 {
                    let pair = u8::try_from(rest % 100).unwrap_or(0);
                    rest /= 100;
                    bytes.push(((pair / 10) << 4) | (pair % 10));
                }
                bytes.push(0xFD);
                bytes
            }
        }
    }

    /// The frequency in hertz from the radio's answer, if the answer is one.
    #[must_use]
    pub fn parse_frequency(self, reply: &[u8]) -> Option<u64> {
        match self {
            Self::Yaesu | Self::Kenwood => {
                // `FA014107000;` on a Yaesu, `FA00014107000;` on a Kenwood: the digits
                // between the command and the terminator are the frequency in hertz
                let text = std::str::from_utf8(reply).ok()?;
                let start = text.find("FA")? + 2;
                let digits: String = text[start..]
                    .chars()
                    .take_while(char::is_ascii_digit)
                    .collect();
                if digits.is_empty() {
                    return None;
                }
                digits.parse().ok()
            }
            Self::Icom { address } => {
                // FE FE E0 <rig> 03 <bcd × 5, least significant byte first> FD
                let start = reply
                    .windows(5)
                    .position(|w| w == [0xFE, 0xFE, CIV_CONTROLLER, address, 0x03])?;
                let data = &reply[start + 5..];
                let end = data.iter().position(|&b| b == 0xFD)?;
                let bcd = &data[..end];
                if bcd.len() < 4 {
                    return None;
                }
                let mut hz: u64 = 0;
                for &byte in bcd.iter().rev() {
                    let (high, low) = (u64::from(byte >> 4), u64::from(byte & 0x0F));
                    if high > 9 || low > 9 {
                        return None;
                    }
                    hz = hz * 100 + high * 10 + low;
                }
                Some(hz)
            }
        }
    }

    /// Whether the radio answers a keying command at all, so a missing answer means
    /// something. Yaesu and Kenwood radios say nothing on success; an Icom always answers
    /// `FB` (done) or `FA` (refused).
    #[must_use]
    pub fn acknowledges_keying(self) -> bool {
        matches!(self, Self::Icom { .. })
    }

    /// Whether `got` holds the radio's answer to `query`, so reading can stop.
    ///
    /// Not the first terminator to arrive: an Icom set to echo its commands (CI-V USB Echo
    /// Back) sends each one back before answering, and one with CI-V transceive on — an
    /// IC-7300's default — announces every turn of its dial and change of mode to address
    /// 00, between our exchanges or in the middle of one. Its answer is the frame addressed
    /// to this controller from the radio. A Yaesu or Kenwood answers with the query's own
    /// two letters, or `?;` for a command it refused; a Kenwood also `E;` for a garbled one and
    /// `O;` for one it could not finish (its references' error messages); a radio left in
    /// auto-information mode by another program reports on its own in between.
    #[must_use]
    pub fn reply_complete(self, query: &[u8], got: &[u8]) -> bool {
        match self {
            Self::Icom { address } => {
                // BCD data never holds FE, so the header cannot turn up inside a frame
                let header = [0xFE, 0xFE, CIV_CONTROLLER, address];
                got.windows(header.len())
                    .position(|w| w == header)
                    .is_some_and(|start| got[start + header.len()..].contains(&0xFD))
            }
            Self::Yaesu | Self::Kenwood => {
                let name = &query[..query.len().min(2)];
                let answered = got
                    .windows(2)
                    .enumerate()
                    .any(|(at, w)| w == name && got[at..].contains(&b';'));
                // `E` and `O` are letters an answer can end in, so only a whole message counts:
                // the pieces between terminators, the last of which is still arriving
                let pieces: Vec<&[u8]> = got.split(|&b| b == b';').collect();
                let kenwood_error = self == Self::Kenwood
                    && pieces[..pieces.len() - 1]
                        .iter()
                        .any(|&piece| piece == b"E" || piece == b"O");
                answered || got.windows(2).any(|w| w == b"?;") || kenwood_error
            }
        }
    }

    /// Whether a CI-V answer says the command was carried out.
    #[must_use]
    pub fn keying_accepted(self, reply: &[u8]) -> bool {
        match self {
            Self::Icom { address } => reply
                .windows(6)
                .any(|w| w == [0xFE, 0xFE, CIV_CONTROLLER, address, 0xFB, 0xFD]),
            _ => true,
        }
    }

    /// What an Icom's answer to a tuning command says: FB is taken, FA (NG) addressed to this
    /// controller is the radio refusing the dial, and anything else — nothing, an echo of the
    /// command, a transceive broadcast — is no answer, which says nothing of the dial.
    ///
    /// # Errors
    /// [`PttError::Refused`] on NG, [`PttError::Backend`] on no answer; `port` names the port.
    pub fn tune_answer(self, port: &str, reply: &[u8]) -> Result<(), PttError> {
        if self.keying_accepted(reply) {
            return Ok(());
        }
        let refused = match self {
            Self::Icom { address } => reply
                .windows(6)
                .any(|w| w == [0xFE, 0xFE, CIV_CONTROLLER, address, 0xFA, 0xFD]),
            Self::Yaesu | Self::Kenwood => false,
        };
        if refused {
            Err(PttError::Refused(format!(
                "{port}: the radio refused the frequency (answer {reply:02X?})"
            )))
        } else {
            Err(PttError::Backend(format!(
                "{port}: the radio did not answer the frequency (answer {reply:02X?})"
            )))
        }
    }

    /// The bytes that ask whether the radio is transmitting (ADR-0141): `TX;` on a Yaesu,
    /// `IF;` on a Kenwood (the transmit digit is one of many it answers), CI-V `1C 00` on an
    /// Icom.
    #[must_use]
    pub fn transmit_query(self) -> Vec<u8> {
        match self {
            Self::Yaesu => b"TX;".to_vec(),
            Self::Kenwood => b"IF;".to_vec(),
            Self::Icom { address } => vec![0xFE, 0xFE, address, CIV_CONTROLLER, 0x1C, 0x00, 0xFD],
        }
    }

    /// Whether the radio's answer says it is transmitting: a Yaesu's `TX0;` is receiving and
    /// `TX1;` or `TX2;` transmitting (its own CAT key, or the microphone's and anything else);
    /// a Kenwood's `IF;` answer carries `0` or `1` tenth from its end (P7 of the 35 characters
    /// after `IF`); an Icom's `1C 00` answer has `00` or `01`. `None` for anything else.
    #[must_use]
    pub fn parse_transmit(self, reply: &[u8]) -> Option<bool> {
        match self {
            Self::Yaesu => {
                let text = std::str::from_utf8(reply).ok()?;
                let start = text.find("TX")? + 2;
                match &text.as_bytes()[start..] {
                    [b'0', b';', ..] => Some(false),
                    [b'1' | b'2', b';', ..] => Some(true),
                    _ => None,
                }
            }
            Self::Kenwood => {
                let text = std::str::from_utf8(reply).ok()?;
                let start = text.find("IF")? + 2;
                let body = text[start..].split(';').next()?.as_bytes();
                if body.len() < 30 {
                    return None;
                }
                match body[body.len() - 10] {
                    b'0' => Some(false),
                    b'1' => Some(true),
                    _ => None,
                }
            }
            Self::Icom { address } => {
                let header = [0xFE, 0xFE, CIV_CONTROLLER, address, 0x1C, 0x00];
                let start = reply.windows(header.len()).position(|w| w == header)?;
                match reply[start + header.len()..] {
                    [0x00, 0xFD, ..] => Some(false),
                    [0x01, 0xFD, ..] => Some(true),
                    _ => None,
                }
            }
        }
    }

    /// The bytes that ask for the power setting (ADR-0143): `PC;` on a Yaesu and a Kenwood,
    /// which answer `PC` and the watts in three digits (Kenwood's PC control command
    /// references: 005 to 100, to 200 on a TS-480HX; the FTDX10 CAT manual: 005 to 100). None
    /// on an Icom, whose `14 0A` is a share of the radio's own maximum, not watts.
    #[must_use]
    pub fn power_query(self) -> Option<Vec<u8>> {
        match self {
            Self::Yaesu | Self::Kenwood => Some(b"PC;".to_vec()),
            Self::Icom { .. } => None,
        }
    }

    /// The watts in the radio's answer to [`Self::power_query`]: `PC` and exactly three
    /// digits. Another form (a radio that puts a band or a mode before the digits) is `None`:
    /// no reading, never a wrong one.
    #[must_use]
    pub fn parse_power(self, reply: &[u8]) -> Option<f64> {
        if matches!(self, Self::Icom { .. }) {
            return None;
        }
        let text = std::str::from_utf8(reply).ok()?;
        let start = text.find("PC")? + 2;
        let digits = text[start..].split(';').next()?;
        if digits.len() != 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        digits.parse::<f64>().ok()
    }

    /// The bytes that ask for the S-meter: `SM0;` (the main receiver) on a Yaesu and a
    /// Kenwood, CI-V `15 02` on an Icom.
    #[must_use]
    pub fn s_meter_query(self) -> Vec<u8> {
        match self {
            Self::Yaesu | Self::Kenwood => b"SM0;".to_vec(),
            Self::Icom { address } => vec![0xFE, 0xFE, address, CIV_CONTROLLER, 0x15, 0x02, 0xFD],
        }
    }

    /// The S-meter reading in the radio's answer, if the answer is one: `SM0` and three digits
    /// on a Yaesu (`SM0123;`, 000–255), four on a Kenwood; on an Icom, four BCD digits in two
    /// bytes, most significant first, 0000–0255.
    #[must_use]
    pub fn parse_s_meter(self, reply: &[u8]) -> Option<f64> {
        match self {
            Self::Yaesu | Self::Kenwood => {
                let text = std::str::from_utf8(reply).ok()?;
                let start = text.find("SM0")? + 3;
                let digits: String = text[start..]
                    .chars()
                    .take_while(char::is_ascii_digit)
                    .collect();
                (!digits.is_empty())
                    .then(|| digits.parse::<u32>().ok().map(f64::from))
                    .flatten()
            }
            Self::Icom { address } => {
                let header = [0xFE, 0xFE, CIV_CONTROLLER, address, 0x15, 0x02];
                let start = reply.windows(header.len()).position(|w| w == header)?;
                let data = &reply[start + header.len()..];
                let end = data.iter().position(|&b| b == 0xFD)?;
                let [high, low] = data[..end] else {
                    return None;
                };
                let mut value = 0u32;
                for byte in [high, low] {
                    let (tens, units) = (byte >> 4, byte & 0x0F);
                    if tens > 9 || units > 9 {
                        return None;
                    }
                    value = value * 100 + u32::from(tens) * 10 + u32::from(units);
                }
                Some(f64::from(value))
            }
        }
    }

    /// The scale an S-meter reading is on.
    #[must_use]
    pub fn s_meter_scale(self) -> &'static str {
        match self {
            Self::Yaesu => "Yaesu SM0, 0-255",
            Self::Kenwood => "Kenwood SM0, the radio's own steps",
            Self::Icom { .. } => "Icom CI-V 15 02, 0-255 (S9 at 120 on most)",
        }
    }

    /// The settings this dialect can be asked for, by name, with the bytes that ask: on a
    /// Yaesu the AGC as it is running (`GT0;` — what AUTO picked, too), the mode (`MD0;`), the
    /// filter width (`SH0;`), the RF gain (`RG0;`), the attenuator (`RA0;`) and the preamp
    /// (`PA0;`), the FTDX10's published commands. None on the others: their answers differ from
    /// model to model.
    #[must_use]
    pub fn settings_queries(self) -> Vec<(&'static str, Vec<u8>)> {
        match self {
            Self::Yaesu => YAESU_SETTINGS
                .iter()
                .map(|&(name, command)| (name, format!("{command};").into_bytes()))
                .collect(),
            Self::Kenwood | Self::Icom { .. } => Vec::new(),
        }
    }

    /// A setting's value in the radio's answer, by the name [`Self::settings_queries`] gave
    /// it: the AGC, mode, attenuator and preamp by their names in the CAT manual, the RF gain
    /// as 0–255 and the width as the manual's table index (its hertz depend on the mode).
    #[must_use]
    pub fn parse_setting(self, name: &str, reply: &[u8]) -> Option<String> {
        if self != Self::Yaesu {
            return None;
        }
        let command = YAESU_SETTINGS.iter().find(|(n, _)| *n == name)?.1;
        let text = std::str::from_utf8(reply).ok()?;
        let start = text.find(command)? + command.len();
        let value: String = text[start..].chars().take_while(|&c| c != ';').collect();
        let pick = |names: &[&str]| -> Option<String> {
            let index = usize::from_str_radix(&value, 16).ok()?;
            names.get(index).map(|&n| n.to_owned())
        };
        match name {
            // the answer's P3: what the AGC is running at, AUTO's choice included
            "agc" => pick(&[
                "OFF",
                "FAST",
                "MID",
                "SLOW",
                "AUTO-FAST",
                "AUTO-MID",
                "AUTO-SLOW",
            ]),
            "mode" => pick(&YAESU_MODES).filter(|m| !m.is_empty()),
            "attenuator" => pick(&["OFF", "6 dB", "12 dB", "18 dB"]),
            "preamp" => pick(&["IPO", "AMP 1", "AMP 2"]),
            // `RG0nnn;`, 000–255
            "rf_gain" => value.parse::<u16>().ok().map(|v| v.to_string()),
            // `SH00nn;`: a fixed 0, then the index into the manual's width table
            "width" => value
                .get(1..)
                .and_then(|index| index.parse::<u8>().ok())
                .map(|index| index.to_string()),
            _ => None,
        }
    }

    /// The bytes that ask for the operating mode: `MD0;` on a Yaesu, `MD;` on a Kenwood
    /// (`OM0;` on a TS-890S or TS-990S; `id` is its answer to `ID;`), CI-V `04` on an Icom.
    #[must_use]
    pub fn mode_query(self, id: Option<u16>) -> Vec<u8> {
        match self {
            Self::Yaesu => b"MD0;".to_vec(),
            Self::Kenwood if kenwood_om(id) => b"OM0;".to_vec(),
            Self::Kenwood => b"MD;".to_vec(),
            Self::Icom { address } => vec![0xFE, 0xFE, address, CIV_CONTROLLER, 0x04, 0xFD],
        }
    }

    /// The mode in the radio's answer to [`Self::mode_query`]. An Icom's data flag is not in
    /// it but in its answer to `1A 06` ([`Self::parse_data_mode`]); a Kenwood's is left unsaid,
    /// since its keying command picks the input (`TX1;`, DATA SEND).
    #[must_use]
    pub fn parse_mode(self, id: Option<u16>, reply: &[u8]) -> Option<RigMode> {
        let mode = |name: &str, sideband: Option<Sideband>, data: Option<bool>| {
            (!name.is_empty()).then(|| RigMode {
                name: name.to_owned(),
                sideband,
                data,
            })
        };
        match self {
            Self::Yaesu => {
                let index = digit_after(reply, "MD0", 16)?;
                let (sideband, data) = match index {
                    1 => (Some(Sideband::Lsb), Some(false)),
                    2 => (Some(Sideband::Usb), Some(false)),
                    8 => (Some(Sideband::Lsb), Some(true)),
                    12 => (Some(Sideband::Usb), Some(true)),
                    _ => (None, None),
                };
                mode(YAESU_MODES[index], sideband, data)
            }
            Self::Kenwood if kenwood_om(id) => {
                let index = digit_after(reply, "OM0", 16)?;
                let sideband = match index {
                    1 | 12 => Some(Sideband::Lsb),
                    2 | 13 => Some(Sideband::Usb),
                    _ => None,
                };
                mode(KENWOOD_OM_MODES[index], sideband, None)
            }
            Self::Kenwood => {
                let index = digit_after(reply, "MD", 10)?;
                if matches!(index, 6 | 9) && !kenwood_proper(id) {
                    // an Elecraft's DATA, or a radio that has not said what it is
                    return None;
                }
                let sideband = match index {
                    1 => Some(Sideband::Lsb),
                    2 => Some(Sideband::Usb),
                    _ => None,
                };
                mode(KENWOOD_MODES[index], sideband, None)
            }
            Self::Icom { address } => {
                let header = [0xFE, 0xFE, CIV_CONTROLLER, address, 0x04];
                let start = reply.windows(header.len()).position(|w| w == header)?;
                let code = *reply.get(start + header.len())?;
                if code == 0xFD {
                    return None;
                }
                let name = ICOM_MODES
                    .iter()
                    .find(|&&(c, _)| c == code)
                    .map_or_else(|| format!("mode {code:02X}"), |&(_, n)| n.to_owned());
                let sideband = match code {
                    0x00 => Some(Sideband::Lsb),
                    0x01 => Some(Sideband::Usb),
                    _ => None,
                };
                mode(&name, sideband, None)
            }
        }
    }

    /// The bytes that ask an Icom whether its data mode is on: CI-V `1A 06`. None for the
    /// others, whose mode says it.
    #[must_use]
    pub fn data_mode_query(self) -> Option<Vec<u8>> {
        match self {
            Self::Icom { address } => {
                Some(vec![0xFE, 0xFE, address, CIV_CONTROLLER, 0x1A, 0x06, 0xFD])
            }
            Self::Yaesu | Self::Kenwood => None,
        }
    }

    /// Whether an Icom's answer to `1A 06` says its data mode is on (`01`–`03`, D1–D3) or off
    /// (`00`). `None` for NG: a radio without one.
    #[must_use]
    pub fn parse_data_mode(self, reply: &[u8]) -> Option<bool> {
        let Self::Icom { address } = self else {
            return None;
        };
        let header = [0xFE, 0xFE, CIV_CONTROLLER, address, 0x1A, 0x06];
        let start = reply.windows(header.len()).position(|w| w == header)?;
        match *reply.get(start + header.len())? {
            0x00 => Some(false),
            0x01..=0x03 => Some(true),
            _ => None,
        }
    }

    /// The command that puts the radio in `want`'s mode, coming from `from`: `MD0C;` (DATA-U),
    /// `MD02;` (USB), `MD08;` or `MD01;` on a Yaesu; `MD2;` or `MD1;` on a Kenwood, or on one
    /// that takes `OM0` the data variant when it was in one (`OM0D;`) and `OM02;` when not; CI-V
    /// `06 01` or `06 00` on an Icom, whose data mode is a command of its own
    /// ([`Self::data_mode_set`]).
    #[must_use]
    pub fn mode_set(self, id: Option<u16>, want: ModeWant, from: Option<&RigMode>) -> Vec<u8> {
        let upper = want.sideband == Sideband::Usb;
        match self {
            Self::Yaesu => {
                let digit = match (upper, want.data) {
                    (true, true) => 'C',
                    (true, false) => '2',
                    (false, true) => '8',
                    (false, false) => '1',
                };
                format!("MD0{digit};").into_bytes()
            }
            Self::Kenwood if kenwood_om(id) => {
                let data = from.is_some_and(|m| m.name.ends_with("-D"));
                let digit = match (upper, data) {
                    (true, true) => 'D',
                    (true, false) => '2',
                    (false, true) => 'C',
                    (false, false) => '1',
                };
                format!("OM0{digit};").into_bytes()
            }
            Self::Kenwood => {
                if upper {
                    b"MD2;".to_vec()
                } else {
                    b"MD1;".to_vec()
                }
            }
            Self::Icom { address } => vec![
                0xFE,
                0xFE,
                address,
                CIV_CONTROLLER,
                0x06,
                u8::from(upper),
                0xFD,
            ],
        }
    }

    /// The command that turns an Icom's data mode on (D1, with the first filter) or off: CI-V
    /// `1A 06 01 01` or `1A 06 00 00`. None for the others.
    #[must_use]
    pub fn data_mode_set(self, data: bool) -> Option<Vec<u8>> {
        match self {
            Self::Icom { address } => {
                let on = u8::from(data);
                Some(vec![
                    0xFE,
                    0xFE,
                    address,
                    CIV_CONTROLLER,
                    0x1A,
                    0x06,
                    on,
                    on,
                    0xFD,
                ])
            }
            Self::Yaesu | Self::Kenwood => None,
        }
    }
}

/// The digit, in `radix`, that follows `tag` in a radio's answer, when the answer ends there:
/// `MD0C;` is 12 after `MD0` in hex, `MD2;` is 2 after `MD`.
fn digit_after(reply: &[u8], tag: &str, radix: u32) -> Option<usize> {
    let text = std::str::from_utf8(reply).ok()?;
    let rest = &text[text.find(tag)? + tag.len()..];
    let mut chars = rest.chars();
    let digit = chars.next()?.to_digit(radix)?;
    (chars.next() == Some(';')).then_some(digit as usize)
}

/// A Yaesu's modes by the hex digit `MD0` answers with and takes, as the FTDX10's CAT manual
/// names them; the FT-991A, FT-891, FT-710 and FTDX101 use the same digits.
const YAESU_MODES: [&str; 16] = [
    "",
    "LSB",
    "USB",
    "CW-U",
    "FM",
    "AM",
    "RTTY-L",
    "CW-L",
    "DATA-L",
    "RTTY-U",
    "DATA-FM",
    "FM-N",
    "DATA-U",
    "AM-N",
    "PSK",
    "DATA-FM-N",
];

/// A Kenwood's modes by the digit `MD` answers with (the TS-480's, TS-590S's and TS-2000's
/// references; Elecraft's for 1–5 and 7). 6 and 9 are FSK on a Kenwood and DATA on an
/// Elecraft, so they are named only for a radio that said it is a Kenwood.
const KENWOOD_MODES: [&str; 10] = [
    "", "LSB", "USB", "CW", "FM", "AM", "FSK", "CW-R", "", "FSK-R",
];

/// The modes of a Kenwood that takes `OM0` (the TS-890S's and TS-990S's references), by its
/// hex digit.
const KENWOOD_OM_MODES: [&str; 16] = [
    "", "LSB", "USB", "CW", "FM", "AM", "FSK", "CW-R", "", "FSK-R", "PSK", "PSK-R", "LSB-D",
    "USB-D", "FM-D", "AM-D",
];

/// An Icom's modes by the byte CI-V command `04` answers with and `06` takes (the IC-7300's
/// CI-V reference, which earlier Icoms share for these).
const ICOM_MODES: [(u8, &str); 11] = [
    (0x00, "LSB"),
    (0x01, "USB"),
    (0x02, "AM"),
    (0x03, "CW"),
    (0x04, "RTTY"),
    (0x05, "FM"),
    (0x06, "WFM"),
    (0x07, "CW-R"),
    (0x08, "RTTY-R"),
    (0x17, "DV"),
    (0x22, "DD"),
];

/// Whether a radio speaking Kenwood's commands takes `OM0;` for its mode rather than `MD;`: the
/// TS-990S (022) and the TS-890S (024).
fn kenwood_om(id: Option<u16>) -> bool {
    matches!(id, Some(22 | 24))
}

/// Whether a radio speaking Kenwood's commands said it is a Kenwood, whose `MD6`/`MD9` are FSK.
fn kenwood_proper(id: Option<u16>) -> bool {
    id.is_some_and(|id| (19..=24).contains(&id))
}

/// What a mode's name says of the modem's audio, for an interface that names modes in words:
/// rigctld's (Hamlib's `USB`, `PKTUSB`, `LSB`, `CW`) and `FLRig`'s, which are the radio's own
/// (`DATA-U`, `USB-D`, `PKT-U`, `DIGU`, `USER-U`). `None` for a name that does not say its
/// sideband: an Elecraft's `DATA`, a `DIG` or `PKT` alone, an SDR's `IQ`.
#[must_use]
pub fn mode_from_name(name: &str) -> Option<RigMode> {
    let word: String = name
        .trim()
        .to_ascii_uppercase()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    if word.is_empty() {
        return None;
    }
    let mode = |sideband: Option<Sideband>, data: bool| {
        Some(RigMode {
            name: name.trim().to_owned(),
            sideband,
            data: sideband.map(|_| data),
        })
    };
    // whatever else the name says, these send no sideband of the modem's audio
    let other = [
        "CW", "RTTY", "FSK", "AM", "FM", "ECSS", "ISB", "DSB", "PSK", "FAX",
    ];
    if other.iter().any(|w| word.contains(w)) {
        return mode(None, false);
    }
    let data = ["DATA", "PKT", "DIG", "USER"]
        .iter()
        .any(|w| word.contains(w))
        || word.contains("USBD")
        || word.contains("LSBD")
        || word.starts_with("DUSB")
        || word.starts_with("DLSB");
    if word.contains("USB") {
        mode(Some(Sideband::Usb), data)
    } else if word.contains("LSB") {
        mode(Some(Sideband::Lsb), data)
    } else if data && word.ends_with('U') {
        mode(Some(Sideband::Usb), true)
    } else if data && word.ends_with('L') {
        mode(Some(Sideband::Lsb), true)
    } else {
        None
    }
}

/// The Yaesu settings a recording keeps, and the command that reads each (answer: the same
/// letters and digit, then the value).
const YAESU_SETTINGS: [(&str, &str); 6] = [
    ("agc", "GT0"),
    ("mode", "MD0"),
    ("width", "SH0"),
    ("rf_gain", "RG0"),
    ("attenuator", "RA0"),
    ("preamp", "PA0"),
];

/// The longest a radio's answer is waited for, however much else it is saying meanwhile.
const REPLY_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// Read from `read` until `complete` says the answer is in, a read comes back empty or
/// times out, or `deadline` passes: what has arrived by then is the answer.
///
/// # Errors
/// A read that fails for another reason than a timeout.
fn collect_reply(
    mut read: impl FnMut(&mut [u8]) -> std::io::Result<usize>,
    complete: impl Fn(&[u8]) -> bool,
    deadline: std::time::Instant,
) -> std::io::Result<Vec<u8>> {
    let mut buffer = [0u8; 64];
    let mut got = Vec::new();
    while !complete(&got) && std::time::Instant::now() < deadline {
        match read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => got.extend_from_slice(&buffer[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => break,
            Err(e) => return Err(e),
        }
    }
    Ok(got)
}

/// What a dial read back after a tune says of it: taken when within 10 Hz of `asked`, refused
/// when it is another (a locked VFO, a band the radio has not got), and nothing known when the
/// radio did not answer — a radio just out of transmit can miss the question (ADR-0129 §13).
fn read_back(path: &str, asked: u64, read: Option<u64>) -> Result<(), PttError> {
    match read {
        Some(now) if now.abs_diff(asked) <= 10 => Ok(()),
        Some(now) => Err(PttError::Refused(format!(
            "{path}: the radio reads {now} Hz after being asked for {asked}; a locked VFO or a \
             band the radio has not got"
        ))),
        None => Err(PttError::Backend(format!(
            "{path}: the radio did not answer after the frequency was set"
        ))),
    }
}

/// What a radio speaking Kenwood's commands has said of itself, in answer to `ID;`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Identity {
    /// No answer, after this many questions. Asked again when the radio next answers a
    /// reading — one switched on after the modem started — up to [`ID_TRIES`] times.
    Silent(u8),
    /// Its number.
    Known(u16),
    /// `?;`: a radio that does not say. Not asked again.
    Unsaid,
}

impl Identity {
    fn id(self) -> Option<u16> {
        match self {
            Self::Known(id) => Some(id),
            Self::Silent(_) | Self::Unsaid => None,
        }
    }
}

/// How many times a Kenwood that answers other questions is asked what it is.
const ID_TRIES: u8 = 3;

/// What keys a radio speaking Kenwood's commands, and why, for the operator: the radio it says
/// it is, the command, and the input that command transmits.
fn describe_kenwood(identity: Identity, input: CatInput) -> String {
    let radio = match identity {
        Identity::Known(id) => {
            kenwood_radio(id).map_or_else(|| format!("radio ID {id:03}"), str::to_owned)
        }
        Identity::Silent(_) => "no answer from the radio".to_owned(),
        Identity::Unsaid => "the radio does not say what it is".to_owned(),
    };
    let command = kenwood_keying(identity.id(), input);
    let what = match (command, identity) {
        (b"TX1;", _) => " (DATA SEND: the data input)",
        (b"TX0;", _) => " (SEND: the microphone)",
        (_, Identity::Silent(_)) => " (SEND: the microphone, on most Kenwoods)",
        _ => "",
    };
    format!(
        "{radio}, keyed with {}{what}",
        String::from_utf8_lossy(command)
    )
}

/// Keying a radio with its own commands over its CAT port.
pub struct CatPtt {
    path: String,
    protocol: CatProtocol,
    port: Box<dyn serialport::SerialPort>,
    /// The input a Kenwood is keyed to transmit.
    input: CatInput,
    /// What a Kenwood said it is.
    identity: Identity,
    /// The radio refused its data mode once: it has none, and its plain sideband is its mode.
    no_data_mode: bool,
}

impl std::fmt::Debug for CatPtt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CatPtt")
            .field("path", &self.path)
            .field("protocol", &self.protocol)
            .field("identity", &self.identity)
            .finish_non_exhaustive()
    }
}

impl CatPtt {
    /// Open the port at the radio's CAT rate, make sure the radio is receiving, and ask a
    /// Kenwood what it is. `input` is the input a Kenwood is keyed to transmit.
    ///
    /// # Errors
    /// If the port cannot be opened, or the radio refuses the first command.
    pub fn open(
        path: &str,
        baud: u32,
        protocol: CatProtocol,
        input: CatInput,
    ) -> Result<Self, PttError> {
        let mut port = serialport::new(path, baud)
            .stop_bits(protocol.stop_bits(baud))
            .timeout(std::time::Duration::from_millis(300))
            .open()
            .map_err(|e| {
                PttError::Backend(format!(
                    "cannot open the CAT port {path} ({e}). `aetherd --list-ports` shows what \
                     is there; a port that exists but will not open is usually held by another \
                     program, such as a rig-control or logging one"
                ))
            })?;
        // RTS and DTR down, as SerialPtt leaves its lines: an interface such as a Digirig keys
        // the radio from one of them on the very port that carries CAT, and Linux and macOS
        // raise both when a port opens — the radio would sit keyed while the modem believed it
        // released, and no watchdog would see it. Windows opens the port with both down
        // already. Best effort: a virtual port may have no lines to set.
        let _ = port.write_request_to_send(false);
        let _ = port.write_data_terminal_ready(false);
        let mut ptt = Self {
            path: path.to_owned(),
            protocol,
            port,
            input,
            identity: Identity::Silent(0),
            no_data_mode: false,
        };
        ptt.set(false)?;
        ptt.identify();
        Ok(ptt)
    }

    /// Ask a Kenwood what it is, which decides how it is keyed: at open, and again after it
    /// answers a reading if it had not answered this.
    fn identify(&mut self) {
        let Some(query) = self.protocol.identity_query() else {
            return;
        };
        let Identity::Silent(asked) = self.identity else {
            return;
        };
        if asked >= ID_TRIES {
            return;
        }
        let reply = self.ask(&query).unwrap_or_default();
        self.identity = match self.protocol.parse_identity(&reply) {
            Some(id) => Identity::Known(id),
            None if reply.windows(2).any(|w| w == b"?;") => Identity::Unsaid,
            None => Identity::Silent(asked + 1),
        };
    }

    /// The command that keys the radio: a Kenwood's by what it said it is.
    fn key_command(&self) -> Vec<u8> {
        match self.protocol {
            CatProtocol::Kenwood => kenwood_keying(self.identity.id(), self.input).to_vec(),
            protocol => protocol.keying(true),
        }
    }

    fn set(&mut self, keyed: bool) -> Result<(), PttError> {
        use std::io::{Read as _, Write as _};

        let command = if keyed {
            self.key_command()
        } else {
            self.protocol.keying(false)
        };
        // what the radio said on its own since the last exchange is not this answer: read
        // first, a transceive broadcast from a turn of the dial was taken for it, the key
        // was reported refused and the burst dropped
        let _ = self.port.clear(serialport::ClearBuffer::Input);
        self.port
            .write_all(&command)
            .and_then(|()| self.port.flush())
            .map_err(|e| PttError::Backend(format!("{}: {e}", self.path)))?;
        if !self.protocol.acknowledges_keying() {
            return Ok(());
        }
        let protocol = self.protocol;
        let port = &mut self.port;
        let got = collect_reply(
            |buffer| port.read(buffer),
            |got| protocol.reply_complete(&command, got),
            std::time::Instant::now() + REPLY_WAIT,
        )
        .map_err(|e| PttError::Backend(format!("{}: {e}", self.path)))?;
        if self.protocol.keying_accepted(&got) {
            Ok(())
        } else {
            Err(PttError::Backend(format!(
                "{}: the radio did not accept the keying command (answer {:02X?}); check the \
                 CI-V address and rate",
                self.path, got
            )))
        }
    }

    /// Send a command a Yaesu or a Kenwood answers with nothing.
    fn send(&mut self, command: &[u8]) -> Result<(), PttError> {
        use std::io::Write as _;

        self.port
            .write_all(command)
            .and_then(|()| self.port.flush())
            .map_err(|e| PttError::Backend(format!("{}: {e}", self.path)))
    }

    /// Send a command an Icom answers FB (done) or NG (refused) to.
    fn command(&mut self, command: &[u8], what: &str) -> Result<(), PttError> {
        let reply = self.ask(command).unwrap_or_default();
        let refused = match self.protocol {
            CatProtocol::Icom { address } => reply
                .windows(6)
                .any(|w| w == [0xFE, 0xFE, CIV_CONTROLLER, address, 0xFA, 0xFD]),
            CatProtocol::Yaesu | CatProtocol::Kenwood => false,
        };
        if self.protocol.keying_accepted(&reply) {
            Ok(())
        } else if refused {
            Err(PttError::Refused(format!(
                "{}: the radio refused the {what} (answer {reply:02X?})",
                self.path
            )))
        } else {
            Err(PttError::Backend(format!(
                "{}: the radio did not answer the {what} (answer {reply:02X?})",
                self.path
            )))
        }
    }

    fn ask(&mut self, query: &[u8]) -> Option<Vec<u8>> {
        use std::io::{Read as _, Write as _};

        let _ = self.port.clear(serialport::ClearBuffer::Input);
        self.port.write_all(query).ok()?;
        self.port.flush().ok()?;
        let protocol = self.protocol;
        let port = &mut self.port;
        let got = collect_reply(
            |buffer| port.read(buffer),
            |got| protocol.reply_complete(query, got),
            std::time::Instant::now() + REPLY_WAIT,
        )
        .ok()?;
        (!got.is_empty()).then_some(got)
    }
}

impl Ptt for CatPtt {
    fn key(&mut self) -> Result<(), PttError> {
        self.set(true)
    }

    fn unkey(&mut self) -> Result<(), PttError> {
        self.set(false)
    }

    fn describe(&self) -> String {
        match self.protocol {
            CatProtocol::Yaesu => format!("Yaesu CAT on {}", self.path),
            CatProtocol::Kenwood => format!(
                "Kenwood CAT on {}, {}",
                self.path,
                describe_kenwood(self.identity, self.input)
            ),
            CatProtocol::Icom { .. } => format!("Icom CI-V on {}", self.path),
        }
    }

    fn frequency_hz(&mut self) -> Option<u64> {
        let query = self.protocol.frequency_query();
        let reply = self.ask(&query)?;
        let hz = self.protocol.parse_frequency(&reply);
        if hz.is_some() {
            // it answers now: one switched on after the modem started says what it is here
            self.identify();
        }
        hz
    }

    fn can_tune(&self) -> bool {
        true
    }

    fn set_frequency_hz(&mut self, hz: u64) -> Result<(), PttError> {
        use std::io::Write as _;

        let command = self.protocol.frequency_set(hz);
        if self.protocol.acknowledges_keying() {
            // an Icom answers FB or FA (NG) to every command, this one included
            let reply = self.ask(&command).unwrap_or_default();
            return self.protocol.tune_answer(&self.path, &reply);
        }
        self.port
            .write_all(&command)
            .and_then(|()| self.port.flush())
            .map_err(|e| PttError::Backend(format!("{}: {e}", self.path)))?;
        // a Yaesu or Kenwood says nothing back: read the dial to see that it moved
        let read = self.frequency_hz();
        read_back(&self.path, hz, read)
    }

    fn radio_transmitting(&mut self) -> Option<bool> {
        let query = self.protocol.transmit_query();
        let reply = self.ask(&query)?;
        self.protocol.parse_transmit(&reply)
    }

    fn reads_transmit(&self) -> bool {
        true
    }

    fn release_command(&self) -> String {
        match self.protocol {
            CatProtocol::Icom { .. } => "CI-V 1C 00 00".to_owned(),
            protocol => String::from_utf8_lossy(&protocol.keying(false)).into_owned(),
        }
    }

    fn power_w(&mut self) -> Option<f64> {
        let query = self.protocol.power_query()?;
        let reply = self.ask(&query)?;
        self.protocol.parse_power(&reply)
    }

    fn reads_power(&self) -> bool {
        self.protocol.power_query().is_some()
    }

    fn rig_mode(&mut self) -> Option<RigMode> {
        let id = self.identity.id();
        let query = self.protocol.mode_query(id);
        let reply = self.ask(&query)?;
        let mut mode = self.protocol.parse_mode(id, &reply)?;
        if mode.sideband.is_some() {
            if self.no_data_mode {
                mode.data = None;
            } else if let Some(query) = self.protocol.data_mode_query() {
                mode.data = self
                    .ask(&query)
                    .and_then(|reply| self.protocol.parse_data_mode(&reply));
            }
        }
        Some(mode)
    }

    fn reads_mode(&self) -> bool {
        true
    }

    fn set_rig_mode(&mut self, want: ModeWant) -> Result<RigMode, PttError> {
        let id = self.identity.id();
        let from = self.rig_mode();
        if let Some(mode) = from.as_ref().filter(|m| m.is(want)) {
            return Ok(mode.clone());
        }
        let unread = |path: &str| {
            PttError::Backend(format!(
                "{path}: the radio did not say its mode after it was set"
            ))
        };
        if let CatProtocol::Icom { .. } = self.protocol {
            if from.as_ref().is_none_or(|m| !m.carries(want.sideband)) {
                let command = self.protocol.mode_set(id, want, from.as_ref());
                self.command(&command, "mode")?;
            }
            // the data mode is a command of its own, and a radio without one refuses it
            if !self.no_data_mode {
                if let Some(command) = self.protocol.data_mode_set(want.data) {
                    if let Err(PttError::Refused(_)) = self.command(&command, "data mode") {
                        self.no_data_mode = true;
                    }
                }
            }
            return self.rig_mode().ok_or_else(|| unread(&self.path));
        }
        let command = self.protocol.mode_set(id, want, from.as_ref());
        self.send(&command)?;
        let mut now = self.rig_mode().ok_or_else(|| unread(&self.path))?;
        if want.data && !now.carries(want.sideband) && self.protocol == CatProtocol::Yaesu {
            // one without the data variant answers `?;` and stays where it was: its plain
            // sideband is the best it has
            let plain = ModeWant {
                data: false,
                ..want
            };
            self.send(&self.protocol.mode_set(id, plain, from.as_ref()))?;
            now = self.rig_mode().ok_or_else(|| unread(&self.path))?;
            if now.carries(want.sideband) {
                self.no_data_mode = true;
                now.data = None;
            }
        }
        Ok(now)
    }

    fn s_meter(&mut self) -> Option<SMeter> {
        let query = self.protocol.s_meter_query();
        let reply = self.ask(&query)?;
        let value = self.protocol.parse_s_meter(&reply)?;
        Some(SMeter {
            value,
            scale: self.protocol.s_meter_scale(),
        })
    }

    fn reads_meter(&self) -> bool {
        true
    }

    fn settings(&mut self) -> Vec<(&'static str, String)> {
        let mut found = Vec::new();
        for (name, query) in self.protocol.settings_queries() {
            // a radio that did not answer one will not answer the next
            let Some(reply) = self.ask(&query) else {
                break;
            };
            if let Some(value) = self.protocol.parse_setting(name, &reply) {
                found.push((name, value));
            }
        }
        found
    }
}

/// Keying through a serial port's RTS or DTR line.
///
/// This is the oldest and most common interface there is: a transistor across one of the
/// port's handshake lines, closing the radio's PTT. The port is held open for the life of the
/// session rather than opened per transmission, because opening a serial port asserts its
/// control lines on some drivers — which would key the radio.
pub struct SerialPtt {
    path: String,
    line: SerialLine,
    port: Box<dyn serialport::SerialPort>,
}

impl std::fmt::Debug for SerialPtt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SerialPtt")
            .field("path", &self.path)
            .field("line", &self.line)
            .finish_non_exhaustive()
    }
}

impl SerialPtt {
    /// Open a port and put its keying line into receive.
    ///
    /// # Errors
    /// If the port cannot be opened, or its control lines cannot be set — which on most
    /// systems means something else already has the port.
    pub fn open(path: &str, line: SerialLine) -> Result<Self, PttError> {
        // the baud rate is irrelevant: nothing is ever written, only the control lines move
        let port = serialport::new(path, 9600)
            .timeout(std::time::Duration::from_millis(100))
            .open()
            .map_err(|e| {
                PttError::Backend(format!(
                    "cannot open the serial port {path} ({e}). `aetherd --list-ports` shows \
                     what is there; a port that exists but will not open is usually held by \
                     another program, such as a rig-control one"
                ))
            })?;
        let mut ptt = Self {
            path: path.to_owned(),
            line,
            port,
        };
        // leave it in receive, whatever opening the port did to the lines
        ptt.set(false)?;
        Ok(ptt)
    }

    fn set(&mut self, keyed: bool) -> Result<(), PttError> {
        let mut apply = |which: SerialLine| -> Result<(), PttError> {
            let result = match which {
                SerialLine::Rts => self.port.write_request_to_send(keyed),
                SerialLine::Dtr => self.port.write_data_terminal_ready(keyed),
                SerialLine::Both => unreachable!("handled by the caller"),
            };
            result.map_err(|e| PttError::Backend(format!("{}: {e}", self.path)))
        };
        match self.line {
            SerialLine::Both => {
                let rts = apply(SerialLine::Rts);
                let dtr = apply(SerialLine::Dtr);
                rts.and(dtr)
            }
            other => apply(other),
        }
    }
}

impl Ptt for SerialPtt {
    fn key(&mut self) -> Result<(), PttError> {
        self.set(true)
    }

    fn unkey(&mut self) -> Result<(), PttError> {
        self.set(false)
    }

    fn describe(&self) -> String {
        let line = match self.line {
            SerialLine::Rts => "RTS",
            SerialLine::Dtr => "DTR",
            SerialLine::Both => "RTS and DTR",
        };
        format!("{line} on {}", self.path)
    }
}

/// Serial ports the system offers, for an operator choosing one.
#[must_use]
pub fn list_serial_ports() -> Vec<SerialPortInfo> {
    serialport::available_ports()
        .map(|ports| ports.into_iter().map(SerialPortInfo::from).collect())
        .unwrap_or_default()
}

/// A serial port as the operator should see it: its name, and what is behind it.
///
/// A radio's USB port often presents two serial ports and only one of them keys. The
/// FTDX10's Silicon Labs bridge calls them the *Enhanced* port (CAT) and the *Standard* port
/// (PTT and CW on its RTS/DTR), and Windows numbers them in whichever order it met them —
/// so "COM6, the one I always use" keys nothing while COM7 does. A name alone cannot say
/// which is which; the description can.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SerialPortInfo {
    /// The name the configuration takes: `COM7`, `/dev/ttyUSB1`.
    pub name: String,
    /// What the driver says is behind it, or empty when it says nothing.
    pub description: String,
}

impl From<serialport::SerialPortInfo> for SerialPortInfo {
    fn from(port: serialport::SerialPortInfo) -> Self {
        let description = match port.port_type {
            serialport::SerialPortType::UsbPort(usb) => {
                let product = usb.product.unwrap_or_default();
                // Windows appends the port's own name to the friendly name; it is the name
                // column already
                let product = product
                    .strip_suffix(&format!(" ({})", port.port_name))
                    .unwrap_or(&product)
                    .to_owned();
                match usb.manufacturer {
                    Some(maker) if !product.starts_with(&maker) && !product.is_empty() => {
                        format!("{maker} {product}")
                    }
                    Some(maker) if product.is_empty() => maker,
                    _ => product,
                }
            }
            serialport::SerialPortType::BluetoothPort => "Bluetooth".to_owned(),
            serialport::SerialPortType::PciPort => "built in".to_owned(),
            serialport::SerialPortType::Unknown => String::new(),
        };
        Self {
            name: port.port_name,
            description,
        }
    }
}

// ── CM108-class interfaces: keying through the codec's own GPIO pin ──────────────────

/// Whether a USB identity is one of the sound-card codecs whose general-purpose pins the
/// DRA, URI, RA-40 and similar interfaces bring out to a PTT transistor: C-Media's CM108,
/// CM108AH, CM108B, CM119, CM119A and CM119B, Solid State System's SSS1621/1623, and the
/// AIOC cable that emulates one. The ids are the ones the parts report; a maker's EEPROM
/// can override them, which is what `[ptt] device` is for.
#[must_use]
pub fn is_gpio_codec(vendor: u16, product: u16) -> bool {
    match vendor {
        0x0D8C => matches!(
            product,
            0x0008..=0x000F | 0x0012 | 0x0013 | 0x0139 | 0x013A | 0x013C
        ),
        0x0C76 => matches!(product, 0x1605 | 0x1607 | 0x160B),
        0x1209 => product == 0x7388,
        _ => false,
    }
}

/// The HID output report that drives one pin, as the CM108 data sheet lays the four bytes
/// out — register bits left alone, the pins' output data, the pins' direction (a set bit
/// makes that pin an output), a spare — behind the report-id byte of zero that a device
/// with unnumbered reports takes. One pin in the mask, so the others are not touched;
/// bit 0 is GPIO1.
#[must_use]
pub fn gpio_report(pin: u8, high: bool) -> [u8; 5] {
    let mask = 1u8 << (pin.clamp(1, 8) - 1);
    [0x00, 0x00, if high { mask } else { 0x00 }, mask, 0x00]
}

/// A CM108-class interface as the operator should see it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct GpioInterfaceInfo {
    /// The path the configuration takes to name this one among several.
    pub path: String,
    /// What the interface calls itself.
    pub name: String,
}

/// The CM108-class interfaces on this machine, for an operator choosing one.
#[must_use]
pub fn list_gpio_interfaces() -> Vec<GpioInterfaceInfo> {
    hidapi::HidApi::new()
        .map(|api| gpio_interfaces_in(&api))
        .unwrap_or_default()
}

fn gpio_interfaces_in(api: &hidapi::HidApi) -> Vec<GpioInterfaceInfo> {
    let mut out: Vec<GpioInterfaceInfo> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for device in api.device_list() {
        if !is_gpio_codec(device.vendor_id(), device.product_id()) {
            continue;
        }
        // Windows lists a codec once per HID collection: one entry per device is enough
        let path = device.path().to_string_lossy().into_owned();
        let key = instance_key(&path);
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        out.push(GpioInterfaceInfo {
            path,
            name: interface_name(device),
        });
    }
    out
}

fn interface_name(device: &hidapi::DeviceInfo) -> String {
    let product = device.product_string().unwrap_or("").trim();
    let maker = device.manufacturer_string().unwrap_or("").trim();
    let mut name = if maker.is_empty() || product.starts_with(maker) {
        product.to_owned()
    } else {
        format!("{maker} {product}")
    };
    if name.is_empty() {
        name = format!(
            "CM108-class codec {:04x}:{:04x}",
            device.vendor_id(),
            device.product_id()
        );
    }
    if let Some(serial) = device.serial_number().filter(|s| !s.trim().is_empty()) {
        name = format!("{name} ({})", serial.trim());
    }
    name
}

/// What identifies the device behind a HID path. Windows gives each of a device's HID
/// collections a path of its own, differing only in a `&colNN` field; the GPIO report is
/// accepted by one of them, so the device is the unit and the collections are tried.
fn instance_key(path: &str) -> String {
    let lower = path.to_ascii_lowercase();
    match lower.find("&col") {
        Some(at) if lower.len() >= at + 6 => format!("{}{}", &lower[..at], &lower[at + 6..]),
        _ => lower,
    }
}

/// Keying through the GPIO pin of a CM108-class sound-card interface — the DRA, URI, RA-40
/// and most "USB radio interface" boards built on a C-Media codec. The codec that carries
/// the audio also holds the PTT transistor, so there is no serial port at all: one USB
/// cable for both.
pub struct GpioPtt {
    name: String,
    pin: u8,
    device: hidapi::HidDevice,
}

impl std::fmt::Debug for GpioPtt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpioPtt")
            .field("name", &self.name)
            .field("pin", &self.pin)
            .finish_non_exhaustive()
    }
}

impl GpioPtt {
    /// Open the interface — the one named by path or by part of its name, or the first
    /// one on the machine — and put its pin into receive.
    ///
    /// # Errors
    /// If there is no such interface, or none of its HID collections takes the report —
    /// which on Linux is usually a `/dev/hidraw` the operator may not write to.
    pub fn open(which: Option<&str>, pin: u8) -> Result<Self, PttError> {
        if !(1..=8).contains(&pin) {
            return Err(PttError::Backend(format!(
                "[ptt] gpio must be 1–8, not {pin}; the DRA and URI boards key on 3"
            )));
        }
        let api = hidapi::HidApi::new()
            .map_err(|e| PttError::Backend(format!("HID devices cannot be listed ({e})")))?;
        let listed = gpio_interfaces_in(&api);
        let chosen = match which {
            Some(wanted) => listed.iter().find(|d| {
                d.path == wanted || d.name.to_lowercase().contains(&wanted.to_lowercase())
            }),
            None => listed.first(),
        };
        let Some(chosen) = chosen else {
            return Err(PttError::Backend(match which {
                Some(wanted) => format!(
                    "no CM108-class interface matches {wanted:?}; `aetherd --list-ports` shows \
                     what is there"
                ),
                None => "no CM108-class interface is plugged in; `aetherd --list-ports` shows \
                         what is there"
                    .to_owned(),
            }));
        };
        let key = instance_key(&chosen.path);
        let mut last_error = String::new();
        let collections: Vec<_> = api
            .device_list()
            .filter(|d| instance_key(&d.path().to_string_lossy()) == key)
            .collect();
        for collection in collections {
            match collection.open_device(&api) {
                Ok(device) => {
                    let mut ptt = Self {
                        name: chosen.name.clone(),
                        pin,
                        device,
                    };
                    match ptt.set(false) {
                        Ok(()) => return Ok(ptt),
                        Err(PttError::Backend(message)) => last_error = message,
                        Err(other) => return Err(other),
                    }
                }
                Err(e) => last_error = e.to_string(),
            }
        }
        Err(PttError::Backend(format!(
            "{}: cannot drive its GPIO ({last_error}). On Linux the hidraw device needs a \
             udev rule; docs/user/gateway-kit.md has it",
            chosen.name
        )))
    }

    fn set(&mut self, high: bool) -> Result<(), PttError> {
        self.device
            .write(&gpio_report(self.pin, high))
            .map(|_| ())
            .map_err(|e| PttError::Backend(format!("{}: {e}", self.name)))
    }
}

impl Ptt for GpioPtt {
    fn key(&mut self) -> Result<(), PttError> {
        self.set(true)
    }

    fn unkey(&mut self) -> Result<(), PttError> {
        self.set(false)
    }

    fn describe(&self) -> String {
        format!("GPIO{} of {}", self.pin, self.name)
    }
}

/// Check that a callsign is one the protocol can carry.
///
/// The link layer packs callsigns six bits per character into seven bytes, so anything
/// outside `A–Z 0–9 - /` or longer than nine characters cannot go on the air at all. Better
/// to say so when the configuration is read than when the first connection is attempted.
///
/// # Errors
/// If the callsign is empty, too long, or holds a character the format has no room for.
pub fn validate_callsign(call: &str) -> Result<(), PttError> {
    aether_link::frames::pack_callsign(call)
        .map(|_| ())
        .map_err(|e| PttError::Backend(format!("callsign {call:?}: {e}")))
}

#[cfg(test)]
mod gpio_tests {
    use super::*;

    #[test]
    fn the_report_drives_one_pin_and_leaves_the_others_alone() {
        assert_eq!(gpio_report(3, true), [0, 0, 0b0100, 0b0100, 0]);
        assert_eq!(gpio_report(3, false), [0, 0, 0, 0b0100, 0]);
        assert_eq!(gpio_report(1, true), [0, 0, 1, 1, 0]);
        assert_eq!(gpio_report(8, true), [0, 0, 0x80, 0x80, 0]);
    }

    #[test]
    fn the_codecs_with_pins_are_known_by_their_ids() {
        assert!(is_gpio_codec(0x0D8C, 0x0008)); // CM108
        assert!(is_gpio_codec(0x0D8C, 0x000F)); // CM119
        assert!(is_gpio_codec(0x0D8C, 0x0012)); // CM108B
        assert!(is_gpio_codec(0x0D8C, 0x013A)); // CM119A
        assert!(is_gpio_codec(0x0C76, 0x1607)); // SSS1623
        assert!(is_gpio_codec(0x1209, 0x7388)); // AIOC
        assert!(!is_gpio_codec(0x0D8C, 0x0100));
        assert!(!is_gpio_codec(0x046D, 0x0008)); // another maker's product 8
    }

    #[test]
    fn a_windows_path_names_the_device_and_not_one_of_its_collections() {
        let one = r"\\?\hid#vid_0d8c&pid_0008&mi_03&col01#7&1a2b&0&0000#{4d1e55b2}";
        let two = r"\\?\hid#vid_0d8c&pid_0008&mi_03&col02#7&1a2b&0&0000#{4d1e55b2}";
        assert_eq!(instance_key(one), instance_key(two));
        assert_ne!(instance_key("/dev/hidraw0"), instance_key("/dev/hidraw1"));
    }

    #[test]
    fn a_pin_the_codecs_do_not_have_is_refused() {
        let error = GpioPtt::open(None, 9).expect_err("no such pin");
        assert!(error.to_string().contains("1–8"), "{error}");
    }
}

#[cfg(test)]
mod release_tests {
    //! ADR-0143: a release the radio did not take is sent again, and a power setting is read.
    use super::{
        CatProtocol, Ptt, PttError, RELEASE_AGAIN, RELEASE_SETTLE, RELEASE_TRIES, ReleaseCheck,
        ReleaseStep, ThreadedPtt, ordinal,
    };
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{Duration, Instant};

    #[test]
    fn a_release_the_radio_took_is_done_at_once() {
        let t = Instant::now();
        let mut check = ReleaseCheck::new(t, true);
        assert_eq!(check.due(), t + RELEASE_SETTLE);
        assert_eq!(
            check.answer(check.due(), Some(false), "RX;"),
            ReleaseStep::Done(None)
        );
    }

    #[test]
    fn a_release_the_radio_missed_is_sent_again_until_it_takes() {
        // KK4ODA-2's TS-480 at 200 W, 2026-11-28: RX; lost to RF in the CAT cable
        let t = Instant::now();
        let mut check = ReleaseCheck::new(t, true);
        assert_eq!(check.answer(t, Some(true), "RX;"), ReleaseStep::Again(None));
        let ReleaseStep::Done(Some(note)) = check.answer(t, Some(false), "RX;") else {
            panic!("the second release took and nothing was said");
        };
        assert!(note.contains("(RX;)") && note.contains("2 sent"), "{note}");
    }

    #[test]
    fn a_radio_that_gives_no_answer_gets_the_release_again_and_is_left_as_before() {
        // a radio just out of transmit can miss the question: a release sent again to a
        // radio already receiving does nothing, and three unanswered are nothing known
        let t = Instant::now();
        let mut check = ReleaseCheck::new(t, true);
        for _ in 1..RELEASE_TRIES {
            assert_eq!(check.answer(t, None, "TX0;"), ReleaseStep::Again(None));
        }
        assert_eq!(check.answer(t, None, "TX0;"), ReleaseStep::Done(None));
        // one that has never answered the question costs one question a release
        let mut check = ReleaseCheck::new(t, false);
        assert_eq!(check.answer(t, None, "TX0;"), ReleaseStep::Done(None));
        // and one whose first answer is that it transmits gets every try
        let mut check = ReleaseCheck::new(t, false);
        assert_eq!(
            check.answer(t, Some(true), "TX0;"),
            ReleaseStep::Again(None)
        );
        assert!(!check.stuck());
    }

    #[test]
    fn a_radio_still_transmitting_after_the_tries_is_said_and_released_every_two_seconds() {
        let t = Instant::now();
        let mut check = ReleaseCheck::new(t, true);
        for _ in 1..RELEASE_TRIES {
            assert_eq!(check.answer(t, Some(true), "RX;"), ReleaseStep::Again(None));
            assert!(!check.stuck());
        }
        let ReleaseStep::Again(Some(said)) = check.answer(t, Some(true), "RX;") else {
            panic!("a radio stuck in transmit was not said");
        };
        assert!(said.contains("after 3 releases (RX;)"), "{said}");
        assert!(check.stuck());
        assert_eq!(check.due(), t + RELEASE_AGAIN);
        // said once; then the release goes again on its two-second beat
        let later = t + RELEASE_AGAIN;
        assert_eq!(
            check.answer(later, Some(true), "RX;"),
            ReleaseStep::Again(None)
        );
        // a question the radio did not answer keeps it going: it said it was transmitting
        assert_eq!(check.answer(later, None, "RX;"), ReleaseStep::Again(None));
        let ReleaseStep::Done(Some(said)) = check.answer(later + RELEASE_AGAIN, Some(false), "RX;")
        else {
            panic!("the release that took at last was not said");
        };
        assert!(
            said.contains("at last") && said.contains("6th release"),
            "{said}"
        );
    }

    #[test]
    fn counts_read_as_words() {
        let words: Vec<String> = [1, 2, 3, 4, 11, 12, 13, 21, 22, 103].map(ordinal).into();
        assert_eq!(
            words,
            [
                "1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "22nd", "103rd"
            ]
        );
    }

    #[test]
    fn the_power_setting_is_read_in_watts_where_a_radio_says_it_so() {
        // Kenwood's PC control command references: PC and three digits, 005 to 200 on a
        // TS-480HX; the FTDX10 CAT manual: the same, 005 to 100
        let kenwood = CatProtocol::Kenwood;
        let yaesu = CatProtocol::Yaesu;
        assert_eq!(kenwood.power_query(), Some(b"PC;".to_vec()));
        assert_eq!(kenwood.parse_power(b"PC200;"), Some(200.0));
        assert_eq!(kenwood.parse_power(b"PC065;"), Some(65.0));
        assert_eq!(yaesu.parse_power(b"PC100;"), Some(100.0));
        // another form, a refusal or nothing: no reading, never a wrong one
        assert_eq!(yaesu.parse_power(b"PC1100;"), None);
        assert_eq!(kenwood.parse_power(b"PC20;"), None);
        assert_eq!(kenwood.parse_power(b"?;"), None);
        assert_eq!(kenwood.parse_power(b""), None);
        // an Icom's 14 0A is a share of its maximum, not watts
        let icom = CatProtocol::Icom { address: 0x94 };
        assert_eq!(icom.power_query(), None);
        assert_eq!(icom.parse_power(b"PC100;"), None);
    }

    /// A radio that ignores the next `ignore` releases, saying it transmits until one takes.
    struct Deaf {
        ignore: Arc<AtomicU32>,
        releases: Arc<AtomicU32>,
        on_air: bool,
    }

    impl Ptt for Deaf {
        fn key(&mut self) -> Result<(), PttError> {
            self.on_air = true;
            Ok(())
        }

        fn unkey(&mut self) -> Result<(), PttError> {
            self.releases.fetch_add(1, Ordering::SeqCst);
            if self.ignore.load(Ordering::SeqCst) > 0 {
                self.ignore.fetch_sub(1, Ordering::SeqCst);
            } else {
                self.on_air = false;
            }
            Ok(())
        }

        fn describe(&self) -> String {
            "a radio on CAT".into()
        }

        fn radio_transmitting(&mut self) -> Option<bool> {
            Some(self.on_air)
        }

        fn reads_transmit(&self) -> bool {
            true
        }

        fn release_command(&self) -> String {
            "RX;".into()
        }
    }

    /// Wait up to `within` for `done`.
    fn waits(within: Duration, mut done: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + within;
        while Instant::now() < end {
            if done() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        done()
    }

    #[test]
    fn the_keying_thread_sends_a_release_again_until_the_radio_takes_it() {
        let ignore = Arc::new(AtomicU32::new(1));
        let releases = Arc::new(AtomicU32::new(0));
        let mut ptt = ThreadedPtt::spawn(Deaf {
            ignore: Arc::clone(&ignore),
            releases: Arc::clone(&releases),
            on_air: false,
        });
        ptt.key().expect("keyed");
        ptt.unkey().expect("the release went out");
        let mut notes = Vec::new();
        assert!(
            waits(Duration::from_secs(2), || {
                notes.extend(ptt.take_notes());
                !notes.is_empty()
            }),
            "nothing said of the release sent again"
        );
        assert_eq!(releases.load(Ordering::SeqCst), 2, "{notes:?}");
        assert!(notes[0].contains("2 sent"), "{notes:?}");
        assert_eq!(ptt.stuck_transmitting(), None);

        // one that ignores every release a settle apart is said stuck, released every two
        // seconds, and said released once one takes
        ignore.store(RELEASE_TRIES, Ordering::SeqCst);
        releases.store(0, Ordering::SeqCst);
        ptt.key().expect("keyed");
        ptt.unkey().expect("the release went out");
        assert!(
            waits(Duration::from_secs(2), || ptt
                .stuck_transmitting()
                .is_some()),
            "a radio stuck in transmit was not said"
        );
        assert_eq!(releases.load(Ordering::SeqCst), RELEASE_TRIES + 1);
        assert!(
            waits(RELEASE_AGAIN + Duration::from_secs(2), || ptt
                .stuck_transmitting()
                .is_none()),
            "the release that took was not said"
        );
        let said = ptt.take_notes();
        assert!(
            said.iter().any(|n| n.contains("after 3 releases")),
            "{said:?}"
        );
        assert!(said.iter().any(|n| n.contains("at last")), "{said:?}");
    }
}
