//! The configuration file an operator writes.
//!
//! Everything here has a default that works, except the callsign, which nobody else can
//! guess. A file that says only `callsign = "W4ODA"` starts a receive-only station on the
//! default sound card with no keying — which is the right thing to hand somebody who wants to
//! listen before they transmit.
//!
//! Unknown keys are refused rather than ignored. A typo in a configuration file that silently
//! does nothing is how a station ends up transmitting with a watchdog the operator believed
//! they had set.

use serde::{Deserialize, Serialize};

use crate::{
    audio::AudioConfig,
    busy::BusyConfig,
    ptt::{PttError, SerialLine},
};

/// How the radio is keyed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", tag = "kind", deny_unknown_fields)]
pub enum PttConfig {
    /// Not at all: VOX, or a receive-only station.
    #[default]
    None,
    /// A serial port's control line.
    Serial {
        /// Device path: `COM3`, `/dev/ttyUSB0`.
        port: String,
        /// Which line keys the radio.
        #[serde(default)]
        line: SerialLineConfig,
    },
    /// Hamlib's rig-control daemon, over TCP.
    Rigctld {
        /// Where it is listening; conventionally `127.0.0.1:4532`.
        #[serde(default = "default_rigctld")]
        address: String,
    },
    /// `FLRig`'s XML-RPC server (W1HKJ): keying, the dial and tuning through the program that
    /// holds the radio's CAT port, which a host program such as `VarAC` can tune through at
    /// the same time — the rules check keeps its dial while the host program has the
    /// frequency.
    Flrig {
        /// Where it is listening; conventionally `127.0.0.1:12345`.
        #[serde(default = "default_flrig")]
        address: String,
    },
    /// `FLRig` for the dial only: VOX (`SignaLink`) keys from audio, so Aether never calls
    /// `rig.set_ptt` and does not fight linbpq's `PTT FLRIG` (ADR-0146).
    #[serde(rename = "flrig_dial")]
    FlrigDial {
        /// Where it is listening; conventionally `127.0.0.1:12345`.
        #[serde(default = "default_flrig")]
        address: String,
    },
    /// The radio's own command set — CAT — over its serial port.
    ///
    /// The port that carries CAT is usually the one a rig-control program would want too,
    /// and a radio keyed this way needs no second port and no control line wired to
    /// anything. The protocols are the manufacturers' published ones.
    Cat {
        /// Device path: `COM6`, `/dev/ttyUSB0`.
        port: String,
        /// Whose command set the radio speaks.
        protocol: CatProtocol,
        /// The port's speed, as set in the radio's menu (CAT RATE, CI-V baud rate).
        #[serde(default = "default_cat_baud")]
        baud: u32,
        /// Icom only: the radio's CI-V address (0x94 for an IC-7300, 0xA4 for an IC-705,
        /// 0xA2 for an IC-9700 — the rig's menu shows it).
        #[serde(default)]
        civ_address: Option<u8>,
        /// A Kenwood's input: the data input (the default) or the microphone — see
        /// [`CatSource`]. A Yaesu's and an Icom's mode chooses, and they ignore it.
        #[serde(default)]
        source: CatSource,
    },
    /// A CM108-class sound-card interface's GPIO pin — the DRA, URI, RA-40 and most
    /// "USB radio interface" boards built on a C-Media codec. The codec that carries the
    /// audio also keys the radio, so there is no serial port at all.
    Cm108 {
        /// Which interface, when there is more than one: the path `aetherd --list-ports`
        /// prints, or part of the name it prints. Unset means the first one found.
        #[serde(default)]
        device: Option<String>,
        /// The pin wired to PTT, 1–8. The DRA and URI boards use 3.
        #[serde(default = "default_gpio")]
        gpio: u8,
    },
    /// The host program keys the radio: VARA's way with `VarAC` and similar programs, which own
    /// the radio's CAT port and key it when the modem says `PTT ON` (ADR-0025). Aether opens
    /// no port on the radio and sends `PTT ON`/`PTT OFF` on the host interface; it can read
    /// no dial, so a station keyed this way usually runs with no regulatory profile, as VARA
    /// does, the operator checking every transmission.
    Host {
        /// Milliseconds from `PTT ON` to the first audio: the time the host program takes to
        /// key the radio. VARA allows for 100.
        #[serde(default = "default_host_lead")]
        lead_ms: u32,
    },
}

fn default_gpio() -> u8 {
    3
}

/// A little over VARA's 100 ms: a host program keying over CAT answers `PTT ON` in tens of
/// milliseconds, and the radio switches in about as many again.
fn default_host_lead() -> u32 {
    150
}

fn default_rigctld() -> String {
    "127.0.0.1:4532".to_owned()
}

fn default_flrig() -> String {
    "127.0.0.1:12345".to_owned()
}

fn default_cat_baud() -> u32 {
    38_400
}

/// A radio's command set, for keying and asking the frequency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CatProtocol {
    /// Yaesu's ASCII CAT (FT-991A, FTDX10, FT-710, FTDX101 and the like): `TX1;` / `TX0;`.
    Yaesu,
    /// Kenwood's, which Elecraft also speaks: `RX;` releases, and the radio is asked what it
    /// is (`ID;`) — a TS-480, TS-590S/SG, TS-890S or TS-990S is keyed with `TX1;` (DATA
    /// SEND, its data input) or `TX0;` (`source = "mic"`), anything else with `TX;`.
    Kenwood,
    /// Icom's CI-V binary frames: command `1C 00`.
    Icom,
}

/// How a station identifies at the end of a session (ADR-0127): one value, so the two can
/// never both be on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IdentifyBy {
    /// A Morse identifier, at `cw_id_wpm` (ADR-0075).
    #[default]
    Morse,
    /// The callsign in ASCII in the data signal: identification frames (§97.119(b)(3)).
    Data,
}

impl IdentifyBy {
    /// The link engine's name for the method.
    #[must_use]
    pub const fn link(self) -> aether_link::IdentifyBy {
        match self {
            Self::Morse => aether_link::IdentifyBy::Morse,
            Self::Data => aether_link::IdentifyBy::Data,
        }
    }
}

/// What the station does when its radio reads a mode that does not send the modem's audio on
/// the declared sideband — LSB, CW, AM, FM, RTTY (`[radio] rig_mode`). Only a keying interface
/// that can ask the radio reads it: CAT, rigctld and `FLRig`. Whatever this says, nothing is
/// keyed while the radio reads such a mode, and a radio already on the sideband, data or plain,
/// is left as it is.
///
/// A home station left in LSB after a phone contact heard nothing of a mobile's call on USB,
/// and said nothing of why (the author, 2026-12-02).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RigModeSetting {
    /// Set the radio to the sideband's data mode: DATA-U on a Yaesu, USB-D on an Icom, PKTUSB
    /// through rigctld; USB on a Kenwood, whose `TX1;` picks the data input; USB on a radio
    /// without a data mode.
    #[default]
    Data,
    /// Set the radio to the plain sideband: USB.
    Plain,
    /// Never change the radio: say so, and hold every transmission until it is put right.
    Check,
}

impl RigModeSetting {
    /// The configuration's word for it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Data => "data",
            Self::Plain => "plain",
            Self::Check => "check",
        }
    }
}

/// Which input a Kenwood keyed over CAT transmits: DATA SEND (`TX1;`) or SEND (`TX0;`), on
/// the radios whose references give `TX1;` that meaning (`ptt::kenwood_keying`). A Kenwood
/// that does not say what it is, a TS-2000 and an Elecraft are keyed with the plain `TX;`
/// whatever this says.
///
/// A Yaesu and an Icom ignore it: their mode decides the input (DATA-U transmits the
/// DATA/USB input). It was once meant for a Yaesu, on the belief that `TX2;` keys the data
/// input and `TX1;` the microphone, which was wrong — `TX1;` is the keying command and `TX2`
/// a status the radio reports when something other than CAT keyed it (an FTDX10 that tuned
/// over CAT and would not key, beta.33). A Kenwood behind a Digirig keyed with `TX;` put out
/// nothing for the same reason in reverse: its `TX;` is SEND, the microphone (2026-11-21).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CatSource {
    /// The DATA / USB input, where a modem's audio arrives.
    #[default]
    Data,
    /// The microphone.
    Mic,
}

/// Which serial control line keys the radio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SerialLineConfig {
    /// Request To Send.
    #[default]
    Rts,
    /// Data Terminal Ready.
    Dtr,
    /// Both together.
    Both,
}

impl From<SerialLineConfig> for SerialLine {
    fn from(value: SerialLineConfig) -> Self {
        match value {
            SerialLineConfig::Rts => Self::Rts,
            SerialLineConfig::Dtr => Self::Dtr,
            SerialLineConfig::Both => Self::Both,
        }
    }
}

/// Who and where: what a field recording says about the station beyond its callsign,
/// so a volunteer's session is usable without a follow-up question (P6-7). All optional;
/// an empty string is "not said".
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperatorSection {
    /// Maidenhead locator, four or six characters: `EM73` or `EM73tv`.
    #[serde(default)]
    pub grid: String,
    /// The radio, in the operator's words.
    #[serde(default)]
    pub rig: String,
    /// Transmitter output, watts.
    #[serde(default)]
    pub power_w: Option<f64>,
    /// The antenna, in the operator's words.
    #[serde(default)]
    pub antenna: String,
}

impl OperatorSection {
    /// The grid must be a locator, when given at all. The power's bounds are the settings
    /// registry's, checked with everyone else's.
    ///
    /// # Errors
    /// When it is not.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if !self.grid.is_empty() && crate::grid::locator(&self.grid).is_none() {
            return Err(ConfigError::Invalid(format!(
                "[operator] grid {:?} is not a Maidenhead locator (EM73 or EM73tv)",
                self.grid
            )));
        }
        Ok(())
    }
}

/// Sound-card settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioSection {
    /// Capture device name, or unset for the system default.
    #[serde(default)]
    pub input: Option<String>,
    /// Playback device name, or unset for the system default.
    #[serde(default)]
    pub output: Option<String>,
    /// Sample rate. The waveform is built around 48 kHz and nothing resamples.
    #[serde(default = "default_rate")]
    pub sample_rate: u32,
    /// Transmit level, as a fraction of full scale: the amplitude of a sine with the same RMS
    /// as the data waveform. See `StationConfig::tx_level`.
    #[serde(default = "default_tx_level")]
    pub tx_level: f64,
}

fn default_rate() -> u32 {
    48_000
}

fn default_tx_level() -> f64 {
    0.25
}

impl Default for AudioSection {
    fn default() -> Self {
        Self {
            input: None,
            output: None,
            sample_rate: default_rate(),
            tx_level: default_tx_level(),
        }
    }
}

/// Limits that keep a station lawful and polite.
///
/// Each flag is a key of the `[radio]` table as the operator writes it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(clippy::struct_excessive_bools)]
pub struct RadioSection {
    /// Longest a single transmission may last, in seconds.
    #[serde(default = "default_max_key")]
    pub max_key_s: f64,
    /// Refuse to start a session while the channel is occupied.
    #[serde(default = "default_true")]
    pub wait_for_clear: bool,
    /// How far above the noise floor counts as occupied, in dB. The floor is the *typical*
    /// noise level — the median of the last ten seconds' quiet, steady blocks, held for up
    /// to a minute while a signal stays —
    /// so a sustained signal raises the level and not the floor, and the margin means what
    /// it says on a bursty band. The level has to be over it for half of the last 400 ms
    /// before the channel is busy: a static crash is a block, a surge of storm noise a few
    /// hundred milliseconds, and nothing that is occupancy is that short. Six is the
    /// default; on the noisiest evening measured it gave a false trip every 75 s and seven
    /// gave none, so seven is a fair choice when the band is stormy.
    #[serde(default = "default_busy_threshold")]
    pub busy_threshold_db: f64,
    /// The waveform's bandwidth in hertz: 2300, the default, or 500 — the bandwidth
    /// peer-to-peer contacts and `VarAC`'s calling frequencies use. Both stations of a
    /// session use the same one. It is the station's own: a host program's `BW500` or
    /// `BW2300` moves it to the other while the program is attached, and a 2300 Hz station
    /// answers a 500 Hz call at 500 Hz, going back after the session (ADR-0026).
    #[serde(default = "default_bandwidth")]
    pub bandwidth: u32,
    /// Answer calls but never make one, and send no beacon, probe or datagram: a station
    /// left listening with nobody at it. §97.221(c) would let an automatically controlled
    /// station *respond* outside the §97.221(b) sub-bands at 500 Hz or less, but every Aether
    /// signal measures wider than that (ADR-0018), so the regulatory gate keeps an automatic
    /// station inside the sub-bands whatever this says; `docs/user/frequency-plan.md`.
    #[serde(default)]
    pub answer_only: bool,
    /// The least time, in milliseconds, between the end of another station's frames and this
    /// station transmitting. For a peer whose radio is keyed by VOX — a `SignaLink`, whose DLY
    /// knob holds the key after the audio stops — and which has not declared that hold as its
    /// turnaround: an answer keyed into the hold is not heard (KE4QCM, 2026-10-05; ADR-0036).
    /// Under protocol 8 (ADR-0069) a caller keys no sooner than the gap after the called
    /// station's frames, and a called station asks for the gap level that starts its slots
    /// that late; the larger of this and what the station learned the other needs is used
    /// (ADR-0054). 0, the default, waits for nothing more than the other station declared.
    #[serde(default)]
    pub answer_gap_ms: u32,
    /// How long, in milliseconds, after this station's radio stops sending it hears again: a
    /// VOX interface's hold (a `SignaLink`'s DLY) and the receiver's recovery. Declared to the
    /// other station in every call and acceptance, so it waits that long before answering
    /// (07-protocol-8.md §3). 0 for a radio keyed by CAT, a serial line or a host program,
    /// which hears again at once; with VOX, its delay time plus 100 ms. Sent in 0.1 s steps,
    /// up to 1.5 s.
    #[serde(default)]
    pub turnaround_ms: u32,
    /// How many tries a call makes before it gives up (ADR-0126): 2, the default, or 6, 8, 10
    /// or 15. Each try is chosen by how well the station called was last heard; a call of two
    /// both-ways tries nobody answers is over in about 40 s and holds the channel about 24 s of
    /// it, and more tries hold it longer for a weak or busy station. A call of more than four
    /// moves to 500 Hz after four unanswered at 2 300 Hz (ADR-0058).
    #[serde(default = "default_call_tries")]
    pub call_tries: u32,
    /// Fastest mode this station will use; lower it for a rig that cannot manage the dense
    /// constellations, or a band where they never work. Indexes the ladder of the bandwidth
    /// in use — the tone floor's kinds, then the OFDM modes (ADR-0013, ADR-0014, ADR-0015):
    /// twenty rungs at 2300 Hz, fifteen at 500 Hz.
    #[serde(default = "default_max_mode")]
    pub max_mode: usize,
    /// Offer payload compression in the connect handshake. Used only if the peer offers it
    /// too. Off by default: compression is deflate over the whole session's byte stream, so
    /// on a weak path a single corrupted frame can desync the stream and turn the rest to
    /// rubbish — a risk not worth its 30–40 % on the marginal links where it would matter
    /// most, until the stream carries its own integrity check.
    #[serde(default)]
    pub compress: bool,
    /// Identify in Morse at the end of each session, the last thing the station sends for it
    /// (ADR-0075). The operator's choice for a callsign that does not require it, off by
    /// default; a US callsign identifies whatever this says, as VARA HF does — computed from
    /// the callsign (`cwid::required_for`), never written here.
    #[serde(default)]
    pub cw_id: bool,
    /// Morse speed in words per minute.
    #[serde(default = "default_cw_wpm")]
    pub cw_id_wpm: f64,
    /// How the station identifies (ADR-0127): `morse`, the default, or `data`, the callsign in
    /// identification frames in its data signal. `cw_id` and a US callsign still decide
    /// whether it identifies; this says how. A host program's `CWID ON` means "identify", by
    /// this choice.
    #[serde(default)]
    pub identify_by: IdentifyBy,
    /// What the station does when the radio reads a mode that does not send its audio on the
    /// declared sideband: set the data mode (`data`, the default), the plain sideband
    /// (`plain`), or only say so (`check`). See [`RigModeSetting`].
    #[serde(default)]
    pub rig_mode: RigModeSetting,
}

