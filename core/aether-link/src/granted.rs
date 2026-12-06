//! Granted slots: the link engine of protocols 8 and 9 (ADR-0069; 9 adds measurement frames,
//! ADR-0077).
//!
//! One [`GrantedEngine`] per station. It is a pure state machine —
//! [`on_frame`](GrantedEngine::on_frame), [`on_tx_done`](GrantedEngine::on_tx_done) and
//! [`tick`](GrantedEngine::tick) in, [`Action`]s out — with no threads, no clock of its own and no
//! physical layer. It replaced protocol 7's turn engine (`LinkEngine`, retired in ADR-0069's Step
//! 5) and kept its data path: selective repeat over a 16-frame window, HARQ with slot inference,
//! re-encoding, the rate controller and the connect handshake's measurements. What it changed is
//! *when* a station may key, and nothing else.
//!
//! It is a port of the reference model's `aether_model.link.granted`, rule by rule and draw by
//! draw: `tools/make_granted_vectors.py` records every input and every action of the model's
//! engines through adversarial sessions, and `tests/granted_vectors.rs` replays the inputs here
//! and compares every action. A mismatch is a bug in this file, not in the vectors.
//!
//! # The protocol in one paragraph
//!
//! The caller is the **master** for the whole session and the only station that keys on its
//! own initiative; the called station is the **slave**. Every master transmission is a header
//! control frame and up to six data frames, each data frame stating exactly how many of the
//! transmission follow it. The header acknowledges the slave's data, recommends the slave's
//! rung, states its own count and *grants* the slave one slot, which starts a fixed gap after
//! the transmission's end and lasts at most the grant: an answer, an answer and `n` data
//! frames, or, when neither side has anything, an open window. The slave keys only in a slot
//! granted by a frame it decoded in time to start the slot on time — the daemon's keying gate
//! drops a transmission that would start late, whatever held it
//! ([`Action::Transmit::not_after`](Action::Transmit)) — and its answer acknowledges the
//! master's data, says what follows it and what it has queued. The master keys again only once
//! the slot can no longer be in use. Only decoded content changes state: a detection, an
//! announcement or a silence moves no deadline. `docs/research/link-architecture/07-protocol-8.md`
//! is the design, `04-formal-spec.md` the rules and their proof, ADR-0069 the decision.
//!
//! # The slot, as both stations reckon it
//!
//! After a transmission ending on the air at `E` whose last frame is of family `f` (ordinary or
//! the tone floor), at gap level `L`:
//!
//! ```text
//! start   = E + max(D_f + KEY, T_granter) + GUARD + LEVEL[L]
//! end_max = start + SLACK + grant
//! ```
//!
//! `D_f` is the decode budget, `KEY` the keying latency a station is allowed, `T_granter` the
//! turnaround the granting station declared at the connection, `GUARD` propagation and clock
//! error. They are protocol constants, the same at both ends: a station slower than they allow
//! asks for a gap level in its answers.

use std::collections::{BTreeMap, HashMap, VecDeque};

use crate::{
    frames::{
        AcceptFrame, CAP_COMPRESSION, CAP_LEVEL_MASK, CONNECT_BODY_8_BYTES, ConnectBody,
        DataHeader, DataKind, FRAGMENT_HEADER, GrantFrame, GrantKind, IdentFrame, MAX_BURST,
        MAX_FOLLOWS, MISSED_UNKNOWN, PROTOCOL_VERSION, Piece, ProbeBody, REPORT, WINDOW,
        bandwidth_code, bandwidth_hz_of, caller_code, data_capacity, data_kind, decode_data,
        encode_data, ident_callsign, identification_frames, in_window, is_acceptance,
        is_identification, level_of, pack_callsign, pieces, seq_after, seq_distance, with_level,
    },
    phy::{Container, HarqBuffer, PhyTiming, SoftFrame, TxFrame},
    rate::{CONTROL_THRESHOLD_DB, FrameOutcome, RateController},
};

// ── what the engine hands its driver ──────────────────────────────────

/// Where a session is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// No session.
    Idle,
    /// Calling, waiting for an acceptance.
    Connecting,
    /// In session.
    Connected,
    /// Closing.
    Disconnecting,
}

/// Something the caller must do, or be told.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Transmit these frames back to back; they occupy `duration_s` of air time.
    Transmit {
        /// The frames, in order.
        frames: Vec<TxFrame>,
        /// Total air time.
        duration_s: f64,
        /// What set it going: the engine's entry point, or the timer that fired
        /// (`timer:proceed`, `frame`, `send`, ...). For the account of the air a harness keeps
        /// (ADR-0069 §5), never for the protocol.
        cause: &'static str,
        /// The latest its radiation may start, on the air's clock, or `None` for one the
        /// station makes on its own initiative. Past it the transmission is not sent at all,
        /// whatever held it — the keying gate's rule (ADR-0069 §2.3) — and the engine is told
        /// ([`GrantedEngine::on_tx_dropped`]).
        not_after: Option<f64>,
        /// The earliest its radiation may start, on the air's clock: the start of the slot it
        /// is the answer in. An answer is decided as soon as what it says is final, so the
        /// daemon renders it while the slot has yet to start and keys it to radiate here
        /// (07-protocol-8.md §10); `None`, as soon as it can.
        not_before: Option<f64>,
        /// The station's closing Morse identifier, this long with the moment of silence that
        /// parts it from the frames: after the frames — behind a `DISC_ACK`, in the time every
        /// DISC grants it — or alone, with no frames; the last thing the station sends for the
        /// session (ADR-0075). Counted in `duration_s`. 0 when the station identifies in its
        /// data signal.
        identifier_s: f64,
        /// How many of the last `frames` are the station's identification frames — its closing
        /// identifier in the data signal (ADR-0127), where `identifier_s` would be its Morse: the
        /// same place, the last thing the station sends for the session.
        ident_frames: usize,
        /// A transmission made outside every slot, which no protocol rule keeps clear: the
        /// closing identifier of a station that could not be given a slot for it. The daemon
        /// waits for a clear channel, as it does for a call (ADR-0075).
        listen_first: bool,
    },
    /// Deliver these payload bytes to the application, in order.
    Deliver(Vec<u8>),
    /// Report something that happened.
    Event {
        /// What happened: `connected`, `disconnected`, `ignored`, `probe`, `probed`, …
        name: &'static str,
        /// Detail for a human.
        detail: String,
    },
}

/// What a probe of ours came back with (ADR-0006): who answered, the SNR they measured
/// on our probe, and the SNR we measured on their answer.
#[derive(Debug, Clone, PartialEq)]
pub struct ProbeResult {
    /// The station that answered.
    pub remote: String,
    /// The SNR it measured on our probe, when it said.
    pub heard_there_db: Option<f64>,
    /// The SNR we measured on its answer.
    pub heard_here_db: f64,
    /// The bandwidth the answering station runs, from its answer's capability byte — a
    /// probe is answered across bandwidths (ADR-0035), and this is how the prober learns
    /// that a call would not be; `None` for a reserved code.
    pub bandwidth_hz: Option<usize>,
}

/// One rung of the Test session's mode ladder (P6-7): the measurement frames sent at it and the
/// other station's report of them (ADR-0077) — the frame error rate it saw at the SNR it
/// measured.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LadderRung {
    /// The rung.
    pub mode: usize,
    /// Measurement frames sent at the rung; a measurement is never sent again.
    pub frames: usize,
    /// Of those, the ones the other station's report says arrived.
    pub decoded: usize,
    /// The SNR the other station measured, from its report; `None` when the measurement's
    /// slot went silent and the report came with a later answer (ADR-0076).
    pub snr_db: Option<f64>,
}

// ── the protocol's constants ──────────────────────────────────────────

/// From a frame's end on the air to its decode reaching the engine, ordinary and tone floor.
/// Measured on the harness (`08-steps-0-and-1.md` §1.3): 11 895 frames of both families on both
/// airs were reported at most 0.157 s after their end, the 99th percentile 0.156 s. Hardware in
/// the loop checks it again before it freezes.
pub const DECODE_BUDGET_S: [f64; 2] = [0.30, 0.30];
/// From the engine's decision to radiation: the daemon's lead (0.1 s) and the sound card
/// (0.25 s). It leaves nothing for rendering, so the daemon renders a slot's data frames before
/// the header granting it is decoded; a station slower than this asks for a level.
pub const KEY_S: f64 = 0.35;
/// Propagation (under 20 ms one way on HF), clock error over a transmission, rounding.
pub const GUARD_S: f64 = 0.05;
/// How late a slot may start on the air and still be used; the keying gate drops past it.
pub const SLACK_S: f64 = 0.35;
/// Extra gap by level: what a slave whose computer decodes or keys late asks for, and what a
/// master that hears nothing twice in a row grants.
pub const LEVELS_S: [f64; 4] = [0.0, 0.5, 1.0, 2.0];
/// How far from its slot a frame that did not decode may begin and still count as one of the
/// transmission's: the receiver places a frame to a few milliseconds, propagation adds 20.
pub const GRID_TOLERANCE_S: f64 = 0.15;
/// Data frames in one transmission (three bits count them in the control frame).
pub const MAX_DATA: usize = 6;
/// How far into a transmission's first frame, a control frame, a cut still leaves nothing of
/// the transmission readable (10-step-3.md §3.6). A tone control frame decodes only from two of
/// its three sync blocks (ADR-0049), and the middle one begins past 45 % of the frame; an
/// ordinary control frame is coded at rate ½ at the most robust, and 60 % of its symbols lost
/// leaves nothing to decode. The daemon reports such a cut with
/// [`GrantedEngine::on_tx_cut_unread`].
pub const HEADER_UNDECODABLE_SHARE: f64 = 0.4;
/// The redundancy versions a copy decodes alone in on every rung: what R7 needs before it may
/// leave a header out, since a count is believed only from a copy that decoded alone (R2). RV 1
/// and 2 never decode alone, and RV 3 only on the rungs whose RV 3 carries every systematic bit
/// (ADR-0043): on ND1J's Tests of 2026-10-15 every headerless transmission of RV 2 and 3 copies
/// went silent, eight of the 21 silent slots (ADR-0073).
pub const READABLE_ALONE_RVS: [u8; 1] = [0];
/// An idle link's open window, after an ordinary and after a floor header.
pub const OPEN_WINDOW_S: [f64; 2] = [4.0, 10.0];
/// How long this station's data must have been acknowledged before a disconnect trusts the
/// session's rate to say what is queued cannot go within the drain (ADR-0135): sooner, the drain
/// runs as ADR-0072 has it.
pub const RATE_KNOWN_AFTER_S: f64 = 30.0;
/// The most tries a call makes: Setup's largest choice (ADR-0126 §7.4), and the most a call asked
/// to last (`call_s`, ADR-0129) is given.
pub const MAX_CALL_TRIES: usize = 15;

/// A call's own try count is 1 to [`MAX_CALL_TRIES`] (ADR-0126 §12): the daemon brings a host
/// program's `RETRIES` into that range before it calls.
fn check_tries(tries: Option<usize>) -> Result<(), &'static str> {
    match tries {
        Some(n) if !(1..=MAX_CALL_TRIES).contains(&n) => Err("a call's tries are 1 to 15"),
        _ => Ok(()),
    }
}

/// The reasons a session ends that leave the other station in it: its frames are answered with
/// a DISC for a link timeout after (ADR-0052).
const LEFT_UNHEARD: [&str; 4] = [
    "aborted",
    "closed (no DISC_ACK)",
    "no response",
    "link timeout",
];
/// The redundancy version of each transmission of a block (ADR-0043).
const RV_SEQUENCE: [u8; 4] = [0, 0, 2, 3];

/// The engine's random draws (a session number, a call's jitter): `SplitMix64`, written out in
/// the model too, so that both draw the same numbers from the same seed and every action can be
/// checked against the model's.
#[derive(Debug, Clone)]
struct Draws {
    state: u64,
}

impl Draws {
    const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    const fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in [0, 1), from the top 53 bits.
    #[allow(clippy::cast_precision_loss)] // 53 bits are exact in an f64
    fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
    }

    fn uniform(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.unit()
    }

    /// Uniform in [0, n).
    const fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }
}

/// How many of `left` queued bytes one new block takes at a rung whose frame carries `capacity`
/// data bytes: as many as it holds, less one when that leaves a body one byte short of a full
/// frame — the one length the container cannot carry (the model's `block_size`).
const fn block_size(capacity: usize, left: usize) -> usize {
    let take = if capacity < left { capacity } else { left };
    if take > 0 && take + 1 == capacity {
        take - 1
    } else {
        take
    }
}

/// `nbytes` queued bytes cut into blocks of `capacity` ([`block_size`]), at most `most` of them:
/// how many blocks, and how many bytes they carry (the model's `cut`).
fn cut(nbytes: usize, capacity: usize, most: usize) -> (usize, usize) {
    let (mut blocks, mut left) = (0, nbytes);
    while left > 0 && blocks < most {
        let take = block_size(capacity, left);
        if take == 0 {
            break;
        }
        left -= take;
        blocks += 1;
    }
    (blocks, nbytes - left)
}

/// A measurement frame's filler: `SplitMix64` from the session and the frame's index, so a frame
/// of every rung carries bytes that look like data — a body of zeros is not what data sends, and
/// on the four-tone kinds it is a lopsided spectrum (12-two-paths-80m.md §9).
fn measure_body(session: u8, index: u8, length: usize) -> Vec<u8> {
    let mut draws =
        Draws::new(0x4D45_4153_5552_4500 | (u64::from(session) << 8) | u64::from(index));
    let mut out = Vec::with_capacity(length + 8);
    while out.len() < length {
        out.extend_from_slice(&draws.next_u64().to_be_bytes());
    }
    out.truncate(length);
    out
}

fn carries_measurement(frames: &[TxFrame]) -> bool {
    frames
        .iter()
        .any(|f| f.container == Container::Data && data_kind(&f.payload) == Some(DataKind::Measure))
}

/// Which side of a session this station is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// No session.
    None,
    /// The caller: the only station that keys on its own initiative.
    Master,
    /// The called station: it keys only in slots the master grants.
    Slave,
}

// ── configuration and counters ────────────────────────────────────────

/// Tuning for a station; the protocol's constants are here too, so a bench can change them for
/// both stations (they must hold the same).
// each flag is an independent switch of one rule, a bench's to flip on its own: an enum of their
// combinations would hide which rule a bench changed
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq)]
pub struct GrantConfig {
    /// Data frames in one transmission, at most [`MAX_DATA`].
    pub max_data_frames: usize,
    /// The longest a transmission may be on the air, seconds: the key-time limit less the
    /// keying's lead and tail (ADR-0017). Unset, the frame count alone decides.
    pub max_burst_s: Option<f64>,
    /// Silent slots in a row before a master gives the session up ("no response").
    pub max_retries: usize,
    /// A call's tries (ADR-0126 §7.4, the operator's setting: 2, 6, 8, 10 or 15): that many
    /// both-ways tries when the station called was not heard lately, floor tries when it was
    /// heard weak; three quick tries and one fewer floor try when it was heard strong. Each try
    /// is the connect request in the robust OFDM data frame, tone-24 or both back to back
    /// ([`GrantedEngine::connect_heard`]), with no random wait; the acceptance is a control frame
    /// ([`AcceptFrame`]).
    pub call_tries: usize,
    /// A call's silent pause before its plan's last try, so that two tries do not fall
    /// in one slow fade (ADR-0126 §7), and a random part of up to that try's length on top, so
    /// that two callers who met on one try seldom meet on the next (§9). The caller neither keys
    /// nor holds a slot in it.
    pub call_pause_s: f64,
    /// A both-ways try is accepted in OFDM only when its OFDM part was read
    /// this much over the OFDM control frame's threshold, on the floor otherwise; a station last
    /// heard this much over it is called with quick tries first (ADR-0126 §2.2, §2.3).
    pub call_answer_margin_db: f64,
    /// DISCs a leaving master sends, unanswered, before it leaves without the `DISC_ACK`.
    pub disc_retries: usize,
    /// A leaving master gives up on what it has not got acknowledged after this many whole
    /// exchanges with nothing new acknowledged, or [`disc_patience_s`](Self::disc_patience_s)
    /// (ADR-0039).
    pub disc_patience_exchanges: f64,
    /// The least of that patience, seconds.
    pub disc_patience_s: f64,
    /// The longest a disconnect waits for what is still queued, counted from when it was
    /// asked: past it the master sends its DISC at its next opportunity, delivered or not, and
    /// says what it left (ADR-0072). A slow path that still delivers never runs out of the
    /// patience — the soak of 2026-10-15 drew three that would have taken 30–40 minutes.
    pub disc_drain_s: f64,
    /// DISCs an aborting master says, one a slot, while nothing answers (ADR-0052).
    pub leave_repeats: usize,
    /// How long a hand-over waits for the program's reply (ADR-0135). A program answers what it
    /// was handed 0.17–0.26 s after it arrives, which was after the station had decided its next
    /// transmission: each miss cost an exchange, about 5 s at 500 Hz. The master holds its next
    /// transmission this long for its program after the slave's last data reached it; after its
    /// own last data it grants the slave's answer one frame of room at the level that covers
    /// this, and the slave decides that answer at the last moment. 0 turns both off.
    pub reply_wait_s: f64,
    /// How long the master keeps holding after each piece of its program's reply, never past
    /// [`Self::reply_wait_s`] (ADR-0135 §6). Winlink Express wrote its reply in two pieces 66 ms
    /// apart on 2026-12-01, and the first, which ended the hold, sent `FF` an exchange later,
    /// 6.7 s. 0 ends the hold at the first write, as before.
    pub reply_quiet_s: f64,
    /// A station asks for the other's control frames on the floor while it hears the other less
    /// than this above the ordinary control frame's threshold (swept 0–3 dB on the review's
    /// campaign: smaller margins win a steady channel at the boundary and lose on fading ones).
    pub answer_floor_margin_db: f64,
    /// How many of the other station's frames, read in a row, must all clear that before a
    /// station asks for ordinary control frames: on a fading path an ordinary frame decodes only
    /// at a peak, so one reading is biased high (three is the fewest that holds completion).
    pub family_readings: usize,
    /// The least silence that ends a session, seconds.
    pub link_timeout_s: f64,
    /// Silence ends a session after this many exchanges of the size in use.
    pub link_timeout_exchanges: f64,
    /// Silence ends a called station's session after this many exchanges of the size in use,
    /// `unheard_caller_s` at least, while it has decoded nothing of its caller but the call since
    /// its acceptance (ADR-0146): a caller that missed the acceptance calls again within a try's
    /// period, and one that read it keys at once, its next transmission inside one exchange.
    pub unheard_caller_s: f64,
    /// See `unheard_caller_s`.
    pub unheard_caller_exchanges: f64,
    /// The rung a session's data starts at before anything is measured.
    pub initial_mode: usize,
    /// The fastest rung this station uses.
    pub max_mode: usize,
    /// The fastest rung the rules allow (ADR-0018).
    pub ceiling: Option<usize>,
    /// Rungs a master steps its own data down by for every data slot heard silent (P9-7).
    pub silence_step: usize,
    /// Transmissions of a block that are combined before its buffer starts over.
    pub max_combines: usize,
    /// Transmissions after which a block the path cannot carry at its rung is re-encoded
    /// (ADR-0038).
    pub reencode_early_after: usize,
    /// How far under what `max_combines` copies make up a rung is hopeless.
    pub reencode_hopeless_db: f64,
    /// Offered in the handshake: compression (bit 0) and the bandwidth (bits 1–2).
    pub capabilities: u8,
    /// Data frames granted to the slave before it has said what it has: a gateway greets.
    pub first_grant: usize,
    /// The first grant's frames are counted in the family of the rung the four channels' mean
    /// prior gives the reading the header reports: the slave's own first rung or a more robust
    /// one, so the room errs toward tone frames, which an OFDM answer fits (ADR-0144, ADR-0145).
    /// Off, they are ordinary frames until the slave says otherwise: on 2026-12-01 Trimode's
    /// welcome was two tone frames, which two ordinary frames' room could not hold, and it
    /// waited an exchange, 5.8 s.
    pub first_grant_predicted: bool,
    /// How far an idle link's open window grows, by doubling, while it stays idle.
    pub window_doublings: usize,
    /// Leave the header out of a transmission it would change nothing in (R7).
    pub elide: bool,
    /// Keep the header on a transmission whose data goes above the rung the slave recommends —
    /// copies still at the rung they first went at, data pinned ([`GrantedEngine::pin_mode`]) —
    /// when the header is ordinary (ADR-0076). Left
    /// out, such a transmission granted nothing when none of its frames decoded: a wait and a
    /// floor poll, where a 0.43 s header would have been read. A floor header costs 3.2 s and
    /// broke even on weak paths, so it is kept only where it is cheap.
    pub header_above_recommendation: bool,
    /// This station's radio: how long after it stops sending it hears again (VOX hold and
    /// receiver recovery). Declared at the connection, 0.1 s steps up to 1.5 s.
    pub turnaround_s: f64,
    /// This station's closing Morse identifier's length, 0 for none: declared at the connection,
    /// so the master grants the slave's in the `DISC_ACK`'s slot and the slave knows how long the
    /// master's lasts (ADR-0075). The length for every callsign not in
    /// [`identifiers`](Self::identifiers).
    pub identifier_s: f64,
    /// The identifier's length by the callsign a session runs under: the daemon's, since the
    /// identifier sends that callsign and whether one is sent at all can follow it (a US callsign
    /// always identifies). Set by [`set_identifiers`](GrantedEngine::set_identifiers).
    pub identifiers: BTreeMap<String, f64>,
    /// How the closing identifier goes (ADR-0127): Morse, the lengths above; or the callsign in
    /// identification frames ([`IdentFrame`]) in the family of the station's last frame — a
    /// length above 0 then only says that the callsign identifies, and the length declared is
    /// the frames' on the floor ([`GrantedEngine::data_identifier_s`]).
    pub identify_by: IdentifyBy,
    /// The least time between the end of the other station's frames and this station
    /// radiating: the operator's `[radio] answer_gap_ms`, or what this station learned the other
    /// needs (ADR-0036, ADR-0054). For a peer whose radio is slower to hear again than it
    /// declared — a VOX interface's hold left at 0. As the master the station keys no sooner
    /// than the gap after the slave's frames; as the slave it asks for the gap level that starts
    /// its slots that late (07-protocol-8.md §10). Set by
    /// [`set_answer_gap`](GrantedEngine::set_answer_gap).
    pub answer_gap_s: f64,
    /// [`DECODE_BUDGET_S`].
    pub decode_budget_s: [f64; 2],
    /// [`KEY_S`].
    pub key_s: f64,
    /// [`GUARD_S`].
    pub guard_s: f64,
    /// [`SLACK_S`].
    pub slack_s: f64,
    /// [`LEVELS_S`].
    pub levels_s: [f64; 4],
    /// [`OPEN_WINDOW_S`].
    pub open_window_s: [f64; 2],
    /// On an idle link the master grants an answer, not an open window, once it has heard
    /// nothing from the slave for this long: a link that is only ever silent cannot tell idle
    /// from dead.
    pub keepalive_s: f64,
    /// Silent slots in a row after which a master raises the gap level one step.
    pub silence_levels_after: usize,
    /// Answer slots looked back over: while any of the last this many went silent, a header
    /// asks for the slave's answers on the floor (10-step-3.md §3.4). The readings that
    /// otherwise decide the family come only from frames that decoded, and miss what kills a
    /// short ordinary answer and spares a floor one — a PACTOR station's bursts on a lopsided
    /// path. 0: only after two silent slots in a row. 4 by the harness (10-step-3.md §5.4).
    pub floor_answer_memory: usize,
    /// Frames whose answer went unheard are held back until an answer says what became of
    /// them, not resent blind (10-step-3.md §3.4). The next transmission carries new data, or no
    /// data at all — a header granting an answer, a poll. A second silent slot in a row sends
    /// them again: answers not getting through must not stop the data too. On the PACTOR path
    /// the slave decoded more frames than protocol 7's and still finished later: copies of
    /// frames it had.
    pub hold_unknown: bool,
    /// Slots answered in a row after which a master lowers the silence level one step.
    pub on_time_to_lower: usize,
    /// Slots answered on time after which a slave asks for one level less.
    pub need_ease_after: usize,
}

impl Default for GrantConfig {
    fn default() -> Self {
        Self {
            max_data_frames: MAX_DATA,
            max_burst_s: None,
            max_retries: 8,
            call_tries: 2,
            call_pause_s: 15.0,
            call_answer_margin_db: 6.0,
            disc_retries: 3,
            disc_patience_exchanges: 2.0,
            disc_patience_s: 20.0,
            disc_drain_s: 60.0,
            leave_repeats: 3,
            reply_wait_s: 0.35,
            reply_quiet_s: 0.1,
            answer_floor_margin_db: 3.0,
            family_readings: 3,
            link_timeout_s: 45.0,
            link_timeout_exchanges: 4.0,
            unheard_caller_s: 45.0,
            unheard_caller_exchanges: 1.0,
            initial_mode: 0,
            max_mode: 19,
            ceiling: None,
            silence_step: 2,
            max_combines: 4,
            reencode_early_after: 2,
            reencode_hopeless_db: 1.0,
            capabilities: 0,
            first_grant: 2,
            first_grant_predicted: true,
            window_doublings: 1,
            elide: true,
            header_above_recommendation: true,
            turnaround_s: 0.0,
            identifier_s: 0.0,
            identifiers: BTreeMap::new(),
            identify_by: IdentifyBy::Morse,
            answer_gap_s: 0.0,
            decode_budget_s: DECODE_BUDGET_S,
            key_s: KEY_S,
            guard_s: GUARD_S,
            slack_s: SLACK_S,
            levels_s: LEVELS_S,
            open_window_s: OPEN_WINDOW_S,
            keepalive_s: 10.0,
            silence_levels_after: 2,
            floor_answer_memory: 4,
            hold_unknown: true,
            on_time_to_lower: 4,
            need_ease_after: 6,
        }
    }
}

/// How a station identifies at the end of a session (ADR-0127).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum IdentifyBy {
    /// A Morse identifier (ADR-0075).
    #[default]
    Morse,
    /// The callsign in identification frames, in the data signal.
    Data,
}

/// Counters a caller can show an operator.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GrantStats {
    /// Data frames put on the air.
    pub frames_sent: usize,
    /// Of those, retransmissions.
    pub frames_resent: usize,
    /// Data frames received and accepted.
    pub frames_received: usize,
    /// Data frames that did not decode.
    pub frames_failed: usize,
    /// Frames recovered only by combining with an earlier transmission.
    pub harq_rescues: usize,
    /// Payload bytes delivered to the application.
    pub bytes_delivered: usize,
    /// Payload bytes the other station acknowledged.
    pub bytes_acked: usize,
    /// Probes this station sent.
    pub probes_sent: usize,
    /// Probes from other stations this one answered.
    pub probes_answered: usize,
    /// Answers to this station's own probes that arrived.
    pub probe_replies: usize,
    /// Frames given another codeword at a slower rung.
    pub frames_reencoded: usize,
    /// Stranded frames whose body fit no rung the path carries, sent in pieces (ADR-0086).
    pub frames_split: usize,
    /// Frames of this station's the other said it never detected (`missed`, ADR-0099).
    pub frames_missed: usize,
    /// Frames of a session this station had left, answered with a DISC (ADR-0052).
    pub left_answered: usize,
    /// Transmissions handed over.
    pub transmissions: usize,
    /// Headers left out of a transmission they changed nothing in (R7).
    pub headers_elided: usize,
    /// Slots this master granted in which it decoded nothing.
    pub silent_slots: usize,
    /// Slots this station was granted and did not use: the grant decoded too late.
    pub forfeits: usize,
    /// Transmissions the keying gate refused to start late
    /// ([`on_tx_dropped`](GrantedEngine::on_tx_dropped)).
    pub dropped: usize,
}