fn default_cw_wpm() -> f64 {
    20.0
}

fn default_max_key() -> f64 {
    30.0
}

fn default_true() -> bool {
    true
}

fn default_busy_threshold() -> f64 {
    6.0
}

const fn default_call_tries() -> u32 {
    2
}

fn default_max_mode() -> usize {
    19
}

fn default_bandwidth() -> u32 {
    2300
}

impl RadioSection {
    /// The fastest rung the station will use, within the ladder of its bandwidth: the
    /// configured `max_mode`, clamped to the ladder's last rung. The default, 19, is the
    /// wide ladder's last; at 500 Hz it means the narrow ladder's last, rung 12, so a station
    /// switched to 500 Hz with nothing else touched runs every rung it has.
    #[must_use]
    pub fn fastest_mode(&self) -> usize {
        let rungs = self
            .params()
            .map_or(aether_link::AWGN_THRESHOLD_DB.len(), |p| {
                aether_phy::modes::air_interface(p).n_rungs()
            });
        self.max_mode.min(rungs - 1)
    }

    /// The waveform the bandwidth names, if this version has it.
    #[must_use]
    pub fn params(&self) -> Option<aether_phy::waveform::WaveformParams> {
        match self.bandwidth {
            2300 => Some(aether_phy::waveform::WIDE_2300),
            500 => Some(aether_phy::waveform::NARROW_500),
            _ => None,
        }
    }
}

impl Default for RadioSection {
    fn default() -> Self {
        Self {
            max_key_s: default_max_key(),
            wait_for_clear: default_true(),
            busy_threshold_db: default_busy_threshold(),
            bandwidth: default_bandwidth(),
            answer_only: false,
            answer_gap_ms: 0,
            turnaround_ms: 0,
            call_tries: default_call_tries(),
            max_mode: default_max_mode(),
            compress: false,
            cw_id: false,
            cw_id_wpm: default_cw_wpm(),
            identify_by: IdentifyBy::Morse,
            rig_mode: RigModeSetting::Data,
        }
    }
}

/// The control interface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlSection {
    /// Whether to listen at all.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Address to listen on. Loopback unless the operator says otherwise, and any other
    /// address requires a token.
    #[serde(default = "default_bind")]
    pub bind: String,
    /// Bearer token, required for a non-loopback bind.
    #[serde(default)]
    pub token: Option<String>,
    /// Directory holding the station panel, served at `/`. A gateway is headless, and a
    /// browser over an SSH tunnel is the only practical way to look at one.
    #[serde(default)]
    pub ui_dir: Option<std::path::PathBuf>,
}

fn default_bind() -> String {
    "127.0.0.1:8515".to_owned()
}

impl Default for ControlSection {
    fn default() -> Self {
        Self {
            enabled: default_true(),
            bind: default_bind(),
            token: None,
            ui_dir: None,
        }
    }
}

/// The VARA-compatible host interface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostSection {
    /// Whether to listen at all. Off by default: a station that has not been asked to accept
    /// commands from other software should not be accepting them.
    #[serde(default)]
    pub enabled: bool,
    /// Command-port address. The data port is the next one up, which every client assumes.
    #[serde(default = "default_host_bind")]
    pub bind: String,
    /// Print every line of the conversation with the host, for the first run against a
    /// client nobody has tried yet.
    #[serde(default)]
    pub trace: bool,
    /// The program moves the radio between channels as it scans: RMS Trimode with several
    /// channels in its `LISTEN` steps, `VarAC`'s Frequency Scanner without a word (ADR-0138 §6,
    /// §8). On, a scanning program is told `PENDING` when a frame that may be a call starts
    /// arriving, and a call heard across one of its steps is not answered. Off by default: a
    /// program on one channel loses nothing to either, and a call read late in one of its
    /// windows is answered as before.
    #[serde(default)]
    pub scans: bool,
}

fn default_host_bind() -> String {
    "127.0.0.1:8300".to_owned()
}

/// The KISS TCP port (ADR-0019): what APRS programs, `VarAC`'s broadcasts and packet programs
/// that use VARA's KISS port connect to. Off by default, on loopback when on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KissSection {
    /// Whether to listen. Off by default: a station nobody asked to take frames from other
    /// software should not be taking them.
    #[serde(default)]
    pub enabled: bool,
    /// Where to listen. 8100 is VARA's KISS port, so a program set up for VARA finds this one
    /// unchanged; loopback, so only programs on this computer can make it transmit.
    #[serde(default = "default_kiss_bind")]
    pub bind: String,
    /// The rung datagrams go at: 1, the tone floor's `tone-36`, which a station of either
    /// bandwidth decodes, as VARA sends KISS frames on its 500 Hz waveform for the same reason.
    #[serde(default = "default_kiss_rung")]
    pub rung: usize,
    /// Wait for a clear channel before a datagram, as VARA's KISS port does; a host program's
    /// `IGNOREKISSDCD ON` turns it off while that program is attached.
    #[serde(default = "default_true")]
    pub wait_for_clear: bool,
    /// The most programs connected at once.
    #[serde(default = "default_kiss_clients")]
    pub max_clients: usize,
    /// Log every frame's command, type and length and its queueing — never its contents.
    #[serde(default)]
    pub trace: bool,
}

impl Default for KissSection {
    fn default() -> Self {
        Self {
            enabled: false,
            bind: default_kiss_bind(),
            rung: default_kiss_rung(),
            wait_for_clear: true,
            max_clients: default_kiss_clients(),
            trace: false,
        }
    }
}

fn default_kiss_bind() -> String {
    format!("127.0.0.1:{}", crate::kiss::DEFAULT_PORT)
}

const fn default_kiss_rung() -> usize {
    1
}

const fn default_kiss_clients() -> usize {
    4
}

/// Which releases the desktop application offers to install.
///
/// Read by the shell, not the daemon: it lives here because this file is the one place a
/// station's settings are, and the panel edits it like any other. Unset, it follows the
/// installation: a beta build follows the betas and a stable build the stable releases
/// ([`UpdateChannel::for_build`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateChannel {
    /// Tagged releases only. Never offered a beta or a nightly.
    Stable,
    /// Betas, and any stable release newer than the beta in hand.
    Beta,
    /// The rolling nightly, and anything newer on the other channels.
    Nightly,
}

impl UpdateChannel {
    /// The channel an installation of `version` follows unless told otherwise: a
    /// pre-release (`0.2.0-beta.56`) the betas, a release the stable channel. A tester's
    /// beta set to stable was offered nothing at all while every release was a beta.
    #[must_use]
    pub fn for_build(version: &str) -> Self {
        if is_prerelease(version) {
            Self::Beta
        } else {
            Self::Stable
        }
    }
}

impl Default for UpdateChannel {
    fn default() -> Self {
        Self::for_build(env!("CARGO_PKG_VERSION"))
    }
}

/// Whether `version` is a pre-release: a hyphen after the patch number (`0.2.0-beta.56`).
#[must_use]
pub fn is_prerelease(version: &str) -> bool {
    version.contains('-')
}

/// Automatic updates of the desktop application.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateSection {
    /// Which channel to follow.
    #[serde(default)]
    pub channel: UpdateChannel,
    /// Whether to look for a newer version when the desktop application starts. Nothing is
    /// installed without asking; this only decides whether the question is asked.
    #[serde(default = "default_true")]
    pub check: bool,
}

impl Default for UpdateSection {
    fn default() -> Self {
        Self {
            channel: UpdateChannel::default(),
            check: true,
        }
    }
}

/// A simulated channel in place of a sound card.
///
/// Two daemons joined by a socket, with noise at a chosen SNR: how Pat or Winlink Express is
/// driven end to end with no radio, and the bench reference a field session is compared
/// with. With either address set the daemon keys nothing, whatever `[ptt]` says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SimSection {
    /// Wait for the other daemon here.
    #[serde(default)]
    pub listen: Option<String>,
    /// Connect to the other daemon there.
    #[serde(default)]
    pub connect: Option<String>,
    /// Signal to noise at this receiver, 3 kHz reference, relative to the level the peer
    /// transmits at (its `tx_level`, taken to be the same as this station's).
    #[serde(default = "default_sim_snr")]
    pub snr_db: f64,
}

impl Default for SimSection {
    fn default() -> Self {
        Self {
            listen: None,
            connect: None,
            snr_db: default_sim_snr(),
        }
    }
}

fn default_sim_snr() -> f64 {
    30.0
}

/// Session recordings, for field validation and for finding out what happened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordSection {
    /// Where recordings go. Unset means `recordings/` beside the configuration file.
    #[serde(default)]
    pub dir: Option<std::path::PathBuf>,
    /// Record every session without being asked: from connect to disconnect, one file each.
    #[serde(default)]
    pub auto: bool,
    /// What every automatic recording says about the station — band, antenna, whatever the
    /// operator would have written down had they been at the radio when the call came.
    #[serde(default)]
    pub notes: String,
    /// Keep the exact audio of every transmission, as handed to the sound card, under
    /// `tx/` in the recordings directory, each with a sidecar describing its envelope. A
    /// developer's option: it is what the modem *sent*, for holding a receiver's recording
    /// or the rig's scope against, and it writes a file per burst.
    #[serde(default)]
    pub tx_audio: bool,
    /// Debug mode: every session a program runs (Winlink Express, Pat, `VarAC` on the host
    /// interface, a `RadioPost` client or gateway on the control API — P2P or through a gateway)
    /// is recorded, and a minute after it ends its recording, audio
    /// included, the logs and the settings without their secrets go to the Aether project's
    /// upload folder (`tools/drive_upload/`). On by default while Aether is in its field
    /// trials: what a session did on a real path is what the project needs most, and asking
    /// for it after the fact found the logs gone (ADR-0050). Nothing goes until the operator
    /// has answered the panel's dialog (or `debug.answer`), kept in `debug-answered.json`
    /// beside this file (§7); the audio carries what was sent.
    #[serde(default = "default_true")]
    pub send_to_project: bool,
}

impl Default for RecordSection {
    fn default() -> Self {
        Self {
            dir: None,
            auto: false,
            notes: String::new(),
            tx_audio: false,
            send_to_project: true,
        }
    }
}

/// Panel preferences: choices the desktop panel makes that are not the modem's to keep,
/// stored here so they survive a restart. Nothing in this section changes what the modem
/// does; the daemon only holds it and hands it back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct PanelSection {
    /// The radio-interface preset the operator chose in Setup, by its stable id. The
    /// devices it selected are saved in their own sections; this keeps the panel's
    /// Interface dropdown on the operator's choice instead of re-guessing it from the
    /// devices every time the panel loads.
    #[serde(default)]
    pub interface: Option<String>,
    /// How the waterfall is drawn.
    #[serde(default)]
    pub waterfall: WaterfallSection,
}

/// The waterfall's controls, as any waterfall has them. Kept here rather than in the
/// browser so they survive a restart and every window of the panel draws alike; this
/// computer's, not a profile's — switching profiles leaves the waterfall as it was.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaterfallSection {
    /// Let the floor follow the quietest fifth of the spectrum.
    #[serde(default = "default_true")]
    pub auto: bool,
    /// The floor when it does not, dBFS.
    #[serde(default = "default_waterfall_floor")]
    pub floor_db: f64,
    /// The range drawn above the floor, dB.
    #[serde(default = "default_waterfall_gain")]
    pub gain_db: f64,
    /// Lines per second.
    #[serde(default = "default_waterfall_speed")]
    pub speed: u32,
    /// The palette's name, as the panel lists them; one it does not know is drawn in its own.
    #[serde(default = "default_waterfall_palette")]
    pub palette: String,
}

fn default_waterfall_floor() -> f64 {
    -90.0
}

fn default_waterfall_gain() -> f64 {
    20.0
}

fn default_waterfall_speed() -> u32 {
    8
}

fn default_waterfall_palette() -> String {
    "aether".to_owned()
}

impl Default for WaterfallSection {
    fn default() -> Self {
        Self {
            auto: true,
            floor_db: default_waterfall_floor(),
            gain_db: default_waterfall_gain(),
            speed: default_waterfall_speed(),
            palette: default_waterfall_palette(),
        }
    }
}

/// Where the daemon's log goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogSection {
    /// `text` for a terminal, `json` (one object per line) for a journal or a log shipper.
    #[serde(default)]
    pub format: crate::log::Format,
    /// Also append to this file. Standard output is always written; a packaged desktop
    /// daemon has no terminal, so without a file nothing it says survives the session.
    #[serde(default)]
    pub file: Option<std::path::PathBuf>,
    /// How many recent entries to keep in memory for the `diagnostics` bundle.
    #[serde(default = "default_log_keep")]
    pub keep: usize,
}

impl Default for LogSection {
    fn default() -> Self {
        Self {
            format: crate::log::Format::Text,
            file: None,
            keep: default_log_keep(),
        }
    }
}

fn default_log_keep() -> usize {
    500
}

impl Default for HostSection {
    fn default() -> Self {
        Self {
            enabled: false,
            bind: default_host_bind(),
            trace: false,
            scans: false,
        }
    }
}

/// The regulatory policy's settings (ADR-0018): which administration's rules the station runs
/// under, and the facts about it those rules turn on. Until the profile, the control and the
/// license class are said, the station transmits nothing: none of them is guessed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegulatorySection {
    /// The rules: `us-fcc-part97`; `none` for another administration's, which Aether does not
    /// check (the control operator does); empty until chosen.
    #[serde(default)]
    pub profile: String,
    /// How the station is controlled (§97.109): `local`, `remote` or `automatic` — the
    /// relationship between the station and its control operator, not whether the modem's
    /// software acknowledges and retries. Empty until said.
    #[serde(default)]
    pub control: String,
    /// The control operator's class: `novice`, `technician`, `general`, `advanced` or
    /// `extra`. Empty until said.
    #[serde(default)]
    pub license_class: String,
    /// The sideband the radio transmits the modem's audio on: `usb` or `lsb`.
    #[serde(default = "default_sideband")]
    pub sideband: String,
    /// The station's ITU region (the United States profile covers Region 2).
    #[serde(default = "default_itu_region")]
    pub itu_region: u8,
    /// Room kept between the signal's occupied edges and a segment's, hertz: the radio's
    /// frequency error and its transmit chain.
    #[serde(default = "default_edge_margin")]
    pub edge_margin_hz: f64,
    /// Say where the voluntary band plan differs from where the station is (never a refusal).
    #[serde(default = "default_true")]
    pub band_plan: bool,
    /// The dial frequency, hertz, for a radio that cannot report its own (serial-line keying).
    /// Ignored when CAT or rigctld keying reads it from the radio.
    #[serde(default)]
    pub dial_hz: Option<u64>,
    /// Log the rule behind every permitted transmission of an automatically controlled
    /// station, not only refusals.
    #[serde(default)]
    pub log_permitted: bool,
}

fn default_sideband() -> String {
    "usb".to_owned()
}

fn default_itu_region() -> u8 {
    2
}

fn default_edge_margin() -> f64 {
    50.0
}

impl Default for RegulatorySection {
    fn default() -> Self {
        Self {
            profile: String::new(),
            control: String::new(),
            license_class: String::new(),
            sideband: default_sideband(),
            itu_region: default_itu_region(),
            edge_margin_hz: default_edge_margin(),
            band_plan: true,
            dial_hz: None,
            log_permitted: false,
        }
    }
}

impl RegulatorySection {
    /// The settings the station runs with. A word this version does not know is left unset,
    /// which the policy refuses to transmit on — though the settings registry refuses such a
    /// file before it gets here.
    #[must_use]
    pub fn settings(&self) -> crate::regulatory::Settings {
        use crate::regulatory::{ControlMode, LicenseClass, Settings, Sideband};
        Settings {
            profile: self.profile.clone(),
            control: ControlMode::parse(&self.control),
            license: LicenseClass::parse(&self.license_class),
            sideband: Sideband::parse(&self.sideband),
            itu_region: self.itu_region,
            margin_hz: self.edge_margin_hz,
            band_plan: self.band_plan,
            dial_hz: self.dial_hz,
            log_permitted: self.log_permitted,
        }
    }
}

/// A whole configuration file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Which shape of file this is. See [`SCHEMA_VERSION`].
    #[serde(default = "first_schema")]
    pub schema_version: u32,
    /// This station's callsign. There is no default; nobody else can supply it. Up to nine
    /// characters of letters, digits, `-` and `/`, so an SSID (`KK4ODA-1`) or a suffix
    /// (`KK4ODA/P`) is part of it; a host program that names its own callsign (Winlink
    /// Express's MYCALL) is answered to as well.
    pub callsign: String,
    /// Who and where, for the field log.
    #[serde(default)]
    pub operator: OperatorSection,
    /// Sound card.
    #[serde(default)]
    pub audio: AudioSection,
    /// Keying.
    #[serde(default)]
    pub ptt: PttConfig,
    /// Limits.
    #[serde(default)]
    pub radio: RadioSection,
    /// The control interface.
    #[serde(default)]
    pub control: ControlSection,
    /// The VARA-compatible host interface.
    #[serde(default)]
    pub host: HostSection,
    /// The KISS TCP port, for APRS and packet programs (ADR-0019).
    #[serde(default)]
    pub kiss: KissSection,
    /// The log.
    #[serde(default)]
    pub log: LogSection,
    /// Automatic updates of the desktop application.
    #[serde(default)]
    pub update: UpdateSection,
    /// Session recordings.
    #[serde(default)]
    pub record: RecordSection,
    /// A simulated channel instead of a sound card.
    #[serde(default)]
    pub sim: SimSection,
    /// Panel preferences the daemon keeps but does not act on.
    #[serde(default)]
    pub panel: PanelSection,
    /// The regulatory policy.
    #[serde(default)]
    pub regulatory: RegulatorySection,
}

/// The shape of configuration file this version writes.
///
/// A file names its shape so a later version can bring it forward. Renaming or moving a key
/// is a new shape, and gets a migration in [`MIGRATIONS`]: a function from the file as one
/// version wrote it to the file as the next expects it, applied in order on the way in. The
/// operator's file is backed up before it is rewritten, and a file from a *newer* version is
/// never read with its unknown keys dropped — a downgrade that silently loses settings is
/// worse than one that says so.
///
/// Adding a key with a default needs no migration going forward — `serde(default)` handles
/// it — but it is a new shape going *back*: every table refuses keys it does not know, so a
/// version from before the key cannot read a file that has one. The number goes up (with a
/// step that changes nothing) so that version starts from the copy kept before the file was
/// brought forward, and the shell's restore puts that copy back (beta.57), rather than the
/// station refusing to start.
pub const SCHEMA_VERSION: u32 = 18;

/// The version a file is when it does not say: the first one shipped.
pub(crate) const fn first_schema() -> u32 {
    1
}

/// One step of bringing a file forward, from version `n` to `n + 1`.
pub type Migration = fn(&mut toml::Table);

/// The steps from the first schema to the current one. `MIGRATIONS[i]` takes a file at
/// version `i + 1` to version `i + 2`.
pub const MIGRATIONS: &[Migration] = &[
    ladder_rungs,
    fast_rungs,
    narrow_middle_rungs,
    betas_follow_betas,
    regulatory_settings,
    kiss_port,
    host_keying,
    flrig_keying,
    answer_gap,
    debug_mode,
    turnaround,
    identifier_at_the_end,
    call_tries,
    identify_by,
    scanning_program,
    rig_mode,
    flrig_dial,
];

/// Schema 1 → 2, the tone floor (ADR-0013): `radio.max_mode` numbers the rungs of the air's
/// ladder where it numbered the OFDM modes. On the 2 300 Hz air every OFDM mode sits two
/// rungs up, above the tone floor's two, so the number moves with it; at 500 Hz the OFDM
/// modes on the ladder keep their numbers — its first two were the OFDM floor the tone floor
/// replaced — and the number stays. A file that does not name one takes the new default.
fn ladder_rungs(table: &mut toml::Table) {
    let Some(toml::Value::Table(radio)) = table.get_mut("radio") else {
        return;
    };
    if matches!(radio.get("bandwidth"), Some(toml::Value::Integer(500))) {
        return;
    }
    if let Some(toml::Value::Integer(mode)) = radio.get_mut("max_mode") {
        // the same mode, renumbered; a number no table ever had stays out of range and is
        // refused as before
        *mode += 2;
    }
}

/// Schema 2 → 3, the fast kinds (ADR-0014): the 2 300 Hz ladder has four more rungs between
/// the tone floor's two and the OFDM modes, so a number from rung 2 up moves four up with its
/// mode; the floor's two keep theirs, and so does every rung at 500 Hz, which has no room for
/// the fast kinds.
fn fast_rungs(table: &mut toml::Table) {
    let Some(toml::Value::Table(radio)) = table.get_mut("radio") else {
        return;
    };
    if matches!(radio.get("bandwidth"), Some(toml::Value::Integer(500))) {
        return;
    }
    if let Some(toml::Value::Integer(mode)) = radio.get_mut("max_mode")
        && *mode >= 2
    {
        *mode += 4;
    }
}

/// Schema 3 → 4, the narrow middle kinds (ADR-0015): the 500 Hz ladder has two more rungs
/// between the tone floor's two and the OFDM modes, so a number from rung 2 up moves two up
/// with its mode; the floor's two keep theirs, and so does every rung at 2 300 Hz.
fn narrow_middle_rungs(table: &mut toml::Table) {
    let Some(toml::Value::Table(radio)) = table.get_mut("radio") else {
        return;
    };
    if !matches!(radio.get("bandwidth"), Some(toml::Value::Integer(500))) {
        return;
    }
    if let Some(toml::Value::Integer(mode)) = radio.get_mut("max_mode")
        && *mode >= 2
    {
        *mode += 2;
    }
}

/// Schema 4 → 5, a beta follows the betas: on a beta build, `update.channel = "stable"`
/// becomes `"beta"`. The panel writes every setting it shows and the daemon writes every
/// setting when it brings a file forward, so nearly every station's file named the stable
/// channel whether or not anybody chose it — and every release so far has been a beta, so a
/// tester on it was offered nothing and told the version in hand was the newest. A stable
/// build leaves the setting alone, and so does a beta after this: choosing stable again is
/// kept.
fn betas_follow_betas(table: &mut toml::Table) {
    betas_follow_betas_on(table, env!("CARGO_PKG_VERSION"));
}

/// [`betas_follow_betas`] as a build of `version` does it.
fn betas_follow_betas_on(table: &mut toml::Table, version: &str) {
    if !is_prerelease(version) {
        return;
    }
    if let Some(toml::Value::Table(update)) = table.get_mut("update")
        && matches!(update.get("channel"), Some(toml::Value::String(c)) if c == "stable")
    {
        update.insert("channel".into(), toml::Value::String("beta".into()));
    }
}

/// Schema 5 → 6, the regulatory policy (ADR-0018): a `[regulatory]` section. What can be
/// read from the file is written into it — `radio.answer_only`, the unattended answer-only
/// station, is automatic control; a callsign the FCC assigns is the United States profile —
/// and what cannot (the control of any other station, the license class) is left for the
/// operator to say: the station transmits nothing until it is.
fn regulatory_settings(table: &mut toml::Table) {
    if table.contains_key("regulatory") {
        return;
    }
    let mut regulatory = toml::Table::new();
    let answer_only = matches!(
        table
            .get("radio")
            .and_then(|r| r.as_table())
            .and_then(|r| r.get("answer_only")),
        Some(toml::Value::Boolean(true))
    );
    if answer_only {
        regulatory.insert("control".into(), toml::Value::String("automatic".into()));
    }
    if let Some(toml::Value::String(call)) = table.get("callsign")
        && is_us_callsign(call)
    {
        regulatory.insert(
            "profile".into(),
            toml::Value::String("us-fcc-part97".into()),
        );
    }
    if !regulatory.is_empty() {
        table.insert("regulatory".into(), toml::Value::Table(regulatory));
    }
}

/// Schema 6 → 7, the KISS port (ADR-0019): nothing moves — `[kiss]` is new, and off until
/// the operator turns it on. The step exists for going back: a version from before the KISS
/// port cannot read a file with a `[kiss]` table, and the new number is what sends it to the
/// copy kept before this version brought the file forward (`<name>.bak-v6`) instead of
/// leaving the station unable to start.
fn kiss_port(_table: &mut toml::Table) {}

/// Schema 7 → 8, keying by the host program (ADR-0025): nothing moves — `[ptt] kind =
/// "host"` is a new choice. The step exists for going back, as the KISS port's did: a version
/// from before it cannot read a file keyed that way, and the new number sends it to the copy
/// kept before this version brought the file forward (`<name>.bak-v7`).
fn host_keying(_table: &mut toml::Table) {}

/// Schema 8 → 9, keying through `FLRig`: nothing moves — `[ptt] kind = "flrig"` is a new
/// choice, and the step is for going back, as the two before it (`<name>.bak-v8`).
fn flrig_keying(_table: &mut toml::Table) {}

/// Schema 17 → 18, dial without keying through `FLRig` (ADR-0146): nothing moves —
/// `[ptt] kind = "flrig_dial"` is a new choice, and the step is for going back
/// (`<name>.bak-v17`).
fn flrig_dial(_table: &mut toml::Table) {}

/// Schema 9 → 10, the answer gap (ADR-0036): nothing moves — `radio.answer_gap_ms` is a new
/// key with a default that answers as before, and the step is for going back
/// (`<name>.bak-v9`).
fn answer_gap(_table: &mut toml::Table) {}

/// Schema 10 → 11, debug mode (ADR-0050): nothing moves — `record.send_to_project` is a new
/// key, and the step is for going back (`<name>.bak-v10`).
fn debug_mode(_table: &mut toml::Table) {}

/// Schema 11 → 12, granted slots (ADR-0069): nothing moves — `radio.turnaround_ms` is a new key,
/// and `radio.answer_gap_ms` keeps its value and what it asks for, the least time after the
/// other station's frames; the step is for going back (`<name>.bak-v11`).
fn turnaround(_table: &mut toml::Table) {}

/// Schema 12 → 13, the closing identifier (ADR-0075): `radio.cw_id_interval_s` goes. Nothing
/// identifies inside a session any more — the Morse identifier is the last thing each station
/// sends at its end — so a ten-minute interval means nothing, and every table refuses a key it
/// does not know. `radio.cw_id` keeps the operator's choice as written: a US callsign
/// identifies whatever it says, computed, never written into the file.
fn identifier_at_the_end(table: &mut toml::Table) {
    if let Some(toml::Value::Table(radio)) = table.get_mut("radio") {
        radio.remove("cw_id_interval_s");
    }
}