// ── internal records ──────────────────────────────────────────────────

/// What a decoded data frame of this session was ([`GrantedEngine::accept`]).
enum Accepted {
    /// Data, under its sequence number.
    Data(u8),
    /// A measurement frame: counted in the report, never delivered.
    Measurement,
    /// Anything else, or a measurement frame of a report already made.
    Not,
}

#[derive(Debug, Clone)]
struct TxRecord {
    seq: u8,
    body: Vec<u8>,
    mode: usize,
    /// The rung the block was cut at, before any re-encoding: what C1 at the sender charges all
    /// of its copies to.
    origin: usize,
    tx_count: usize,
    acked: bool,
    reencoded: usize,
    /// Sent in a transmission whose answer went unheard: whether it arrived is not known.
    unknown: bool,
    /// The body in pieces at `mode` when it fits no rung the path carries whole (ADR-0086);
    /// `None` for a frame sent whole.
    pieces: Option<Vec<(Piece, Vec<u8>)>>,
    /// How many times each piece has gone. Nothing says which pieces arrived, so a piece goes
    /// again only once every piece of its block has gone as often.
    piece_sends: Vec<usize>,
}

impl TxRecord {
    const fn sent(&self) -> bool {
        self.tx_count > 0 || self.reencoded > 0
    }

    /// The frames it takes to send.
    fn frames(&self) -> usize {
        self.pieces.as_ref().map_or(1, Vec::len)
    }
}

/// The pieces of one block heard so far, placed by their offsets: the pieces of two splits at
/// different boundaries still make the block (ADR-0086).
#[derive(Debug, Clone, Default)]
struct Pieces {
    data: Vec<u8>,
    have: Vec<bool>,
    /// The block's length, once its last piece is heard.
    total: Option<usize>,
}

impl Pieces {
    fn place(&mut self, offset: usize, piece: &[u8], last: bool) {
        let end = offset + piece.len();
        if last {
            self.total = Some(end);
        }
        if self.data.len() < end {
            self.data.resize(end, 0);
            self.have.resize(end, false);
        }
        self.data[offset..end].copy_from_slice(piece);
        self.have[offset..end].fill(true);
    }

    /// The whole block, once every byte of it is heard.
    fn body(&self) -> Option<Vec<u8>> {
        let total = self.total?;
        (self.have.len() >= total && self.have[..total].iter().all(|&h| h))
            .then(|| self.data[..total].to_vec())
    }
}

/// What the engine keeps of a frame it was handed: everything but the decoding.
#[derive(Debug, Clone, Copy)]
struct Heard {
    mode: usize,
    floor: bool,
    snr_db: f64,
    trusted: bool,
    follows: Option<u8>,
    echo: Option<f64>,
    t_start: f64,
    t_end: f64,
}

impl Heard {
    fn of<F: SoftFrame>(frame: &F) -> Self {
        Self {
            mode: frame.mode(),
            floor: frame.floor(),
            snr_db: frame.snr_db(),
            trusted: frame.trusted(),
            follows: frame.follows(),
            echo: frame.echo(),
            t_start: frame.t_start(),
            t_end: frame.t_end(),
        }
    }
}

#[derive(Debug, Clone)]
struct RxRecord {
    frame: Heard,
    slot: usize,
    payload: Option<Vec<u8>>,
    seq: Option<u8>,
    combined: bool,
}

/// What the engine made of the last session data frame it was handed
/// ([`GrantedEngine::last_data`]): for a recording, never for a decision. A sidecar could only say
/// whether a frame decoded on its own; which block it was a copy of, and whether copies combined
/// into it, had to be reconstructed from the sends and the acknowledgements
/// (`tools/rung_reading.py`, `docs/research/rate-control/01-evidence.md` §8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DataHeard {
    /// Its sequence number: its header's when it decoded, the one its slot gave it when it did
    /// not — what its copies are combined under — or none (a measurement frame, a piece's
    /// transmission, a frame off the transmission's grid).
    pub seq: Option<u8>,
    /// Combined with copies of its block the engine held.
    pub combined: bool,
    /// And the combination decoded: the block came by combining, not by this copy alone.
    pub rescued: bool,
}

/// What one of this station's control frames said it had received: the frames it missed and
/// the next new one — what the sender's next transmission is laid out from.
#[derive(Debug, Clone)]
struct AckSnapshot {
    missing: Vec<u8>,
    next_new: u8,
}

/// A set of families: the ordinary and the tone floor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Families {
    ordinary: bool,
    floor: bool,
}

impl Families {
    const fn of(floor: bool) -> Self {
        Self {
            ordinary: !floor,
            floor,
        }
    }

    const fn both() -> Self {
        Self {
            ordinary: true,
            floor: true,
        }
    }

    const fn insert(&mut self, floor: bool) {
        if floor {
            self.floor = true;
        } else {
            self.ordinary = true;
        }
    }

    const fn with(mut self, floor: bool) -> Self {
        self.insert(floor);
        self
    }

    /// The largest of `f` over the members.
    fn max_of(self, f: impl Fn(bool) -> f64) -> f64 {
        let mut most = f64::NEG_INFINITY;
        for (member, floor) in [(self.ordinary, false), (self.floor, true)] {
            if member {
                most = most.max(f(floor));
            }
        }
        most
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SlotKind {
    Header,
    Disc,
    Connect,
    Probe,
    Leave,
}

/// A slot this station granted: the other station's time on the air, and this station's wait
/// for it.
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)]
struct Slot {
    id: u64,
    kind: SlotKind,
    /// The longest the answering transmission may be, its identifier included.
    grant_s: f64,
    /// The family of the granting transmission's last frame: the gap's decode budget.
    last_floor: bool,
    /// Every family the answer, and what follows it, may be in: the wait covers the slowest.
    answer_floors: Families,
    level: usize,
    granter_turnaround_s: f64,
    open_window: bool,
    /// The granting transmission carried data: a silent slot steps its rung down. Measurement
    /// frames are none: a measurement always carries its header, and the slot's silence says the
    /// header or the answer was lost, not that the rung measured was too fast (ADR-0077).
    data: bool,
    granted: usize,
    tx_end: f64,
    start: f64,
    end_max: f64,
    /// `tx_end` is where the granting transmission really ended (`on_tx_done`), not this
    /// engine's estimate.
    final_: bool,
    /// A frame of the other station's, begun in the slot, decoded.
    heard: bool,
    stated_end: Option<f64>,
    stated_floor: bool,
}

impl Slot {
    fn new(kind: SlotKind, grant_s: f64, last_floor: bool, answer_floors: Families) -> Self {
        Self {
            id: 0,
            kind,
            grant_s,
            last_floor,
            answer_floors,
            level: 0,
            granter_turnaround_s: 0.0,
            open_window: false,
            data: false,
            granted: 0,
            tx_end: 0.0,
            start: 0.0,
            end_max: 0.0,
            final_: false,
            heard: false,
            stated_end: None,
            stated_floor: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AnswerKind {
    Ans,
    Window,
    /// A call's acceptance (ADR-0126).
    ConnectAck,
    ProbeAck,
    Disc,
    DiscAck,
}

/// A transmission this station owes in a slot it was granted (or, idle, a call's or a probe's
/// or a left session's slot).
#[derive(Debug, Clone)]
struct Answer {
    what: AnswerKind,
    start: f64,
    not_after: f64,
    /// The family of its control frame.
    floor: bool,
    session: u8,
    /// The end of the transmission it answers.
    anchor: f64,
    remote: String,
    snr_db: Option<f64>,
    /// Data time granted after the answer.
    room_s: f64,
}

impl Answer {
    fn new(what: AnswerKind, start: f64, not_after: f64, floor: bool) -> Self {
        Self {
            what,
            start,
            not_after,
            floor,
            session: 0,
            anchor: 0.0,
            remote: String::new(),
            snr_db: None,
            room_s: 0.0,
        }
    }
}

/// When a transmission may radiate, and what goes after its frames.
#[derive(Debug, Clone, Copy, Default)]
struct Keying {
    /// The latest its radiation may start (the keying gate's limit).
    not_after: Option<f64>,
    /// The earliest (the start of the slot it answers in).
    not_before: Option<f64>,
    /// The closing identifier after the frames, or alone (ADR-0075).
    identifier_s: f64,
    /// Made outside every slot: the daemon listens first.
    listen_first: bool,
}

impl Keying {
    /// An answer in its slot.
    const fn answering(answer: &Answer, identifier_s: f64) -> Self {
        Self {
            not_after: Some(answer.not_after),
            not_before: Some(answer.start),
            identifier_s,
            listen_first: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Timer {
    Link,
    Connect,
    Probe,
    Proceed,
    Answer,
    Leave,
    Ident,
}

impl Timer {
    const fn cause(self) -> &'static str {
        match self {
            Self::Link => "timer:link",
            Self::Connect => "timer:connect",
            Self::Probe => "timer:probe",
            Self::Proceed => "timer:proceed",
            Self::Answer => "timer:answer",
            Self::Leave => "timer:leave",
            Self::Ident => "timer:ident",
        }
    }
}

/// The armed timers, in the order they were first armed: a timer armed again keeps its place,
/// and timers due together expire in that order (the model's dictionary keeps it so).
#[derive(Debug, Clone, Default)]
struct Deadlines(Vec<(Timer, f64)>);

impl Deadlines {
    fn set(&mut self, timer: Timer, at: f64) {
        if let Some(entry) = self.0.iter_mut().find(|e| e.0 == timer) {
            entry.1 = at;
        } else {
            self.0.push((timer, at));
        }
    }

    fn get(&self, timer: Timer) -> Option<f64> {
        self.0.iter().find(|e| e.0 == timer).map(|e| e.1)
    }

    fn remove(&mut self, timer: Timer) {
        self.0.retain(|e| e.0 != timer);
    }

    fn earliest(&self) -> Option<f64> {
        self.0.iter().map(|e| e.1).reduce(f64::min)
    }
}

// ── the engine ────────────────────────────────────────────────────────

/// The link engine of protocol 8: granted slots (ADR-0069).
#[allow(clippy::struct_excessive_bools)]
pub struct GrantedEngine {
    /// The callsigns this station answers to; the first is the one it calls as.
    pub callsigns: Vec<String>,
    /// The callsign this station's session or call goes as.
    pub my_call: String,
    /// The other station of the session or call.
    pub remote_call: String,
    /// Counters.
    pub stats: GrantStats,
    /// The last frame handed to [`Self::on_frame`], if the engine filed it as this session's
    /// data: what a recording keeps of it beside what the receiver made of it.
    last_data: Option<DataHeard>,
    timing: PhyTiming,
    config: GrantConfig,
    rng: Draws,
    state: State,
    role: Role,
    session: u8,
    now: f64,
    actions: Vec<Action>,
    deadlines: Deadlines,
    cause: &'static str,
    /// The slot this station granted last — a call's, a probe's, a header's, a DISC's.
    slot: Option<Slot>,
    next_slot_id: u64,
    /// This station's transmissions handed over and not yet done, in order, each with the slot
    /// it granted — `on_tx_done` reports where that slot's granting transmission ended —, the
    /// closing identifier it carries behind a `DISC_ACK`, owed again if it is dropped, and
    /// whether it carries a measurement, asked again if it is dropped.
    in_flight: VecDeque<(Option<u64>, f64, bool)>,
    /// Nothing this station starts on its own — a call, a probe, a leaving DISC — or answers
    /// while idle keys before this: the last slot it granted may still be in use.
    hold_until: f64,
    /// A session this station has left: its number, until when its frames are answered,
    /// whether the other station's DISC ended it (ADR-0052), and whether this station was its
    /// slave (only a master sends headers: to a station that was the master, a header with the
    /// number is another session's — ADR-0098).
    left: Option<(u8, f64, bool, bool)>,
    leave_repeats: usize,
    call_jitter: f64,
    /// This station's closing identifier's length for the session under way or just ended:
    /// what its call or acceptance declared, so what the other station reckons with.
    my_ident_s: f64,
    /// The closing identifier of a session that has ended, not yet handed over: its length, or 0
    /// (ADR-0075).
    id_owed: f64,
    /// Whether the owed identifier goes on its own initiative — no slot could be had for it —
    /// rather than in time the closing exchange left this station.
    id_alone: bool,
    /// Whether the owed identifier listens first: one on its own, and a master's after a session
    /// in which it read the other station no more — that station may be sending its own
    /// (ADR-0075).
    id_listen: bool,
    /// The callsign the owed identifier sends: the ended session's own (ADR-0127).
    id_call: String,
    /// The callsign of the station whose closing this station's owed identifier follows: its
    /// identification frames, decoded, say where its transmission ended (ADR-0127).
    id_peer: String,
    /// Where the ended session's last granting transmission of this station's ended: the other
    /// station's identification frames after it are its closing's.
    id_after: f64,
    /// The family of the last frame this station sent: an identification frame alone goes in
    /// it (ADR-0127 §2.2).
    sent_floor: bool,
    /// The first frame of a two-frame identification heard: its text and its end.
    ident_heard: Option<(String, f64)>,
    probing: Option<String>,
    probe_unsent: bool,
    last_probe: Option<ProbeResult>,
    ended_peer_snr_db: Option<f64>,
    /// See [`Self::ended_undelivered_bytes`].
    ended_undelivered: usize,
    /// What the other station reported of each measurement ([`Self::measure`]): the Test's
    /// ladder.
    ladder: Vec<LadderRung>,
    pinned: Option<usize>,
    pin_body: Option<usize>,
    connect_tries: usize,
    /// The call's tries, one a letter: `C` quick, `S` floor, `H` both ways (ADR-0126).
    call_plan: Vec<u8>,
    /// The try of a call this station has answered: its session and where it ends, in
    /// hundredths of a second — a both-ways try's two parts are answered once.
    call_answered: Option<(u8, i64)>,
    /// The caller code of the session's caller, for its acceptance.
    peer_caller_code: u8,
    /// What [`send`](Self::send) was given and no frame carries yet: kept across the start of a
    /// session, cleared at its end (ADR-0052).
    tx_queue: VecDeque<u8>,
    // per session
    top_acked_mode: Option<usize>,
    records: BTreeMap<u8, TxRecord>,
    tx_base: u8,
    tx_next: u8,
    peer_snr_db: Option<f64>,
    /// How many frames of this station's last transmission the other said it never detected
    /// (`missed`, ADR-0099); `None` before it has said, or when it could not count them.
    peer_missed: Option<u8>,
    heard_db: Option<f64>,
    /// The readings of the last `family_readings` frames of the other's decoded.
    heard_recent: Vec<f64>,
    peer_capabilities: u8,
    peer_turnaround_s: f64,
    peer_identifier_s: f64,
    /// The master read the slave's DISC: the slave has left, and the master closes the session
    /// with its own so that the slave's closing identifier gets its slot (ADR-0075).
    peer_left: bool,
    disc_requested: bool,
    disc_tries: usize,
    patience_until: Option<f64>,
    /// When a disconnect was asked: by this station's operator, or — for the master — when it
    /// first read the slave's request (ADR-0072).
    leave_since: Option<f64>,
    /// How long this session's disconnect waits for what is queued
    /// ([`disconnect_within`](Self::disconnect_within)).
    leave_drain_s: f64,
    /// Since when the session has been up, how much of this station's data it has had
    /// acknowledged, and when the first of it was: the rate a disconnect weighs what is queued
    /// against (ADR-0135).
    up_since: Option<f64>,
    acked_bytes: usize,
    first_ack_at: Option<f64>,
    /// A disconnect gave up on this station's queue: it could not go within the drain at the
    /// session's rate, and it is no longer sent or offered (ADR-0135).
    abandoned: bool,
    /// The other station's transmission being received has delivered data to this station's
    /// program: a hand-over, after which the program may answer (ADR-0135).
    delivered_here: bool,
    /// The slave's data frames the master decoded in the slot its last answer opened: the
    /// answer's `n` counts them, sent in that very transmission (ADR-0135).
    want_decoded: usize,
    /// The master has held this slot's end for its program's reply; it is holding it now.
    reply_waited: bool,
    reply_waiting: bool,
    /// When the hold for the program's reply ends, whatever the program writes.
    reply_until: f64,
    /// The blocks the transmission being built carries.
    sent_now: Vec<u8>,
    /// A measurement asked for ([`Self::measure`]) and not yet sent: its rung and frames.
    measure_ask: Option<(usize, usize)>,
    /// A measurement sent and not yet reported: its rung and the frames it went with. Until the
    /// report, this station sends no data, and every control frame of its says so (the
    /// `measure` bit): the other station keeps the report for it, and whatever that station
    /// holds to combine is of measurement frames, which it drops (ADR-0077).
    measure_out: Option<(usize, usize)>,
    /// The measurement's answer came without its report: the report follows a poll, and the SNR
    /// it carries is the poll's, not the rung's (ADR-0076).
    measure_unheard: bool,
    /// The measurement out is a repeat, its first slot silent ([`Self::measurement_unheard`]).
    measure_again: bool,
    /// The rate controller: the rung this station's own data goes at, from what the other
    /// station's acknowledgements say of its frames (ADR-0094, ADR-0099).
    rate: RateController,
    /// The rung the other station's data last decoded at: the other half of an exchange's size
    /// ([`Self::exchange_s`]).
    last_rx_mode: Option<usize>,
    /// Frames of the other station's last transmission this station never detected, by a count
    /// it stated ([`MISSED_UNKNOWN`] when it read none): said in the next control frame
    /// (ADR-0099).
    missed: u8,
    /// Copies sent since the last acknowledgement — block, rung, air — for [`Self::rate`].
    sent_copies: Vec<(u8, usize, f64)>,
    /// The fastest rung pieces may go at in this session: one under the lowest rung a block's
    /// pieces went their copies at without arriving (ADR-0099 §2.2). What one block's pieces
    /// showed holds for every block in pieces: each found it on its own, four copies a rung.
    piece_bound: Option<usize>,
    /// The rate controller's choice when this station last read an answer: a stranded frame
    /// goes in pieces only below it, never on silence steps alone (ADR-0086) — with the band
    /// gone, frames of a fast rung split onto the floor made each try 25 s, and the master tried
    /// past where the timed-out slave reckons it gives up: the two closing identifiers
    /// overlapped.
    answered_rung: Option<usize>,
    rx_base: u8,
    rx_buf: HashMap<u8, Vec<u8>>,
    max_seen: Option<u8>,
    harq: HashMap<u8, (HarqBuffer, usize, usize)>,
    /// Blocks the other station is sending in pieces, as far as they are heard: while one is
    /// incomplete, a frame that does not decode may be a piece of it, and no sequence number is
    /// inferred for one (ADR-0086).
    pieces: HashMap<u8, Pieces>,
    /// The frames heard of the other station's transmission being received.
    rx: Vec<RxRecord>,
    rx_t0: Option<f64>,
    /// Where that transmission's data frames are, as its opening control frame stated: the
    /// first one's start, how many, their family.
    grid: Option<(f64, usize, bool)>,
    ack_history: Vec<AckSnapshot>,
    /// The report of the other station's last measurement, as a bitmap ([`REPORT`]): what this
    /// station's acknowledgements carry from the measurement until the other station's data
    /// comes again.
    measured: Option<u16>,
    /// The transmission being received is a measurement: its frames are filler, and one that
    /// does not decode is never sent again — nothing to combine it with.
    rx_measure: bool,
    /// A piece of a block has decoded in the transmission being received: its other frames are
    /// pieces too, and none is combined or given a sequence number.
    rx_pieces: bool,
    // the master
    level_asked: usize,
    silence_level: usize,
    silent: usize,
    /// Whether each of the last answer slots went silent, the latest last.
    recent_silent: VecDeque<bool>,
    answered_run: usize,
    /// Frames the slave said it has queued; `None` before its first answer.
    slave_want: Option<usize>,
    slave_leaves: bool,
    slave_floor_only: bool,
    hdr_floor: bool,
    /// Every family the slave may answer in when it has not read the header (R6).
    possible: Families,
    idle_windows: usize,
    ack_owed: bool,
    heard_at: f64,
    /// A frame of the session other than a call has been decoded since it came up: until then a
    /// called station's silence lasts `unheard_caller_s` (ADR-0146).
    caller_heard: bool,
    /// How far past the slot's slack the slave's answers have been seen to start: added to the
    /// wait for a slot nothing of which decoded, so it only ever delays the master.
    peer_late_s: f64,
    // the slave
    answer: Option<Answer>,
    /// The header of the master transmission being received, if it was read.
    grant: Option<GrantFrame>,
    grant_floor: bool,
    /// Where that transmission ends, as the frames read of it say: the slot's anchor.
    m_end: Option<f64>,
    m_last_floor: bool,
    /// The end of the last master transmission this station answered or forfeited.
    answered_end: Option<f64>,
    ans_sticky: bool,
    need_level: usize,
    on_time: usize,
    window: Option<(f64, f64, bool)>,
}

impl std::fmt::Debug for GrantedEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GrantedEngine")
            .field("my_call", &self.my_call)
            .field("remote_call", &self.remote_call)
            .field("state", &self.state)
            .field("role", &self.role)
            .field("session", &self.session)
            .finish_non_exhaustive()
    }
}

/// The rate controller on an air's table (the model's `_rate_controller`).
/// Whether the air `config`'s capability byte states is the 2 300 Hz one, whose guess differs
/// (ADR-0111; the model's `GrantedEngine._air_guess`).
fn wide_air(config: &GrantConfig) -> bool {
    bandwidth_hz_of(config.capabilities) != Some(500)
}

fn rate_for(timing: &PhyTiming) -> RateController {
    let thresholds = if timing.mode_threshold_db.is_empty() {
        crate::rate::AWGN_THRESHOLD_DB.to_vec()
    } else {
        timing.mode_threshold_db.clone()
    };
    let payload = if timing.data_capacity.is_empty() {
        vec![0; thresholds.len()]
    } else {
        timing.data_capacity.clone()
    };
    let frame_s: Vec<f64> = (0..thresholds.len())
        .map(|m| timing.data_frame_s_for(m))
        .collect();
    let capacity: Vec<usize> = (0..thresholds.len())
        .map(|m| timing.data_capacity.get(m).map_or(0, |&c| data_capacity(c)))
        .collect();
    RateController::for_table(
        &thresholds,
        &payload,
        &capacity,
        &frame_s,
        timing.floor_modes,
        &timing.echo_limit,
    )
}

/// Whole steps of `step` in `x`, as the model's `int(x / step + 1e-9)`: truncated toward zero.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn whole(x: f64) -> usize {
    let n = (x + 1e-9).trunc();
    if n <= 0.0 { 0 } else { n as usize }
}

/// The model's `round`: to the nearest integer, ties to even.
#[allow(clippy::cast_possible_truncation)]
fn round_even(x: f64) -> i64 {
    x.round_ties_even() as i64
}

impl GrantedEngine {
    /// Build a station.
    #[must_use]
    #[allow(clippy::too_many_lines)] // the engine's state, a field a line
    pub fn new(my_call: &str, timing: PhyTiming, config: GrantConfig, seed: u64) -> Self {
        let call = my_call.trim().to_ascii_uppercase();
        let rate = rate_for(&timing).for_air(wide_air(&config));
        let drain = config.disc_drain_s;
        let mut engine = Self {
            callsigns: vec![call.clone()],
            my_call: call,
            remote_call: String::new(),
            stats: GrantStats::default(),
            last_data: None,
            timing,
            config,
            rng: Draws::new(seed),
            state: State::Idle,
            role: Role::None,
            session: 0,
            now: 0.0,
            actions: Vec::new(),
            deadlines: Deadlines::default(),
            cause: "",
            slot: None,
            next_slot_id: 0,
            in_flight: VecDeque::new(),
            hold_until: 0.0,
            left: None,
            leave_repeats: 0,
            call_jitter: 0.0,
            my_ident_s: 0.0,
            id_owed: 0.0,
            id_alone: false,
            id_listen: false,
            id_call: String::new(),
            id_peer: String::new(),
            id_after: 0.0,
            sent_floor: true,
            ident_heard: None,
            probing: None,
            probe_unsent: false,
            last_probe: None,
            ended_peer_snr_db: None,
            ended_undelivered: 0,
            ladder: Vec::new(),
            pinned: None,
            pin_body: None,
            connect_tries: 0,
            call_plan: Vec::new(),
            call_answered: None,
            peer_caller_code: 0,
            tx_queue: VecDeque::new(),
            top_acked_mode: None,
            records: BTreeMap::new(),
            tx_base: 0,
            tx_next: 0,
            peer_snr_db: None,
            peer_missed: None,
            heard_db: None,
            heard_recent: Vec::new(),
            peer_capabilities: 0,
            peer_turnaround_s: 0.0,
            peer_identifier_s: 0.0,
            peer_left: false,
            disc_requested: false,
            disc_tries: 0,
            patience_until: None,
            leave_since: None,
            leave_drain_s: drain,
            up_since: None,
            acked_bytes: 0,
            first_ack_at: None,
            abandoned: false,
            delivered_here: false,
            want_decoded: 0,
            reply_waited: false,
            reply_waiting: false,
            reply_until: 0.0,
            sent_now: Vec::new(),
            measure_ask: None,
            measure_out: None,
            measure_unheard: false,
            measure_again: false,
            rate,
            last_rx_mode: None,
            missed: MISSED_UNKNOWN,
            sent_copies: Vec::new(),
            piece_bound: None,
            answered_rung: None,
            rx_base: 0,
            rx_buf: HashMap::new(),
            max_seen: None,
            harq: HashMap::new(),
            pieces: HashMap::new(),
            rx: Vec::new(),
            rx_t0: None,
            grid: None,
            ack_history: Vec::new(),
            measured: None,
            rx_measure: false,
            rx_pieces: false,
            level_asked: 0,
            silence_level: 0,
            silent: 0,
            recent_silent: VecDeque::new(),
            answered_run: 0,
            slave_want: None,
            slave_leaves: false,
            slave_floor_only: false,
            hdr_floor: true,
            possible: Families::of(true),
            idle_windows: 0,
            ack_owed: false,
            heard_at: 0.0,
            caller_heard: false,
            peer_late_s: 0.0,
            answer: None,
            grant: None,
            grant_floor: false,
            m_end: None,
            m_last_floor: false,
            answered_end: None,
            ans_sticky: true,
            need_level: 0,
            on_time: 0,
            window: None,
        };
        engine.reset_session();
        engine
    }

    // ── per-session state ─────────────────────────────────────────────

    fn reset_session(&mut self) {
        self.call_answered = None;
        self.top_acked_mode = None;
        self.records.clear();
        self.tx_base = 0;
        self.tx_next = 0;
        self.peer_snr_db = None;
        self.peer_missed = None;
        self.heard_db = None;
        self.heard_recent.clear();
        self.peer_capabilities = 0;
        self.peer_turnaround_s = 0.0;
        self.peer_identifier_s = 0.0;
        self.peer_left = false;
        self.disc_requested = false;
        self.disc_tries = 0;
        self.patience_until = None;
        self.leave_since = None;
        self.leave_drain_s = self.config.disc_drain_s;
        self.up_since = None;
        self.acked_bytes = 0;
        self.first_ack_at = None;
        self.abandoned = false;
        self.delivered_here = false;
        self.want_decoded = 0;
        self.reply_waited = false;
        self.reply_waiting = false;
        self.sent_now.clear();
        self.measure_ask = None;
        self.measure_out = None;
        self.measure_unheard = false;
        self.measure_again = false;
        self.rate = rate_for(&self.timing).for_air(wide_air(&self.config));
        self.last_rx_mode = None;
        self.missed = MISSED_UNKNOWN;
        self.price_controllers();
        self.sent_copies.clear();
        self.piece_bound = None;
        self.answered_rung = None;
        self.rx_base = 0;
        self.rx_buf.clear();
        self.max_seen = None;
        self.harq.clear();
        self.pieces.clear();
        self.rx.clear();
        self.rx_t0 = None;
        self.grid = None;
        self.ack_history.clear();
        self.measured = None;
        self.rx_measure = false;
        self.rx_pieces = false;
        self.slot = None;
        self.level_asked = 0;
        self.silence_level = 0;
        self.silent = 0;
        self.recent_silent.clear();
        self.answered_run = 0;
        self.slave_want = None;
        self.slave_leaves = false;
        self.slave_floor_only = false;
        self.hdr_floor = true;
        self.possible = Families::of(true);
        self.idle_windows = 0;
        self.ack_owed = false;
        self.heard_at = self.now;
        self.caller_heard = false;
        self.peer_late_s = 0.0;
        self.answer = None;
        self.grant = None;
        self.grant_floor = false;
        self.m_end = None;
        self.m_last_floor = false;
        self.answered_end = None;
        self.ans_sticky = true;
        self.need_level = 0;
        self.on_time = 0;
        self.window = None;
        for timer in [Timer::Proceed, Timer::Answer, Timer::Link] {
            self.deadlines.remove(timer);
        }
    }

    // ── what a caller can read ────────────────────────────────────────

    /// Where a session is.
    #[must_use]
    pub const fn state(&self) -> State {
        self.state
    }

    /// Which side of the session this station is.
    #[must_use]
    pub const fn role(&self) -> Role {
        self.role
    }

    /// The session number, 0 outside one.
    #[must_use]
    pub const fn session(&self) -> u8 {
        self.session
    }

    /// The timing the engine runs on.
    #[must_use]
    pub const fn timing(&self) -> &PhyTiming {
        &self.timing
    }

    /// The configuration.
    #[must_use]
    pub const fn config(&self) -> &GrantConfig {
        &self.config
    }

    /// How the other station says it hears this one (every control frame carries it).
    #[must_use]
    pub const fn peer_snr_db(&self) -> Option<f64> {
        self.peer_snr_db
    }

    /// The last session's [`peer_snr_db`](Self::peer_snr_db), as it ended.
    #[must_use]
    pub const fn ended_peer_snr_db(&self) -> Option<f64> {
        self.ended_peer_snr_db
    }

    /// How many of this station's bytes the last session ended without the other station
    /// having them in order, counted before the queue was let go. A slave reads the master's
    /// DISC, the acknowledgement it carries (ADR-0135) and the end of the session in one frame,
    /// so what a daemon reports of its program's messages at the end has only this count to go
    /// by (ADR-0135 §7).
    #[must_use]
    pub const fn ended_undelivered_bytes(&self) -> usize {
        self.ended_undelivered
    }

    /// What the other station offered in the handshake, its level bits off.
    #[must_use]
    pub const fn peer_capabilities(&self) -> u8 {
        self.peer_capabilities
    }

    /// For a display: the rate controller's smoothed reading of how the other station hears this
    /// one (what it chooses this station's rung by), and how many frames of this station's last
    /// transmission the other said it never detected (ADR-0099).
    #[must_use]
    pub fn rate_readings(&self) -> (Option<f64>, Option<u8>) {
        (self.rate.snr_db(), self.peer_missed)
    }

    /// What this station's last probe came back with.
    #[must_use]
    pub const fn last_probe(&self) -> Option<&ProbeResult> {
        self.last_probe.as_ref()
    }

    /// The fastest rung the other station acknowledged a frame of this session at.
    #[must_use]
    pub const fn top_acked_mode(&self) -> Option<usize> {
        self.top_acked_mode
    }

    /// The measurements' rungs reported so far, not yet taken.
    #[must_use]
    pub fn ladder(&self) -> &[LadderRung] {
        &self.ladder
    }

    /// Whether a session is up.
    #[must_use]
    pub fn connected(&self) -> bool {
        self.state == State::Connected
    }

    /// The rung this station's data goes at now.
    #[must_use]
    pub fn current_mode(&self) -> usize {
        self.burst_mode()
    }

    /// How many frames of this station's last transmission the other said it never detected
    /// (`missed`, ADR-0099); `None` before it has said, or when it could not count them.
    #[must_use]
    pub const fn peer_missed(&self) -> Option<u8> {
        self.peer_missed
    }

    /// The path's echo as the session's frames have read it (ADR-0087), smoothed: what keeps
    /// the rungs it breaks off the ladder. `None` before any reading.
    #[must_use]
    pub fn echo(&self) -> Option<f64> {
        self.rate.echo()
    }

    /// The families the rate controller prices an exchange by, as this engine last told it.
    #[must_use]
    pub const fn rate_families(&self) -> Option<(bool, bool)> {
        self.rate.families()
    }

    /// The gap level in use: what a master grants, what a slave asks for.
    #[must_use]
    pub fn level(&self) -> usize {
        if self.role == Role::Master {
            self.level_asked.max(self.silence_level)
        } else {
            self.asked_level()
        }
    }

    /// Whether a probe is out.
    #[must_use]
    pub const fn probing(&self) -> bool {
        self.probing.is_some()
    }

    /// Whether this session's disconnect gave up on what was queued, which could not go within
    /// the drain at the session's rate (ADR-0135): the engine has said so in a `disconnect` event.
    #[must_use]
    pub const fn queue_given_up(&self) -> bool {
        self.abandoned
    }

    /// Whether the station has asked to leave a session that is still up.
    #[must_use]
    pub fn disconnect_requested(&self) -> bool {
        self.disc_requested && self.state == State::Connected
    }

    /// When, at the latest, a disconnect asked for stops waiting for what is queued (engine
    /// time); the DISC goes at the master's next opportunity after it. `None` when none was
    /// asked. A slave's counts from its own request; the master's count starts when it reads
    /// it, an answer later.
    #[must_use]
    pub fn leave_by(&self) -> Option<f64> {
        if self.state != State::Connected {
            return None;
        }
        self.leave_since.map(|since| since + self.leave_drain_s)
    }

    /// Payload bytes queued or sent and not yet acknowledged.
    #[must_use]
    pub fn tx_pending_bytes(&self) -> usize {
        self.tx_queue.len()
            + self
                .records
                .values()
                .filter(|r| !r.acked)
                .map(|r| r.body.len())
                .sum::<usize>()
    }

    /// Payload bytes the other station does not hold in order yet: the queue and every frame
    /// from the lowest unacknowledged one up.
    #[must_use]
    pub fn tx_undelivered_bytes(&self) -> usize {
        self.tx_queue.len() + self.records.values().map(|r| r.body.len()).sum::<usize>()
    }

    /// The bytes a second this station's data has been acknowledged at since the session came
    /// up, once some has been acknowledged for [`RATE_KNOWN_AFTER_S`] (ADR-0135); `None` before,
    /// and outside a session. The measure a disconnect's drain and an external program's held
    /// `DISCONNECT` (ADR-0134 §6) judge what is queued by.
    #[must_use]
    pub fn session_rate(&self) -> Option<f64> {
        if self.state != State::Connected {
            return None;
        }
        let up = self.up_since?;
        let first = self.first_ack_at?;
        if self.now - first < RATE_KNOWN_AFTER_S {
            return None;
        }
        #[allow(clippy::cast_precision_loss)]
        Some(self.acked_bytes as f64 / (self.now - up).max(1e-9))
    }

    /// How long what this station has not yet had acknowledged would take at
    /// [`Self::session_rate`]: 0 with nothing queued, `None` while the rate is not known.
    #[must_use]
    pub fn queue_finish_s(&self) -> Option<f64> {
        let rate = self.session_rate()?;
        let left = self.tx_undelivered_bytes();
        #[allow(clippy::cast_precision_loss)]
        Some(if left == 0 { 0.0 } else { left as f64 / rate })
    }

    /// Whether everything this station was given has been acknowledged.
    #[must_use]
    pub fn all_acknowledged(&self) -> bool {
        self.tx_queue.is_empty() && self.records.values().all(|r| r.acked)
    }

    /// The earliest this station starts anything on its own (ADR-0075): after a `DISC_ACK` it
    /// answered, the latest the other station's closing identifier can end. The engine holds
    /// its own calls and probes to it; its driver holds what it sends outside the engine, a
    /// beacon or a datagram — on 2026-10-23 a repeating beacon keyed 10 ms after the slave's
    /// identifier and covered the master's whole (15-wc4y-2300-beta120.md §3).
    #[must_use]
    pub fn hold_until(&self) -> f64 {
        self.hold_until
    }

    /// The tries of the current (or last) call so far.
    #[must_use]
    pub const fn connect_tries(&self) -> usize {
        self.connect_tries
    }

    /// The tries the call under way will make (ADR-0126): its plan's length.
    #[must_use]
    pub fn call_tries_planned(&self) -> usize {
        self.call_plan.len()
    }

    /// The tries of the call under way, or of the last one: `C`, `S` and `H` (ADR-0126 §2.2).
    #[must_use]
    pub fn call_plan(&self) -> &[u8] {
        &self.call_plan
    }

    /// When the call's next try falls due, while it waits.
    #[must_use]
    pub fn connect_due(&self) -> Option<f64> {
        self.deadlines.get(Timer::Connect)
    }

    /// The earliest timer.
    #[must_use]
    pub fn next_deadline(&self) -> Option<f64> {
        self.deadlines.earliest()
    }

    /// The actions produced since the last call.
    pub fn drain(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.actions)
    }

    /// Start the counters again.
    pub fn reset_stats(&mut self) {
        self.stats = GrantStats::default();
    }

    /// The measurements' rungs reported so far, taken.
    pub fn take_ladder(&mut self) -> Vec<LadderRung> {
        std::mem::take(&mut self.ladder)
    }

    // ── public commands ───────────────────────────────────────────────

    /// The callsigns this station answers to; the first is the one it calls as.
    ///
    /// # Errors
    /// While a session is up, for an empty list, or for a callsign that cannot be packed.
    pub fn set_callsigns<S: AsRef<str>>(&mut self, calls: &[S]) -> Result<(), &'static str> {
        if self.state != State::Idle {
            return Err("a session is running");
        }
        let cleaned: Vec<String> = calls
            .iter()
            .map(|c| c.as_ref().trim().to_ascii_uppercase())
            .filter(|c| !c.is_empty())
            .collect();
        if cleaned.is_empty() {
            return Err("at least one callsign is needed");
        }
        if cleaned.iter().any(|c| pack_callsign(c).is_err()) {
            return Err("a callsign cannot be packed");
        }
        self.my_call.clone_from(&cleaned[0]);
        self.callsigns = cleaned;
        Ok(())
    }