/// Schema 13 → 14, the capped call (ADR-0126): nothing moves — `radio.call_tries` is a new key
/// whose default makes the call link protocol 13 makes, and the step is for going back
/// (`<name>.bak-v13`).
fn call_tries(_table: &mut toml::Table) {}

/// Schema 14 → 15, the data identifier (ADR-0127): nothing moves — `radio.identify_by` is a new
/// key whose default is the Morse identifier every earlier version sends, and the step is for
/// going back (`<name>.bak-v14`).
fn identify_by(_table: &mut toml::Table) {}

/// Schema 15 → 16, the scanning program (ADR-0138 §6): nothing moves — `host.scans` is a new
/// key whose default is the one-channel program every earlier version assumed, and the step is
/// for going back (`<name>.bak-v15`).
fn scanning_program(_table: &mut toml::Table) {}

/// Schema 16 → 17, the radio's mode kept on the sideband: nothing moves — `radio.rig_mode` is a
/// new key whose default sets a radio found off its sideband to the data mode, and the step is
/// for going back (`<name>.bak-v16`).
fn rig_mode(_table: &mut toml::Table) {}

/// Whether a callsign is one the FCC assigns: a prefix of one or two letters (K, N, W, or
/// AA–AL), a digit, and one to three letters; an SSID or a `/` indicator after it is ignored.
/// Schema 5 → 6's guess at a file's regulatory profile, and frozen with that step; whether a
/// callsign must send the Morse identifier is `cwid::required_for`'s to say (ADR-0075).
#[must_use]
pub fn is_us_callsign(call: &str) -> bool {
    let base = call
        .trim()
        .split(['-', '/'])
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let bytes = base.as_bytes();
    let Some(digit) = bytes.iter().position(u8::is_ascii_digit) else {
        return false;
    };
    let (prefix, rest) = (&bytes[..digit], &bytes[digit + 1..]);
    let letters = |b: &[u8]| b.iter().all(u8::is_ascii_uppercase);
    let prefix_ok = match prefix {
        [b'K' | b'N' | b'W'] => true,
        [b'A', second] => (b'A'..=b'L').contains(second),
        [b'K' | b'N' | b'W', second] => second.is_ascii_uppercase(),
        _ => false,
    };
    prefix_ok && letters(rest) && (1..=3).contains(&rest.len())
}

/// Bring a parsed file forward through `migrations`, starting at `from`.
///
/// Returns the version it ended at. Separated from the file handling so the machinery can
/// be tested with a made-up chain of steps while the real chain is still empty.
pub(crate) fn migrate_with(table: &mut toml::Table, from: u32, migrations: &[Migration]) -> u32 {
    let mut version = from;
    while let Some(step) = usize::try_from(version.saturating_sub(1))
        .ok()
        .and_then(|index| migrations.get(index))
    {
        step(table);
        version += 1;
        table.insert(
            "schema_version".into(),
            toml::Value::Integer(i64::from(version)),
        );
    }
    version
}

/// Why a configuration was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    /// The file could not be read.
    Read(String),
    /// The file is not valid TOML, or has a key this version does not define.
    Parse(String),
    /// A value is outside what the modem can do.
    Invalid(String),
}

impl core::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Read(detail) => write!(f, "cannot read the configuration: {detail}"),
            Self::Parse(detail) => write!(f, "configuration is not valid: {detail}"),
            Self::Invalid(detail) => write!(f, "configuration will not work: {detail}"),
        }
    }
}

impl core::error::Error for ConfigError {}

impl From<PttError> for ConfigError {
    fn from(error: PttError) -> Self {
        Self::Invalid(error.to_string())
    }
}

impl Config {
    /// The smallest configuration: a callsign and every default — what a file that says
    /// only `callsign = "…"` parses to.
    #[must_use]
    pub fn with_callsign(callsign: &str) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            callsign: callsign.to_owned(),
            operator: OperatorSection::default(),
            audio: AudioSection::default(),
            ptt: PttConfig::default(),
            radio: RadioSection::default(),
            control: ControlSection::default(),
            host: HostSection::default(),
            kiss: KissSection::default(),
            log: LogSection::default(),
            update: UpdateSection::default(),
            record: RecordSection::default(),
            sim: SimSection::default(),
            panel: PanelSection::default(),
            regulatory: RegulatorySection::default(),
        }
    }

    /// Parse a configuration from TOML text.
    ///
    /// # Errors
    /// If the text is not valid TOML, carries a key this version does not define, or holds a
    /// value the modem cannot work with.
    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        Self::parse_migrating(text).map(|(config, _)| config)
    }

    /// Parse, bringing an older file forward; also says which version the text was.
    fn parse_migrating(text: &str) -> Result<(Self, u32), ConfigError> {
        let mut table: toml::Table =
            toml::from_str(text).map_err(|e| ConfigError::Parse(e.message().to_owned()))?;
        let written_at = match table.get("schema_version") {
            None => first_schema(),
            Some(toml::Value::Integer(n)) => u32::try_from(*n).unwrap_or(u32::MAX),
            Some(other) => {
                return Err(ConfigError::Parse(format!(
                    "schema_version must be a whole number, not {other}"
                )));
            }
        };
        if written_at > SCHEMA_VERSION {
            return Err(ConfigError::Parse(format!(
                "{}. Install that version, or start again from `aetherd --example-config`",
                newer_file(written_at)
            )));
        }
        let reached = migrate_with(&mut table, written_at, MIGRATIONS);
        debug_assert_eq!(reached, SCHEMA_VERSION, "the migration chain is incomplete");
        let config: Self = toml::Value::Table(table)
            .try_into()
            .map_err(|e: toml::de::Error| ConfigError::Parse(e.message().to_owned()))?;
        config.validate()?;
        Ok((config, written_at))
    }

    /// Read a configuration file, bringing it forward if an older version wrote it.
    ///
    /// An older file is backed up beside itself as `<name>.bak-v<n>` and rewritten at the
    /// current schema, so the next start reads it without a migration and the operator can
    /// see what changed — and go back, with the backup and the previous version, if they
    /// have to.
    ///
    /// # Errors
    /// If the file cannot be read, or its contents are refused.
    pub fn load(path: &std::path::Path) -> Result<Self, ConfigError> {
        Self::load_noting(path).map(|(config, _)| config)
    }

    /// [`load`](Self::load), and what the operator has to be told about how it was read.
    ///
    /// A file a *newer* version wrote cannot be read: its keys may mean things this version
    /// has never heard of. Refusing it left a station that went back a version unable to
    /// start at all — the newer version had brought the file forward on its first start, and
    /// the previous one was put back over it (beta.56 to beta.52, 2026-09-25). But bringing
    /// it forward kept the file as it was, `<name>.bak-v<n>`: a version that finds a newer
    /// file starts from the newest such copy it can read, keeps the newer file beside it as
    /// `<name>.newer-v<m>`, and says so — in the note this returns, which the panel shows.
    ///
    /// # Errors
    /// If the file cannot be read, or its contents are refused — a newer file too, when no
    /// copy this version can read was kept beside it.
    pub fn load_noting(path: &std::path::Path) -> Result<(Self, Option<String>), ConfigError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| ConfigError::Read(format!("{}: {e}", path.display())))?;
        if let Some(written_at) = schema_of(&text)
            && written_at > SCHEMA_VERSION
        {
            return Self::load_from_backup(path, &text, written_at);
        }
        let (config, written_at) = Self::parse_migrating(&text)?;
        if written_at < SCHEMA_VERSION {
            let backup = backup_path(path, written_at);
            std::fs::write(&backup, &text)
                .map_err(|e| ConfigError::Read(format!("{}: {e}", backup.display())))?;
            config.save(path)?;
        }
        Ok((config, None))
    }

    /// Start from the newest copy beside `path` this version can read, the file at `path`
    /// having been written by a newer one; keep that file as `<name>.newer-v<written_at>`.
    fn load_from_backup(
        path: &std::path::Path,
        text: &str,
        written_at: u32,
    ) -> Result<(Self, Option<String>), ConfigError> {
        let name = file_name_of(path);
        let Some((schema, backup)) = backups_beside(path)
            .into_iter()
            .find(|(schema, _)| *schema <= SCHEMA_VERSION)
        else {
            return Err(ConfigError::Parse(format!(
                "{}, and no copy it can read was kept beside it ({name}.bak-v<n>). Start the \
                 newer version again, or start again from `aetherd --example-config`",
                newer_file(written_at)
            )));
        };
        let backup_text = std::fs::read_to_string(&backup)
            .map_err(|e| ConfigError::Read(format!("{}: {e}", backup.display())))?;
        let (config, _) = Self::parse_migrating(&backup_text).map_err(|e| {
            ConfigError::Parse(format!(
                "{}; the copy kept beside it, {}, was refused too: {e}",
                newer_file(written_at),
                file_name_of(&backup)
            ))
        })?;
        let kept = path.with_file_name(format!("{name}.newer-v{written_at}"));
        std::fs::write(&kept, text)
            .map_err(|e| ConfigError::Read(format!("{}: {e}", kept.display())))?;
        config.save(path)?;
        let note = format!(
            "{name} was written by a newer version of Aether HF (settings schema \
             {written_at}; this one reads up to {SCHEMA_VERSION}), so this one started from \
             {backup_name}, the copy kept before that version brought it forward (schema \
             {schema}). The newer file is kept as {kept_name}: settings changed since then \
             are in it.",
            backup_name = file_name_of(&backup),
            kept_name = file_name_of(&kept),
        );
        Ok((config, Some(note)))
    }

    /// Check the values against what the modem can actually do.
    ///
    /// # Errors
    /// If a value is outside that.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.callsign.trim().is_empty() {
            return Err(ConfigError::Invalid("a callsign is required".into()));
        }
        crate::ptt::validate_callsign(&self.callsign)?;
        self.operator.validate()?;
        // Every bound a single setting has — a level between 0 and 1, a pin from 1 to 8, a
        // bandwidth this version has a waveform for — is written once, in the settings
        // registry, and checked here for all of them at once. What follows is what a
        // registry cannot say: a rule between two settings, or one that holds only
        // sometimes.
        let document = serde_json::to_value(self)
            .map_err(|e| ConfigError::Invalid(format!("cannot read the settings: {e}")))?;
        crate::settings::check_bounds(&document)?;
        if let PttConfig::Cat {
            protocol,
            civ_address,
            ..
        } = &self.ptt
            && *protocol == CatProtocol::Icom
            && civ_address.is_none()
        {
            return Err(ConfigError::Invalid(
                "[ptt] protocol = \"icom\" needs civ_address, the radio's CI-V address \
                 (0x94 for an IC-7300, 0xA4 for an IC-705, 0xA2 for an IC-9700)"
                    .into(),
            ));
        }
        if self.sim.listen.is_some() && self.sim.connect.is_some() {
            return Err(ConfigError::Invalid(
                "[sim] listen and connect are alternatives; set one of them".into(),
            ));
        }
        // the speed is checked when an identifier will go out: the setting on, or a callsign
        // that requires one whatever it says (ADR-0075)
        let identifies = self.radio.cw_id || crate::cwid::required_for(&self.callsign).is_some();
        if identifies && !(5.0..=40.0).contains(&self.radio.cw_id_wpm) {
            return Err(ConfigError::Invalid(format!(
                "cw_id_wpm is {}; below 5 an identifier takes longer than the transmission \
                 and above 40 very few people can copy it",
                self.radio.cw_id_wpm
            )));
        }
        // the registry bounds `max_mode` to the widest table; a narrower table clamps
        // (`RadioSection::fastest_mode`) rather than refuses, so `bandwidth = 500` with
        // everything else left alone works
        debug_assert!(
            self.radio.params().is_some(),
            "the registry lists a bandwidth the physical layer does not have"
        );
        if let Some(clash) = self.port_clash() {
            return Err(ConfigError::Invalid(clash));
        }
        // The control interface can key a transmitter, so an address the network can reach
        // is refused here rather than started open and warned about.
        if self.control.enabled
            && !crate::control::server::is_loopback(&self.control.bind)
            && self.control.token.is_none()
        {
            return Err(ConfigError::Invalid(format!(
                "control.bind is {}, which is reachable from the network, and this interface \
                 can key a transmitter. Set control.token, or bind to 127.0.0.1.",
                self.control.bind
            )));
        }
        Ok(())
    }

    /// Two of the station's ports on one number: the second would not open. A host programs
    /// port set to the control port's 8515 stopped a gateway's Aether at start; the host
    /// programs' data port is the next number up, so 8514 takes the control port too. Ports
    /// are compared without their addresses, since one bound to every address holds the
    /// number on loopback as well. Port 0 asks for any free port, so it clashes with nothing.
    #[must_use]
    pub fn port_clash(&self) -> Option<String> {
        let port = |bind: &str| {
            bind.rsplit(':')
                .next()
                .and_then(|p| p.parse::<u32>().ok())
                .filter(|p| *p != 0)
        };
        // (port, what it is, the advice for moving it); the later of a clashing pair moves
        let mut taken: Vec<(u32, String, &str)> = Vec::new();
        if self.control.enabled
            && let Some(p) = port(&self.control.bind)
        {
            let what = format!("the control port ([control] bind {})", self.control.bind);
            taken.push((p, what, "Give it another number."));
        }
        if self.host.enabled
            && let Some(p) = port(&self.host.bind)
        {
            let advice = "Give the host programs port another number: 8300 is the usual one,                           and RadioPost does not use it.";
            let command = format!("the host programs port ([host] bind {})", self.host.bind);
            let data = format!(
                "the host programs' data port (the next number up from [host] bind {})",
                self.host.bind
            );
            taken.push((p, command, advice));
            taken.push((p + 1, data, advice));
        }
        if self.kiss.enabled
            && let Some(p) = port(&self.kiss.bind)
        {
            let what = format!("the KISS port ([kiss] bind {})", self.kiss.bind);
            taken.push((
                p,
                what,
                "Give the KISS port another number: 8100 is the usual one.",
            ));
        }
        for (i, (p, later, advice)) in taken.iter().enumerate() {
            if let Some((_, earlier, _)) = taken[..i].iter().find(|(q, _, _)| q == p) {
                return Some(format!(
                    "{earlier} and {later} are both port {p}, and the second would not open. \
                     {advice}"
                ));
            }
        }
        None
    }

    /// Sound-card settings in the form the audio layer wants.
    #[must_use]
    pub fn audio_config(&self) -> AudioConfig {
        AudioConfig {
            input: self.audio.input.clone(),
            output: self.audio.output.clone(),
            sample_rate: self.audio.sample_rate,
            // a whole transmission is queued at once, so the queue must hold the longest
            // one the station may make — and the tail after it — or its start is dropped
            max_playback_s: self.radio.max_key_s + 2.0,
            ..AudioConfig::default()
        }
    }

    /// Control-interface settings in the form the server wants.
    ///
    /// The panel directory comes from the file if it says; otherwise from `AETHER_UI_DIR`,
    /// which is how the desktop shell points a daemon it started at the panel it ships with;
    /// otherwise a `ui` directory beside the binary, which is how a package lays it out. A
    /// daemon that cannot find one still runs — it just answers `/` with a 404.
    #[must_use]
    pub fn control_config(&self) -> crate::control::ControlConfig {
        let ui_dir = self
            .control
            .ui_dir
            .clone()
            .or_else(|| std::env::var_os("AETHER_UI_DIR").map(std::path::PathBuf::from))
            .or_else(|| {
                let beside = std::env::current_exe().ok()?.parent()?.join("ui");
                beside.is_dir().then_some(beside)
            });
        crate::control::ControlConfig {
            bind: self.control.bind.clone(),
            token: self.control.token.clone(),
            ui_dir,
        }
    }

    /// The port external programs attach to, while that port is on (`[host]`).
    #[must_use]
    pub fn external_port(&self) -> Option<u16> {
        if !self.host.enabled {
            return None;
        }
        self.host
            .bind
            .rsplit_once(':')
            .and_then(|(_, port)| port.parse().ok())
    }

    /// Host-interface settings in the form the adapter wants.
    #[must_use]
    pub fn host_config(&self) -> crate::host::HostConfig {
        crate::host::HostConfig {
            enabled: self.host.enabled,
            bind: self.host.bind.clone(),
            trace: self.host.trace,
            buffer_repeat: crate::host::BUFFER_REPEAT,
            program_idle: crate::host::PROGRAM_IDLE,
            second_disconnect: crate::host::SECOND_DISCONNECT,
        }
    }

    /// KISS-port settings in the form the server wants.
    #[must_use]
    pub fn kiss_config(&self) -> crate::kiss::KissConfig {
        crate::kiss::KissConfig {
            enabled: self.kiss.enabled,
            bind: self.kiss.bind.clone(),
            rung: self.kiss.rung,
            wait_for_clear: self.kiss.wait_for_clear,
            max_clients: self.kiss.max_clients,
            trace: self.kiss.trace,
        }
    }

    /// The simulated channel, if the file asks for one.
    #[must_use]
    pub fn sim_config(&self) -> Option<crate::sim::SimConfig> {
        let peer = match (&self.sim.listen, &self.sim.connect) {
            (Some(address), _) => crate::sim::Peer::Listen(address.clone()),
            (None, Some(address)) => crate::sim::Peer::Connect(address.clone()),
            (None, None) => return None,
        };
        Some(crate::sim::SimConfig {
            peer,
            snr_db: self.sim.snr_db,
            // the waveform's RMS is the level over root two: see `StationConfig::tx_level`
            signal_rms: self.audio.tx_level / std::f64::consts::SQRT_2,
            sample_rate: self.audio.sample_rate,
        })
    }

    /// The regulatory settings the station acts on: Setup step 1's — except while the host
    /// program keys the radio (`[ptt] kind = "host"`), when none of them acts: no rules profile
    /// and no control, which is what Setup shows (*Host*) and what a station that cannot read
    /// its dial can honour (ADR-0025). The author's decision, 2026-11-19: KK4ODA-1's Aether
    /// profile for `VarAC` kept the Automatic its `RadioPost` gateway had set, greyed under
    /// *Host*, and it refused `VarAC`'s CQs. The file keeps what it says, for another radio
    /// control.
    #[must_use]
    pub fn regulatory_in_force(&self) -> crate::regulatory::Settings {
        let settings = self.regulatory.settings();
        if matches!(self.ptt, PttConfig::Host { .. }) {
            crate::regulatory::Settings {
                profile: "none".to_owned(),
                control: None,
                ..settings
            }
        } else {
            settings
        }
    }

    /// Busy-detector settings in the form the detector wants.
    #[must_use]
    pub fn busy_config(&self) -> BusyConfig {
        BusyConfig {
            threshold_db: self.radio.busy_threshold_db,
            ..BusyConfig::default()
        }
    }
}

/// Settings that take effect without restarting the daemon.
///
/// Everything else needs one: a sound card is opened once, and a control socket is bound
/// once. Saying which is which is the difference between a setting that appears to work and
/// one that does.
pub const LIVE_KEYS: &[&str] = &[
    "audio.tx_level",
    "radio.max_key_s",
    "radio.wait_for_clear",
    "radio.max_mode",
    // the station moves to its own bandwidth once idle, as it does for a host program's
    // BW commands (ADR-0026)
    "radio.bandwidth",
    "radio.answer_only",
    "radio.answer_gap_ms",
    // declared in the next call or acceptance
    "radio.turnaround_ms",
    // the next call's
    "radio.call_tries",
    "radio.busy_threshold_db",
    // the identifier is rendered at each transmission, so its settings apply to the next
    "radio.cw_id",
    "radio.cw_id_wpm",
    // declared in the next call or acceptance, as the identifier's length is
    "radio.identify_by",
    // at the next reading of the radio's mode
    "radio.rig_mode",
    // read at the next frame that may be a call
    "host.scans",
    // the keying backend is rebuilt on the run loop (ADR-0146)
    "ptt.kind",
    "ptt.address",
    "ptt.port",
    "ptt.line",
    "ptt.protocol",
    "ptt.baud",
    "ptt.civ_address",
    "ptt.source",
    "ptt.device",
    "ptt.gpio",
    "ptt.lead_ms",
    "record.auto",
    "record.notes",
    "record.send_to_project",
    "operator.grid",
    "operator.rig",
    "operator.power_w",
    "operator.antenna",
    "panel.interface",
    "panel.waterfall.auto",
    "panel.waterfall.floor_db",
    "panel.waterfall.gain_db",
    "panel.waterfall.speed",
    "panel.waterfall.palette",
    "regulatory.profile",
    "regulatory.control",
    "regulatory.license_class",
    "regulatory.sideband",
    "regulatory.itu_region",
    "regulatory.edge_margin_hz",
    "regulatory.band_plan",
    "regulatory.dial_hz",
    "regulatory.log_permitted",
    // the KISS port restarts in place: no program attached elsewhere is interrupted
    "kiss.enabled",
    "kiss.bind",
    "kiss.rung",
    "kiss.wait_for_clear",
    "kiss.max_clients",
    "kiss.trace",
];

/// Whether two JSON values say the same thing, with `20` and `20.0` counting as the same:
/// the panel sends whole numbers as integers and the file round-trips them as floats, and a
/// "change" between the two once restarted the modem on every save.
pub(crate) fn same_value(a: &serde_json::Value, b: &serde_json::Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        // exact on purpose: the question is whether the same number was written twice
        (Some(x), Some(y)) => x.to_bits() == y.to_bits() || (x - y).abs() < f64::EPSILON,
        _ => a == b,
    }
}

impl Config {
    /// Merge a JSON object of dotted keys into this configuration.
    ///
    /// Returns the keys that were changed. The result is validated before it is returned, so
    /// a caller never receives a configuration it cannot run.
    ///
    /// # Errors
    /// If a key is not one this version defines, a value is the wrong type, or the merged
    /// configuration would not work.
    pub fn merge(&mut self, changes: &serde_json::Value) -> Result<Vec<String>, ConfigError> {
        let Some(object) = changes.as_object() else {
            return Err(ConfigError::Invalid(
                "changes must be an object of dotted keys, like {\"radio.max_mode\": 8}".into(),
            ));
        };

        // Round-trip through the serialised form so the merge works on exactly the shape the
        // file has, and so an unknown key is refused by the same `deny_unknown_fields` that
        // refuses one in the file.
        let mut document = serde_json::to_value(&*self)
            .map_err(|e| ConfigError::Invalid(format!("cannot read the current settings: {e}")))?;

        let mut changed = Vec::new();
        for (key, value) in object {
            let parts: Vec<&str> = key.split('.').collect();
            // `split` always yields at least one part, even for an empty key, so this
            // cannot fail; the empty name is then refused by `deny_unknown_fields` below.
            let Some((last, path)) = parts.split_last() else {
                return Err(ConfigError::Invalid(format!("{key} is not a setting")));
            };
            let mut cursor = &mut document;
            for part in path {
                let Some(map) = cursor.as_object_mut() else {
                    return Err(ConfigError::Invalid(format!("{key} is not a setting")));
                };
                cursor = map
                    .entry((*part).to_owned())
                    .or_insert_with(|| serde_json::json!({}));
            }
            let Some(map) = cursor.as_object_mut() else {
                return Err(ConfigError::Invalid(format!("{key} is not a setting")));
            };
            // Only a value that differs is a change. The panel sends its whole form, and a
            // save that merely repeated the sound card's name used to count as a change to
            // it — and, once a change to it meant a restart, restarted the modem for
            // nothing every time a level or a note was saved.
            let before = map.insert((*last).to_owned(), value.clone());
            if !before.as_ref().is_some_and(|old| same_value(old, value)) {
                changed.push(key.clone());
            }
        }

        // A change of keying kind takes the old kind's fields with it: `port` and `line`
        // belong to a serial port and `address` to rigctld, the tagged enum refuses a mix,
        // and a client cannot remove a key — it can only say which kind it wants now.
        if object.contains_key("ptt.kind")
            && let Some(ptt) = document
                .get_mut("ptt")
                .and_then(serde_json::Value::as_object_mut)
        {
            ptt.retain(|field, _| field == "kind" || object.contains_key(&format!("ptt.{field}")));
        }

        let merged: Self =
            serde_json::from_value(document).map_err(|e| ConfigError::Parse(format!("{e}")))?;
        merged.validate()?;
        *self = merged;
        changed.sort();
        Ok(changed)
    }

    /// Whether a change to this key takes effect without a restart.
    #[must_use]
    pub fn is_live(key: &str) -> bool {
        LIVE_KEYS.contains(&key)
    }

    /// Write this configuration to a file, atomically.
    ///
    /// Written beside the target and then renamed over it: a configuration half-written by a
    /// machine that lost power is a station that will not start, and the operator would have
    /// no way to know what it used to say.
    ///
    /// # Errors
    /// If the configuration cannot be serialised or the file cannot be replaced.
    pub fn save(&self, path: &std::path::Path) -> Result<(), ConfigError> {
        self.validate()?;
        let text = toml::to_string_pretty(self)
            .map_err(|e| ConfigError::Invalid(format!("cannot write these settings: {e}")))?;
        let temporary = path.with_extension("toml.new");
        std::fs::write(&temporary, text)
            .map_err(|e| ConfigError::Read(format!("{}: {e}", temporary.display())))?;
        std::fs::rename(&temporary, path)
            .map_err(|e| ConfigError::Read(format!("{}: {e}", path.display())))?;
        Ok(())
    }
}

/// What a file from a newer version is, in words: its schema and this build's.
fn newer_file(written_at: u32) -> String {
    format!(
        "this file was written by a newer aetherd (schema {written_at}; this one, {}, \
         reads up to {SCHEMA_VERSION})",
        env!("CARGO_PKG_VERSION")
    )
}

/// The schema a file says it is, if it is TOML that says; an unreadable one is left to the
/// parser to explain.
fn schema_of(text: &str) -> Option<u32> {
    let table: toml::Table = toml::from_str(text).ok()?;
    match table.get("schema_version") {
        Some(toml::Value::Integer(n)) => u32::try_from(*n).ok(),
        _ => None,
    }
}

/// A path's file name, for a message.
fn file_name_of(path: &std::path::Path) -> String {
    path.file_name().map_or_else(
        || "station.toml".to_owned(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// The copies bringing a file forward kept beside `path` (`<name>.bak-v<n>`), as (schema,
/// path), newest schema first.
fn backups_beside(path: &std::path::Path) -> Vec<(u32, std::path::PathBuf)> {
    let prefix = format!("{}.bak-v", file_name_of(path));
    let dir = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => std::path::PathBuf::from("."),
    };
    let mut found: Vec<(u32, std::path::PathBuf)> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let schema = name.to_str()?.strip_prefix(&prefix)?.parse().ok()?;
            Some((schema, entry.path()))
        })
        .collect();
    found.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    found
}

/// Where the copy of an older file goes before it is rewritten.
fn backup_path(path: &std::path::Path, written_at: u32) -> std::path::PathBuf {
    let name = path.file_name().map_or_else(
        || "station.toml".to_owned(),
        |n| n.to_string_lossy().into_owned(),
    );
    path.with_file_name(format!("{name}.bak-v{written_at}"))
}

/// An example file, for `aetherd --example-config`.
pub const EXAMPLE: &str = r#"# Aether HF station configuration.
#
# Only `callsign` has no default. A file with nothing else in it starts a receive-only
# station on the default sound card, which is a good way to listen before transmitting.

# The shape of this file. Leave it: a newer aetherd uses it to bring the file forward.
schema_version = 18

# Up to nine characters of letters, digits, - and /: an SSID (KK4ODA-1) or a suffix
# (KK4ODA/P) is part of it. A host program that names its own callsign is answered to too.
callsign = "N0CALL"

[operator]
# Who and where, for the field log a recording becomes: nothing here is needed to operate.
# grid = "EM73tv"                    # Maidenhead locator, four or six characters
# rig = "FTDX10"
# power_w = 30
# antenna = "EFHW at 10 m"

[audio]
# Names as `aetherd --list-devices` prints them. Unset means the system default.
# input = "USB Audio CODEC"
# output = "USB Audio CODEC"
sample_rate = 48000
# Transmit level as a fraction of full scale: the amplitude of a sine with the same RMS as
# the data waveform (which is what Tune plays). The audio's RMS is this over root two —
# 0.25 is -15 dBFS RMS, peaks around -6 dBFS. Leave headroom: the waveform has peaks.
tx_level = 0.25