    fn calling_as(&mut self, as_call: Option<&str>) -> Result<(), &'static str> {
        match as_call {
            None => {
                self.my_call.clone_from(&self.callsigns[0]);
                Ok(())
            }
            Some(call) => {
                let call = call.trim().to_ascii_uppercase();
                if self.callsigns.contains(&call) {
                    self.my_call = call;
                    Ok(())
                } else {
                    Err("not one of this station's callsigns")
                }
            }
        }
    }

    /// Call a station; the caller is the session's master once it reads the acceptance. The
    /// first try goes once the last slot this station granted can no longer be in use.
    ///
    /// # Errors
    /// In a session, for a callsign that cannot be packed, or calling as one this station
    /// does not answer to.
    pub fn connect(
        &mut self,
        remote_call: &str,
        as_call: Option<&str>,
    ) -> Result<(), &'static str> {
        self.connect_heard(remote_call, as_call, None)
    }

    /// [`connect`](Self::connect), saying the SNR this station last read the one it calls at, if
    /// lately (the daemon's heard list): it chooses the call's tries (ADR-0126 §2.3).
    ///
    /// # Errors
    /// As [`connect`](Self::connect).
    pub fn connect_heard(
        &mut self,
        remote_call: &str,
        as_call: Option<&str>,
        heard_db: Option<f64>,
    ) -> Result<(), &'static str> {
        self.connect_lasting(remote_call, as_call, heard_db, None, None)
    }

    /// Whether a call to a station heard at `heard_db` would open with quick OFDM tries
    /// (ADR-0126 §2.3), which only a station running the call's bandwidth reads: the daemon
    /// keeps them for a station known to.
    #[must_use]
    pub fn quick_tries_for(&self, heard_db: Option<f64>) -> bool {
        self.plan_for(heard_db, Some(1)).first() == Some(&b'C')
    }

    /// [`connect_heard`](Self::connect_heard), with the call's tries to keep starting for at
    /// least `call_s` seconds (ADR-0129): a call to a station that scans its channels makes
    /// [`tries_lasting`](Self::tries_lasting) tries. `tries`: this call's own count, 1 to
    /// [`MAX_CALL_TRIES`], in place of `call_tries`: the count a host program gave with
    /// `RETRIES` (ADR-0126 §12).
    ///
    /// # Errors
    /// As [`connect`](Self::connect), and a `tries` outside 1 to [`MAX_CALL_TRIES`].
    pub fn connect_lasting(
        &mut self,
        remote_call: &str,
        as_call: Option<&str>,
        heard_db: Option<f64>,
        call_s: Option<f64>,
        tries: Option<usize>,
    ) -> Result<(), &'static str> {
        if self.state != State::Idle {
            return Err("already in a session");
        }
        check_tries(tries)?;
        let remote = remote_call.trim().to_ascii_uppercase();
        if pack_callsign(&remote).is_err() {
            return Err("the callsign cannot be packed");
        }
        self.calling_as(as_call)?;
        if self.id_owed > 0.0 && remote == self.remote_call {
            // the station calls back the one it just lost: the communication goes on, and is
            // identified at the end of the session this call opens (ADR-0055 §4, ADR-0075)
            self.drop_identifier();
        } else if self.id_owed > 0.0 {
            // another station: the last communication's identifier goes now, ahead of the call
            self.deadlines
                .set(Timer::Ident, self.now.max(self.hold_until));
        }
        self.remote_call = remote;
        self.session = self.new_session_number();
        self.state = State::Connecting;
        self.role = Role::None;
        self.connect_tries = 0;
        self.call_plan = self.plan_for(heard_db, Some(self.tries_lasting(call_s, heard_db, tries)));
        self.left = None;
        self.deadlines.remove(Timer::Leave);
        self.reset_session();
        self.my_ident_s = self.ident_for(&self.my_call.clone());
        self.cause = "connect";
        // an identifier still owed to another station's session goes first: the call waits
        // for it, as for the last slot this station granted
        if self.now >= self.hold_until - 1e-9 && self.deadlines.get(Timer::Ident).is_none() {
            self.send_connect();
        } else {
            self.deadlines.set(Timer::Connect, self.hold_until);
        }
        Ok(())
    }

    fn new_session_number(&mut self) -> u8 {
        // 1–255, and never 0 in the control frame's seven bits: a header with no counts, at
        // level 0, and an SNR of 0 dB would be all zeros, which the PHY refuses
        loop {
            let session = u8::try_from(1 + self.rng.below(255)).unwrap_or(1);
            if session & 0x7F != 0 {
                return session;
            }
        }
    }

    /// Ask a station whether it hears this one, outside a session (ADR-0006). The probe grants
    /// its answer a slot, at the level this station's own turnaround needs (a probe carries no
    /// turnaround); the answer comes in it or not at all.
    ///
    /// # Errors
    /// In a session, with a probe out, for a callsign that cannot be packed, or asking as one
    /// this station does not answer to.
    pub fn probe(&mut self, remote_call: &str, as_call: Option<&str>) -> Result<(), &'static str> {
        if self.state != State::Idle {
            return Err("already in a session");
        }
        if self.probing.is_some() {
            return Err("a probe is already out");
        }
        let remote = remote_call.trim().to_ascii_uppercase();
        if pack_callsign(&remote).is_err() {
            return Err("the callsign cannot be packed");
        }
        self.calling_as(as_call)?;
        self.probing = Some(remote);
        if self.id_owed > 0.0 {
            // it goes first
            self.deadlines
                .set(Timer::Ident, self.now.max(self.hold_until));
        }
        self.last_probe = None;
        self.stats.probes_sent += 1;
        self.cause = "probe";
        self.probe_unsent = true;
        if self.now >= self.hold_until - 1e-9 && self.deadlines.get(Timer::Ident).is_none() {
            self.send_probe();
        } else {
            self.deadlines.set(Timer::Probe, self.hold_until);
        }
        Ok(())
    }

    /// Orderly close. The master finishes what it has queued, and what the slave has, for no
    /// longer than `disc_drain_s` from now (ADR-0072) or its patience with nothing moving
    /// (ADR-0039), then sends DISC; the slave asks to leave in its next answer and the master
    /// closes the session.
    pub fn disconnect(&mut self) {
        self.disconnect_within(None);
    }

    /// [`disconnect`](Self::disconnect), waiting no longer than `drain_s` for what is queued
    /// (`None`: `disc_drain_s`): 0 leaves at the master's next opportunity with what it has not
    /// delivered left undelivered — the Test, whose last queued bytes are its ladder's filler
    /// (ADR-0076).
    pub fn disconnect_within(&mut self, drain_s: Option<f64>) {
        if self.state == State::Idle {
            return;
        }
        self.disc_requested = true;
        if let Some(drain) = drain_s {
            self.leave_drain_s = drain.max(0.0);
        }
        if self.leave_since.is_none() {
            self.leave_since = Some(self.now);
        }
        if drain_s.is_none() {
            self.give_up_if_hopeless();
        }
        if self.role == Role::Slave && self.window.is_some() {
            self.cause = "disconnect";
            self.try_window();
        }
    }

    /// A disconnect whose queue could not go within the drain at this session's rate leaves it
    /// at once (ADR-0135). On 2026-11-24 Winlink Express gave up on a 52 kB file after five
    /// minutes, with 43.7 kB queued at 224 bit/s, and the drain sent on for 70 s: 1.7 kB of a
    /// message nobody would ever have whole. A queue that would go in time — the `FQ` a program
    /// writes before it asks to leave — still goes first, as ADR-0072 has it; so does any queue
    /// before the session's rate is known ([`RATE_KNOWN_AFTER_S`]). The bytes stay counted as
    /// undelivered, so a program is not told its message went.
    fn give_up_if_hopeless(&mut self) {
        if self.abandoned {
            return;
        }
        let left = self.tx_undelivered_bytes();
        let (Some(rate), Some(need)) = (self.session_rate(), self.queue_finish_s()) else {
            return;
        };
        if left == 0 || need <= self.leave_drain_s {
            return;
        }
        let drain = self.leave_drain_s;
        self.abandoned = true;
        self.leave_drain_s = 0.0;
        self.event(
            "disconnect",
            format!(
                "{left} bytes not delivered: at this session's {:.0} bit/s they would take about \
                 {need:.0} s, more than the {drain:.0} s a disconnect waits for them; closing \
                 without them",
                rate * 8.0
            ),
        );
    }

    /// Drop the session now. A master says DISC from idle, on the floor, at its next
    /// opportunities, until one is answered or `leave_repeats` have gone; a slave, which never
    /// keys outside a slot, answers the old session's next header with a DISC in its slot
    /// (ADR-0052).
    pub fn abort(&mut self) {
        if self.state == State::Idle {
            return;
        }
        let was_master = self.role == Role::Master;
        self.cause = "abort";
        self.end_session("aborted", false);
        if was_master && self.left.is_some() {
            self.leave_repeats = self.config.leave_repeats;
            self.deadlines
                .set(Timer::Leave, self.now.max(self.hold_until));
        } else if was_master {
            self.identify_after_leaving();
        }
    }

    /// Queue bytes for the other station.
    pub fn send(&mut self, data: &[u8]) {
        self.tx_queue.extend(data.iter().copied());
        if self.role == Role::Slave && self.window.is_some() {
            self.cause = "send";
            self.try_window();
        }
        if self.reply_waiting && !data.is_empty() {
            // the program answers what it was handed: the master's next transmission carries
            // it, once the program has been quiet a moment, since a reply may come in pieces
            // (ADR-0135 §6)
            let at = (self.now + self.config.reply_quiet_s).min(self.reply_until);
            if at > self.now {
                self.deadlines.set(Timer::Proceed, at);
                return;
            }
            self.reply_waiting = false;
            self.deadlines.remove(Timer::Proceed);
            self.proceed();
        }
    }

    /// The least time between the other station's frames and this station radiating
    /// ([`GrantConfig::answer_gap_s`]): the daemon's, for the station it is calling or in a
    /// session with. From the next key as the master, the next answer as the slave.
    pub const fn set_answer_gap(&mut self, seconds: f64) {
        self.config.answer_gap_s = seconds.max(0.0);
    }

    /// This station's own new data goes at `mode` until unpinned, in bodies of at most
    /// `body_bytes` — the benches' and the tests'. The Test's ladder measures a rung with
    /// [`Self::measure`] instead.
    ///
    /// # Errors
    /// For a mode outside the table, or a body of no bytes.
    pub fn pin_mode(
        &mut self,
        mode: Option<usize>,
        body_bytes: Option<usize>,
    ) -> Result<(), &'static str> {
        if let Some(m) = mode
            && m >= self.timing.data_capacity.len()
        {
            return Err("mode is not in the table");
        }
        if body_bytes == Some(0) {
            return Err("body_bytes must be at least 1");
        }
        self.pinned = mode;
        self.pin_body = if mode.is_some() { body_bytes } else { None };
        Ok(())
    }

    /// The rung this station's own data is pinned at ([`Self::pin_mode`]), if any.
    #[must_use]
    pub const fn pinned_mode(&self) -> Option<usize> {
        self.pinned
    }

    /// Measure `mode` on the path to the other station (ADR-0077): `frames` frames of filler at
    /// it, in a transmission of their own as soon as all of this station's data is acknowledged
    /// — as many as the transmission holds — never delivered and never sent again. What the
    /// other station reports of them goes to [`Self::take_ladder`]; this station's data waits
    /// for the report. Asked again before it is sent, the later asking stands.
    ///
    /// # Errors
    /// For a mode outside the table, or no frames.
    pub fn measure(&mut self, mode: usize, frames: usize) -> Result<(), &'static str> {
        if mode >= self.timing.data_capacity.len() {
            return Err("mode is not in the table");
        }
        if frames == 0 {
            return Err("a measurement takes at least one frame");
        }
        self.measure_ask = Some((mode, frames));
        self.measure_again = false;
        if self.role == Role::Slave && self.window.is_some() {
            self.cause = "measure";
            self.try_window();
        }
        Ok(())
    }

    /// What the engine made of the last frame handed to [`Self::on_frame`], if it filed it as
    /// this session's data.
    #[must_use]
    pub const fn last_data(&self) -> Option<DataHeard> {
        self.last_data
    }

    /// A measurement is asked for and not yet reported.
    #[must_use]
    pub const fn measuring(&self) -> bool {
        self.measure_ask.is_some() || self.measure_out.is_some()
    }

    /// The slowest mode of a family that carries a connect body: what calls, acceptances,
    /// probes and their answers go at.
    ///
    /// # Panics
    /// If no mode of either family carries one.
    #[must_use]
    pub fn robust_mode(&self, floor: bool) -> usize {
        let need = CONNECT_BODY_8_BYTES + 5;
        for (mode, &bytes) in self.timing.data_capacity.iter().enumerate() {
            if self.timing.is_floor(mode) == floor && bytes >= need {
                return mode;
            }
        }
        assert!(floor, "no mode carries a connect frame");
        self.robust_mode(false)
    }

    /// Data frames of `frame_s` seconds one transmission may carry, one at least.
    #[must_use]
    pub fn burst_capacity(&self, frame_s: f64) -> usize {
        let mut count = self.config.max_data_frames.min(MAX_DATA);
        if let Some(limit) = self.config.max_burst_s
            && frame_s > 0.0
        {
            count = count.min(whole(limit / frame_s).max(1));
        }
        count
    }

    /// The longest a transmission may be on the air.
    pub const fn set_max_burst_s(&mut self, seconds: Option<f64>) {
        self.config.max_burst_s = seconds;
    }

    /// The fastest rung the rules allow.
    pub const fn set_ceiling(&mut self, rung: Option<usize>) {
        self.config.ceiling = rung;
    }

    /// [`set_ceiling`](Self::set_ceiling)'s rung.
    #[must_use]
    pub const fn ceiling(&self) -> Option<usize> {
        self.config.ceiling
    }

    /// The fastest rung this station uses, live.
    pub const fn set_max_mode(&mut self, rung: usize) {
        self.config.max_mode = rung;
    }

    /// How long after this station keys its radiation starts: the daemon's lead and the sound
    /// card's output latency, as the card reports it once it runs. What the engine keys an
    /// answer that much ahead of its slot by, and measures its own lateness against `KEY` with.
    pub const fn set_tx_latency_s(&mut self, seconds: f64) {
        self.timing.tx_latency_s = seconds;
    }

    /// This station's closing identifier's length for every callsign not given its own
    /// ([`GrantConfig::identifier_s`]): from the next call or acceptance on.
    pub const fn set_identifier_s(&mut self, seconds: f64) {
        self.config.identifier_s = seconds.max(0.0);
    }

    /// The closing identifier's length by callsign ([`GrantConfig::identifiers`]), 0 for a
    /// callsign that sends none: from the next call or acceptance on. A session keeps the length
    /// its call or acceptance declared, which is what the other station reckons with.
    pub fn set_identifiers<S: AsRef<str>>(&mut self, lengths: &[(S, f64)]) {
        self.config.identifiers = lengths
            .iter()
            .map(|(call, seconds)| (call.as_ref().trim().to_ascii_uppercase(), seconds.max(0.0)))
            .collect();
    }

    /// How the closing identifier goes (ADR-0127): from the next call or acceptance on, as the
    /// identifier's length is.
    pub const fn set_identify_by(&mut self, method: IdentifyBy) {
        self.config.identify_by = method;
    }

    /// The callsign the closing identifier owed names: the ended session's own, kept when it
    /// ended (ADR-0127), or the one this station calls as when nothing has been owed yet. A
    /// program that ran the session under a callsign of its own may have left before the
    /// identifier goes, and the station's callsigns gone back to its own with it; the identifier
    /// still names the session's (report 19 §6).
    #[must_use]
    pub fn identifier_call(&self) -> &str {
        if self.id_call.is_empty() {
            &self.my_call
        } else {
            &self.id_call
        }
    }

    /// The length a station that identifies in its data signal declares (ADR-0127 §2.3): its
    /// identification frames on the floor, in 0.5 s steps — the closing's family is not known
    /// at the call, and the floor's frames are the longer, so the other station's reckoning
    /// covers either. 0 for a callsign that sends nothing.
    #[must_use]
    pub fn data_identifier_s(&self, call: &str) -> f64 {
        let n = identification_frames(call).len() as f64;
        (n * self.ctl_s(true) * 2.0 - 1e-9).ceil() / 2.0
    }

    fn ident_for(&self, call: &str) -> f64 {
        let length = self
            .config
            .identifiers
            .get(&call.to_ascii_uppercase())
            .copied()
            .unwrap_or(self.config.identifier_s);
        if length > 0.0 && self.config.identify_by == IdentifyBy::Data {
            return self.data_identifier_s(call);
        }
        length
    }

    /// The other station's closing identifier's length, as its call or acceptance declared it:
    /// the session's, and kept once it ends, while the identifiers are still to go (ADR-0075). A
    /// recording runs on past the session's end until it has (ADR-0076).
    #[must_use]
    pub const fn peer_identifier_s(&self) -> f64 {
        self.peer_identifier_s
    }

    /// The family of the last frame this station sent: an identification frame the daemon sends
    /// on its own goes in it (ADR-0127 §2.2).
    #[must_use]
    pub const fn sent_floor(&self) -> bool {
        self.sent_floor
    }

    /// Whether a session's closing identifier is owed and not yet handed over: the daemon tells
    /// a host program the session is over only once it has gone out (ADR-0075).
    #[must_use]
    pub fn identifier_owed(&self) -> bool {
        self.id_owed > 0.0
    }

    /// This station's radio: how long after it stops sending it hears again — what the next
    /// call or acceptance declares.
    pub const fn set_turnaround_s(&mut self, seconds: f64) {
        self.config.turnaround_s = seconds;
    }

    /// The tries of the next call (ADR-0126 §7.4): the operator's setting, live.
    pub fn set_call_tries(&mut self, tries: usize) {
        self.config.call_tries = tries.max(1);
    }

    /// Another air from the next session on (ADR-0026).
    ///
    /// # Errors
    /// While a session, a call or a probe is running.
    pub fn set_air(
        &mut self,
        timing: PhyTiming,
        capabilities: u8,
        max_mode: Option<usize>,
    ) -> Result<(), &'static str> {
        if self.state != State::Idle || self.probing.is_some() {
            return Err("a session, a call or a probe is running");
        }
        self.move_to(timing, capabilities, max_mode);
        Ok(())
    }

    /// An unanswered call's next tries go out on another air, its tries and timers standing
    /// (ADR-0058).
    ///
    /// # Errors
    /// When no call is going out.
    pub fn move_call(
        &mut self,
        timing: PhyTiming,
        capabilities: u8,
        max_mode: Option<usize>,
    ) -> Result<(), &'static str> {
        if self.state != State::Connecting {
            return Err("no call is going out");
        }
        self.move_to(timing, capabilities, max_mode);
        Ok(())
    }

    fn move_to(&mut self, timing: PhyTiming, capabilities: u8, max_mode: Option<usize>) {
        self.timing = timing;
        self.config.capabilities = capabilities;
        if let Some(rung) = max_mode {
            self.config.max_mode = rung;
        }
        self.rate = rate_for(&self.timing).for_air(wide_air(&self.config));
        self.price_controllers();
    }

    // ── inputs ────────────────────────────────────────────────────────

    /// A transmission finished. `frames_end` is where its last frame ended on the air — the
    /// card's clock less the keying tail; `now` when not given. The slot a transmission granted
    /// is measured from it, as the other station measures it from the frames it hears end.
    pub fn on_tx_done(&mut self, now: f64, frames_end: Option<f64>) {
        self.now = self.now.max(now);
        let Some((granted, _, _)) = self.in_flight.pop_front() else {
            return;
        };
        let current = self.slot.as_ref().map(|s| (s.id, s.final_));
        if let (Some(id), Some((slot_id, false))) = (granted, current)
            && id == slot_id
        {
            if let Some(slot) = self.slot.as_mut() {
                slot.final_ = true;
            }
            self.open_slot(frames_end.unwrap_or(now));
        }
    }

    /// A transmission was cut — an abort, the key watchdog — before any frame of it could be
    /// read: its first frame a control frame not [`HEADER_UNDECODABLE_SHARE`] of the way out
    /// (10-step-3.md §3.6). The other station learned nothing from it, so it granted nothing.
    /// No slot waits on it, and what waited for this station's own transmission to end — the
    /// master's next key, an abort's DISC — waits only for the cut. Reported as ending where
    /// its frames would have ([`Self::on_tx_done`]), it held a Test's leaving DISC 29 s for the
    /// slot of a header nobody had read.
    pub fn on_tx_cut_unread(&mut self, now: f64) {
        self.now = self.now.max(now);
        let Some((granted, ident, measured)) = self.in_flight.pop_front() else {
            return;
        };
        self.owe_again(ident);
        self.ask_again(measured);
        let current = self.slot.as_ref().map(|s| (s.id, s.final_));
        if let (Some(id), Some((slot_id, false))) = (granted, current)
            && id == slot_id
        {
            self.slot = None;
            self.hold_until = self.now;
            if self.role == Role::Master
                && matches!(self.state, State::Connected | State::Disconnecting)
            {
                self.deadlines.set(Timer::Proceed, self.now);
            }
        }
    }

    /// The keying gate did not start a transmission: it would have begun past its `not_after`,
    /// and nothing of it was sent.
    pub fn on_tx_dropped(&mut self, now: f64) {
        self.now = self.now.max(now);
        if let Some((_, ident, measured)) = self.in_flight.pop_front() {
            self.owe_again(ident);
            self.ask_again(measured);
        }
        self.stats.dropped += 1;
    }

    /// A measurement that never reached the air is asked for again, not reported.
    const fn ask_again(&mut self, measured: bool) {
        if measured && self.measure_out.is_some() && self.measure_ask.is_none() {
            self.measure_ask = self.measure_out.take();
            self.measure_unheard = false;
        }
    }

    /// The daemon is holding this station's last transmission. A slot is absolute and a late
    /// answer is dropped by the gate, so what moves is only what waits for this station's own
    /// transmission to end: the master's next key, a call's next try, a probe's wait, a leaving
    /// DISC's repeat.
    pub fn on_tx_delayed(&mut self, seconds: f64) {
        if seconds <= 0.0 {
            return;
        }
        for entry in &mut self.deadlines.0 {
            if !matches!(entry.0, Timer::Link | Timer::Answer) {
                entry.1 += seconds;
            }
        }
        self.hold_until += seconds;
    }

    /// Time passes.
    pub fn tick(&mut self, now: f64) {
        self.now = self.now.max(now);
        let mut order = self.deadlines.0.clone();
        // stable, so timers due together keep the order they were first armed in
        order.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        for (timer, _) in order {
            if self.deadlines.get(timer).unwrap_or(f64::INFINITY) <= self.now + 1e-9 {
                self.deadlines.remove(timer);
                self.cause = timer.cause();
                self.expire(timer);
            }
        }
    }

    /// A frame announced and not yet decoded. Inside a session it changes nothing: only decoded
    /// content does (ADR-0069 §2.5). A caller or a prober takes it as carrier — its next try,
    /// or its giving up, waits past the frame, which may be the answer.
    pub fn on_preamble(&mut self, t_start: f64, now: f64, frame_s: Option<f64>) {
        self.now = self.now.max(now);
        if self.state != State::Connecting && self.probing.is_none() {
            return;
        }
        let length = frame_s.unwrap_or_else(|| self.timing.data_frame_s_for(0));
        let clear = t_start + length + self.budget(true) + self.config.guard_s;
        if let Some(due) = self.deadlines.get(Timer::Connect)
            && self.connect_tries > 0
        {
            self.deadlines.set(Timer::Connect, due.max(clear));
        }
        if let Some(due) = self.deadlines.get(Timer::Probe)
            && !self.probe_unsent
        {
            self.deadlines.set(Timer::Probe, due.max(clear));
        }
    }

    /// A frame detected, decoded or not.
    pub fn on_frame<F: SoftFrame>(&mut self, frame: &F, now: f64) {
        self.now = self.now.max(now);
        self.cause = "frame";
        self.last_data = None;
        let heard = Heard::of(frame);
        let (payload, _) = frame.decode(None);
        if frame.container() == Container::Control {
            // a control frame not read changes nothing
            let Some(payload) = payload else { return };
            if is_acceptance(&payload) {
                if let Ok(acc) = AcceptFrame::decode(&payload) {
                    self.on_acceptance(&acc, &heard);
                }
                return;
            }
            if is_identification(&payload) {
                // no session's: it changes no session state (ADR-0127 §2.4)
                if let Ok(ident) = IdentFrame::decode(&payload) {
                    self.on_identification(ident, &heard);
                }
                return;
            }
            if let Ok(ctl) = GrantFrame::decode(&payload) {
                self.on_control(&ctl, &heard);
            }
            return;
        }
        if let Some(payload) = &payload
            && !self.outside(payload, &heard)
        {
            return;
        }
        if !matches!(self.state, State::Connected | State::Disconnecting) {
            return;
        }
        if payload.is_none() && !heard.trusted {
            return; // untrusted and unread: nothing at all
        }
        if heard.floor != self.timing.is_floor(heard.mode) {
            self.stats.frames_failed += 1; // the chips are noise
        } else if self.role == Role::Master {
            self.master_data(frame, &heard, payload.is_some());
        } else if self.role == Role::Slave {
            self.slave_data(frame, &heard, payload.is_some());
        }
    }

    /// Handle a decoded DATA frame that is no session data — a call, an acceptance, a probe or
    /// its answer — and `true` only for this session's data.
    fn outside(&mut self, payload: &[u8], frame: &Heard) -> bool {
        let Ok((header, body)) = decode_data(payload) else {
            return false;
        };
        match header.kind {
            DataKind::ConnectReq => {
                self.on_request(header, &body, frame);
                false
            }
            // protocol 12's acceptance; since 13 an acceptance is a control frame
            DataKind::ConnectAck => false,
            DataKind::Probe | DataKind::ProbeAck => {
                self.on_probe(header.kind, &body, frame);
                false
            }
            // a beacon or a datagram is nobody's session's, whatever its session byte says
            kind => !kind.outside_sessions() && header.session == self.session,
        }
    }

    // ── timers ────────────────────────────────────────────────────────

    fn expire(&mut self, timer: Timer) {
        match timer {
            Timer::Link => {
                // whole exchanges of the size in use now: the answer that last armed the
                // timer may have moved the link to the floor, whose exchanges are three times
                // as long
                let due = self.heard_at + self.silence_limit();
                if due > self.now {
                    self.deadlines.set(Timer::Link, due);
                } else {
                    self.end_session("link timeout", false);
                }
            }
            Timer::Connect => {
                if self.now < self.hold_until - 1e-9 {
                    // a closing identifier went first
                    self.deadlines.set(Timer::Connect, self.hold_until);
                } else {
                    self.retry_connect();
                }
            }
            Timer::Probe => {
                if self.probe_unsent && self.now < self.hold_until - 1e-9 {
                    self.deadlines.set(Timer::Probe, self.hold_until);
                } else if self.probe_unsent {
                    self.send_probe();
                } else if let Some(remote) = self.probing.take() {
                    self.event("probe", format!("{remote}: no answer"));
                }
            }
            Timer::Proceed => self.proceed(),
            Timer::Answer => self.key_answer(),
            Timer::Leave => self.repeat_leave(),
            Timer::Ident => self.send_identifier(),
        }
    }

    fn event(&mut self, name: &'static str, detail: String) {
        self.actions.push(Action::Event { name, detail });
    }

    // ── timing ────────────────────────────────────────────────────────

    fn budget(&self, floor: bool) -> f64 {
        self.config.decode_budget_s[usize::from(floor)]
    }

    const fn own_latency(&self) -> f64 {
        self.timing.tx_latency_s
    }

    /// Where the slot granted by a transmission ending at `end` starts, as both stations
    /// reckon it (07-protocol-8.md §3.1).
    fn slot_start(&self, end: f64, floor: bool, level: usize, granter_turnaround: f64) -> f64 {
        let cfg = &self.config;
        let gap = (self.budget(floor) + cfg.key_s).max(granter_turnaround) + cfg.guard_s;
        end + gap + cfg.levels_s[level.min(cfg.levels_s.len() - 1)]
    }

    /// The earliest this station keys after the other's transmission ends at `end`: with its
    /// last frame decoded, and radiating no sooner than the other hears again (§3.2). The
    /// keying latency counted is this station's own, never more than the protocol's.
    fn after(&self, end: f64, floor: bool, other_turnaround: f64) -> f64 {
        let lead = self.config.key_s.min(self.own_latency());
        end + self.budget(floor).max(other_turnaround - lead) + self.config.guard_s
    }

    /// How long after the other station's frames this station's radiation waits: the other's
    /// declared turnaround, or the answer gap when that is longer.
    const fn peer_wait_s(&self) -> f64 {
        self.peer_turnaround_s.max(self.config.answer_gap_s)
    }

    /// The gap level this station asks for as the slave: what its own lateness needs, and at
    /// least what starts its slots the answer gap after the master's frames.
    fn asked_level(&self) -> usize {
        let gap = self.config.answer_gap_s;
        if gap <= 0.0 {
            return self.need_level;
        }
        let base = [false, true]
            .into_iter()
            .map(|floor| (self.budget(floor) + self.config.key_s).max(self.peer_turnaround_s))
            .fold(f64::INFINITY, f64::min);
        self.need_level
            .max(self.level_for(gap - base - self.config.guard_s))
    }

    /// The smallest gap level at least `extra_s` long.
    fn level_for(&self, extra_s: f64) -> usize {
        self.config
            .levels_s
            .iter()
            .position(|&step| extra_s <= step + 1e-9)
            .unwrap_or(self.config.levels_s.len() - 1)
    }

    fn ctl_s(&self, floor: bool) -> f64 {
        self.timing.control_frame_s_for(floor)
    }

    fn frame_s(&self, floor: bool) -> f64 {
        match self.timing.floor_data_frame_s {
            Some(long) if floor => long,
            _ => self.timing.data_frame_s,
        }
    }

    fn robust_frame_s(&self, floor: bool) -> f64 {
        self.timing.data_frame_s_for(self.robust_mode(floor))
    }

    fn window_s(&self, floor: bool, index: usize) -> f64 {
        self.config.open_window_s[usize::from(floor)] * f64::from(1u32 << index.min(16))
    }

    /// One whole exchange of the size in use: two full transmissions at the rungs the link runs
    /// at with their control frames, the gaps at the highest level and the slack — or an idle
    /// exchange's longest open window, whichever is longer.
    #[allow(clippy::cast_precision_loss)]
    fn exchange_s(&self) -> f64 {
        let burst_floor = self.timing.is_floor(self.burst_mode());
        let peer_floor = self.last_rx_mode.map(|m| self.timing.is_floor(m));
        let floor = burst_floor || peer_floor == Some(true) || self.hdr_floor;
        let frame = peer_floor.map_or(self.frame_s(burst_floor), |f| {
            self.frame_s(burst_floor).max(self.frame_s(f))
        });
        let gap = self.slot_start(
            0.0,
            true,
            self.config.levels_s.len() - 1,
            self.peer_turnaround_s,
        ) + self.config.slack_s;
        let busy = 2.0 * (self.ctl_s(floor) + self.burst_capacity(frame) as f64 * frame + gap);
        let idle = self.ctl_s(true) + self.window_s(true, self.config.window_doublings) + 2.0 * gap;
        busy.max(idle)
    }

    fn link_timeout(&self) -> f64 {
        self.config
            .link_timeout_s
            .max(self.config.link_timeout_exchanges * self.exchange_s())
    }

    /// How long silence keeps the session: the link timeout, or, at a called station that has
    /// decoded nothing of its caller but the call since its acceptance, at most
    /// `unheard_caller_s` (ADR-0146). The left session is remembered for the whole link timeout
    /// all the same, so a caller's header that comes late is answered with a DISC.
    fn silence_limit(&self) -> f64 {
        if self.role == Role::Slave && !self.caller_heard {
            let unheard = self
                .config
                .unheard_caller_s
                .max(self.config.unheard_caller_exchanges * self.exchange_s());
            unheard.min(self.link_timeout())
        } else {
            self.link_timeout()
        }
    }

    fn disc_patience(&self) -> f64 {
        self.config
            .disc_patience_s
            .max(self.config.disc_patience_exchanges * self.exchange_s())
    }

    /// A decoded frame of the session: the link is alive, and what it read of the path's echo
    /// goes to the rate controller (ADR-0087) — the acceptance first. Any frame but a call says
    /// the caller read the acceptance (ADR-0146).
    fn heard(&mut self, frame: &Heard) {
        self.caller_heard = true;
        self.heard_any(frame);
    }

    /// A call of the session decoded: heard as [`Self::heard`], saying nothing of whether the
    /// caller read the acceptance (ADR-0146).
    fn heard_call(&mut self, frame: &Heard) {
        self.heard_any(frame);
    }

    fn heard_any(&mut self, frame: &Heard) {
        self.heard_db = Some(frame.snr_db);
        self.heard_recent.push(frame.snr_db);
        let keep = self.config.family_readings;
        if self.heard_recent.len() > keep {
            self.heard_recent.drain(..self.heard_recent.len() - keep);
        }
        self.price();
        self.rate.observe_echo(frame.echo, frame.snr_db);
        self.heard_at = self.now;
        self.deadlines
            .set(Timer::Link, self.now + self.silence_limit());
    }

    /// The rate controller ranks rungs per second of a whole exchange: what one
    /// costs beyond its data frames, by the protocol's lengths — a control frame each way and
    /// the two gaps (the decode budgets are the families' alike) — and the frames a full
    /// transmission at each rung carries (the model's `_delivery_controller`).
    fn price_controllers(&mut self) {
        let (floor_s, ordinary_s, gap_s, burst) = self.exchange_prices();
        self.rate
            .price_exchanges(floor_s, ordinary_s, gap_s, &burst);
    }

    /// What an exchange costs beyond its data frames on this air, for a rate controller: a
    /// control frame each way (floor, ordinary), the two gaps, and how many frames of each rung
    /// a transmission holds.
    fn exchange_prices(&self) -> (f64, f64, f64, Vec<usize>) {
        let floor_s = self.ctl_s(true);
        let ordinary_s = self.ctl_s(false);
        let gap_s = self.slot_start(0.0, true, 0, 0.0) + self.after(0.0, true, 0.0);
        let burst: Vec<usize> = (0..self.timing_rungs())
            .map(|m| self.burst_capacity(self.timing.data_frame_s_for(m)))
            .collect();
        (floor_s, ordinary_s, gap_s, burst)
    }

    /// The rungs of this air's table.
    fn timing_rungs(&self) -> usize {
        if self.timing.mode_threshold_db.is_empty() {
            crate::rate::AWGN_THRESHOLD_DB.len()
        } else {
            self.timing.mode_threshold_db.len()
        }
    }

    /// The families both stations' control frames go in now — this station's own and the one
    /// it asks of the other — for the rate controller, which prices a transmission at any rung
    /// with them (the model's `_price`).
    fn price(&mut self) {
        let own = if self.role == Role::Master {
            self.hdr_floor
        } else {
            self.ans_sticky
        };
        let other = self.wants_floor();
        self.rate.set_families(own, other);
    }

    // ── rate and family ───────────────────────────────────────────────

    fn cap(&self) -> usize {
        self.config
            .ceiling
            .map_or(self.config.max_mode, |c| self.config.max_mode.min(c))
    }

    fn floor_only(&self) -> bool {
        self.config.ceiling.is_some_and(|c| self.timing.is_floor(c))
    }

    /// The rung this station's data goes at: the pinned rung of a bench or the Test's ladder,
    /// else the rate controller's ([`Self::own_choice`]).
    fn burst_mode(&self) -> usize {
        self.pinned
            .map_or_else(|| self.own_choice(), |pinned| pinned.min(self.cap()))
    }

    /// The rate controller's choice once it has a reading, the configured initial rung before
    /// (the model's `_own_choice`).
    fn own_choice(&self) -> usize {
        if self.rate.snr_db().is_none() {
            return self.config.initial_mode.min(self.cap());
        }
        self.rate.choice().min(self.cap())
    }

    /// The rate controller's try: the rung one new frame of this transmission goes at, or
    /// `None`.
    fn probe_rung(&self) -> Option<usize> {
        if self.pinned.is_some() {
            return None;
        }
        self.rate.probing().filter(|&probe| probe <= self.cap())
    }

    /// The other station's reading of this one, from a control frame: what the rate controller
    /// seeds from, the first time one comes.
    fn peer_reading(&mut self, snr_db: f64) {
        self.peer_snr_db = Some(snr_db);
        if self.rate.snr_db().is_none() {
            self.rate.seed(snr_db);
        }
    }

    fn ctl_threshold(&self) -> f64 {
        self.timing
            .control_threshold_db
            .unwrap_or(CONTROL_THRESHOLD_DB)[0]
    }

    /// Whether this station needs the other's control frames on the floor: it hears the other
    /// under the ordinary control frame's threshold plus a margin, or not yet at all.
    fn wants_floor(&self) -> bool {
        if self.timing.floor_modes == 0 {
            return false;
        }
        if self.floor_only() || self.heard_recent.is_empty() {
            return true;
        }
        let weakest = self
            .heard_recent
            .iter()
            .copied()
            .reduce(f64::min)
            .unwrap_or(f64::NEG_INFINITY);
        weakest < self.ctl_threshold() + self.config.answer_floor_margin_db
    }

    #[allow(clippy::cast_precision_loss)]
    fn hopeless(&self, mode: usize) -> bool {
        let (Some(peer), Some(threshold)) = (self.peer_snr_db, self.rate.threshold_db(mode)) else {
            return false;
        };
        let reach = threshold - 10.0 * (self.config.max_combines.max(1) as f64).log10();
        peer < reach - self.config.reencode_hopeless_db
    }

    fn fits(&self, body_len: usize, mode: usize) -> bool {
        let cap = data_capacity(self.timing.capacity(mode));
        body_len == cap || body_len + 2 <= cap
    }

    /// The rung a stranded frame goes at from now on: the most robust usable rung below
    /// `from_mode`, in the family of the recommendation `to_mode` and no faster than it, that
    /// its body fits (ADR-0085). Every data frame of a family is as long as the others, so a
    /// slower rung than the recommendation costs that frame no air, and the recommendation may
    /// name a rung the path has never carried. A body that fits nothing there goes in pieces
    /// ([`split_rung`](Self::split_rung)): a rung above the recommendation strands it again
    /// (ADR-0086).
    fn reencode_target(&self, body_len: usize, from_mode: usize, to_mode: usize) -> Option<usize> {
        let floor = self.timing.is_floor(to_mode);
        self.rate.modes().iter().copied().find(|&mode| {
            mode < from_mode
                && mode <= to_mode
                && mode < self.timing.data_capacity.len()
                && self.timing.is_floor(mode) == floor
                && self.fits(body_len, mode)
        })
    }

    /// The rung a stranded frame whose body fits no rung up to the recommendation `to_mode`
    /// goes at in pieces: of the usable rungs below `from_mode`, in the recommendation's family
    /// and no faster than it, the one that cuts the body into the fewest pieces, and of those the
    /// most robust (ADR-0086). Every frame of a family is as long as the others, so the pieces
    /// are the air: a 50-byte body is two pieces at 500 Hz rung 2 and two at rung 1, which goes.
    fn split_rung(&self, body_len: usize, from_mode: usize, to_mode: usize) -> Option<usize> {
        let floor = self.timing.is_floor(to_mode);
        let mut best: Option<(usize, usize)> = None;
        for &mode in self.rate.modes() {
            if mode < from_mode
                && mode <= to_mode
                && mode < self.timing.data_capacity.len()
                && self.timing.is_floor(mode) == floor
                && data_capacity(self.timing.capacity(mode)) >= FRAGMENT_HEADER + 3
                && let Ok(parts) = pieces(&vec![0; body_len], self.timing.capacity(mode))
                && best.is_none_or(|(_, count)| parts.len() < count)
            {
                best = Some((mode, parts.len()));
            }
        }
        best.map(|(mode, _)| mode)
    }

    // ── keying ────────────────────────────────────────────────────────

    /// Hand a transmission over; returns where it ends on the air, as far as this engine knows.
    /// An identifier goes after the frames (ADR-0075).
    fn transmit(&mut self, mut frames: Vec<TxFrame>, keying: Keying, granting: Option<u64>) -> f64 {
        let carried = if frames.is_empty() {
            0.0
        } else {
            keying.identifier_s
        };
        let mut identifier_s = keying.identifier_s;
        let mut ident_frames = 0;
        if identifier_s > 0.0 && self.config.identify_by == IdentifyBy::Data {
            // the station's identification frames, in the family of its last frame (ADR-0127)
            let floor = frames
                .last()
                .map_or(self.sent_floor, |f| self.is_floor_tx(f));
            let call = self.identifier_call().to_owned();
            for ident in identification_frames(&call) {
                if let Ok(payload) = ident.encode() {
                    frames.push(TxFrame {
                        container: Container::Control,
                        payload: payload.to_vec(),
                        mode: 0,
                        rv: 0,
                        floor,
                        follows: 0,
                    });
                    ident_frames += 1;
                }
            }
            identifier_s = 0.0;
        }
        if let Some(last) = frames.last() {
            self.sent_floor = self.is_floor_tx(last);
        }
        // the frames' air time first, then the identifier: the model's association
        let frames_s: f64 = frames.iter().map(|f| self.timing.frame_s(f)).sum();
        let dur = identifier_s + frames_s;
        let measured = carries_measurement(&frames);
        self.actions.push(Action::Transmit {
            frames,
            duration_s: dur,
            cause: self.cause,
            not_after: keying.not_after,
            not_before: keying.not_before,
            identifier_s,
            ident_frames,
            listen_first: keying.listen_first,
        });
        self.in_flight.push_back((granting, carried, measured));
        self.stats.transmissions += 1;
        let mut on_air = self.now + self.own_latency();
        if let Some(earliest) = keying.not_before {
            on_air = on_air.max(earliest);
        }
        on_air + dur
    }

    fn is_floor_tx(&self, frame: &TxFrame) -> bool {
        if frame.container == Container::Control {
            frame.floor
        } else {
            self.timing.is_floor(frame.mode)
        }
    }

    fn control(ctl: &GrantFrame, floor: bool) -> TxFrame {
        TxFrame {
            container: Container::Control,
            payload: ctl.encode().to_vec(),
            mode: 0,
            rv: 0,
            floor,
            follows: 0,
        }
    }

    // ── slots this station grants ─────────────────────────────────────

    /// Key a transmission that grants a slot, and wait for the slot — placed from this engine's
    /// estimate of the transmission's end until `on_tx_done` says where it was.
    fn key_granting(&mut self, mut slot: Slot, frames: Vec<TxFrame>) {
        self.next_slot_id += 1;
        slot.id = self.next_slot_id;
        let id = slot.id;
        self.slot = Some(slot);
        let end = self.transmit(frames, Keying::default(), Some(id));
        self.open_slot(end);
    }

    fn open_slot(&mut self, end: f64) {
        let Some(slot) = self.slot.as_ref() else {
            return;
        };
        let start = self.slot_start(end, slot.last_floor, slot.level, slot.granter_turnaround_s);
        let end_max = start
            + slot.grant_s
            + if slot.open_window {
                0.0
            } else {
                self.config.slack_s
            };
        if let Some(slot) = self.slot.as_mut() {
            slot.tx_end = end;
            slot.start = start;
            slot.end_max = end_max;
        }
        self.arm_wait();
    }

    /// When this station may key again: a gap after the end a decoded frame of the slot stated,
    /// or after the slot's latest end when nothing of it was decoded (§3.2).
    fn slot_close(&self, slot: &Slot) -> f64 {
        if let Some(end) = slot.stated_end {
            return self.after(end, slot.stated_floor, self.peer_wait_s());
        }
        let end = slot.end_max + self.peer_late_s;
        self.after(end, slot.answer_floors.floor, self.peer_wait_s())
    }

    /// Arm what ends this station's wait for the slot it granted last.
    fn arm_wait(&mut self) {
        let Some(slot) = self.slot.as_ref() else {
            return;
        };
        let due = self.slot_close(slot);
        let kind = slot.kind;
        self.hold_until = due;
        if kind == SlotKind::Connect && self.state == State::Connecting {
            self.deadlines.set(Timer::Connect, due + self.call_jitter);
        } else if kind == SlotKind::Probe {
            if self.probing.is_some() && !self.probe_unsent {
                self.deadlines.set(Timer::Probe, due);
            }
        } else if self.role == Role::Master
            && matches!(self.state, State::Connected | State::Disconnecting)
        {
            self.deadlines.set(Timer::Proceed, self.now.max(due));
        }
    }

    /// A frame of the other station's is of the slot this station granted last if it began
    /// after the granting transmission ended: the other station keys only in a slot.
    fn in_slot(&self, frame: &Heard) -> bool {
        self.slot
            .as_ref()
            .is_some_and(|s| s.final_ && frame.t_start >= s.tx_end - 1e-9)
    }

    /// A decoded frame of the slot says where the other station's transmission ends.
    fn state_end(&mut self, end: f64, floor: bool) {
        let Some(slot) = self.slot.as_mut() else {
            return;
        };
        slot.heard = true;
        if slot.stated_end.is_none_or(|stated| end >= stated - 1e-9) {
            slot.stated_end = Some(end);
            slot.stated_floor = floor;
        }
        self.arm_wait();
    }

    // ── the call and the probe ────────────────────────────────────────

    /// The gap level a call grants its acceptance (capability bits 3–4): up one every second
    /// try, and the top level on the plan's last, so that a called station whose computer decodes
    /// or keys late, or whose radio holds its transmitter after a call, is reached before the call
    /// gives up (ADR-0126 §10).
    fn call_level(&self) -> usize {
        let top = self.config.levels_s.len() - 1;
        let tries = self.call_plan.len();
        if tries > 1 && self.connect_tries == tries - 1 {
            return top;
        }
        top.min(self.connect_tries / 2)
    }

    fn families(&self) -> Families {
        if self.timing.floor_modes > 0 {
            Families::both()
        } else {
            Families::of(false)
        }
    }

    fn data_frame(payload: Vec<u8>, mode: usize) -> TxFrame {
        TxFrame {
            container: Container::Data,
            payload,
            mode,
            rv: 0,
            floor: false,
            follows: 0,
        }
    }

    fn retry_connect(&mut self) {
        if self.state != State::Connecting {
            return;
        }
        if self.connect_tries >= self.call_plan.len() {
            self.end_session("no answer", false);
            return;
        }
        self.send_connect();
    }

    /// A call's tries (ADR-0126 §2.3, §7.4), `call_tries` of them unless `tries` says:
    /// both-ways tries when the station called was not heard lately; three quick tries and one
    /// fewer floor try when it was heard strong; floor tries when it was heard weak. With two:
    /// H H, C C C S, S S.
    fn plan_for(&self, heard_db: Option<f64>, tries: Option<usize>) -> Vec<u8> {
        let n = tries.unwrap_or(self.config.call_tries).max(1);
        if self.timing.floor_modes == 0 {
            return vec![b'C'; n];
        }
        if self.floor_only() {
            return vec![b'S'; n];
        }
        let Some(heard) = heard_db else {
            return vec![b'H'; n];
        };
        if heard >= self.ctl_threshold() + self.config.call_answer_margin_db {
            let mut plan = vec![b'C'; 3];
            plan.extend(std::iter::repeat_n(b'S', (n - 1).max(1)));
            return plan;
        }
        vec![b'S'; n]
    }

    /// The silent pause before the plan's last try (ADR-0126 §7): `call_pause_s` and a uniform
    /// part of up to that try's length (§9), so that two callers who met on one try seldom meet
    /// the same way on the next.
    fn pause_before_next(&mut self) -> f64 {
        let tries = self.call_plan.len();
        if tries > 1 && self.connect_tries == tries - 1 {
            let last = self.try_s(self.call_plan[tries - 1]);
            self.config.call_pause_s + self.rng.uniform(0.0, last)
        } else {
            0.0
        }
    }

    /// How many tries a call makes when its tries are to keep starting for at least `call_s`
    /// seconds (ADR-0129 §2.5): the fewest, from `call_tries` (or the call's own `tries`,
    /// ADR-0126 §12, which the caller keeps within 1 to [`MAX_CALL_TRIES`]) to
    /// [`MAX_CALL_TRIES`], whose tries before the pause start that far apart, the first to
    /// the last, in the plan `heard_db` chooses; `call_tries` with no `call_s`, and
    /// [`MAX_CALL_TRIES`] when even that many do not last so long.
    #[must_use]
    pub fn tries_lasting(
        &self,
        call_s: Option<f64>,
        heard_db: Option<f64>,
        tries: Option<usize>,
    ) -> usize {
        let least = tries.unwrap_or(self.config.call_tries).max(1);
        let Some(call_s) = call_s.filter(|&s| s > 0.0) else {
            return least;
        };
        for n in least..=MAX_CALL_TRIES {
            let starts = self.call_offsets(&self.plan_for(heard_db, Some(n)));
            if starts.len() >= 2 && starts[starts.len() - 2] - starts[0] >= call_s - 1e-9 {
                return n;
            }
        }
        least.max(MAX_CALL_TRIES)
    }

    /// When each try of a call of `plan` (`C`, `S` and `H` tries) starts, in seconds from the
    /// first's start, as this engine schedules a call nobody answers (ADR-0129 §2.3): each try's
    /// frames from its own latency, the slot it grants its acceptance at the try's level, the
    /// wait out of that slot as [`slot_close`](Self::slot_close) reckons it for a session that
    /// has not begun, and before the last try the pause at its longest. What a scanning station
    /// derives its dwell and linger from ([`call_gaps`](Self::call_gaps)), and
    /// [`tries_lasting`](Self::tries_lasting).
    #[must_use]
    pub fn call_offsets(&self, plan: &[u8]) -> Vec<f64> {
        let cfg = &self.config;
        let top = cfg.levels_s.len() - 1;
        let turnaround = self.declared_turnaround();
        let wait = cfg.answer_gap_s.max(0.0); // no turnaround heard from the other station yet
        let mut starts = vec![0.0];
        let Some(before_last) = plan.len().checked_sub(1) else {
            return starts;
        };
        for (i, &kind) in plan[..before_last].iter().enumerate() {
            let level = top.min(i / 2);
            let floors: &[bool] = match kind {
                b'C' => &[false],
                b'S' => &[true],
                _ => &[false, true],
            };
            let start = starts[starts.len() - 1];
            let end = start + self.own_latency() + self.try_s(kind);
            let slot = self.slot_start(end, kind != b'C', level, turnaround);
            let grant = floors.iter().map(|&f| self.ctl_s(f)).fold(0.0, f64::max);
            let end_max = slot + grant + cfg.slack_s;
            let mut due = self.after(end_max, floors.contains(&true), wait);
            if i + 2 == plan.len() {
                due += cfg.call_pause_s + self.try_s(plan[before_last]);
            }
            starts.push(due);
        }
        starts
    }

    /// Over every call this engine makes — each plan, 2 to [`MAX_CALL_TRIES`] tries — the
    /// longest gap between two tries' starts before the pause, and the longest of all (the
    /// pause's, at its longest): a scanning station's dwell and linger before its own move's
    /// deafness (ADR-0129 §2.3, rules 3 and 5).
    #[must_use]
    pub fn call_gaps(&self) -> (f64, f64) {
        let (mut before, mut longest) = (0.0_f64, 0.0_f64);
        for n in 2..=MAX_CALL_TRIES {
            for heard in [None, Some(f64::INFINITY), Some(f64::NEG_INFINITY)] {
                let starts = self.call_offsets(&self.plan_for(heard, Some(n)));
                let gaps: Vec<f64> = starts.windows(2).map(|w| w[1] - w[0]).collect();
                if let Some((_, first)) = gaps.split_last() {
                    before = first.iter().copied().fold(before, f64::max);
                }
                longest = gaps.iter().copied().fold(longest, f64::max);
            }
        }
        (before, longest)
    }

    /// The most a try of a call can be moved past a frame heard arriving
    /// ([`on_preamble`](Self::on_preamble)): the longest frame this station can be told of, from
    /// its start, and the wait after it. A scanning station's dwell covers it as well as the gaps
    /// between tries (ADR-0129 §9): a tone arrival on noise is heeded, and one had pushed a try
    /// past the gateway's visit to the caller's dial.
    #[must_use]
    pub fn call_deferral_s(&self) -> f64 {
        let t = &self.timing;
        let longest = t
            .data_frame_s
            .max(t.control_frame_s)
            .max(t.floor_data_frame_s.unwrap_or(0.0))
            .max(t.floor_control_frame_s.unwrap_or(0.0));
        longest + self.budget(true) + self.config.guard_s
    }

    /// This station's turnaround as a call states it: the connect body's quantised value, which
    /// is what the slot a try grants is reckoned from.
    fn declared_turnaround(&self) -> f64 {
        let body = ConnectBody {
            src: self.my_call.clone(),
            dst: self.my_call.clone(),
            caps: self.config.capabilities,
            version: PROTOCOL_VERSION,
            snr_db: None,
            turnaround_s: self.config.turnaround_s,
            identifier_s: 0.0,
        };
        body.encode()
            .ok()
            .and_then(|b| ConnectBody::decode(&b).ok())
            .map_or(self.config.turnaround_s, |b| b.turnaround_s)
    }

    /// A try's length: its OFDM part, its floor part, or both.
    fn try_s(&self, kind: u8) -> f64 {
        let ofdm = self.timing.data_frame_s_for(self.robust_mode(false));
        if kind == b'C' {
            return ofdm;
        }
        let floor = self.timing.data_frame_s_for(self.robust_mode(true));
        if kind == b'S' { floor } else { ofdm + floor }
    }

    /// A try of the call (ADR-0126 §7, §9): the connect request in a quick try (the robust
    /// OFDM data frame, an OFDM acceptance), a floor try (tone-24, a floor acceptance) or both
    /// back to back (either acceptance), the OFDM part stating one frame to follow; the slot
    /// sized for the longest acceptance the try allows; no random wait after it, but the pause
    /// before the last try.
    fn send_connect(&mut self) {
        let Some(&kind) = self.call_plan.get(self.connect_tries) else {
            return;
        };
        let level = self.call_level();
        let body = ConnectBody {
            src: self.my_call.clone(),
            dst: self.remote_call.clone(),
            caps: with_level(self.config.capabilities, u8::try_from(level).unwrap_or(3)),
            version: PROTOCOL_VERSION,
            snr_db: None,
            turnaround_s: self.config.turnaround_s,
            identifier_s: self.my_ident_s,
        };
        let Ok(body) = body.encode() else { return };
        let Ok(stated) = ConnectBody::decode(&body) else {
            return;
        };
        let header = DataHeader {
            kind: DataKind::ConnectReq,
            seq: 0,
            session: self.session,
            piece: None,
        };
        let mut frames = Vec::new();
        let parts: &[(bool, u8)] = match kind {
            b'C' => &[(false, 0)],
            b'S' => &[(true, 0)],
            _ => &[(false, 1), (true, 0)],
        };
        for &(floor, follows) in parts {
            let mode = self.robust_mode(floor);
            let Ok(payload) = encode_data(&header, &body, self.timing.capacity(mode)) else {
                return;
            };
            let mut frame = Self::data_frame(payload, mode);
            frame.follows = follows;
            frames.push(frame);
        }
        let families = match kind {
            b'C' => Families::of(false),
            b'S' => Families::of(true),
            _ => Families::both(),
        };
        self.connect_tries += 1;
        self.call_jitter = self.pause_before_next();
        let mut slot = Slot::new(
            SlotKind::Connect,
            families.max_of(|f| self.ctl_s(f)),
            kind != b'C',
            families,
        );
        slot.level = level;
        slot.granter_turnaround_s = stated.turnaround_s;
        self.key_granting(slot, frames);
    }

    /// A call's connect body, if it calls this station in its version and bandwidth
    /// (ADR-0126 §7); said and `None` otherwise.
    fn call_for_us(&mut self, body: &[u8]) -> Option<ConnectBody> {
        let req = ConnectBody::decode(body).ok()?;
        if !self.callsigns.contains(&req.dst) {
            return None;
        }
        if req.version != PROTOCOL_VERSION {
            self.event(
                "ignored",
                format!("{} calls with link protocol {}", req.src, req.version),
            );
            return None;
        }
        if bandwidth_code(req.caps) != bandwidth_code(self.config.capabilities) {
            let mismatch = self.mismatch(req.caps);
            self.event(
                "ignored",
                format!("{} calls in another bandwidth{mismatch}", req.src),
            );
            return None;
        }
        Some(req)
    }

    /// A call heard in a session: `true` when it ends the session and is answered as from
    /// idle (the peer under a new session number), `false` otherwise — a try whose acceptance was
    /// not read is answered again in its own slot, on the floor for a both-ways try (ADR-0126 §9).
    fn called_again(
        &mut self,
        src: &str,
        session: u8,
        frame: &Heard,
        timing: (f64, f64, bool),
    ) -> bool {
        let (start, end, floor) = timing;
        if self.role != Role::Slave || src != self.remote_call {
            return false; // another station's call: this one is in a session
        }
        if session == self.session {
            if self.m_end.is_none() && self.grant.is_none() {
                self.heard_call(frame);
                self.schedule_acceptance(session, frame, start, end, floor);
            }
            return false;
        }
        self.end_session(&format!("{src} called again"), false);
        true
    }

    /// A try of a call heard (ADR-0126 §7).
    fn on_request(&mut self, header: DataHeader, body: &[u8], frame: &Heard) {
        let Some(req) = self.call_for_us(body) else {
            return;
        };
        let both = !frame.floor && frame.follows.unwrap_or(0) >= 1;
        let end = if both {
            frame.t_end + self.timing.data_frame_s_for(self.robust_mode(true))
        } else {
            frame.t_end
        };
        let start = self.slot_start(
            end,
            both || frame.floor,
            usize::from(level_of(req.caps)),
            req.turnaround_s,
        );
        let floor = self.acceptance_floor(frame, both);
        // a both-ways try heard again says the acceptance was lost: the floor's outlasts a VOX
        // hold and comes through an echo, and its caller listens for it (ADR-0126 §9)
        let again = floor || (both && self.timing.floor_modes > 0);
        if matches!(self.state, State::Connected | State::Disconnecting)
            && !self.called_again(&req.src, header.session, frame, (start, end, again))
        {
            return;
        }
        if start < self.hold_until - 1e-9 || self.probing.is_some() {
            return;
        }
        if self.state == State::Connecting {
            if req.src == self.remote_call && self.my_call > self.remote_call {
                return; // simultaneous calls: the higher callsign keeps calling
            }
            self.deadlines.remove(Timer::Connect);
        }
        self.drop_identifier();
        self.my_call.clone_from(&req.dst);
        self.remote_call.clone_from(&req.src);
        self.session = header.session;
        self.left = None;
        self.deadlines.remove(Timer::Leave);
        self.reset_session();
        self.my_ident_s = self.ident_for(&req.dst);
        self.peer_capabilities = req.caps & !CAP_LEVEL_MASK;
        self.peer_turnaround_s = req.turnaround_s;
        self.peer_identifier_s = req.identifier_s;
        self.peer_caller_code = caller_code(&req.src).unwrap_or(0);
        self.state = State::Connected;
        self.role = Role::Slave;
        self.up_since = Some(self.now);
        self.heard_call(frame);
        self.measure_lateness(frame);
        self.ans_sticky = floor;
        let remote = self.remote_call.clone();
        self.event("connected", format!("{remote} (slave)"));
        self.event("role", "slave".to_owned());
        self.schedule_acceptance(header.session, frame, start, end, floor);
    }

    /// The acceptance's family (ADR-0126 §7): a quick try's in OFDM, the only one its caller
    /// listens for; a floor try's on the floor; a both-ways try's in OFDM only when its OFDM part
    /// was read `call_answer_margin_db` over the OFDM control frame's threshold.
    fn acceptance_floor(&self, frame: &Heard, both: bool) -> bool {
        if self.timing.floor_modes == 0 {
            return false;
        }
        if frame.floor || self.floor_only() {
            return true;
        }
        if !both {
            return false;
        }
        frame.snr_db < self.ctl_threshold() + self.config.call_answer_margin_db
    }

    fn schedule_acceptance(
        &mut self,
        session: u8,
        frame: &Heard,
        start: f64,
        end: f64,
        floor: bool,
    ) {
        #[allow(clippy::cast_possible_truncation)]
        let key = (session, (end * 100.0).round() as i64);
        if self.call_answered == Some(key) {
            return; // the other part of a both-ways try already answered
        }
        self.call_answered = Some(key);
        let mut answer = Answer::new(
            AnswerKind::ConnectAck,
            start,
            start + self.config.slack_s,
            floor,
        );
        answer.session = self.session;
        answer.anchor = end;
        answer.snr_db = Some(frame.snr_db);
        self.schedule(answer);
    }

    fn send_acceptance(&mut self, answer: &Answer) {
        if self.session != answer.session || self.role != Role::Slave {
            return;
        }
        let ctl = AcceptFrame {
            caller: self.peer_caller_code,
            session: self.session,
            level: u8::try_from(self.asked_level()).unwrap_or(3),
            snr_db: answer.snr_db,
            bandwidth: bandwidth_code(self.config.capabilities),
            version: PROTOCOL_VERSION,
            turnaround_s: self.config.turnaround_s,
            identifier_s: self.my_ident_s,
            compression: self.config.capabilities & CAP_COMPRESSION != 0,
        };
        let frame = TxFrame {
            container: Container::Control,
            payload: ctl.encode().to_vec(),
            mode: 0,
            rv: 0,
            floor: answer.floor,
            follows: 0,
        };
        self.transmit(vec![frame], Keying::answering(answer, 0.0), None);
    }

    fn on_acceptance(&mut self, acc: &AcceptFrame, frame: &Heard) {
        if self.state != State::Connecting || acc.session != self.session {
            return;
        }
        if caller_code(&self.my_call).ok() != Some(acc.caller) {
            return;
        }
        let remote = self.remote_call.clone();
        if acc.bandwidth != bandwidth_code(self.config.capabilities) {
            self.event("ignored", format!("{remote} answers in another bandwidth"));
            return;
        }
        if acc.version != PROTOCOL_VERSION {
            self.event(
                "ignored",
                format!("{remote} answers with link protocol {}", acc.version),
            );
            return;
        }
        self.deadlines.remove(Timer::Connect);
        self.peer_capabilities = acc.capabilities();
        self.peer_turnaround_s = acc.turnaround_s;
        self.peer_identifier_s = acc.identifier_s;
        self.level_asked = usize::from(acc.level);
        self.state = State::Connected;
        self.role = Role::Master;
        self.up_since = Some(self.now);
        self.heard(frame);
        if let Some(snr) = acc.snr_db {
            self.peer_snr_db = Some(snr);
            self.rate.seed(snr);
            if self.timing.floor_modes > 0 {
                self.hdr_floor = self.floor_only()
                    || snr < self.ctl_threshold() + self.config.answer_floor_margin_db;
            }
        }
        self.possible = Families::of(frame.floor);
        self.event("connected", format!("{remote} (master)"));
        self.event("role", "master".to_owned());
        if self.slot.is_some() && self.in_slot(frame) {
            self.state_end(frame.t_end, frame.floor);
        } else {
            self.arm_wait();
        }
    }

    /// The probe goes on the tone floor (ADR-0016). It carries no turnaround: its level covers
    /// this station's own.
    fn send_probe(&mut self) {
        self.probe_unsent = false;
        let Some(remote) = self.probing.clone() else {
            return;
        };
        let level =
            self.level_for(self.config.turnaround_s - self.budget(true) - self.config.key_s);
        let body = ProbeBody {
            src: self.my_call.clone(),
            dst: remote,
            snr_db: None,
            caps: with_level(self.config.capabilities, u8::try_from(level).unwrap_or(3)),
        };
        let mode = self.robust_mode(true);
        let header = DataHeader {
            kind: DataKind::Probe,
            seq: 0,
            session: 0,
            piece: None,
        };
        let Ok(body) = body.encode() else { return };
        let Ok(payload) = encode_data(&header, &body, self.timing.capacity(mode)) else {
            return;
        };
        let families = self.families();
        let mut slot = Slot::new(
            SlotKind::Probe,
            families.max_of(|f| self.robust_frame_s(f)),
            self.timing.is_floor(mode),
            families,
        );
        slot.level = level;
        self.key_granting(slot, vec![Self::data_frame(payload, mode)]);
    }

    fn on_probe(&mut self, kind: DataKind, body: &[u8], frame: &Heard) {
        let Ok(pb) = ProbeBody::decode(body) else {
            return;
        };
        if kind == DataKind::Probe {
            if !self.callsigns.contains(&pb.dst) || self.state != State::Idle {
                return; // a session's frames matter more than a question from outside it
            }
            if self.probing.is_some() {
                return;
            }
            let start = self.slot_start(
                frame.t_end,
                frame.floor,
                usize::from(level_of(pb.caps)),
                0.0,
            );
            if start < self.hold_until - 1e-9 {
                return;
            }
            // answered across bandwidths too, on the floor both airs share (ADR-0035)
            let across = bandwidth_code(pb.caps) != bandwidth_code(self.config.capabilities);
            self.my_call.clone_from(&pb.dst);
            self.stats.probes_answered += 1;
            let mismatch = self.mismatch(pb.caps);
            self.event(
                "probed",
                format!("{} at {:.1} dB{mismatch}", pb.src, frame.snr_db),
            );
            let mut answer = Answer::new(
                AnswerKind::ProbeAck,
                start,
                start + self.config.slack_s,
                self.timing.floor_modes > 0 && (across || frame.floor || self.floor_only()),
            );
            answer.remote = pb.src;
            answer.snr_db = Some(frame.snr_db);
            answer.anchor = frame.t_end;
            self.schedule(answer);
            return;
        }
        if self.probing.as_deref() != Some(pb.src.as_str()) || pb.dst != self.my_call {
            return;
        }
        self.deadlines.remove(Timer::Probe);
        self.probing = None;
        self.stats.probe_replies += 1;
        self.last_probe = Some(ProbeResult {
            remote: pb.src.clone(),
            heard_there_db: pb.snr_db,
            heard_here_db: frame.snr_db,
            bandwidth_hz: bandwidth_hz_of(pb.caps),
        });
        let theirs = pb
            .snr_db
            .map_or_else(|| "?".to_owned(), |snr| format!("{snr:.0}"));
        let mismatch = self.mismatch(pb.caps);
        self.event(
            "probe",
            format!(
                "{} hears us at {theirs} dB, heard at {:.1} dB{mismatch}",
                pb.src, frame.snr_db
            ),
        );
        if self
            .slot
            .as_ref()
            .is_some_and(|s| s.kind == SlotKind::Probe)
            && self.in_slot(frame)
        {
            self.state_end(frame.t_end, frame.floor);
        }
    }

    fn mismatch(&self, caps: u8) -> String {
        if bandwidth_code(caps) == bandwidth_code(self.config.capabilities) {
            return String::new();
        }
        let named = |hz: Option<usize>| {
            hz.map_or_else(
                || "an unknown bandwidth".to_owned(),
                |hz| format!("{hz} Hz"),
            )
        };
        format!(
            " — runs {}, this station {}",
            named(bandwidth_hz_of(caps)),
            named(bandwidth_hz_of(self.config.capabilities))
        )
    }

    // ── control frames ────────────────────────────────────────────────

    fn on_control(&mut self, ctl: &GrantFrame, frame: &Heard) {
        if matches!(self.state, State::Idle | State::Connecting) {
            self.answer_left(ctl, frame);
            return;
        }
        if ctl.session != self.session & 0x7F {
            return;
        }
        if self.role == Role::Master {
            self.master_control(ctl, frame);
        } else {
            self.slave_control(ctl, frame);
        }
    }

    // ── the master ────────────────────────────────────────────────────

    fn master_control(&mut self, ctl: &GrantFrame, frame: &Heard) {
        if !self.in_slot(frame) {
            return; // a frame of a slot already closed: its timing is nothing's now
        }
        self.heard(frame);
        if let Some(snr) = ctl.snr_db {
            self.peer_reading(snr);
        }
        match ctl.kind {
            GrantKind::DiscAck => {
                if self.state == State::Disconnecting {
                    // the slave's closing identifier follows its DISC_ACK, as long as it
                    // declared (ADR-0075): its transmission ends there, and the master's
                    // identifier goes after it, whatever the slot's latest end
                    self.state_end(frame.t_end + self.peer_identifier_s, frame.floor);
                    let reason = if self.peer_left {
                        "peer disconnected"
                    } else {
                        "closed"
                    };
                    self.end_session(reason, false);
                }
                return;
            }
            GrantKind::Disc => {
                // the slave has left (an abort, a left session's answer). The master closes
                // with a DISC of its own, whose slot carries the slave's closing identifier
                // (ADR-0075); ended here, neither station's identifier had a place both could
                // count on
                self.peer_left = true;
                self.state = State::Disconnecting;
                self.state_end(frame.t_end, frame.floor);
                return;
            }
            GrantKind::Header => return,
            GrantKind::Answer => {}
        }
        if let Some(slot) = self.slot.as_ref()
            && !slot.open_window
        {
            let late = frame.t_start - slot.start - self.config.slack_s;
            if late > self.peer_late_s {
                self.peer_late_s = late;
            } else {
                self.peer_late_s = 0.0f64.max(late).max(self.peer_late_s - 0.1);
            }
        }
        self.take_ack(ctl, true);
        self.slave_want = Some(usize::from(ctl.n));
        self.want_decoded = 0;
        self.level_asked = usize::from(ctl.level);
        self.hdr_floor = ctl.fam || self.floor_only();
        self.possible = Families::of(frame.floor);
        self.slave_leaves = ctl.flag;
        if ctl.flag && self.leave_since.is_none() {
            self.leave_since = Some(self.now);
        }
        if ctl.count == 0 {
            self.slave_floor_only = ctl.data_floor;
        }
        self.open_rx(frame, usize::from(ctl.count), ctl.data_floor);
        self.note_opening(ctl);
        if ctl.count > 0 || ctl.measure {
            self.ack_owed = true;
        }
        let last_floor = if ctl.count > 0 {
            ctl.data_floor
        } else {
            frame.floor
        };
        let end = frame.t_end + f64::from(ctl.count) * self.frame_s(ctl.data_floor);
        self.state_end(end, last_floor);
    }

    fn master_data<F: SoftFrame>(&mut self, soft: &F, frame: &Heard, decoded: bool) {
        if !self.in_slot(frame) {
            if decoded {
                // of an earlier slot, decoded late: what it carries is kept (sequence numbers
                // make that safe), its timing is not
                let (payload, _) = soft.decode(None);
                if let Some(payload) = payload {
                    self.accept(&payload, true);
                }
            }
            return;
        }
        let index = self.take_data(soft, frame);
        self.note_data(index);
        if index.is_none_or(|i| self.rx[i].payload.is_none()) {
            return;
        }
        if index.is_some_and(|i| self.rx[i].seq.is_some()) {
            self.want_decoded += 1;
        }
        let rescued = index.is_some_and(|i| self.rx[i].combined);
        self.heard(frame);
        self.ack_owed = true;
        if let Some(follows) = frame.follows
            && follows < MAX_FOLLOWS
            && !rescued
        {
            // a count rescued with its block is not believed (the note at `take_data`): the
            // master waits for the slot's latest end
            let floor = self.timing.is_floor(frame.mode);
            let end = frame.t_end + f64::from(follows) * (frame.t_end - frame.t_start);
            self.state_end(end, floor);
        } else if let Some(slot) = self.slot.as_mut() {
            slot.heard = true;
        }
    }

    /// The slot is over: the master keys again.
    fn proceed(&mut self) {
        if self.role != Role::Master
            || !matches!(self.state, State::Connected | State::Disconnecting)
        {
            return;
        }
        if self.wait_for_reply() {
            return;
        }
        self.reply_waiting = false;
        self.reply_waited = false;
        // The slave's answer counts its own frames sent in that very transmission among those it
        // still has: what of them arrived is not wanted again. Granted again, they cost an
        // exchange at the end of every run of the slave's data — the slot the slave answers with
        // nothing, then the DISC (2026-11-24, report 21 §8.1; ADR-0135)
        if let Some(want) = self.slave_want
            && want > 0
        {
            self.slave_want = Some(want.saturating_sub(self.want_decoded));
        }
        self.want_decoded = 0;
        self.close_slot();
        if self.state == State::Idle {
            return;
        }
        if self.state == State::Disconnecting {
            if self.disc_tries >= self.config.disc_retries {
                let reason = if self.peer_left {
                    "peer disconnected"
                } else {
                    "closed (no DISC_ACK)"
                };
                self.end_session_unread(reason);
                return;
            }
            self.send_disc();
            return;
        }
        if (self.disc_requested || self.slave_leaves) && self.can_leave() {
            self.state = State::Disconnecting;
            self.send_disc();
            return;
        }
        self.send_header();
    }

    /// Whether the master may send its DISC now. What the slave still has goes first, and the
    /// master's own queue when the disconnect is its own; when the slave asked, its operator
    /// has stopped receiving, and what the master has not delivered stays undelivered
    /// (ADR-0023's receiving station; `80m-leave-together-500`). Either waits no longer than
    /// the drain's limit from when the disconnect was asked (ADR-0072) or the patience with
    /// nothing moving (ADR-0039), and says what it leaves.
    /// Hold the master's next transmission [`GrantConfig::reply_wait_s`] for its program's
    /// reply when the slave's last data has just reached it (ADR-0135): the slave wants nothing
    /// more, this station has nothing to send, nobody is leaving. [`Self::send`] shortens the
    /// wait to [`GrantConfig::reply_quiet_s`] after each piece of the reply (ADR-0135 §6).
    fn wait_for_reply(&mut self) -> bool {
        if self.config.reply_wait_s <= 0.0
            || self.reply_waited
            || !self.delivered_here
            || self.state != State::Connected
            || self.disc_requested
            || self.slave_leaves
            || self.has_work()
        {
            return false;
        }
        if self.slave_want.is_some_and(|want| want > self.want_decoded) {
            return false;
        }
        self.reply_waited = true;
        self.reply_waiting = true;
        self.reply_until = self.now + self.config.reply_wait_s;
        self.deadlines.set(Timer::Proceed, self.reply_until);
        true
    }

    fn can_leave(&mut self) -> bool {
        let own_done = self.all_acknowledged() || self.slave_leaves || self.abandoned;
        if own_done && self.slave_want.unwrap_or(0) == 0 && self.max_seen.is_none() {
            return true;
        }
        if self.patience_until.is_none() {
            self.patience_until = Some(self.now + self.disc_patience());
        }
        let since = *self.leave_since.get_or_insert(self.now);
        if self.now >= since + self.leave_drain_s {
            let why = format!("{:.0} s after the disconnect was asked", self.now - since);
            self.say_left(&why);
            return true;
        }
        if self.patience_until.is_some_and(|until| self.now >= until) {
            let why = format!("nothing acknowledged for {:.0} s", self.disc_patience());
            self.say_left(&why);
            return true;
        }
        false
    }

    /// What a closing master leaves behind, said once as it decides to close: its own queue
    /// when the disconnect is its own, and what the slave still said it had.
    fn say_left(&mut self, why: &str) {
        let mut left = Vec::new();
        // given up at the disconnect, the queue was said then (ADR-0135)
        let own = if self.slave_leaves || self.abandoned {
            0
        } else {
            self.tx_undelivered_bytes()
        };
        if own > 0 {
            left.push(format!("{own} bytes not delivered"));
        }
        let theirs = self.slave_want.unwrap_or(0);
        if theirs > 0 {
            left.push(format!(
                "the other station's last {theirs} frames not received"
            ));
        }
        if !left.is_empty() {
            self.event("disconnect", format!("{}; closing {why}", left.join("; ")));
        }
    }

    /// What the slave sent in the slot goes to the rate controller; silence is counted and
    /// stepped down from (ADR-0069 §2.5).
    fn close_slot(&mut self) {
        let Some(slot) = self.slot.take() else {
            return;
        };
        let records = std::mem::take(&mut self.rx);
        self.observe(&records);
        self.restart_rx();
        if !slot.open_window {
            self.recent_silent.push_back(!slot.heard);
            while self.recent_silent.len() > self.config.floor_answer_memory {
                self.recent_silent.pop_front();
            }
        }
        if slot.heard {
            self.silent = 0;
            self.answered_run += 1;
            if self.answered_run >= self.config.on_time_to_lower && self.silence_level > 0 {
                self.silence_level -= 1;
                self.answered_run = 0;
            }
            self.idle_windows = if slot.open_window {
                self.idle_windows + 1
            } else {
                0
            };
            return;
        }
        if slot.open_window {
            self.idle_windows += 1; // an open window nobody needed is no silence
            return;
        }
        self.stats.silent_slots += 1;
        self.silent += 1;
        self.answered_run = 0;
        if self.measure_out.is_some() {
            self.measurement_unheard();
        }
        if slot.data && self.config.hold_unknown {
            for s in self.unacked() {
                if let Some(rec) = self.records.get_mut(&s) {
                    rec.unknown = true;
                }
            }
        }
        if self.silent >= self.config.silence_levels_after
            && self.silence_level < self.config.levels_s.len() - 1
        {
            self.silence_level += 1;
        }
        if slot.data {
            self.rate.silent(self.config.silence_step);
        }
        if self.silent > self.config.max_retries {
            self.end_session("no response", false);
        }
    }

    /// A measurement's slot went silent. The other station may have read none of it, not its
    /// header and not its frames, and then its next answer reports the measurement before:
    /// WC4Y's rung 9 went into the Test as 3 of 4 decoded on rung 8's report, where KK4ODA-1
    /// had decoded none of it (15-wc4y-2300-beta120.md §6). This station cannot tell that from
    /// an answer lost, so the rung is measured again; silent a second time, it is recorded with
    /// nothing decoded and no SNR.
    fn measurement_unheard(&mut self) {
        let Some((mode, sent)) = self.measure_out else {
            return;
        };
        if !self.measure_again {
            self.measure_again = true;
            self.ask_again(true);
            return;
        }
        self.measure_out = None;
        self.measure_again = false;
        self.measure_unheard = false;
        self.ladder.push(LadderRung {
            mode,
            frames: sent,
            decoded: 0,
            snr_db: None,
        });
    }

    fn has_work(&self) -> bool {
        if self.abandoned {
            return false;
        }
        !self.tx_queue.is_empty() || !self.unacked().is_empty() || self.measuring()
    }

    /// Whether the slave's slot is counted in tone frames: as its last answer with no data
    /// stated, and before it has answered, as its rate controller will choose its first data
    /// from the reading this header reports, rounded as the header carries it (ADR-0144). The
    /// guess prices an exchange in the control families the two stations will use: the slave's
    /// answers in the one this station asks for, this station's headers in the one the slave's
    /// reading of the call asks for (the model's `_slave_sized_floor`).
    fn slave_sized_floor(&mut self) -> bool {
        let Some(heard) = self.heard_db else {
            return self.slave_floor_only;
        };
        if self.slave_want.is_some()
            || !self.config.first_grant_predicted
            || self.timing.floor_modes == 0
        {
            return self.slave_floor_only;
        }
        #[allow(clippy::cast_precision_loss)]
        let reading = round_even(heard).clamp(-31, 31) as f64;
        let mut guess = rate_for(&self.timing).for_air(wide_air(&self.config));
        let (floor_s, ordinary_s, gap_s, burst) = self.exchange_prices();
        guess.price_exchanges(floor_s, ordinary_s, gap_s, &burst);
        let slave_asks_floor = self
            .peer_snr_db
            .is_none_or(|there| there < self.ctl_threshold() + self.config.answer_floor_margin_db);
        guess.set_families(self.wants_floor(), slave_asks_floor);
        // kept as what this station knows of the slave's family until an answer states it: the
        // slave's family is learned only from an answer with no data in it, and a first answer
        // that carries two tone frames of three would otherwise leave the third ordinary room it
        // cannot use, an exchange more
        self.slave_floor_only = self.timing.is_floor(guess.safe_first_mode(reading));
        self.slave_floor_only
    }

    /// (data frames granted, open window, window index): the master's policy (§5.2).
    fn grant_size(&self, rung: usize) -> (usize, bool, usize) {
        let frame = self.frame_s(self.timing.is_floor(rung));
        let mut fit = self.config.max_data_frames.min(MAX_DATA);
        if let Some(limit) = self.config.max_burst_s {
            let room = limit - self.ctl_s(true) - self.peer_identifier_s;
            fit = fit.min(whole(room / frame));
        }
        match self.slave_want {
            None => (self.config.first_grant.min(fit), false, 0),
            Some(want) if want > 0 => (want.min(fit), false, 0),
            Some(_) => {
                let idle = !self.has_work() && !self.disc_requested;
                if idle && self.now - self.heard_at < self.config.keepalive_s {
                    (0, true, self.config.window_doublings.min(self.idle_windows))
                } else {
                    (0, false, 0)
                }
            }
        }
    }

    /// Whether this transmission may go without its header (R7): data only, nothing granted
    /// beyond an answer, the gap at level 0, nothing to acknowledge or recommend anew, the last
    /// slot heard, no measurement under way, and the answer's family one the slave surely
    /// holds.
    fn elide(&self, n: usize, open_window: bool, wanted: bool) -> bool {
        self.config.elide
            && !open_window
            && n == 0
            && self.slave_want == Some(0)
            && self.silent == 0
            && self.level() == 0
            && self.possible == Families::of(wanted)
            && !self.ack_owed
            && self.has_work()
    }

    #[allow(clippy::too_many_lines)]
    fn send_header(&mut self) {
        // the slave's slot is sized in the family it says its data goes in (`data_floor`), and
        // the header says which: the slave reckons its room as `n` frames of it. Sized in one
        // family and stated in another, five OFDM frames' slot was read as five tone frames,
        // 27 s, and the master's next header went 9 s into it (ADR-0099 §2.2)
        let slave_floor = self.slave_sized_floor();
        let sized = self.robust_mode(slave_floor);
        let (mut n, open_window, index) = self.grant_size(sized);
        let wanted =
            self.wants_floor() || self.silent >= 2 || self.recent_silent.iter().any(|&s| s);
        let mut elide = self.elide(n, open_window, wanted);
        let hdr_floor = self.hdr_floor || self.silent >= 2 || self.floor_only();
        let room = self.config.max_burst_s.unwrap_or(f64::INFINITY);
        let data = if open_window {
            Vec::new()
        } else {
            self.data_frames(room - self.ctl_s(hdr_floor))
        };
        // a measurement's frames, and every transmission until its report, say so in the
        // header, which therefore always goes (ADR-0077)
        let measuring = self.measure_out.is_some();
        elide = elide && !measuring;
        // the header is left out only of a transmission that carries no fewer data frames for
        // it: capped at the four whose counts can anchor it, the 15-byte rung of the 500 Hz air
        // sent 136 transmissions where protocol 7 sent 82 (the link bench, AWGN -3 dB). And only
        // where a count can anchor it at all: the slave believes a count only from a copy that
        // decoded alone (R2), and only an RV 0 copy can on every rung (ADR-0073)
        elide = elide
            && !data.is_empty()
            && data.len() <= usize::from(MAX_FOLLOWS) + 1
            && data.iter().any(|f| READABLE_ALONE_RVS.contains(&f.rv));
        // The last of this station's data: the slave's program will likely answer it, so the
        // answer gets a frame of room and a slot that opens late enough for the reply to be in
        // it (ADR-0135). An answer states its own length, so unused room costs nothing when it is
        // heard.
        let reply = self.config.reply_wait_s > 0.0
            && !data.is_empty()
            && !measuring
            && self.tx_queue.is_empty()
            && self.unacked().iter().all(|s| self.sent_now.contains(s));
        let reply_level = if reply {
            self.level_for(self.config.reply_wait_s)
        } else {
            0
        };
        if reply {
            n = n.max(1);
            elide = elide && reply_level == 0;
        }
        // data above the rung the slave asks for is a bet that it decodes — copies still at the
        // rung they first went at, data pinned — and when none of it does, a transmission
        // without its header granted nothing: a wait and a floor poll. An ordinary header is
        // cheap, so it goes (ADR-0076)
        if self.config.header_above_recommendation && !hdr_floor {
            // above the station's own choice is a try's frame, or a pinned rung's, the same bet
            // (ADR-0099 §2.2)
            let chosen = self.own_choice();
            elide = elide && !data.iter().any(|f| f.mode > chosen);
        }
        let level = if elide {
            0
        } else {
            self.level().max(reply_level)
        };
        if !elide {
            self.possible.insert(wanted);
        }
        let mut answer_floors = self.possible.with(wanted);
        let ans_s = answer_floors.max_of(|f| self.ctl_s(f));
        let slave_floor = self.timing.is_floor(sized);
        #[allow(clippy::cast_precision_loss)]
        let grant_s = if open_window {
            self.window_s(hdr_floor, index)
        } else {
            if n > 0 {
                answer_floors.insert(slave_floor);
            }
            ans_s + n as f64 * self.frame_s(slave_floor)
        };
        let data_floor = data.first().is_some_and(|f| self.timing.is_floor(f.mode));
        let carried = !data.is_empty();
        let mut frames = data;
        if elide {
            self.stats.headers_elided += 1;
        } else {
            let (base, bitmap) = self.ack_fields();
            let ctl = GrantFrame {
                kind: GrantKind::Header,
                session: self.session & 0x7F,
                count: u8::try_from(frames.len()).unwrap_or(7),
                data_floor,
                level: u8::try_from(level).unwrap_or(3),
                fam: wanted,
                flag: open_window,
                ident: false,
                measure: measuring,
                base,
                bitmap,
                snr_db: self.heard_db,
                slot_floor: self.timing.is_floor(sized),
                missed: self.missed,
                n: u8::try_from(if open_window { index } else { n }).unwrap_or(7),
            };
            frames.insert(0, Self::control(&ctl, hdr_floor));
            self.ack_owed = false;
        }
        let mut slot = Slot::new(
            SlotKind::Header,
            grant_s,
            if carried { data_floor } else { hdr_floor },
            answer_floors,
        );
        slot.level = level;
        slot.granter_turnaround_s = self.config.turnaround_s;
        slot.open_window = open_window;
        slot.data = carried && !measuring;
        slot.granted = n;
        self.key_granting(slot, frames);
    }

    /// DISC grants the `DISC_ACK`'s slot with the slave's identifier time: its closing identifier
    /// goes right behind the `DISC_ACK`. The master's goes on its own once that slot is over
    /// (ADR-0075), the last thing either station sends for the session.
    fn send_disc(&mut self) {
        self.disc_tries += 1;
        let wanted = self.wants_floor() || self.silent >= 1;
        let floor = self.hdr_floor || self.silent >= 1 || self.floor_only();
        let level = self.level();
        // The DISC acknowledges what the slave has sent, and its `flag` says it does: a DISC
        // without it (beta.174's) carries zeros, which would read as acknowledging every sequence
        // number half a window behind 0 (ADR-0135)
        let mut ctl = GrantFrame::new(GrantKind::Disc, self.session & 0x7F);
        ctl.level = u8::try_from(level).unwrap_or(3);
        ctl.fam = wanted;
        ctl.flag = true;
        ctl.ident = self.peer_identifier_s > 0.0;
        ctl.snr_db = self.heard_db;
        let (base, bitmap) = self.ack_fields();
        ctl.base = base;
        ctl.bitmap = bitmap;
        self.possible.insert(wanted);
        let answer_floors = self.possible.with(wanted);
        let mut slot = Slot::new(
            SlotKind::Disc,
            answer_floors.max_of(|f| self.ctl_s(f)) + self.peer_identifier_s,
            floor,
            answer_floors,
        );
        slot.level = level;
        slot.granter_turnaround_s = self.config.turnaround_s;
        self.key_granting(slot, vec![Self::control(&ctl, floor)]);
    }

    // ── the slave ─────────────────────────────────────────────────────

    /// Place a frame of the master's among its transmissions: `false` for one of a transmission
    /// this station has answered already, decoded late, and for one that cannot be the master's.
    /// A frame that begins at or after the end of the transmission being received starts the
    /// next one — once this station has answered that transmission, or when the frame decoded:
    /// the master keys only after the slot, so until then a frame nothing vouches for is no
    /// transmission of its, and changes nothing (ADR-0069 §2.5).
    fn placed(&mut self, frame: &Heard, decoded: bool) -> bool {
        if let Some(answered) = self.answered_end
            && frame.t_end <= answered + 1e-6
        {
            return false;
        }
        if let Some(m_end) = self.m_end
            && frame.t_start >= m_end - 1e-3
        {
            let owed = self
                .answered_end
                .is_none_or(|answered| (m_end - answered).abs() > 1e-6);
            if owed && !decoded {
                return false;
            }
            self.next_transmission();
        }
        true
    }

    /// The master transmission being received is over and another begins. What is left of the
    /// last was heard after its answer, or with no anchor to answer it by: nothing the rate
    /// controller can take as a transmission.
    fn next_transmission(&mut self) {
        self.restart_rx();
        self.grant = None;
        self.m_end = None;
        self.window = None;
        if self
            .answer
            .as_ref()
            .is_some_and(|a| matches!(a.what, AnswerKind::Ans | AnswerKind::Window))
        {
            self.answer = None;
            self.deadlines.remove(Timer::Answer);
        }
    }

    fn slave_control(&mut self, ctl: &GrantFrame, frame: &Heard) {
        if !self.placed(frame, true) {
            if ctl.kind == GrantKind::Header {
                self.take_ack(ctl, false);
            }
            return;
        }
        self.heard(frame);
        self.measure_lateness(frame);
        if let Some(snr) = ctl.snr_db {
            self.peer_reading(snr);
        }
        if ctl.kind == GrantKind::Disc {
            if ctl.flag {
                // what the master acknowledges with it is delivered: the program's last bytes (an
                // FQ) are not reported lost at the end (ADR-0135)
                self.take_ack(ctl, false);
            }
            self.end_session("peer disconnected", true);
            self.answer_disc(ctl, frame, GrantKind::DiscAck);
            return;
        }
        if ctl.kind != GrantKind::Header {
            return;
        }
        self.open_rx(frame, usize::from(ctl.count), ctl.data_floor);
        self.note_opening(ctl);
        self.take_ack(ctl, true);
        self.ans_sticky = ctl.fam || self.floor_only();
        self.grant = Some(*ctl);
        self.grant_floor = frame.floor;
        self.m_end = Some(frame.t_end + f64::from(ctl.count) * self.frame_s(ctl.data_floor));
        self.m_last_floor = if ctl.count > 0 {
            ctl.data_floor
        } else {
            frame.floor
        };
        self.schedule_slave();
    }

    fn slave_data<F: SoftFrame>(&mut self, soft: &F, frame: &Heard, decoded: bool) {
        if !self.placed(frame, decoded) {
            if decoded {
                let (payload, _) = soft.decode(None);
                if let Some(payload) = payload {
                    self.accept(&payload, true);
                }
            }
            return;
        }
        let index = self.take_data(soft, frame);
        self.note_data(index);
        if index.is_some_and(|i| self.rx[i].payload.is_some()) {
            let rescued = index.is_some_and(|i| self.rx[i].combined);
            self.heard(frame);
            self.measure_lateness(frame);
            if self.m_end.is_none()
                && !rescued
                && let Some(follows) = frame.follows
                && follows < MAX_FOLLOWS
            {
                // the header was not read: the transmission's end is the one this frame states —
                // if its own copy decoded (the note at `take_data`)
                self.m_end = Some(frame.t_end + f64::from(follows) * (frame.t_end - frame.t_start));
                self.m_last_floor = self.timing.is_floor(frame.mode);
                self.schedule_slave();
            }
        }
        self.decide_if_final();
    }

    /// How late this station's receiver reported a frame of the other's, and how late its
    /// keying is, against what the slot allows: the level its answers ask for. Up at once, down
    /// one level after `need_ease_after` frames on time.
    fn measure_lateness(&mut self, frame: &Heard) {
        let mut late = self.now - frame.t_end - self.budget(frame.floor);
        late += 0.0f64.max(self.own_latency() - self.config.key_s);
        let need = self.level_for(late);
        if need > self.need_level {
            self.need_level = need;
            self.on_time = 0;
        } else if need < self.need_level {
            self.on_time += 1;
            if self.on_time >= self.config.need_ease_after {
                self.need_level -= 1;
                self.on_time = 0;
            }
        }
    }

    /// The slot the master transmission being received grants. A value the master can change is
    /// taken only from that transmission's own header; without it, the one that fits every slot
    /// the master may have granted — level 0, an answer alone, the family last asked for
    /// (ADR-0069 §2.3).
    fn schedule_slave(&mut self) {
        let Some(m_end) = self.m_end else {
            return;
        };
        if self.state != State::Connected {
            return;
        }
        if self
            .answered_end
            .is_some_and(|answered| (m_end - answered).abs() < 1e-6)
        {
            return;
        }
        let grant = self.grant;
        let level = grant.map_or(0, |g| usize::from(g.level));
        let start = self.slot_start(m_end, self.m_last_floor, level, self.peer_turnaround_s);
        let floor = self.ans_sticky;
        if let Some(g) = grant
            && g.flag
        {
            let window = self.window_s(self.grant_floor, usize::from(g.n));
            self.window = Some((start, start + window, floor));
            self.answer = None;
            self.deadlines.remove(Timer::Answer);
            if self.has_work() || self.disc_requested {
                self.try_window();
            }
            return;
        }
        self.window = None;
        let mut room = 0.0;
        if let Some(g) = grant {
            room = f64::from(g.n) * self.frame_s(g.slot_floor);
        }
        let mut answer = Answer::new(AnswerKind::Ans, start, start + self.config.slack_s, floor);
        answer.session = self.session;
        answer.anchor = m_end;
        answer.room_s = room;
        self.schedule(answer);
    }

    /// Whether `now` is too late to start an answer due at `start` on time.
    fn too_late(&self, start: f64) -> bool {
        self.now > start - self.own_latency() + self.config.slack_s + 1e-9
    }

    /// Owe an answer in a slot — or forfeit it, decoded too late to start on time. Nothing is
    /// ever sent late.
    fn schedule(&mut self, answer: Answer) {
        if self.too_late(answer.start) {
            self.stats.forfeits += 1;
            if answer.what == AnswerKind::Ans {
                self.forfeit(answer.anchor);
            }
            return;
        }
        let at = self.now.max(answer.start - self.own_latency());
        self.answer = Some(answer);
        self.deadlines.set(Timer::Answer, at);
        self.decide_if_final();
    }

    /// Decide an owed answer as soon as what it says is final, not at the last moment: it
    /// radiates at its slot's start all the same (`not_before`), and the daemon renders it
    /// meanwhile — four tone frames take up to 0.18 s to render, more under load, which the
    /// keying latency the slot allows has no room for (07-protocol-8.md §10). An answer to a
    /// call, a probe or a DISC is final at once; a slot's answer once every data frame its
    /// header stated has been reported, decoded or not. Without the header, or with a frame
    /// never reported, it is decided at the last moment, as it always was.
    fn decide_if_final(&mut self) {
        let Some(what) = self.answer.as_ref().map(|a| a.what) else {
            return;
        };
        if what == AnswerKind::Window || (what == AnswerKind::Ans && !self.heard_all()) {
            return;
        }
        if what == AnswerKind::Ans
            && self.config.reply_wait_s > 0.0
            && self.delivered_here
            && !self.has_work()
        {
            // its program was just handed data and may answer it: decided at the last moment, so
            // that the reply goes in this answer (ADR-0135)
            return;
        }
        self.deadlines.remove(Timer::Answer);
        self.key_answer();
    }

    /// Every data frame the header being answered stated has been reported.
    fn heard_all(&self) -> bool {
        let (Some((_, count, _)), Some(_)) = (self.grid, self.grant) else {
            return false;
        };
        (0..count).all(|k| self.rx.iter().any(|r| r.slot == k))
    }

    /// A transmission of the master's this station will not answer: what it heard of it is
    /// still news of the path.
    fn forfeit(&mut self, anchor: f64) {
        self.answered_end = Some(anchor);
        let records = std::mem::take(&mut self.rx);
        self.observe(&records);
        self.restart_rx();
    }

    fn key_answer(&mut self) {
        let Some(answer) = self.answer.take() else {
            return;
        };
        if answer.what == AnswerKind::Window {
            self.try_window();
            return;
        }
        if self.too_late(answer.start) {
            self.stats.forfeits += 1; // the tick came too late
            if answer.what == AnswerKind::Ans {
                self.forfeit(answer.anchor);
            }
            return;
        }
        match answer.what {
            AnswerKind::ConnectAck => self.send_acceptance(&answer),
            AnswerKind::ProbeAck => self.send_probe_answer(&answer),
            AnswerKind::Disc | AnswerKind::DiscAck => self.send_disc_answer(&answer),
            AnswerKind::Ans if self.state == State::Connected && self.role == Role::Slave => {
                self.answered_end = Some(answer.anchor);
                let keying = Keying {
                    not_after: Some(answer.not_after),
                    not_before: Some(answer.start),
                    ..Keying::default()
                };
                self.send_answer(answer.floor, answer.room_s, keying, None);
            }
            _ => {}
        }
    }

    /// Inside an open window: speak now if there is something to say, ending inside it.
    fn try_window(&mut self) {
        let Some((start, end, floor)) = self.window else {
            return;
        };
        if self.state != State::Connected {
            return;
        }
        let on_air = self.now + self.own_latency();
        if on_air < start - 1e-9 {
            self.answer = Some(Answer::new(AnswerKind::Window, start, end, floor));
            self.deadlines
                .set(Timer::Answer, start - self.own_latency());
            return;
        }
        if !(self.has_work() || self.disc_requested) {
            return;
        }
        let room = end - on_air - self.ctl_s(floor);
        if room < 0.0 {
            return;
        }
        self.window = None;
        self.answered_end = self.m_end;
        self.send_answer(floor, room, Keying::default(), Some(end));
    }

    fn send_answer(&mut self, floor: bool, room_s: f64, keying: Keying, window_end: Option<f64>) {
        let records = std::mem::take(&mut self.rx);
        let snr = self.observe(&records);
        self.restart_rx();
        if snr.is_some() {
            self.heard_db = snr;
        }
        let mut room_s = room_s;
        if let Some(limit) = self.config.max_burst_s {
            room_s = room_s.min(limit - self.ctl_s(floor));
        }
        let data = self.data_frames(room_s);
        // with no data after it, the bit says where this station's data can go: only on the
        // floor, when its ceiling or its pinned rung is there
        let data_floor = data
            .first()
            .map_or_else(|| self.data_floor_only(), |f| self.timing.is_floor(f.mode));
        let fam = self.wants_floor();
        let queued = self.queued_frames().min(7);
        let (base, bitmap) = self.ack_fields();
        let ctl = GrantFrame {
            kind: GrantKind::Answer,
            session: self.session & 0x7F,
            count: u8::try_from(data.len()).unwrap_or(7),
            data_floor,
            level: u8::try_from(self.asked_level()).unwrap_or(3),
            fam,
            flag: self.disc_requested,
            ident: false,
            measure: self.measure_out.is_some(),
            base,
            bitmap,
            snr_db: self.heard_db,
            slot_floor: false,
            missed: self.missed,
            n: u8::try_from(queued).unwrap_or(7),
        };
        let mut frames = vec![Self::control(&ctl, floor)];
        frames.extend(data);
        let mut keying = keying;
        if let Some(window_end) = window_end {
            let frames_s: f64 = frames.iter().map(|f| self.timing.frame_s(f)).sum();
            keying.not_after = Some(window_end - frames_s);
        }
        self.transmit(frames, keying, None);
    }

    /// Whether this station's data can go only on the tone floor: its ceiling, or the rung it is
    /// pinned at, is a floor rung.
    fn data_floor_only(&self) -> bool {
        let limit = self
            .pinned
            .map_or_else(|| self.cap(), |pinned| pinned.min(self.cap()));
        if self.timing.floor_modes > 0 && self.timing.is_floor(limit) {
            return true;
        }
        // the rate controller chose a floor rung: the master sizes this station's slot in the
        // family it states (the model's `_data_floor_only`)
        self.rate.snr_db().is_some() && self.timing.is_floor(self.burst_mode())
    }

    fn queued_frames(&self) -> usize {
        if self.abandoned {
            return 0;
        }
        let cap = data_capacity(self.timing.capacity(self.burst_mode()));
        let unacked: usize = self
            .unacked()
            .iter()
            .filter_map(|s| self.records.get(s))
            .map(TxRecord::frames)
            .sum();
        let queued = unacked + self.tx_queue.len().div_ceil(cap.max(1));
        queued + self.measure_ask.map_or(0, |(_, frames)| frames)
    }

    fn send_probe_answer(&mut self, answer: &Answer) {
        if self.state != State::Idle {
            return;
        }
        let body = ProbeBody {
            src: self.my_call.clone(),
            dst: answer.remote.clone(),
            snr_db: answer.snr_db,
            caps: self.config.capabilities,
        };
        let mode = self.robust_mode(answer.floor);
        let header = DataHeader {
            kind: DataKind::ProbeAck,
            seq: 0,
            session: 0,
            piece: None,
        };
        let Ok(body) = body.encode() else { return };
        let Ok(payload) = encode_data(&header, &body, self.timing.capacity(mode)) else {
            return;
        };
        self.transmit(
            vec![Self::data_frame(payload, mode)],
            Keying::answering(answer, 0.0),
            None,
        );
    }

    /// A `DISC_ACK`, and right behind it this station's closing identifier — the last thing it
    /// sends for the session, in the time every DISC grants it (07-protocol-8.md §5.4: the
    /// `DISC_ACK`'s slot always includes the identifier the slave declared). A DISC heard again is
    /// answered again, identifier and all, so the identifier stays last (ADR-0075). Or a DISC, to
    /// a left session's header, after which the other station closes.
    fn send_disc_answer(&mut self, answer: &Answer) {
        let kind = if answer.what == AnswerKind::DiscAck {
            GrantKind::DiscAck
        } else {
            GrantKind::Disc
        };
        let mut ctl = GrantFrame::new(kind, answer.session & 0x7F);
        ctl.snr_db = answer.snr_db;
        let mut ident_s = 0.0;
        if kind == GrantKind::DiscAck && self.my_ident_s > 0.0 {
            ident_s = self.my_ident_s;
            self.id_owed = 0.0;
            self.id_call.clone_from(&self.my_call);
            self.deadlines.remove(Timer::Ident);
        }
        if kind == GrantKind::Disc {
            self.stats.left_answered += 1;
        }
        self.transmit(
            vec![Self::control(&ctl, answer.floor)],
            Keying::answering(answer, ident_s),
            None,
        );
        if ident_s != 0.0 {
            self.hold_until = self.hold_until.max(self.closing_hold(answer.start));
        }
    }

    /// The latest the other station's closing identifier can be on the air, after a `DISC_ACK`
    /// of this station's that answered in a slot starting at `start`: the slot's latest end as
    /// that station may reckon it — its slack, a floor `DISC_ACK`, this station's identifier — the
    /// wait that follows, at the top gap level with room for a slow keying, and the other's
    /// declared identifier (ADR-0075). Nothing this station starts on its own keys before it: a
    /// call answered or made into the other's identifier would go over it.
    fn closing_hold(&self, start: f64) -> f64 {
        let cfg = &self.config;
        let latest = start + cfg.slack_s + self.ctl_s(true) + self.my_ident_s;
        let wait = self.budget(true).max(cfg.turnaround_s) + cfg.guard_s + cfg.levels_s[3];
        latest + wait + cfg.key_s + cfg.slack_s + self.peer_identifier_s
    }

    /// A `DISC_ACK` to a DISC, or a DISC to a left session's header: in the slot the frame
    /// grants, or not at all.
    fn answer_disc(&mut self, ctl: &GrantFrame, frame: &Heard, kind: GrantKind) {
        let end = frame.t_end + f64::from(ctl.count) * self.frame_s(ctl.data_floor);
        let last_floor = if ctl.count > 0 {
            ctl.data_floor
        } else {
            frame.floor
        };
        let start = self.slot_start(
            end,
            last_floor,
            usize::from(ctl.level),
            self.peer_turnaround_s,
        );
        let what = if kind == GrantKind::DiscAck {
            AnswerKind::DiscAck
        } else {
            AnswerKind::Disc
        };
        let mut answer = Answer::new(
            what,
            start,
            start + self.config.slack_s,
            ctl.fam || self.floor_only(),
        );
        answer.session = ctl.session;
        answer.anchor = end;
        answer.snr_db = Some(frame.snr_db);
        self.schedule(answer);
    }

    // ── sending data ──────────────────────────────────────────────────

    fn unacked(&self) -> Vec<u8> {
        let mut seqs: Vec<u8> = self
            .records
            .iter()
            .filter(|(_, r)| !r.acked && r.sent())
            .map(|(&s, _)| s)
            .collect();
        seqs.sort_by_key(|&s| seq_distance(s, self.tx_base));
        seqs
    }

    /// The rung the new blocks of this transmission go at (ADR-0130): of the usable rungs of
    /// `mode`'s family up to it, the most robust at which what they carry takes no more frames
    /// than at `mode`. Every data frame of a family takes the same air, so such a rung costs
    /// nothing, as a stranded frame's target costs nothing (ADR-0085); the choice is the rate
    /// controller's guess for a transmission filled to its rung, and short replies sent at it
    /// went at 64-QAM where nothing decoded alone (report 18 §4).
    ///
    /// `room` is the frames the transmission has left for new blocks. A try's frame (`probe`)
    /// keeps its rung and goes first: it is the controller's measurement. A pinned rung is kept,
    /// as is a transmission its new blocks fill (the model's `_carrying_rung`).
    fn carrying_rung(&self, mode: usize, probe: Option<usize>, room: usize) -> usize {
        if self.pinned.is_some() {
            return mode;
        }
        let mut frames = room.min(WINDOW.saturating_sub(seq_distance(self.tx_next, self.tx_base)));
        let mut left = self.tx_queue.len();
        if let Some(rung) = probe
            && frames > 0
        {
            left -= block_size(data_capacity(self.timing.capacity(rung)), left);
            frames -= 1;
        }
        if frames == 0 || left == 0 {
            return mode;
        }
        let (count, carried) = cut(left, data_capacity(self.timing.capacity(mode)), frames);
        let floor = self.timing.is_floor(mode);
        self.rate
            .modes()
            .iter()
            .copied()
            .take_while(|&m| m < mode)
            .find(|&m| {
                self.timing.is_floor(m) == floor
                    && m < self.timing.data_capacity.len()
                    && cut(carried, data_capacity(self.timing.capacity(m)), count).1 == carried
            })
            .unwrap_or(mode)
    }

    /// Whether a new block can be cut for this transmission: data queued, the window open, no
    /// measurement asked for.
    fn can_cut(&self) -> bool {
        !self.tx_queue.is_empty()
            && self.measure_ask.is_none()
            && seq_distance(self.tx_next, self.tx_base) < WINDOW
    }

    /// This station's data for a transmission, laid out as protocol 7 laid out a burst: the
    /// unacknowledged frames first — re-encoded when stranded (ADR-0038), or in pieces
    /// (ADR-0086) — then new ones, one family a transmission, as many as `room_s` and [`MAX_DATA`] allow. Each frame states how
    /// many follow it, three meaning three or more. A measurement asked for goes alone once
    /// nothing of this station's data is unacknowledged, and nothing goes while one waits for
    /// its report.
    #[allow(clippy::too_many_lines)]
    fn data_frames(&mut self, room_s: f64) -> Vec<TxFrame> {
        self.sent_now.clear();
        if room_s <= 0.0 || self.measure_out.is_some() || self.abandoned {
            return Vec::new();
        }
        if self.measure_ask.is_some() && self.unacked().is_empty() {
            return self.measurement(room_s);
        }
        let mut mode = self.burst_mode();
        let mut probe = self.probe_rung();
        let mut across = false;
        if let Some(rung) = probe
            && self.timing.is_floor(rung) != self.timing.is_floor(mode)
        {
            if self.can_cut() {
                // across the floor's edge a try is a whole transmission
                mode = rung;
                across = true;
            }
            // of new data: with none to cut at the try's rung the transmission is not the
            // try's, or the other family's frames in flight never went (the model's
            // `_data_frames`)
            probe = None;
        }
        // the stuck frames' targets are bounded by the station's own choice (ADR-0099 §2.2); a
        // split, by its choice when it last read an answer (ADR-0086)
        let chosen = self.burst_mode();
        let asked = self.answered_rung;
        // what an unheard answer would have said is not resent blind: it waits for an answer —
        // through one silent slot. Two in a row and the answers are not getting through, and
        // the frames go again rather than not at all
        let unacked: Vec<u8> = self
            .unacked()
            .into_iter()
            .filter(|s| self.silent >= 2 || self.records.get(s).is_some_and(|r| !r.unknown))
            .collect();
        for &s in &unacked {
            let Some((tx_count, rec_mode, body_len, in_pieces)) = self
                .records
                .get(&s)
                .map(|r| (r.tx_count, r.mode, r.body.len(), r.pieces.is_some()))
            else {
                continue;
            };
            let hopeless = self.hopeless(rec_mode);
            // D3: HARQ cannot rescue a block whose family the path does not carry — it comes
            // down at its next transmission, not after its copies and rounds of pieces there
            let refused = self.rate.refuses(rec_mode);
            let due = if refused {
                1
            } else if hopeless {
                self.config.reencode_early_after
            } else {
                self.config.max_combines
            };
            // a block in pieces that went its copies at their rung without arriving is evidence
            // of its own that the rung does not carry it: split again below it, in its family,
            // whatever the choice (ADR-0099 §2.2, ADR-0086's split again) — new data can decode
            // at a rung its pieces never do, and the choice would hold the block there for good
            let spent = in_pieces && tx_count >= due;
            let pieces_stuck =
                spent || (in_pieces && self.piece_bound.is_some_and(|bound| rec_mode > bound));
            if (tx_count >= due && chosen < rec_mode) || pieces_stuck {
                if let Some(target) = self.reencode_target(body_len, rec_mode, chosen) {
                    if let Some(rec) = self.records.get_mut(&s) {
                        rec.mode = target;
                        rec.pieces = None;
                        rec.reencoded += rec.tx_count;
                        rec.tx_count = 0;
                        self.stats.frames_reencoded += 1;
                    }
                    continue;
                }
                // a body that fits no rung up to the choice goes in pieces, each a frame of its
                // own (ADR-0086). Not on silence alone: with the band gone, frames of a fast rung
                // split onto the floor made each try 25 s, and the master tried past where the
                // timed-out slave reckons it gives up
                let mut bound = asked;
                if pieces_stuck {
                    bound = Some(bound.map_or(rec_mode.saturating_sub(1), |b| {
                        b.min(rec_mode.saturating_sub(1))
                    }));
                }
                if let (Some(b), Some(limit)) = (bound, self.piece_bound) {
                    bound = Some(b.min(limit));
                }
                let Some(bound) = bound.filter(|&b| b < rec_mode) else {
                    continue;
                };
                // and not before the copy the receiver combines with every one it holds (it
                // starts over only after that one fails), unless the report says combining
                // cannot reach; pieces are never combined, so a block in pieces goes again in
                // pieces at `due`
                if !hopeless && !refused && !in_pieces && tx_count <= due {
                    continue;
                }
                let Some(target) = self.split_rung(body_len, rec_mode, bound) else {
                    continue;
                };
                if spent {
                    let below = rec_mode - 1;
                    self.piece_bound = Some(self.piece_bound.map_or(below, |b| b.min(below)));
                }
                let capacity = self.timing.capacity(target);
                if let Some(rec) = self.records.get_mut(&s)
                    && let Ok(parts) = pieces(&rec.body, capacity)
                {
                    rec.mode = target;
                    rec.piece_sends = vec![0; parts.len()];
                    rec.pieces = Some(parts);
                    rec.reencoded += rec.tx_count;
                    rec.tx_count = 0;
                    self.stats.frames_split += 1;
                }
            }
        }
        let mut family = self.timing.is_floor(mode);
        if !across && let Some(first) = unacked.first().and_then(|s| self.records.get(s)) {
            // a try across the edge takes the transmission: the other family's frames in
            // flight wait it out, or on a path that always leaves one unacknowledged it never goes
            family = self.timing.is_floor(first.mode);
        }
        let mut seqs: Vec<u8> = unacked
            .iter()
            .copied()
            .filter(|s| {
                self.records
                    .get(s)
                    .is_some_and(|r| self.timing.is_floor(r.mode) == family)
            })
            .collect();
        let frame_s = self.frame_s(family);
        let mut room = self.burst_capacity(frame_s);
        if room_s.is_finite() {
            room = room.min(whole(room_s / frame_s));
        }
        if room == 0 {
            return Vec::new();
        }
        let split: Vec<u8> = seqs
            .iter()
            .copied()
            .filter(|s| self.records.get(s).is_some_and(|r| r.pieces.is_some()))
            .collect();
        if !split.is_empty() {
            self.sent_now.clone_from(&split);
            return self.piece_frames(&split, room);
        }
        seqs.truncate(room);
        // a measurement asked for waits only for what is in flight: nothing new goes before it
        let new_frames = family == self.timing.is_floor(mode) && self.measure_ask.is_none();
        if new_frames && !across {
            // what the transmission carries goes as robustly as it fits (ADR-0130); a try across
            // the floor's edge is the whole transmission's, a measurement of its rung
            mode = self.carrying_rung(mode, probe, room - seqs.len());
        }
        while new_frames
            && seqs.len() < room
            && seq_distance(self.tx_next, self.tx_base) < WINDOW
            && !self.tx_queue.is_empty()
        {
            // a try is one new frame of the transmission
            let at = probe.take().unwrap_or(mode);
            let mut take = self.tx_queue.len();
            if let Some(body) = self.pin_body {
                take = take.min(body);
            }
            let take = block_size(data_capacity(self.timing.capacity(at)), take);
            let body: Vec<u8> = self.tx_queue.drain(..take).collect();
            let seq = self.tx_next;
            self.records.insert(
                seq,
                TxRecord {
                    seq,
                    body,
                    mode: at,
                    origin: at,
                    tx_count: 0,
                    acked: false,
                    reencoded: 0,
                    unknown: false,
                    pieces: None,
                    piece_sends: Vec::new(),
                },
            );
            self.tx_next = seq_after(self.tx_next, 1);
            seqs.push(seq);
        }
        self.sent_now.clone_from(&seqs);
        let mut frames = Vec::with_capacity(seqs.len());
        let count = seqs.len();
        for (i, s) in seqs.iter().enumerate() {
            let Some(rec) = self.records.get_mut(s) else {
                continue;
            };
            if rec.sent() {
                self.stats.frames_resent += 1;
            }
            rec.tx_count += 1;
            let header = DataHeader {
                kind: DataKind::Data,
                seq: rec.seq,
                session: self.session,
                piece: None,
            };
            let Ok(payload) = encode_data(&header, &rec.body, self.timing.capacity(rec.mode))
            else {
                continue;
            };
            let rv = RV_SEQUENCE[(rec.tx_count - 1) % RV_SEQUENCE.len()];
            let follows =
                u8::try_from((count - 1 - i).min(usize::from(MAX_FOLLOWS))).unwrap_or(MAX_FOLLOWS);
            let rung = rec.mode;
            frames.push(TxFrame {
                container: Container::Data,
                payload,
                mode: rung,
                rv,
                floor: false,
                follows,
            });
            // every copy of a block, re-encoded or not, is charged to the rung it was cut at
            let air = self.frame_s(self.timing.is_floor(rung));
            let origin = self.records.get(s).map_or(rung, |r| r.origin);
            self.sent_copies.push((*s, origin, air));
        }
        self.stats.frames_sent += frames.len();
        frames
    }

    /// A transmission of pieces, and of nothing else: the receiver gives a frame that does not
    /// decode a sequence number by its slot, which a piece does not have, so pieces and whole
    /// frames never share a transmission, and a piece goes at RV 0 — it is never combined
    /// (ADR-0086). Nothing says which pieces arrived, so a block sends each piece once before any
    /// again — as the unacknowledged frames of a block sent whole all go again — and the blocks
    /// go in order, as many pieces as `room`. A repeat in the room left would cost a frame's air
    /// whether or not its piece was lost, and pieces go at the rung the other station
    /// recommends, where few are.
    fn piece_frames(&mut self, seqs: &[u8], room: usize) -> Vec<TxFrame> {
        let mut chosen: Vec<(u8, usize)> = Vec::new();
        for &s in seqs {
            let Some(rec) = self.records.get_mut(&s) else {
                continue;
            };
            let Some(&least) = rec.piece_sends.iter().min() else {
                continue;
            };
            let take: Vec<usize> = rec
                .piece_sends
                .iter()
                .enumerate()
                .filter(|&(_, &sends)| sends == least)
                .map(|(k, _)| k)
                .take(room - chosen.len())
                .collect();
            if take.is_empty() {
                break;
            }
            rec.tx_count += 1;
            if least > 0 {
                self.stats.frames_resent += take.len();
            }
            for k in take {
                rec.piece_sends[k] += 1;
                chosen.push((s, k));
            }
        }
        let count = chosen.len();
        let mut frames = Vec::with_capacity(count);
        for (i, &(s, k)) in chosen.iter().enumerate() {
            let Some(rec) = self.records.get(&s) else {
                continue;
            };
            let Some((piece, bytes)) = rec.pieces.as_ref().and_then(|p| p.get(k)) else {
                continue;
            };
            let header = DataHeader {
                kind: DataKind::Data,
                seq: rec.seq,
                session: self.session,
                piece: Some(*piece),
            };
            let Ok(payload) = encode_data(&header, bytes, self.timing.capacity(rec.mode)) else {
                continue;
            };
            let follows =
                u8::try_from((count - 1 - i).min(usize::from(MAX_FOLLOWS))).unwrap_or(MAX_FOLLOWS);
            frames.push(TxFrame {
                container: Container::Data,
                payload,
                mode: rec.mode,
                rv: 0,
                floor: false,
                follows,
            });
        }
        self.stats.frames_sent += frames.len();
        frames
    }

    /// The measurement asked for, as many of its frames as the transmission holds: filler at its
    /// rung, each stating how many follow, indexed in place of a sequence number.
    fn measurement(&mut self, room_s: f64) -> Vec<TxFrame> {
        let Some((mode, asked)) = self.measure_ask else {
            return Vec::new();
        };
        let mode = mode.min(self.cap());
        let frame_s = self.frame_s(self.timing.is_floor(mode));
        let mut count = asked.min(MAX_DATA).min(self.burst_capacity(frame_s));
        if room_s.is_finite() {
            count = count.min(whole(room_s / frame_s));
        }
        if count == 0 {
            return Vec::new();
        }
        self.measure_ask = None;
        self.measure_out = Some((mode, count));
        self.measure_unheard = false;
        let capacity = self.timing.capacity(mode);
        let body = data_capacity(capacity);
        let mut frames = Vec::with_capacity(count);
        for i in 0..count {
            let index = u8::try_from(i).unwrap_or(u8::MAX);
            let header = DataHeader {
                kind: DataKind::Measure,
                seq: index,
                session: self.session,
                piece: None,
            };
            let Ok(payload) =
                encode_data(&header, &measure_body(self.session, index, body), capacity)
            else {
                continue;
            };
            let follows =
                u8::try_from((count - 1 - i).min(usize::from(MAX_FOLLOWS))).unwrap_or(MAX_FOLLOWS);
            frames.push(TxFrame {
                container: Container::Data,
                payload,
                mode,
                rv: 0,
                floor: false,
                follows,
            });
        }
        self.stats.frames_sent += count;
        frames
    }

    /// The other station's acknowledgement of this one's data, and its recommendation — or its
    /// report of this station's measurement (a header decoded late reports nothing: the next one
    /// says it again).
    fn take_ack(&mut self, ctl: &GrantFrame, fresh: bool) {
        if fresh && let Some((mode, sent)) = self.measure_out {
            if ctl.reports() {
                self.measure_out = None;
                let decoded = (0..sent).filter(|&i| ctl.measured(i)).count();
                // a report after an answer that carried none is the poll's answer: its frames
                // counted, its SNR not the rung's (ADR-0076). After a silent slot the rung is
                // measured again (`measurement_unheard`)
                let snr_db = if self.measure_unheard {
                    None
                } else {
                    ctl.snr_db
                };
                self.measure_unheard = false;
                self.measure_again = false;
                self.ladder.push(LadderRung {
                    mode,
                    frames: sent,
                    decoded,
                    snr_db,
                });
            } else {
                self.measure_unheard = true;
            }
        }
        let mut progress = false;
        let mut newly: Vec<u8> = Vec::new();
        for rec in self.records.values_mut() {
            rec.unknown = false; // the answer says what arrived
        }
        for (&s, rec) in &mut self.records {
            if !rec.acked && rec.sent() && ctl.received(s) {
                rec.acked = true;
                progress = true;
                newly.push(s);
                self.top_acked_mode = Some(self.top_acked_mode.unwrap_or(0).max(rec.mode));
                self.stats.bytes_acked += rec.body.len();
                self.acked_bytes += rec.body.len();
                if self.first_ack_at.is_none() {
                    self.first_ack_at = Some(self.now);
                }
            }
        }
        while self.tx_base != self.tx_next
            && self.records.get(&self.tx_base).is_some_and(|r| r.acked)
        {
            self.records.remove(&self.tx_base);
            self.tx_base = seq_after(self.tx_base, 1);
        }
        if progress && self.patience_until.is_some() {
            self.patience_until = Some(self.now + self.disc_patience());
        }
        if fresh && !self.sent_copies.is_empty() {
            // an answer to a transmission of this station's: how many of its frames the other
            // station never detected, recorded (ADR-0099; the account already counts them)
            self.peer_missed = (ctl.missed != MISSED_UNKNOWN).then_some(ctl.missed);
            self.stats.frames_missed += usize::from(self.peer_missed.unwrap_or(0));
            self.judge_copies(&newly);
        }
        if fresh && self.rate.snr_db().is_some() {
            self.answered_rung = Some(self.rate.choice());
        }
    }

    /// What an acknowledgement says of the copies sent since the last one, to the rate controller — a
    /// block it acknowledges for the first time was delivered by the latest of them, every other
    /// copy was air spent for nothing (the model's `_judge_copies`).
    fn judge_copies(&mut self, newly: &[u8]) {
        let mut credited: Vec<u8> = Vec::new();
        let mut outcomes = Vec::with_capacity(self.sent_copies.len());
        for &(seq, mode, air) in self.sent_copies.iter().rev() {
            let ok = newly.contains(&seq) && !credited.contains(&seq);
            if ok {
                credited.push(seq);
            }
            outcomes.push(FrameOutcome {
                mode,
                air_s: air,
                capacity: data_capacity(self.timing.capacity(mode)),
                detected: true,
                decoded: ok,
                combined: false,
            });
        }
        outcomes.reverse();
        self.sent_copies.clear();
        let reading = self.peer_snr_db;
        self.price();
        self.rate.observe_frames(&outcomes, reading);
    }

    // ── receiving data ────────────────────────────────────────────────

    // A frame's count rides in its chips, outside the codeword, so a CRC that passes vouches for
    // the payload and not for the count. A copy that decodes alone was read well enough for its
    // count too; a copy HARQ rescued was not — it is the earlier copies that decoded — and on the
    // scenario harness one read three frames to follow as none: the slave answered over them
    // (10-step-3.md §6). Such a count places no end: the slave keeps waiting for one it can
    // believe (a silent slot at worst), the master for the slot's latest end.

    /// A data frame of the transmission being received: decoded alone, or combined with an
    /// earlier copy of its block, its sequence number inferred from its slot.
    /// Returns where its record is kept, if it is.
    fn take_data<F: SoftFrame>(&mut self, soft: &F, frame: &Heard) -> Option<usize> {
        let (payload, buffer) = soft.decode(None);
        if payload.is_none() && !self.on_grid(frame) {
            self.stats.frames_failed += 1; // where no frame of the transmission can be
            return None;
        }
        let t0 = *self.rx_t0.get_or_insert(frame.t_start);
        let frame_s = (frame.t_end - frame.t_start).max(1e-6);
        let slot = usize::try_from(round_even((frame.t_start - t0) / frame_s).max(0)).unwrap_or(0);
        self.rx.push(RxRecord {
            frame: *frame,
            slot,
            payload: None,
            seq: None,
            combined: false,
        });
        let index = self.rx.len() - 1;
        if let Some(payload) = payload {
            return self.keep(index, &payload);
        }
        if self.rx_measure || self.rx_pieces || !self.pieces.is_empty() {
            // a measurement frame is never sent again, and a piece has no slot of its own in
            // the sequence (ADR-0086): nothing to combine either with
            self.stats.frames_failed += 1;
            return Some(index);
        }
        let guess = self.infer_seq(slot);
        self.rx[index].seq = guess;
        let Some(guess) = guess.filter(|&g| in_window(g, self.rx_base, WINDOW)) else {
            self.stats.frames_failed += 1;
            return Some(index);
        };
        if self.harq.get(&guess).is_some_and(|h| h.2 != frame.mode) {
            self.harq.remove(&guess); // re-encoded at another mode: start over
        }
        if let Some((prev, combines, _)) = self.harq.get(&guess).cloned() {
            self.rx[index].combined = true;
            let (combined, merged) = soft.decode(Some(&prev));
            if let Some(combined) = combined {
                self.stats.harq_rescues += 1;
                return self.keep(index, &combined);
            }
            let entry = if combines + 1 >= self.config.max_combines {
                (buffer, 0, frame.mode)
            } else {
                (merged, combines + 1, frame.mode)
            };
            self.harq.insert(guess, entry);
        } else {
            self.harq.insert(guess, (buffer, 0, frame.mode));
        }
        self.stats.frames_failed += 1;
        Some(index)
    }

    /// The decoded payload of the record at `index`: kept if it is this session's data or a
    /// measurement frame of it, the record dropped otherwise.
    fn keep(&mut self, index: usize, payload: &[u8]) -> Option<usize> {
        // its own record is read before anything that looks over the transmission's others
        self.rx[index].payload = Some(payload.to_vec());
        let seq = match self.accept(payload, false) {
            Accepted::Data(seq) => Some(seq),
            Accepted::Measurement => None,
            Accepted::Not => {
                self.rx.remove(index);
                return None;
            }
        };
        self.rx[index].seq = seq;
        Some(index)
    }

    /// What [`Self::take_data`] filed, for [`Self::last_data`]; nothing for a frame it kept no
    /// record of (off the grid, or decoded and not this session's).
    fn note_data(&mut self, index: Option<usize>) {
        if let Some(record) = index.map(|i| &self.rx[i]) {
            self.last_data = Some(DataHeard {
                seq: record.seq,
                combined: record.combined,
                rescued: record.combined && record.payload.is_some(),
            });
        }
    }

    fn restart_rx(&mut self) {
        self.rx.clear();
        self.rx_t0 = None;
        self.delivered_here = false;
        self.grid = None;
        self.rx_measure = false;
        self.rx_pieces = false;
    }

    /// A piece decoded: the transmission being received is of pieces, and what its frames that
    /// did not decode were given — a sequence number by their slots, a buffer to combine — was
    /// of a block they are not (ADR-0086).
    fn pieces_heard(&mut self) {
        if self.rx_pieces {
            return;
        }
        self.rx_pieces = true;
        for record in &mut self.rx {
            if record.payload.is_none()
                && let Some(seq) = record.seq.take()
            {
                self.harq.remove(&seq);
            }
        }
    }

    /// The block a decoded frame carries or completes: its body, or for a piece the block once
    /// every piece of it is heard, `None` until then (ADR-0086).
    fn block_of(&mut self, header: DataHeader, body: Vec<u8>) -> Option<Vec<u8>> {
        let Some(piece) = header.piece else {
            return Some(body);
        };
        if self.rx_buf.contains_key(&header.seq) {
            return Some(body);
        }
        let held = self.pieces.entry(header.seq).or_default();
        held.place(usize::from(piece.offset), &body, piece.last);
        held.body()
    }

    /// What the other station's opening control frame says of its own frames: measurement
    /// frames follow, or its last were and their report is owed; or data follows, and the report
    /// of its last measurement is over.
    fn note_opening(&mut self, ctl: &GrantFrame) {
        if ctl.measure {
            self.measurement_heard(ctl.count > 0);
        } else if ctl.count > 0 {
            self.measured = None;
        }
    }

    /// The other station is measuring: `new`, the transmission being received is its
    /// measurement; otherwise its last one was. Nothing of its data is in flight while it
    /// measures, so whatever this station holds to combine is of measurement frames — kept, the
    /// next data frame under the sequence number inferred for one would combine with another
    /// codeword — and goes.
    fn measurement_heard(&mut self, new: bool) {
        if self.rx_measure {
            return;
        }
        if new {
            self.rx_measure = true;
            self.measured = Some(REPORT);
        } else if self.measured.is_none() {
            self.measured = Some(REPORT);
        }
        self.harq.clear();
        for record in &mut self.rx {
            if record.payload.is_none() {
                record.seq = None;
            }
        }
    }

    /// A control frame read opens the other station's transmission and states it: `count` data
    /// frames of `floor`'s family, back to back from its end. Nothing heard before is of it, and
    /// from now on a frame that does not decode counts only where one of those frames can be.
    fn open_rx(&mut self, opener: &Heard, count: usize, floor: bool) {
        self.rx_t0 = Some(opener.t_end);
        self.grid = Some((opener.t_end, count, floor));
        let records = std::mem::take(&mut self.rx);
        self.rx = records
            .into_iter()
            .filter(|r| self.on_grid(&r.frame))
            .collect();
    }

    /// Whether a frame sits where a data frame of the transmission being received can: in its
    /// family, on its slots, within its count — as its opening control frame stated, or, without
    /// it, in line with a frame of it that decoded. A false detection between the slots is a
    /// failure of nothing: counted in, it stepped the rate down the floor.
    #[allow(clippy::cast_precision_loss)]
    fn on_grid(&self, frame: &Heard) -> bool {
        let floor = self.timing.is_floor(frame.mode);
        if let Some((t0, count, grid_floor)) = self.grid {
            let slot_s = self.frame_s(grid_floor);
            let k = round_even((frame.t_start - t0) / slot_s);
            return floor == grid_floor
                && k >= 0
                && usize::try_from(k).is_ok_and(|k| k < count)
                && (frame.t_start - (t0 + k as f64 * slot_s)).abs() <= GRID_TOLERANCE_S;
        }
        let Some(reference) = self
            .rx
            .iter()
            .find(|r| r.payload.is_some())
            .map(|r| r.frame)
        else {
            return true;
        };
        let slot_s = (reference.t_end - reference.t_start).max(1e-6);
        let k = round_even((frame.t_start - reference.t_start) / slot_s);
        let offset = (frame.t_start - (reference.t_start + k as f64 * slot_s)).abs();
        floor == self.timing.is_floor(reference.mode) && offset <= GRID_TOLERANCE_S
    }

    fn infer_seq(&self, slot: usize) -> Option<u8> {
        let anchors: Vec<(usize, u8)> = self
            .rx
            .iter()
            .filter(|r| r.payload.is_some())
            .filter_map(|r| r.seq.map(|seq| (r.slot, seq)))
            .collect();
        let fallback = [AckSnapshot {
            missing: Vec::new(),
            next_new: self.rx_base,
        }];
        let snapshots: &[AckSnapshot] = if self.ack_history.is_empty() {
            &fallback
        } else {
            &self.ack_history
        };
        for snap in snapshots {
            let mut expected = snap.missing.clone();
            let mut s = snap.next_new;
            while expected.len() < MAX_BURST {
                expected.push(s);
                s = seq_after(s, 1);
            }
            let mut offset: Option<i64> = None;
            let mut consistent = true;
            for &(a_slot, a_seq) in &anchors {
                let Some(position) = expected.iter().position(|&e| e == a_seq) else {
                    consistent = false;
                    break;
                };
                let this =
                    i64::try_from(position).unwrap_or(0) - i64::try_from(a_slot).unwrap_or(0);
                match offset {
                    None => offset = Some(this),
                    Some(o) if o != this => {
                        consistent = false;
                        break;
                    }
                    Some(_) => {}
                }
            }
            if !consistent {
                continue;
            }
            let idx = i64::try_from(slot).unwrap_or(i64::MAX) + offset.unwrap_or(0);
            if let Ok(idx) = usize::try_from(idx)
                && idx < expected.len()
            {
                return Some(expected[idx]);
            }
        }
        None
    }

    /// Take a decoded data frame of this session. `late`: of a transmission already over — its
    /// data is kept, a measurement frame is of a report already made.
    fn accept(&mut self, payload: &[u8], late: bool) -> Accepted {
        let Ok((header, body)) = decode_data(payload) else {
            return Accepted::Not;
        };
        if header.session != self.session {
            return Accepted::Not;
        }
        if header.kind == DataKind::Measure {
            if late {
                return Accepted::Not;
            }
            self.measurement_heard(true);
            if usize::from(header.seq) < WINDOW - 1
                && let Some(report) = self.measured.as_mut()
            {
                *report |= 2 << header.seq;
            }
            return Accepted::Measurement;
        }
        if header.kind != DataKind::Data {
            return Accepted::Not;
        }
        if !late {
            self.measured = None;
        }
        self.stats.frames_received += 1;
        if header.piece.is_some() && !late {
            self.pieces_heard();
        }
        if in_window(header.seq, self.rx_base, WINDOW) {
            if self.max_seen.is_none_or(|seen| {
                seq_distance(header.seq, self.rx_base) > seq_distance(seen, self.rx_base)
            }) {
                self.max_seen = Some(header.seq);
            }
            // a block in pieces is acknowledged once whole
            if let Some(block) = self.block_of(header, body) {
                self.rx_buf.entry(header.seq).or_insert(block);
                self.pieces.remove(&header.seq);
                self.harq.remove(&header.seq);
            }
            while let Some(data) = self.rx_buf.remove(&self.rx_base) {
                self.harq.remove(&self.rx_base);
                self.pieces.remove(&self.rx_base);
                self.rx_base = seq_after(self.rx_base, 1);
                self.stats.bytes_delivered += data.len();
                if !data.is_empty() {
                    self.actions.push(Action::Deliver(data));
                    if !late {
                        self.delivered_here = true;
                    }
                }
            }
            if self
                .max_seen
                .is_some_and(|seen| seq_distance(seen, self.rx_base) >= WINDOW)
            {
                self.max_seen = None;
            }
        }
        Accepted::Data(header.seq)
    }

    /// What this station heard of the other's transmission being closed: the SNR measured on it
    /// (its frames that decoded or that the PHY trusts), the rung its data went at, and how many
    /// of the frames a count stated it never detected, said in this station's next control frame
    /// (ADR-0099; the model's `_observe`). Returns the SNR.
    #[allow(clippy::cast_precision_loss)]
    fn observe(&mut self, records: &[RxRecord]) -> Option<f64> {
        let snrs: Vec<f64> = records
            .iter()
            .filter(|r| r.payload.is_some() || r.frame.trusted)
            .map(|r| r.frame.snr_db)
            .collect();
        if let Some(last) = records.iter().rev().find(|r| r.payload.is_some()) {
            self.last_rx_mode = Some(last.frame.mode);
        }
        let stated = match self.grid {
            Some((_, count, _)) => Some(count),
            // without the opening control frame, a count this station can believe (R2)
            None => records
                .iter()
                .filter_map(|r| {
                    r.frame
                        .follows
                        .filter(|&f| r.payload.is_some() && !r.combined && f < MAX_FOLLOWS)
                        .map(|f| r.slot + 1 + usize::from(f))
                })
                .max(),
        };
        self.missed = stated.map_or(MISSED_UNKNOWN, |stated| {
            let missed = (0..stated)
                .filter(|k| !records.iter().any(|r| r.slot == *k))
                .count()
                .min(MAX_DATA);
            u8::try_from(missed).unwrap_or(MISSED_UNKNOWN)
        });
        (!snrs.is_empty()).then(|| snrs.iter().sum::<f64>() / snrs.len() as f64)
    }

    fn receive_window(&self) -> (u16, Vec<u8>, u8) {
        let mut bitmap = 0u16;
        let mut missing = Vec::new();
        let limit = self
            .max_seen
            .map_or(0, |seen| seq_distance(seen, self.rx_base) + 1);
        for i in 0..WINDOW {
            let s = seq_after(self.rx_base, u8::try_from(i).unwrap_or(0));
            if self.rx_buf.contains_key(&s) {
                bitmap |= 1 << i;
            } else if i < limit {
                missing.push(s);
            }
        }
        (
            bitmap,
            missing,
            seq_after(self.rx_base, u8::try_from(limit).unwrap_or(0)),
        )
    }

    /// What a control frame says this station has received — remembered, for the slot
    /// inference of the copies sent after it.
    fn ack_fields(&mut self) -> (u8, u16) {
        let (bitmap, missing, next_new) = self.receive_window();
        let snap = AckSnapshot { missing, next_new };
        self.ack_history.insert(0, snap);
        self.ack_history.truncate(2);
        // a report: nothing of the other's data is beyond base
        (self.rx_base, self.measured.unwrap_or(bitmap))
    }

    // ── the end ───────────────────────────────────────────────────────

    /// An idle station hears a control frame of a session it left: a DISC is answered with its
    /// `DISC_ACK`, a header (the master it left still in the session) with a DISC if this
    /// station was the slave — in the frame's slot, or not at all (ADR-0052, ADR-0098). A
    /// `DISC_ACK` ends the leaving.
    fn answer_left(&mut self, ctl: &GrantFrame, frame: &Heard) {
        let Some((session, until, disc_heard, was_slave)) = self.left else {
            return;
        };
        if self.now > until {
            self.left = None;
            return;
        }
        if ctl.session != session & 0x7F {
            return;
        }
        if ctl.kind == GrantKind::DiscAck {
            self.left = None;
            self.deadlines.remove(Timer::Leave);
            let leaving = self
                .slot
                .as_ref()
                .is_some_and(|slot| slot.kind == SlotKind::Leave);
            if leaving && self.in_slot(frame) {
                // an aborting master's DISC answered: the slave's identifier follows the
                // DISC_ACK, and this station's own goes after it (ADR-0075)
                self.state_end(frame.t_end + self.peer_identifier_s, frame.floor);
            }
            self.identify_after_leaving();
            return;
        }
        if self.state == State::Connecting {
            return; // a call of this station's is out: its slot is the one that matters
        }
        if self.id_owed > 0.0 && self.id_alone {
            // the other station is still there: its next words may close the session properly,
            // and this station's identifier is not sent over it on its own (ADR-0075)
            self.deadlines
                .set(Timer::Ident, self.now + self.exchange_s());
        }
        if ctl.kind == GrantKind::Disc {
            self.answer_disc(ctl, frame, GrantKind::DiscAck);
        } else if ctl.kind == GrantKind::Header && was_slave && !disc_heard {
            // the master it left still in the session. A station that was the master hears a
            // header with the number only from another pair's session — seven bits, one in 127:
            // its DISC, in that header's slot, ended a gateway's next session (ADR-0098)
            self.answer_disc(ctl, frame, GrantKind::Disc);
        }
    }

    /// An aborting master's DISC, from idle: on the floor, granting the `DISC_ACK`'s slot, up
    /// to `leave_repeats` times, each once the last one's slot is over.
    fn repeat_leave(&mut self) {
        let Some((session, until, _, _)) = self.left else {
            self.identify_after_leaving();
            return;
        };
        if self.state != State::Idle || self.leave_repeats == 0 {
            self.identify_after_leaving();
            return;
        }
        if self.now < self.hold_until - 1e-9 {
            self.deadlines.set(Timer::Leave, self.hold_until);
            return;
        }
        if self.now > until {
            self.left = None;
            self.identify_after_leaving();
            return;
        }
        self.leave_repeats -= 1;
        let mut ctl = GrantFrame::new(GrantKind::Disc, session & 0x7F);
        ctl.fam = true;
        ctl.level = u8::try_from(self.silence_level).unwrap_or(3);
        ctl.ident = self.peer_identifier_s > 0.0;
        let mut slot = Slot::new(
            SlotKind::Leave,
            self.ctl_s(true) + self.peer_identifier_s,
            true,
            Families::of(true),
        );
        slot.level = self.silence_level;
        slot.granter_turnaround_s = self.config.turnaround_s;
        self.key_granting(slot, vec![Self::control(&ctl, true)]);
        if self.leave_repeats > 0 {
            self.deadlines.set(Timer::Leave, self.hold_until);
        } else {
            self.identify_after_leaving();
        }
    }

    // ── the closing identifier (ADR-0075, ADR-0127) ───────────────────

    /// Another station's identification frame (ADR-0127 §2.4): its callsign, heard; no session's
    /// state changes. A master waiting for its closing slave's identifier to be over takes the
    /// slave's last frame, decoded, for where its transmission ends — sooner than the length it
    /// declared, which covers the floor — and keys its own after it.
    fn on_identification(&mut self, ident: IdentFrame, heard: &Heard) {
        let first = self.ident_heard.take();
        if ident.more {
            self.ident_heard = Some((ident.text, heard.t_end));
            return;
        }
        let mut text = ident.text;
        if let Some((part, end)) = first
            && (0.0..=0.25).contains(&(heard.t_start - end))
        {
            text = part + &text;
        }
        let pull = text == self.id_peer
            && self.id_owed > 0.0
            && !self.id_alone
            && heard.t_start >= self.id_after - 1e-9;
        self.event("ident_heard", text);
        if !pull {
            return;
        }
        let Some(armed) = self.deadlines.get(Timer::Ident) else {
            return;
        };
        let due = self.after(heard.t_end, heard.floor, self.peer_wait_s());
        if due < armed - 1e-9 {
            self.hold_until = due;
            self.deadlines.set(Timer::Ident, self.now.max(due));
        }
    }

    /// An aborting master's leaving is over — its DISC answered, or the last one's slot past:
    /// its closing identifier goes once that slot can no longer be in use.
    fn identify_after_leaving(&mut self) {
        if self.id_owed > 0.0 && !self.id_alone && self.state == State::Idle {
            self.deadlines
                .set(Timer::Ident, self.now.max(self.hold_until));
        }
    }

    /// The closing identifier on its own: a master's, once the last slot it granted is over, or
    /// a station's that no slot could be had for, listening first. Nothing of the session
    /// follows it.
    fn send_identifier(&mut self) {
        let length = self.id_owed;
        if length <= 0.0 {
            return;
        }
        if self.state != State::Idle
            && !(self.state == State::Connecting && self.connect_tries == 0)
        {
            return; // a session is under way: it ends with an identifier of its own
        }
        if self.now < self.hold_until - 1e-9 {
            self.deadlines.set(Timer::Ident, self.hold_until);
            return;
        }
        self.id_owed = 0.0;
        let keying = Keying {
            identifier_s: length,
            listen_first: self.id_listen,
            ..Keying::default()
        };
        let end = self.transmit(Vec::new(), keying, None);
        // a call or a probe of this station's, and an answer to another's, waits for it
        self.hold_until = self.hold_until.max(end);
    }

    /// No identifier for the session just ended: the communication goes on in a new one.
    fn drop_identifier(&mut self) {
        self.id_owed = 0.0;
        self.deadlines.remove(Timer::Ident);
    }

    /// A `DISC_ACK` that carried the closing identifier did not go out: the identifier is owed
    /// again — behind the next `DISC_ACK`, or on its own if no DISC comes (ADR-0075).
    fn owe_again(&mut self, ident: f64) {
        if ident <= 0.0 || self.state != State::Idle || self.id_owed > 0.0 {
            return;
        }
        self.id_owed = ident;
        self.id_call.clone_from(&self.my_call);
        self.id_alone = true;
        self.id_listen = true;
        self.deadlines
            .set(Timer::Ident, self.now + self.exchange_s());
    }

    fn end_session(&mut self, reason: &str, disc_heard: bool) {
        self.end_session_with(reason, disc_heard, false);
    }

    /// A master's session that ends with the other station unread: every DISC unanswered.
    fn end_session_unread(&mut self, reason: &str) {
        self.end_session_with(reason, false, true);
    }

    fn end_session_with(&mut self, reason: &str, disc_heard: bool, unread: bool) {
        let granted_until = self.slot.as_ref().map_or(self.now, |s| s.tx_end);
        let left = (self.state != State::Connecting
            && (LEFT_UNHEARD.contains(&reason) || disc_heard))
            .then(|| {
                (
                    self.session,
                    self.now + self.link_timeout(),
                    disc_heard,
                    self.role == Role::Slave,
                )
            });
        // a session that came up ends with this station's closing identifier — unless the other
        // station ended it by calling again, which goes on in the session its call opens
        // (ADR-0055 §4); a call never answered is the daemon's to identify (ADR-0055)
        let owes = self.state != State::Connecting
            && self.my_ident_s > 0.0
            && !reason.ends_with(" called again");
        let was_master = self.role == Role::Master;
        self.ended_peer_snr_db = self.peer_snr_db;
        self.ended_undelivered = self.tx_undelivered_bytes();
        let kept = (
            self.peer_turnaround_s,
            self.peer_identifier_s,
            self.silence_level,
        );
        self.state = State::Idle;
        self.role = Role::None;
        self.deadlines.remove(Timer::Connect);
        self.deadlines.remove(Timer::Ident);
        self.reset_session();
        self.tx_queue.clear();
        // what answering or leaving the old session in its slots still needs
        (
            self.peer_turnaround_s,
            self.peer_identifier_s,
            self.silence_level,
        ) = kept;
        self.left = left;
        self.id_owed = if owes { self.my_ident_s } else { 0.0 };
        self.id_call.clone_from(&self.my_call);
        self.id_peer = if was_master {
            ident_callsign(&self.remote_call)
        } else {
            String::new()
        };
        self.id_after = granted_until;
        self.event("disconnected", reason.to_owned());
        if !owes {
            return;
        }
        // where the closing identifier goes (ADR-0075): the master's once the last slot it
        // granted can no longer be in use — an aborting master's once its leaving is over; a
        // slave's behind its DISC_ACK, or on its own, listening first, when nothing of the
        // session is heard for an exchange — a live master keys at least that often
        self.id_alone = !was_master;
        // a master that read nothing of the other station at the end listens before its own: the
        // other may have given the session up first and be sending its identifier alone
        self.id_listen =
            self.id_alone || unread || matches!(reason, "no response" | "link timeout");
        if was_master && reason != "aborted" {
            self.deadlines
                .set(Timer::Ident, self.now.max(self.hold_until));
        } else if !was_master && reason == "link timeout" {
            // a slave that timed out cannot hear the master, so listening first cannot keep
            // their identifiers apart: it waits until the master has given up and identified.
            // The master gives up no later than its own link timeout after the last answer it
            // can have read — this station's last slot, inside the exchange after the frame that
            // last armed this station's timer — and identifies then (I1; the band-closes
            // scenario's two identifiers met 0.6 s apart)
            let at = self.now + self.exchange_s() + self.peer_identifier_s;
            self.deadlines.set(Timer::Ident, at);
        } else if !was_master {
            let at = if left.is_none() {
                self.now
            } else {
                self.now + self.exchange_s()
            };
            self.deadlines.set(Timer::Ident, at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rate::{AWGN_THRESHOLD_DB, FRAME_S, PAYLOAD_BYTES};

    /// The 2 300 Hz air's timing, as the model's harness hands it to the engine.
    fn wide() -> PhyTiming {
        PhyTiming {
            data_frame_s: FRAME_S[6],
            control_frame_s: 0.434,
            turnaround_s: 0.25,
            detect_latency_s: 0.15,
            tx_latency_s: 0.0,
            preamble_detect_s: Some(0.31),
            data_capacity: PAYLOAD_BYTES.to_vec(),
            mode_threshold_db: AWGN_THRESHOLD_DB.to_vec(),
            floor_data_frame_s: Some(FRAME_S[0]),
            floor_control_frame_s: Some(3.2),
            floor_modes: 6,
            control_threshold_db: Some(CONTROL_THRESHOLD_DB),
            floor_preamble_detect_s: Some(0.54),
            echo_limit: Vec::new(),
        }
    }

    #[test]
    fn a_stranded_frame_goes_at_the_most_robust_rung_of_its_new_family() {
        // ADR-0085, as test_granted.py has it: every data frame of a family is as long as the
        // others, so the body goes at the most robust usable rung it fits, not the recommendation
        let engine = GrantedEngine::new("W4ODA", wide(), GrantConfig::default(), 1);
        assert_eq!(
            engine.reencode_target(20, 6, 4),
            Some(1),
            "tone-36 under the fast tones"
        );
        // among the OFDM rungs the lowest usable one: rung 6 is beaten and off the ladder
        assert_eq!(engine.reencode_target(20, 9, 7), Some(7));
        // never into the floor while the recommendation is an OFDM rung
        let full = data_capacity(PAYLOAD_BYTES[9]);
        assert_eq!(engine.reencode_target(full, 9, 7), None);
    }

    #[test]
    fn a_body_that_fits_no_rung_up_to_the_recommendation_goes_in_the_fewest_pieces() {
        // ADR-0086, as test_granted.py has it: whole only up to the recommendation, in pieces
        // when the body fits none — at the rung up to it that cuts the fewest, the most robust of
        // those
        let engine = GrantedEngine::new("W4ODA", wide(), GrantConfig::default(), 1);
        // 60 bytes fit rung 3 whole, above a recommendation of rung 2: two pieces at rung 2,
        // two at rung 1 (31 bytes a piece), which goes
        assert_eq!(engine.reencode_target(60, 9, 2), None);
        assert_eq!(engine.split_rung(60, 9, 2), Some(1));
        // 72 bytes: two pieces at rung 2, three at rung 1
        assert_eq!(engine.split_rung(72, 3, 2), Some(2));
        // under an OFDM recommendation among the OFDM rungs: 100 bytes are two pieces at rungs
        // 8 and 9, three at rung 7; below rung 0, nowhere
        assert_eq!(engine.split_rung(100, 12, 9), Some(8));
        assert_eq!(engine.split_rung(10, 0, 0), None);
    }

    /// The wide engine with a reading of 15 dB, as the model's tests seed it: C1 chooses rung 17
    /// (64-QAM 2/3), and `queued` bytes wait to go.
    #[test]
    fn a_call_takes_its_own_tries_and_refuses_a_count_outside_its_range() {
        // ADR-0126 §12, as test_call_timing.py has it: a host program's RETRIES is the call's
        // own count, in place of call_tries, fewer as well as more
        let mut engine = GrantedEngine::new("W4ODA", wide(), GrantConfig::default(), 1);
        for bad in [0, MAX_CALL_TRIES + 1] {
            assert!(
                engine
                    .connect_lasting("KK4XYZ", None, None, None, Some(bad))
                    .is_err()
            );
            assert_eq!(engine.state(), State::Idle);
        }
        engine
            .connect_lasting("KK4XYZ", None, None, None, Some(4))
            .expect("idle");
        assert_eq!(engine.call_tries_planned(), 4);
        engine.abort();
        engine
            .connect_lasting("KK4XYZ", None, None, None, Some(1))
            .expect("idle");
        assert_eq!(engine.call_tries_planned(), 1);
        assert_eq!(engine.tries_lasting(Some(1.0), None, Some(4)), 4);
        assert_eq!(
            engine.tries_lasting(None, None, None),
            engine.config.call_tries
        );
    }

    fn seeded(queued: usize) -> GrantedEngine {
        let mut engine = GrantedEngine::new("W4ODA", wide(), GrantConfig::default(), 1);
        engine.rate.seed(15.0);
        engine.send(&vec![0; queued]);
        engine
    }

    #[test]
    fn a_short_transmission_goes_at_the_most_robust_rung_that_carries_it() {
        // ADR-0130, as test_granted.py has it: 40 bytes go at BPSK 1/3 (43 bytes), not at the
        // choice; 583 bytes, two frames at rung 17, at rung 15 (386 a frame)
        let engine = seeded(40);
        assert_eq!(engine.own_choice(), 17);
        assert_eq!(engine.carrying_rung(17, None, 6), 7);
        assert_eq!(seeded(583).carrying_rung(17, None, 6), 15);
        // what fills its frames goes at the choice
        assert_eq!(seeded(20_000).carrying_rung(17, None, 6), 17);
        // never into the floor under an OFDM choice; on the floor down to tone-24, and a body
        // one byte short of its frame (20 of 21 bytes) goes at tone-36
        assert_eq!(seeded(10).carrying_rung(7, None, 6), 7);
        assert_eq!(seeded(19).carrying_rung(4, None, 6), 0);
        assert_eq!(seeded(20).carrying_rung(4, None, 6), 1);
    }

    #[test]
    fn a_try_keeps_its_rung_and_the_rest_goes_robustly() {
        // ADR-0130: the try's frame at rung 18 takes 655 of 800 bytes; the 145 left go at rung 11
        // (190 bytes; rung 10's 141 do not hold them)
        let mut engine = seeded(800);
        assert_eq!(engine.carrying_rung(17, Some(18), 6), 11);
        engine
            .pin_mode(Some(17), None)
            .expect("rung 17 is in the table");
        assert_eq!(
            engine.carrying_rung(17, None, 6),
            17,
            "a pinned rung is kept"
        );
    }

    #[test]
    fn pieces_of_two_splits_make_their_block() {
        // the receiver places pieces by offset: a piece of a split at rung 2 and the rest of one
        // at rung 0 make the block (ADR-0086)
        let block: Vec<u8> = (0..72).collect();
        let mut held = Pieces::default();
        let first = pieces(&block, 51).expect("rung 2's pieces");
        held.place(usize::from(first[0].0.offset), &first[0].1, first[0].0.last);
        assert_eq!(held.body(), None);
        for (piece, bytes) in pieces(&block, 24).expect("rung 0's pieces").iter().skip(2) {
            held.place(usize::from(piece.offset), bytes, piece.last);
        }
        assert_eq!(held.body(), Some(block));
    }

    #[test]
    fn the_draws_are_the_models() {
        // SplitMix64 from seed 0, as `granted.Draws(0)` draws it
        let mut draws = Draws::new(0);
        assert_eq!(draws.next_u64(), 0xE220_A839_7B1D_CDAF);
        assert_eq!(draws.next_u64(), 0x6E78_9E6A_A1B9_65F4);
    }
}