[ptt]
# kind = "none"                       # VOX, or receive only
# kind = "serial"                     # a serial control line
# port = "COM3"                       # `aetherd --list-ports` shows what is there
# line = "rts"                        # rts | dtr | both
# kind = "cat"                        # the radio's own commands over its CAT port
# port = "COM6"
# protocol = "yaesu"                  # yaesu | kenwood | icom
# baud = 38400                        # the rate set in the radio's menu
# civ_address = 148                   # icom only: the CI-V address (0x94 = 148)
# source = "data"                     # kenwood only: data (TX1;) or mic (TX0;)
# kind = "cm108"                      # a DRA, URI or other CM108-class interface's GPIO pin
# device = "..."                      # which one, when there are several: its path or name
# gpio = 3                            # the pin wired to PTT (3 on the DRA and URI boards)
# kind = "host"                       # the host program keys the radio on PTT ON, as VarAC
#                                     # keys VARA's: no port here (ADR-0025)
# lead_ms = 150                       # PTT ON to the first audio: the host's time to key
# kind = "flrig"                      # FLRig's XML-RPC server: keying, the dial and tuning
# address = "127.0.0.1:12345"         # through the program a host program can tune by too
# kind = "flrig_dial"                 # FLRig for the dial only; VOX keys (ADR-0146)
# address = "127.0.0.1:12345"
kind = "rigctld"                      # Hamlib's rig control daemon
address = "127.0.0.1:4532"

[radio]
# The longest a single transmission may last. If this fires the key is released and stays
# released until the software asks again from a clean state.
max_key_s = 30.0
# Wait for a clear channel before starting a session. A session already under way always
# answers: the peer is waiting, and silence only makes it retransmit.
wait_for_clear = true
busy_threshold_db = 6.0
# The waveform: 2300 Hz, or 500 Hz — the bandwidth peer-to-peer contacts and VarAC's
# calling frequencies use. Both stations of a session use the same one. This is the station's
# own: a host program's BW500/BW2300 moves it while the program is attached, and a 2300 Hz
# station answers a 500 Hz call at 500 Hz, then comes back.
bandwidth = 2300
# Answer calls but never make one, and send no beacon, probe or KISS datagram: a station
# left listening with nobody at it. Under automatic control ([regulatory] control) it still
# transmits only inside the §97.221(b) sub-bands, or on 6 m: every Aether signal measures over
# the 500 Hz that §97.221(c) allows elsewhere (docs/user/fcc-regulatory-controls.md).
answer_only = false
# How long after this radio stops sending it hears again, in milliseconds: a VOX interface's
# hold (a SignaLink's DLY knob) and the receiver's recovery. The other station is told, and
# waits that long before answering. 0 for a radio keyed by CAT, a serial line or a host program;
# with VOX, the delay time plus 100. Up to 1500.
turnaround_ms = 0
# How many tries a call makes before it gives up: 2, 6, 8, 10 or 15. Two reach most stations and
# give the channel back in about 40 s when nobody answers; more tries keep calling a weak or busy
# station longer, and hold the channel longer.
call_tries = 2
# The least time between the end of another station's frames and this station transmitting, in
# milliseconds, for a station keyed by VOX that has not set its own turnaround: 500-800 suits
# a SignaLink. 0 waits for nothing more than the other station says it needs.
answer_gap_ms = 0
# The fastest mode this station will use: a rung of the ladder — the tone floor's kinds (six
# at 2300 Hz, four at 500), then the OFDM modes — 0 to 19 at 2300 Hz; at 500 Hz the ladder has
# fifteen rungs and anything past 14 means 14.
max_mode = 19
# Offer payload compression. Used only if the other station offers it too. Off by default:
# it is deflate over the whole session, so on a weak path one corrupted frame can desync the
# stream and spoil the rest.
compress = false
# Identify in Morse at the end of each session: the last thing the station sends for it. A US
# callsign always does, whatever this says (§97.119, as VARA HF does); for any other callsign
# it is your call, off by default.
cw_id = false
cw_id_wpm = 20.0
# How the station identifies: "morse", or "data" for the callsign in ASCII inside the data
# signal (§97.119(b)(3)), which takes a fraction of a second where Morse takes several. Morse
# speed applies to Morse only.
identify_by = "morse"
# What Aether does when the radio reads a mode that does not send its audio on the sideband
# ([regulatory] sideband): LSB, CW, AM, FM, RTTY. "data" sets the data mode (DATA-U, USB-D,
# PKTUSB; USB on a Kenwood or a radio without one), "plain" sets USB, "check" changes nothing.
# Nothing is keyed in such a mode, and a radio already in USB or its data mode is left alone.
# Only CAT, rigctld and FLRig can ask the radio. Takes effect at once.
rig_mode = "data"

[control]
# The modem's own interface: JSON over WebSocket at ws://<bind>/v1, or POST /v1/<method>.
enabled = true
# Loopback needs no token. Any other address does, and the daemon refuses to start without
# one rather than leaving a transmitter open to the network.
bind = "127.0.0.1:8515"
# token = "a long random string"
# The station panel, served at http://<bind>/ so a headless gateway can be watched from a
# browser over an SSH tunnel. Point it at the `app/ui` directory of a checkout, or at wherever
# your package installed it.
# ui_dir = "/usr/share/aetherd/ui"

[host]
# The VARA-compatible host interface, so Winlink Express, Pat and VarAC can use this
# station. Off unless asked for. The data port is the command port plus one, and both have to
# be free. `VERSION` answers with Aether's name, not VARA's — see docs/spec/host-interfaces.md.
enabled = false
bind = "127.0.0.1:8300"
# Print every line exchanged with the host program, for the first run against a new one.
trace = false
# The program moves the radio between channels as it scans (RMS Trimode with several
# channels, or VarAC's Frequency Scanner). On, it is told PENDING when a frame that may be a
# call starts arriving, and a call heard across one of its steps is not answered (ADR-0138).
# Takes effect at once.
scans = false

[kiss]
# The KISS TCP port, for APRS programs, VarAC's broadcasts and packet programs that use VARA's
# KISS port (ADR-0019, docs/user/kiss.md). Off unless asked for; loopback, so only programs on
# this computer can make the station transmit. Changes take effect without a restart.
enabled = false
bind = "127.0.0.1:8100"
rung = 1                   # tone-36: heard by stations of either bandwidth
wait_for_clear = true      # wait for a clear channel before each datagram
max_clients = 4
trace = false              # log every frame's type and length (never its contents)

[log]
# `text` for a terminal; `json` writes one object per line for a journal or a log shipper.
format = "text"
# Also append to a file. A desktop shell has no terminal, so this is where its story goes.
# file = "aetherd.log"
# How many recent entries the `diagnostics` bundle carries.
keep = 500

[update]
# The desktop application looks for a newer version when it starts and asks before
# installing one. `stable` is tagged releases only; `beta` adds the betas; `nightly` adds
# the nightly build. Unset, a beta installation follows `beta` and a stable one `stable`.
# A headless gateway ignores this section.
# channel = "beta"
check = true

[record]
# Session recordings: a 48 kHz WAV of what the radio delivered and a JSON file saying what
# the modem made of it — every frame, its SNR, whether it decoded. `record.start` on the
# control API (or the panel's Record button) starts one; `auto = true` records every session
# on its own, which is what a gateway and field validation want.
# dir = "recordings"                  # default: recordings/ beside this file
auto = false
# What every automatic recording says about the station: the band, the antenna, the
# frequency when there is no rig control to ask (with [ptt] kind = "cat" or "rigctld" the
# frequency is asked for and recorded on its own).
notes = ""
# Every transmission's exact audio too, under tx/ with an envelope sidecar: for chasing a
# problem in the transmitted signal, not for everyday use.
# tx_audio = false
# Debug mode: record every session a program runs (Winlink Express, Pat, VarAC, RadioPost) and,
# a minute after it ends, send its recording — audio included, so what was sent with it —
# the logs and the settings without their secrets to the Aether project's upload folder.
# On while Aether is in its field trials; false keeps everything on this computer.
send_to_project = true

# [panel]
# The desktop panel keeps its own choices here; it writes this itself.
# interface = "yaesu-usb"             # the Setup interface the operator picked
# [panel.waterfall]                   # how the waterfall is drawn: auto, floor_db,
#                                     # gain_db, speed, palette

[sim]
# A simulated channel instead of a sound card: two daemons joined by a socket, with noise
# at this SNR (3 kHz reference, relative to the other end's tx_level). One end listens and
# the other connects; a daemon with either set keys nothing. This is how Pat or Winlink
# Express is tried end to end with no radio.
# listen = "127.0.0.1:8600"
# connect = "127.0.0.1:8600"
snr_db = 30.0

[regulatory]
# The rules every transmission is judged against before the radio is keyed (ADR-0018,
# docs/user/fcc-regulatory-controls.md). Until the profile, the control and the license
# class are set, nothing is transmitted.
# profile = "us-fcc-part97"           # or "none" under another administration's rules
# control = "local"                   # local, remote or automatic (§97.109)
# license_class = "general"           # novice, technician, general, advanced or extra
sideband = "usb"                      # the sideband the radio sends the modem's audio on
itu_region = 2
edge_margin_hz = 50.0                 # room kept at a segment's edges
band_plan = true                      # say where the voluntary band plan differs
# dial_hz = 14105000                  # the dial, when the radio cannot report it (serial keying)
log_permitted = false
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_smallest_useful_file_is_a_callsign() {
        let config = Config::parse("callsign = \"W4ODA\"").expect("parse");
        assert_eq!(config.callsign, "W4ODA");
        assert_eq!(
            config.ptt,
            PttConfig::None,
            "a station must not key by default"
        );
        assert!(config.radio.wait_for_clear, "and must be polite by default");
        assert_eq!(config.audio.input, None);
    }

    #[test]
    fn the_example_file_is_valid() {
        // it is the first thing an operator edits, so it has to parse as shipped
        let config = Config::parse(EXAMPLE).expect("the example does not parse");
        assert_eq!(config.callsign, "N0CALL");
        assert!(matches!(config.ptt, PttConfig::Rigctld { .. }));
    }

    #[test]
    fn the_example_file_says_the_schema_this_version_writes() {
        // A file written from the example is brought forward at load, so a stale number breaks
        // no station — but the scenario harness reads the number from `--example-config` to
        // know what a build is (`schema_of` in tools/session_matrix.py), and a build that says
        // one schema less is held to none of the checks that schema brought. ADR-0075 bumped
        // the constant to 13 and left the example at 12, and its identifier checks never ran.
        let line = EXAMPLE
            .lines()
            .find(|line| line.starts_with("schema_version"))
            .expect("the example says its schema");
        assert_eq!(line, format!("schema_version = {SCHEMA_VERSION}"));
    }

    #[test]
    fn every_ptt_backend_can_be_asked_for() {
        let serial = Config::parse(
            "callsign = \"W4ODA\"\n[ptt]\nkind = \"serial\"\nport = \"COM3\"\nline = \"dtr\"\n",
        )
        .expect("serial");
        assert_eq!(
            serial.ptt,
            PttConfig::Serial {
                port: "COM3".into(),
                line: SerialLineConfig::Dtr
            }
        );

        let rig = Config::parse("callsign = \"W4ODA\"\n[ptt]\nkind = \"rigctld\"\n").expect("rig");
        assert_eq!(
            rig.ptt,
            PttConfig::Rigctld {
                address: "127.0.0.1:4532".into()
            }
        );

        // FLRig's XML-RPC server, at its conventional address unless told otherwise
        let flrig =
            Config::parse("callsign = \"W4ODA\"\n[ptt]\nkind = \"flrig\"\n").expect("flrig");
        assert_eq!(
            flrig.ptt,
            PttConfig::Flrig {
                address: "127.0.0.1:12345".into()
            }
        );
        let elsewhere = Config::parse(
            "callsign = \"W4ODA\"\n[ptt]\nkind = \"flrig\"\naddress = \"192.168.1.20:12345\"\n",
        )
        .expect("flrig elsewhere");
        assert_eq!(
            elsewhere.ptt,
            PttConfig::Flrig {
                address: "192.168.1.20:12345".into()
            }
        );

        // dial through FLRig, VOX keys (ADR-0146)
        let dial = Config::parse(
            "callsign = \"W4ODA\"\n[ptt]\nkind = \"flrig_dial\"\naddress = \"127.0.0.1:12345\"\n",
        )
        .expect("flrig_dial");
        assert_eq!(
            dial.ptt,
            PttConfig::FlrigDial {
                address: "127.0.0.1:12345".into()
            }
        );

        // the host program keys the radio (ADR-0025), a little over VARA's 100 ms after PTT ON
        let host = Config::parse("callsign = \"W4ODA\"\n[ptt]\nkind = \"host\"\n").expect("host");
        assert_eq!(host.ptt, PttConfig::Host { lead_ms: 150 });
        let slower = Config::parse("callsign = \"W4ODA\"\n[ptt]\nkind = \"host\"\nlead_ms = 300\n")
            .expect("host with a lead");
        assert_eq!(slower.ptt, PttConfig::Host { lead_ms: 300 });
        assert!(
            Config::parse("callsign = \"W4ODA\"\n[ptt]\nkind = \"host\"\nlead_ms = 5000\n")
                .is_err(),
            "five seconds of dead air before every burst was accepted"
        );

        let gpio = Config::parse("callsign = \"W4ODA\"\n[ptt]\nkind = \"cm108\"\n").expect("cm108");
        assert_eq!(
            gpio.ptt,
            PttConfig::Cm108 {
                device: None,
                gpio: 3
            }
        );
        let named = Config::parse(
            "callsign = \"W4ODA\"\n[ptt]\nkind = \"cm108\"\ndevice = \"DRA-36\"\ngpio = 4\n",
        )
        .expect("cm108 named");
        assert!(matches!(named.ptt, PttConfig::Cm108 { gpio: 4, .. }));
        assert!(
            Config::parse("callsign = \"W4ODA\"\n[ptt]\nkind = \"cm108\"\ngpio = 9\n").is_err(),
            "a pin the codecs do not have"
        );
    }

    #[test]
    fn a_typo_is_refused_rather_than_ignored() {
        // the failure this prevents: an operator who believes they set a watchdog and did not
        let error = Config::parse("callsign = \"W4ODA\"\n[radio]\nmax_key_sec = 10.0\n")
            .expect_err("a misspelt key was accepted");
        assert!(matches!(error, ConfigError::Parse(_)), "{error}");
    }

    #[test]
    fn a_callsign_is_required_and_has_to_be_one() {
        assert!(Config::parse("[radio]\nmax_key_s = 10.0\n").is_err());
        assert!(Config::parse("callsign = \"\"").is_err());
        assert!(
            Config::parse("callsign = \"NOT A CALLSIGN!\"").is_err(),
            "a callsign the protocol cannot carry was accepted"
        );
    }

    #[test]
    fn a_sample_rate_the_waveform_cannot_use_is_refused() {
        // nothing resamples, so a device at another rate puts every timing estimate out by
        // the ratio — a failure that would look like a bad band rather than a typo
        let error = Config::parse("callsign = \"W4ODA\"\n[audio]\nsample_rate = 44100\n")
            .expect_err("44.1 kHz was accepted");
        assert!(matches!(error, ConfigError::Invalid(_)), "{error}");
    }

    #[test]
    fn limits_that_would_do_nothing_are_refused() {
        for text in [
            "callsign = \"W4ODA\"\n[radio]\nmax_key_s = 0.0\n",
            "callsign = \"W4ODA\"\n[radio]\nmax_mode = 14\n",
            // 2750 Hz is not a waveform yet
            "callsign = \"W4ODA\"\n[radio]\nbandwidth = 2750\n",
            "callsign = \"W4ODA\"\n[audio]\ntx_level = 0.0\n",
            "callsign = \"W4ODA\"\n[audio]\ntx_level = 2.0\n",
        ] {
            assert!(
                Config::parse(text).is_err(),
                "accepted a setting that cannot work: {text}"
            );
        }
    }

    #[test]
    fn a_control_bind_the_network_can_reach_needs_a_token() {
        let open = "callsign = \"W4ODA\"\n[control]\nbind = \"0.0.0.0:8515\"\n";
        let error = Config::parse(open).expect_err("an open control bind was accepted");
        assert!(matches!(error, ConfigError::Invalid(_)), "{error}");
        assert!(
            error.to_string().contains("127.0.0.1"),
            "the message does not say what to do instead: {error}"
        );

        let with_token =
            "callsign = \"W4ODA\"\n[control]\nbind = \"0.0.0.0:8515\"\ntoken = \"secret\"\n";
        assert!(Config::parse(with_token).is_ok(), "a token should allow it");

        let disabled =
            "callsign = \"W4ODA\"\n[control]\nenabled = false\nbind = \"0.0.0.0:8515\"\n";
        assert!(
            Config::parse(disabled).is_ok(),
            "a bind that is never listened on is not a risk"
        );
    }

    #[test]
    fn the_host_interface_is_off_until_it_is_asked_for() {
        // it lets other software key this radio; that is not a default
        let config = Config::parse("callsign = \"W4ODA\"").expect("parse");
        assert!(!config.host.enabled);
        assert_eq!(config.host.bind, "127.0.0.1:8300");

        let on = Config::parse("callsign = \"W4ODA\"\n[host]\nenabled = true\n").expect("parse");
        assert!(on.host.enabled);
    }

    #[test]
    fn no_two_of_the_stations_ports_share_a_number() {
        let with = |extra: &str| Config::parse(&format!("callsign = \"W4ODA\"\n{extra}"));
        // the gateway's mistake: the host programs port on the control port's number
        let clash = with("[host]\nenabled = true\nbind = \"127.0.0.1:8515\"\n")
            .expect_err("8515 is the control port's");
        let said = clash.to_string();
        for part in [
            "the control port",
            "[host] bind 127.0.0.1:8515",
            "8300 is the usual one",
        ] {
            assert!(said.contains(part), "{part}: {said}");
        }
        // one below: the host programs' data port lands on the control port
        let data = with("[host]\nenabled = true\nbind = \"127.0.0.1:8514\"\n")
            .expect_err("8514's data port is 8515");
        assert!(data.to_string().contains("data port"), "{data}");
        // the KISS port on the host programs' data port
        let kiss =
            with("[host]\nenabled = true\n[kiss]\nenabled = true\nbind = \"127.0.0.1:8301\"\n")
                .expect_err("8301 is the host programs' data port");
        assert!(kiss.to_string().contains("8100 is the usual one"), "{kiss}");
        // what is not listened on clashes with nothing, and the defaults are apart
        assert!(
            with("[host]\nbind = \"127.0.0.1:8515\"\n").is_ok(),
            "host off"
        );
        assert!(
            with("[host]\nenabled = true\n[kiss]\nenabled = true\n").is_ok(),
            "the defaults: 8515, 8300 and 8301, 8100"
        );
        // port 0 is any free port, as the two-daemon tests bind everything
        let any = "[control]\nbind = \"127.0.0.1:0\"\n[host]\nenabled = true\nbind = \
                   \"127.0.0.1:0\"\n[kiss]\nenabled = true\nbind = \"127.0.0.1:0\"\n";
        assert!(with(any).is_ok(), "port 0 clashes with nothing");
    }

    #[test]
    fn morse_identification_is_off_by_default_and_its_speed_is_checked() {
        let plain = Config::parse("callsign = \"W4ODA\"").expect("parse");
        assert!(!plain.radio.cw_id, "it identified without being asked to");

        let on = Config::parse("callsign = \"W4ODA\"\n[radio]\ncw_id = true\n").expect("parse");
        assert!(on.radio.cw_id);

        for bad in ["cw_id_wpm = 1.0", "cw_id_wpm = 200.0"] {
            let text = format!("callsign = \"W4ODA\"\n[radio]\ncw_id = true\n{bad}\n");
            assert!(Config::parse(&text).is_err(), "accepted {bad}");
        }
        // the speed is only checked when it will actually be used: a US callsign identifies
        // whatever the setting says (ADR-0075), any other only when asked to
        let unused = "callsign = \"VE3XYZ\"\n[radio]\ncw_id_wpm = 200.0\n";
        assert!(Config::parse(unused).is_ok());
        let required = "callsign = \"W4ODA\"\n[radio]\ncw_id_wpm = 200.0\n";
        assert!(
            Config::parse(required).is_err(),
            "a US callsign's speed went unchecked"
        );
    }

    #[test]
    fn schema_13_retires_the_identifier_interval() {
        // ADR-0075: nothing identifies inside a session, so the ten-minute interval means
        // nothing; a file that has it is brought forward without it, the setting kept as written
        let text = "schema_version = 12\ncallsign = \"KK4ODA\"\n[radio]\ncw_id = false\n\
                    cw_id_wpm = 18.0\ncw_id_interval_s = 300.0\n";
        let config = Config::parse(text).expect("a schema 12 file reads");
        assert!(!config.radio.cw_id, "the setting is not rewritten");
        assert!((config.radio.cw_id_wpm - 18.0).abs() < 1e-9);
        let saved = toml::to_string_pretty(&config).expect("write");
        assert!(!saved.contains("cw_id_interval_s"), "{saved}");
        // and a current file cannot carry it
        let current = format!(
            "schema_version = {SCHEMA_VERSION}\ncallsign = \"KK4ODA\"\n[radio]\n\
             cw_id_interval_s = 300.0\n"
        );
        assert!(Config::parse(&current).is_err());
    }

    #[test]
    fn a_setting_can_be_changed_by_its_dotted_name() {
        let mut config = Config::parse("callsign = \"W4ODA\"").expect("parse");
        let changed = config
            .merge(&serde_json::json!({"radio.max_mode": 8, "audio.tx_level": 0.3}))
            .expect("merge");
        assert_eq!(changed, vec!["audio.tx_level", "radio.max_mode"]);
        assert_eq!(config.radio.max_mode, 8);
        assert!((config.audio.tx_level - 0.3).abs() < 1e-12);
        // everything not named is left alone
        assert_eq!(config.callsign, "W4ODA");
        assert!(config.radio.wait_for_clear);
    }

    #[test]
    fn changing_the_keying_kind_leaves_the_old_kind_behind() {
        // the panel says `ptt.kind = "rigctld"` with an address; the serial port and line
        // of the kind before must not survive to make the file invalid
        let mut config = Config::parse(
            "callsign = \"W4ODA\"\n[ptt]\nkind = \"serial\"\nport = \"COM7\"\nline = \"dtr\"\n",
        )
        .expect("parse");
        config
            .merge(&serde_json::json!({"ptt.kind": "rigctld", "ptt.address": "127.0.0.1:4532"}))
            .expect("rigctld");
        assert_eq!(
            config.ptt,
            PttConfig::Rigctld {
                address: "127.0.0.1:4532".into()
            }
        );
        config
            .merge(&serde_json::json!({"ptt.kind": "serial", "ptt.port": "COM3"}))
            .expect("serial again");
        assert_eq!(
            config.ptt,
            PttConfig::Serial {
                port: "COM3".into(),
                line: SerialLineConfig::Rts
            }
        );
        config
            .merge(&serde_json::json!({"ptt.kind": "none"}))
            .expect("none");
        assert_eq!(config.ptt, PttConfig::None);
    }

    #[test]
    fn cat_keying_is_read_and_checked() {
        let config = Config::parse(
            "callsign = \"W4ODA\"\n[ptt]\nkind = \"cat\"\nport = \"COM6\"\nprotocol = \"yaesu\"\n",
        )
        .expect("yaesu");
        assert_eq!(
            config.ptt,
            PttConfig::Cat {
                port: "COM6".into(),
                protocol: CatProtocol::Yaesu,
                baud: 38_400,
                civ_address: None,
                source: CatSource::Data,
            }
        );
        // an Icom without its address cannot be spoken to
        let error = Config::parse(
            "callsign = \"W4ODA\"\n[ptt]\nkind = \"cat\"\nport = \"COM4\"\nprotocol = \"icom\"\n",
        )
        .expect_err("icom without an address");
        assert!(error.to_string().contains("civ_address"), "{error}");
        let config = Config::parse(
            "callsign = \"W4ODA\"\n[ptt]\nkind = \"cat\"\nport = \"COM4\"\nprotocol = \"icom\"\nciv_address = 148\nbaud = 19200\n",
        )
        .expect("icom");
        assert!(matches!(
            config.ptt,
            PttConfig::Cat {
                protocol: CatProtocol::Icom,
                civ_address: Some(0x94),
                baud: 19_200,
                ..
            }
        ));
    }

    #[test]
    fn repeating_a_setting_is_not_a_change() {
        // the panel sends its whole form on every save; only what differs is reported, or
        // a restart-needing key that did not move would restart the modem for nothing
        let mut config = Config::parse(EXAMPLE).expect("example");
        let same = config.audio.input.clone();
        let changed = config
            .merge(&serde_json::json!({
                "audio.input": same,
                "callsign": config.callsign.clone(),
                "radio.max_mode": 8,
            }))
            .expect("merge");
        assert_eq!(changed, vec!["radio.max_mode"]);
        // a whole number sent as an integer is the float the file holds
        let changed = config
            .merge(&serde_json::json!({"radio.cw_id_wpm": 20, "radio.max_key_s": 30}))
            .expect("merge");
        assert!(changed.is_empty(), "{changed:?}");
    }

    #[test]
    fn a_change_that_would_not_work_is_refused_and_changes_nothing() {
        // the station has to be left running on what it had; a half-applied configuration is
        // worse than a refused one
        let mut config = Config::parse("callsign = \"W4ODA\"").expect("parse");
        let before = config.clone();
        for bad in [
            serde_json::json!({"radio.max_mode": 99}),
            serde_json::json!({"audio.sample_rate": 44100}),
            serde_json::json!({"callsign": "NOT A CALL!"}),
            serde_json::json!({"radio.max_key_s": 0}),
            serde_json::json!({"radio.no_such_setting": 1}),
            serde_json::json!({"radio.max_mode": "eight"}),
            serde_json::json!("not an object"),
        ] {
            assert!(config.merge(&bad).is_err(), "accepted {bad}");
            assert_eq!(config, before, "a refused change was partly applied: {bad}");
        }
    }

    #[test]
    fn which_settings_need_a_restart_is_stated_rather_than_guessed() {
        // a sound card is opened once and a socket is bound once; a setting that silently
        // does nothing until the next restart is worse than one that says so
        assert!(Config::is_live("radio.max_mode"));
        assert!(Config::is_live("radio.wait_for_clear"));
        assert!(Config::is_live("radio.answer_only"));
        // the waveform was once a restart; the station moves between its two bandwidths
        // while idle now, for a host program's BW commands as for its own (ADR-0026)
        assert!(Config::is_live("radio.bandwidth"));
        // a station switched to 500 Hz with nothing else touched runs every narrow rung:
        // the wide default of 19 clamps to the narrow ladder's last, 14 (ADR-0015)
        let narrow = Config::parse("callsign = \"W4ODA\"\n[radio]\nbandwidth = 500\n")
            .expect("a narrow station");
        assert_eq!(
            narrow.radio.params(),
            Some(aether_phy::waveform::NARROW_500)
        );
        assert_eq!(narrow.radio.max_mode, 19);
        assert_eq!(narrow.radio.fastest_mode(), 14);
        let wide =
            Config::parse("schema_version = 3\ncallsign = \"W4ODA\"\n[radio]\nmax_mode = 8\n")
                .expect("a wide station");
        assert_eq!(wide.radio.fastest_mode(), 8);
        assert!(!Config::is_live("audio.input"));
        assert!(!Config::is_live("ptt.port"));
        assert!(!Config::is_live("control.bind"));
        // the panel's own choice takes effect at once and travels in the file
        assert!(Config::is_live("panel.interface"));
    }

    #[test]
    fn the_panel_interface_choice_is_kept_and_handed_back() {
        let mut config = Config::parse("callsign = \"W4ODA\"").expect("parse");
        assert_eq!(config.panel.interface, None);
        let changed = config
            .merge(&serde_json::json!({ "panel.interface": "yaesu-usb" }))
            .expect("merge");
        assert_eq!(changed, vec!["panel.interface".to_owned()]);
        assert_eq!(config.panel.interface.as_deref(), Some("yaesu-usb"));
        // it round-trips through a saved file exactly as written
        let dir = std::env::temp_dir().join(format!("aether-panel-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("station.toml");
        config.save(&path).expect("save");
        let reloaded = Config::load(&path).expect("reload");
        assert_eq!(reloaded.panel.interface.as_deref(), Some("yaesu-usb"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_and_reloading_gives_back_the_same_configuration() {
        let mut config = Config::parse(EXAMPLE).expect("parse");
        config
            .merge(&serde_json::json!({"callsign": "W4ODA", "radio.max_mode": 9}))
            .expect("merge");

        let dir = std::env::temp_dir().join(format!("aether-cfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("station.toml");
        config.save(&path).expect("save");

        let reloaded = Config::load(&path).expect("reload");
        assert_eq!(reloaded, config);
        assert!(
            !path.with_extension("toml.new").exists(),
            "the temporary file was left behind"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_does_not_say_its_schema_is_the_first_one() {
        // read as the first schema and brought forward: its max_mode numbered the OFDM modes
        let (config, written_at) =
            Config::parse_migrating("callsign = \"W4ODA\"\n[radio]\nmax_mode = 8\n")
                .expect("parse");
        assert_eq!(written_at, 1);
        assert_eq!(
            config.radio.max_mode, 14,
            "the same mode, six rungs up the ladder: the tone floor's two, its fast kinds' four"
        );
        assert_eq!(config.schema_version, SCHEMA_VERSION);
        // and it is written out saying which it now is, so the next version can tell
        let text = toml::to_string_pretty(&config).expect("serialise");
        assert!(
            text.starts_with(&format!("schema_version = {SCHEMA_VERSION}\n")),
            "{text}"
        );
    }

    #[test]
    fn the_ladder_migration_renumbers_the_fastest_mode_on_the_wide_air_only() {
        // schema 1 -> 2 (ADR-0013): max_mode numbers the rungs of the ladder, where it
        // numbered the OFDM modes — two rungs up at 2300 Hz, above the tone floor's two;
        // at 500 Hz the OFDM modes on the ladder keep their numbers. Schema 2 -> 3 (ADR-0014):
        // at 2300 Hz a rung from 2 up moves four more, above the fast kinds. Schema 3 -> 4
        // (ADR-0015): at 500 Hz a rung from 2 up moves two, above the narrow middle kinds
        let migrated = |text: &str, from: u32| {
            let mut table: toml::Table = toml::from_str(text).expect("toml");
            assert_eq!(migrate_with(&mut table, from, MIGRATIONS), SCHEMA_VERSION);
            table["radio"].get("max_mode").cloned()
        };
        assert_eq!(
            migrated("[radio]\nmax_mode = 13\n", 1),
            Some(toml::Value::Integer(19))
        );
        assert_eq!(
            migrated("[radio]\nbandwidth = 2300\nmax_mode = 0\n", 1),
            Some(toml::Value::Integer(6))
        );
        assert_eq!(
            migrated("[radio]\nbandwidth = 500\nmax_mode = 9\n", 1),
            Some(toml::Value::Integer(11))
        );
        assert_eq!(
            migrated("[radio]\nmax_key_s = 20.0\n", 1),
            None,
            "the default applies"
        );
        // from schema 2: the floor's two rungs keep their numbers, the rest move four
        for (from, to) in [(0, 0), (1, 1), (2, 6), (15, 19)] {
            assert_eq!(
                migrated(&format!("[radio]\nmax_mode = {from}\n"), 2),
                Some(toml::Value::Integer(to))
            );
        }
        assert_eq!(
            migrated("[radio]\nbandwidth = 500\nmax_mode = 12\n", 2),
            Some(toml::Value::Integer(14))
        );
        // from schema 3: at 500 Hz the floor's two rungs keep their numbers, the rest move
        // two; at 2300 Hz nothing moves
        for (from, to) in [(0, 0), (1, 1), (2, 4), (12, 14)] {
            assert_eq!(
                migrated(&format!("[radio]\nbandwidth = 500\nmax_mode = {from}\n"), 3),
                Some(toml::Value::Integer(to))
            );
        }
        for rung in [0, 2, 19] {
            assert_eq!(
                migrated(&format!("[radio]\nmax_mode = {rung}\n"), 3),
                Some(toml::Value::Integer(rung))
            );
        }
        // a file with no [radio] at all is left alone
        let mut table: toml::Table = toml::from_str("callsign = \"W4ODA\"\n").expect("toml");
        migrate_with(&mut table, 1, MIGRATIONS);
        assert!(table.get("radio").is_none());
    }

    #[test]
    fn a_file_from_a_newer_version_is_refused_not_misread() {
        let error = Config::parse("schema_version = 99\ncallsign = \"W4ODA\"").unwrap_err();
        let message = error.to_string();
        assert!(message.contains("newer aetherd"), "{message}");
        assert!(message.contains("schema 99"), "{message}");
    }

    #[test]
    fn migrations_run_in_order_from_where_the_file_is() {
        // a made-up chain: v1 -> v2 renames a key, v2 -> v3 moves it into a table
        fn one_to_two(table: &mut toml::Table) {
            if let Some(value) = table.remove("call") {
                table.insert("callsign".into(), value);
            }
        }
        fn two_to_three(table: &mut toml::Table) {
            if let Some(level) = table.remove("tx_level") {
                let mut audio = toml::Table::new();
                audio.insert("tx_level".into(), level);
                table.insert("audio".into(), toml::Value::Table(audio));
            }
        }
        let chain: &[Migration] = &[one_to_two, two_to_three];

        let mut table: toml::Table =
            toml::from_str("call = \"W4ODA\"\ntx_level = 0.3\n").expect("toml");
        assert_eq!(migrate_with(&mut table, 1, chain), 3);
        assert_eq!(table["schema_version"], toml::Value::Integer(3));
        let config: Config = toml::Value::Table(table)
            .try_into()
            .expect("a current file");
        assert_eq!(config.callsign, "W4ODA");
        assert!((config.audio.tx_level - 0.3).abs() < 1e-9);

        // a file already at v2 only takes the second step
        let mut table: toml::Table =
            toml::from_str("schema_version = 2\ncallsign = \"W4ODA\"\ntx_level = 0.3\n")
                .expect("toml");
        assert_eq!(migrate_with(&mut table, 2, chain), 3);
        assert!(table.get("tx_level").is_none());

        // and the real chain, applied to a current file, changes nothing
        let mut table: toml::Table = toml::from_str(EXAMPLE).expect("toml");
        let before = table.clone();
        assert_eq!(
            migrate_with(&mut table, SCHEMA_VERSION, MIGRATIONS),
            SCHEMA_VERSION
        );
        assert_eq!(table, before);
    }

    #[test]
    fn every_file_a_released_version_wrote_still_loads_with_nothing_lost() {
        fn leaves(prefix: &str, table: &toml::Table, out: &mut Vec<(String, toml::Value)>) {
            for (key, value) in table {
                let name = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                match value {
                    toml::Value::Table(inner) => leaves(&name, inner, out),
                    other => out.push((name, other.clone())),
                }
            }
        }
        // `tests/data/config/` holds a file as each released version wrote it. A release
        // adds its own; this test is the promise that an upgrade keeps the operator's
        // settings. The check is that loading and saving keeps every key and value the
        // file had — a migration may move a key or renumber a value that means the same
        // thing on the new schema (schema 2's ladder, ADR-0013), but it may not drop one.
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/config");
        let mut seen = 0;
        for entry in std::fs::read_dir(&dir).expect("fixture directory") {
            let path = entry.expect("entry").path();
            if path.extension().is_none_or(|e| e != "toml") {
                continue;
            }
            seen += 1;
            let text = std::fs::read_to_string(&path).expect("read fixture");
            let config = Config::parse(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let mut written: toml::Table = toml::from_str(&text).expect("fixture toml");
            // what the file says, in the current schema's terms
            let from = match written.get("schema_version") {
                Some(toml::Value::Integer(n)) => u32::try_from(*n).expect("a schema"),
                _ => first_schema(),
            };
            migrate_with(&mut written, from, MIGRATIONS);
            written.remove("schema_version");
            let saved: toml::Table =
                toml::from_str(&toml::to_string_pretty(&config).expect("write"))
                    .expect("saved toml");
            // every leaf the operator wrote is still there, with the same value — the value
            // the migrations mean it as
            let mut wrote = Vec::new();
            leaves("", &written, &mut wrote);
            let mut kept = Vec::new();
            leaves("", &saved, &mut kept);
            for (name, value) in &wrote {
                let found = kept.iter().find(|(n, _)| n == name);
                assert!(
                    found.is_some_and(|(_, v)| v == value),
                    "{}: {name} = {value} was lost or changed on load",
                    path.display()
                );
            }
        }
        assert!(seen > 0, "no fixtures in {}", dir.display());
    }

    #[test]
    fn an_older_file_is_backed_up_and_rewritten_when_loaded() {
        let dir = std::env::temp_dir().join(format!("aether-mig-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("station.toml");
        // a current file is loaded without being touched
        let current = format!("schema_version = {SCHEMA_VERSION}\ncallsign = \"W4ODA\"\n");
        std::fs::write(&path, &current).expect("write");
        let config = Config::load(&path).expect("load");
        assert_eq!(config.callsign, "W4ODA");
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            current,
            "a current file must not be rewritten on load"
        );
        // an older one is backed up as it was and rewritten at the current schema
        let older = "callsign = \"W4ODA\"\n[radio]\nmax_mode = 11\n";
        std::fs::write(&path, older).expect("write");
        let config = Config::load(&path).expect("load");
        assert_eq!(config.radio.max_mode, 17);
        let backup = backup_path(&path, 1);
        assert_eq!(
            backup.file_name().and_then(|n| n.to_str()),
            Some("station.toml.bak-v1")
        );
        assert_eq!(std::fs::read_to_string(&backup).expect("backup"), older);
        let rewritten = Config::parse_migrating(&std::fs::read_to_string(&path).expect("read"))
            .expect("the rewritten file");
        assert_eq!(
            rewritten.1, SCHEMA_VERSION,
            "rewritten at the current schema"
        );
        assert_eq!(rewritten.0, config);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_beta_installation_follows_the_beta_channel() {
        // every release so far is a beta, and a tester's file set to stable — which nearly
        // every file was, since the panel writes every setting — was offered nothing at all
        assert_eq!(
            UpdateChannel::for_build("0.2.0-beta.56"),
            UpdateChannel::Beta
        );
        assert_eq!(UpdateChannel::for_build("0.2.0"), UpdateChannel::Stable);
        assert_eq!(
            UpdateChannel::default(),
            UpdateChannel::for_build(env!("CARGO_PKG_VERSION"))
        );
        let file = "schema_version = 4\ncallsign = \"W4ODA\"\n[update]\nchannel = \"stable\"\n";
        let mut on_a_beta: toml::Table = toml::from_str(file).expect("toml");
        betas_follow_betas_on(&mut on_a_beta, "0.2.0-beta.56");
        assert_eq!(on_a_beta["update"]["channel"].as_str(), Some("beta"));
        let mut on_a_release: toml::Table = toml::from_str(file).expect("toml");
        betas_follow_betas_on(&mut on_a_release, "0.2.0");
        assert_eq!(on_a_release["update"]["channel"].as_str(), Some("stable"));
        // a nightly stays a nightly, a file that names no channel takes the build's default
        for kept in ["nightly", "beta"] {
            let text = format!("callsign = \"W4ODA\"\n[update]\nchannel = \"{kept}\"\n");
            let mut table: toml::Table = toml::from_str(&text).expect("toml");
            betas_follow_betas_on(&mut table, "0.2.0-beta.56");
            assert_eq!(table["update"]["channel"].as_str(), Some(kept));
        }
        let unset = Config::parse("callsign = \"W4ODA\"\n").expect("parse");
        assert_eq!(unset.update.channel, UpdateChannel::default());
        // and once the file is at schema 5, stable is a choice this build keeps
        let chosen = format!(
            "schema_version = {SCHEMA_VERSION}\ncallsign = \"W4ODA\"\n[update]\nchannel = \"stable\"\n"
        );
        assert_eq!(
            Config::parse(&chosen).expect("parse").update.channel,
            UpdateChannel::Stable
        );
    }

    #[test]
    fn a_file_from_a_newer_version_starts_from_the_copy_kept_before_it() {
        // beta.56 brought a beta.52 station's file to schema 5 and kept it as bak-v2; the
        // previous version was then put back over it and would not start
        let dir = std::env::temp_dir().join(format!("aether-newer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("station.toml");
        let future = SCHEMA_VERSION + 1;
        let newer = format!("schema_version = {future}\ncallsign = \"W4ODA\"\n");
        std::fs::write(&path, &newer).expect("write");
        // with nothing kept beside it, it is refused and says so, naming this build
        let error = Config::load_noting(&path).unwrap_err().to_string();
        assert!(error.contains("no copy it can read"), "{error}");
        assert!(error.contains(env!("CARGO_PKG_VERSION")), "{error}");
        // with copies kept, the newest this version reads is the one it starts from
        std::fs::write(dir.join("station.toml.bak-v1"), "callsign = \"N0OLD\"\n").expect("write");
        std::fs::write(
            dir.join(format!("station.toml.bak-v{SCHEMA_VERSION}")),
            format!("schema_version = {SCHEMA_VERSION}\ncallsign = \"KK4ODA\"\n"),
        )
        .expect("write");
        std::fs::write(
            dir.join(format!("station.toml.bak-v{future}")),
            format!("schema_version = {future}\ncallsign = \"N0NEW\"\n"),
        )
        .expect("write");
        let (config, note) = Config::load_noting(&path).expect("started from a copy");
        assert_eq!(config.callsign, "KK4ODA");
        let note = note.expect("the operator is told");
        assert!(
            note.contains(&format!("station.toml.bak-v{SCHEMA_VERSION}")),
            "{note}"
        );
        assert!(
            note.contains(&format!("station.toml.newer-v{future}")),
            "{note}"
        );
        // the newer file is kept as it was, and the one in its place is this version's
        let kept = dir.join(format!("station.toml.newer-v{future}"));
        assert_eq!(std::fs::read_to_string(&kept).expect("kept"), newer);
        let (again, note) = Config::load_noting(&path).expect("now it reads");
        assert_eq!(again.callsign, "KK4ODA");
        assert!(note.is_none(), "a file of its own is read without a word");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_configuration_survives_a_round_trip_through_toml() {
        let config = Config::parse(EXAMPLE).expect("parse");
        let text = toml::to_string(&config).expect("serialise");
        assert_eq!(Config::parse(&text).expect("reparse"), config);
    }
}
