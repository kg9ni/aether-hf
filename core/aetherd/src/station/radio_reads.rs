//! What a recording keeps of the radio itself: its S-meter, its dial and its settings, read in
//! the background while a recording runs and the station is idle, and the operator's marks
//! (the busy detector's investigation, `docs/research/busy-detection/00-recording-plan.md`).
//!
//! The audio says what the radio delivered. The S-meter follows the radio's AGC itself, which
//! the audio can only suggest, and a change of dial or of a setting at the radio explains a
//! change of level that nothing in the audio does: the first batch of the investigation's
//! recordings opened on a 26 dB rise of the whole passband that only the operator could have
//! said was a knob. A mark is the operator's press of a button at a moment that matters — each
//! move part C of the plan asks for — in place of a stopwatch.
//!
//! The radio is asked only while the station is idle (no session, call, probe or Test, nothing
//! queued, not transmitting), so a reading is never on the keying port when a slot needs the
//! key; the keying thread takes the run loop's own requests before any reading in any case
//! (`ThreadedPtt`). The S-meter four times a second, the dial once a second, the settings every
//! five. The dial is read once a second whenever the station is idle, recording or not: the
//! panel's dial readout and the rules' verdict follow a knob turned at the radio within a second
//! or so, where the display's own ten-second ask left them behind (the author, 2026-11-05).
//! Only a keying interface on a thread of its own reads in the background: CAT, rigctld and
//! `FLRig`.
//!
//! The radio's own transmit state is read too, twice a second, whenever the station is not
//! transmitting and no session is up (ADR-0141): a beacon, a call or a probe the station starts
//! by itself waits while the radio says it is transmitting, so that it is not keyed over the
//! operator on the microphone. A keying line, a GPIO pin, VOX or a host program cannot be asked;
//! the station says so once, at the first such transmission.
//!
//! The radio's power setting is read every five seconds while the station is idle, where the
//! keying can ask (a Kenwood's or a Yaesu's `PC;`, ADR-0143), and a setting above the power
//! Setup step 1 gives for the station is said in the log and on the panel: KK4ODA-2's TS-480HX
//! ran 200 W into a mobile antenna on 2026-11-28 with 65 W in Setup, and RF in its CAT cable
//! garbled the releases. What the keying thread had to say of a release — one the radio took
//! only when sent again — goes into the log here too.

use super::{State, Station};
use crate::ptt::{Asked, Ptt, Readings};

/// How often the S-meter is asked for, seconds.
pub const METER_EVERY_S: f64 = 0.25;
/// How often the dial is asked for, seconds.
pub const DIAL_EVERY_S: f64 = 1.0;
/// How often the settings are asked for, seconds.
pub const SETTINGS_EVERY_S: f64 = 5.0;
/// After this many S-meter questions in a row have gone unanswered, the meter is not asked
/// again for the rest of the recording: a radio or server without one (rigctld answers
/// `RPRT` for a rig whose backend has no `STRENGTH`, and drops the connection each time).
pub const METER_GIVE_UP: u32 = 8;
/// How often the radio is asked whether it is transmitting, seconds.
pub const TRANSMIT_EVERY_S: f64 = 0.5;
/// How old an answer that the radio is transmitting may be and still hold a transmission: four
/// questions. An answer older than that is a radio that stopped answering, and holds nothing.
pub const TRANSMIT_FRESH_S: f64 = 2.0;
/// An answer taken this soon after the station's own release may still be its own transmission
/// ending, the radio's relays and its CAT a little behind the audio.
pub const OWN_RELEASE_S: f64 = 0.5;
/// How long a scan stays on its dial after the radio last said it was transmitting for another
/// program (ADR-0129 §18): the other program's turnaround in its handshake, its answer to an
/// acknowledgement, and its identification after a session. Mercury waits 0.7 s before it answers
/// a frame and identifies 2 s after a session; `Data2G` identifies 2.5 s after one.
pub const KEYED_ELSEWHERE_HOLD_S: f64 = 10.0;
/// How often the radio's power setting is asked for, seconds (ADR-0143).
pub const POWER_EVERY_S: f64 = 5.0;
/// A power setting this far above Setup's is still Setup's: a radio steps its power in watts.
pub const POWER_SLACK_W: f64 = 0.5;

/// Whether a power setting of `radio_w` is above Setup's `setup_w`: never when Setup gives
/// none (ADR-0143).
#[must_use]
pub fn power_over(radio_w: f64, setup_w: Option<f64>) -> bool {
    setup_w.is_some_and(|setup| setup > 0.0 && radio_w > setup + POWER_SLACK_W)
}

/// When a reading due at `due` and taken at `now` is next due: on its own beat, so passes that
/// do not fall on it do not slow it (a 0.25 s beat on 0.1 s passes is not every 0.3 s), or a
/// whole beat from now when it has fallen behind.
pub(super) fn next_due(due: f64, now: f64, every: f64) -> f64 {
    if due + every > now {
        due + every
    } else {
        now + every
    }
}

/// The radio's readings for the recording running, and the operator's marks in it.
#[derive(Debug, Default)]
pub(super) struct RadioReads {
    next_meter: f64,
    next_dial: f64,
    next_settings: f64,
    /// S-meter questions unanswered in a row.
    meter_misses: u32,
    /// Marks pressed in the recording.
    pub(super) marks: u32,
    next_transmit: f64,
    /// The radio's last word on its transmitting, and when it was said, on the station's clock.
    pub(super) radio_on_air: Option<(f64, bool)>,
    /// When the radio last said it was transmitting, not by this station's keying (ADR-0129 §18).
    pub(super) keyed_elsewhere_at: Option<f64>,
    /// Whether the station has said its keying cannot ask the radio.
    pub(super) said_unasked: bool,
    next_power: f64,
    /// The radio's last power setting, watts (ADR-0143).
    pub(super) power_w: Option<f64>,
    /// The power setting and Setup's power the log last spoke of: said again when either
    /// changes while the radio is above Setup's.
    power_said: Option<(f64, Option<f64>)>,
    /// When the radio last answered anything, on the station's clock: a question asked here, or
    /// a scan's move. A scan tells the radio answering nothing at all from a dial it will not
    /// take by it (ADR-0129 §19).
    pub(super) answered_at: Option<f64>,
}

impl<P: Ptt> Station<P> {
    /// Called every pass: put what the radio has said into the recording, and ask it again
    /// what is due.
    pub(super) fn read_radio(&mut self, now: f64) {
        for readings in self.ptt.inner_mut().take_readings() {
            let at = now - readings.at.elapsed().as_secs_f64();
            self.keep_readings(at, &readings);
        }
        // a release the radio took only when sent again, or not at all (ADR-0143)
        for note in self.ptt.inner_mut().take_notes() {
            self.note("release", &note);
        }
        if self.transmitting {
            return;
        }
        // the radio's own transmitting, whenever the station could start a transmission of its
        // own: idle, calling or probing, but never in a session, where it keys in slots
        let transmit = self.ptt.inner().reads_transmit()
            && !matches!(self.engine.state(), State::Connected | State::Disconnecting)
            && now >= self.radio_reads.next_transmit;
        if self.movable().is_err() {
            if transmit {
                self.ptt.inner_mut().request_readings(Asked {
                    transmit,
                    ..Asked::default()
                });
                let reads = &mut self.radio_reads;
                reads.next_transmit = next_due(reads.next_transmit, now, TRANSMIT_EVERY_S);
            }
            return;
        }
        let recording = self.recording.is_some();
        let reads = &self.radio_reads;
        let meter = recording
            && self.ptt.inner().reads_meter()
            && reads.meter_misses < METER_GIVE_UP
            && now >= reads.next_meter;
        let dial = self.ptt.can_tune() && now >= reads.next_dial;
        let settings = recording && now >= reads.next_settings;
        let power = self.ptt.inner().reads_power() && now >= reads.next_power;
        let (mode, set_mode) = self.mode_questions(now);
        let asked = Asked {
            meter,
            dial,
            settings,
            transmit,
            power,
            mode,
            set_mode,
        };
        if !asked.any() {
            return;
        }
        self.ptt.inner_mut().request_readings(asked);
        let reads = &mut self.radio_reads;
        if asked.meter {
            reads.next_meter = next_due(reads.next_meter, now, METER_EVERY_S);
        }
        if asked.dial {
            reads.next_dial = next_due(reads.next_dial, now, DIAL_EVERY_S);
        }
        if asked.settings {
            reads.next_settings = next_due(reads.next_settings, now, SETTINGS_EVERY_S);
        }
        if asked.transmit {
            reads.next_transmit = next_due(reads.next_transmit, now, TRANSMIT_EVERY_S);
        }
        if asked.power {
            reads.next_power = next_due(reads.next_power, now, POWER_EVERY_S);
        }
    }

    /// The radio's power setting against Setup's (ADR-0143): `null` until the radio has
    /// said; `over` when it is above the power Setup step 1 gives for the station.
    pub fn power_status(&self) -> serde_json::Value {
        let Some(radio_w) = self.radio_reads.power_w else {
            return serde_json::Value::Null;
        };
        let setup_w = self.config.operator.power_w;
        serde_json::json!({
            "radio_w": radio_w,
            "setup_w": setup_w,
            "over": power_over(radio_w, setup_w),
        })
    }

    /// Why the radio is still transmitting after the station released it, while it is: the
    /// keying thread sends the release again every two seconds meanwhile (ADR-0143).
    pub fn radio_stuck(&self) -> Option<String> {
        self.ptt.inner().stuck_transmitting()
    }

    /// A power setting read: kept, and said in the log when it goes above Setup's power, when
    /// either changes while it is above, and when it comes back within.
    fn note_power(&mut self, radio_w: f64) {
        self.radio_reads.power_w = Some(radio_w);
        let setup_w = self.config.operator.power_w;
        let now = (radio_w, setup_w);
        let was = self.radio_reads.power_said;
        let was_over = was.is_some_and(|(w, s)| power_over(w, s));
        if power_over(radio_w, setup_w) {
            if was != Some(now) {
                self.radio_reads.power_said = Some(now);
                self.note(
                    "power",
                    &format!(
                        "the radio is set to {radio_w:.0} W, more than the {:.0} W Setup step 1 \
                         gives for this station: turn the radio's power down, or correct Power \
                         in Setup",
                        setup_w.unwrap_or_default()
                    ),
                );
            }
        } else {
            if was_over {
                self.note(
                    "power",
                    &format!("the radio is set to {radio_w:.0} W again, within Setup's power"),
                );
            }
            self.radio_reads.power_said = Some(now);
        }
    }

    /// Whether the radio says it is transmitting now, not by this station's keying: a fresh
    /// answer, not one taken while this station's own transmission was ending (ADR-0141).
    pub(super) fn radio_on_air(&self, now: f64) -> bool {
        self.radio_reads.radio_on_air.is_some_and(|(at, on_air)| {
            on_air && now - at <= TRANSMIT_FRESH_S && at >= self.released_at + OWN_RELEASE_S
        })
    }

    /// Whether the radio said, within [`KEYED_ELSEWHERE_HOLD_S`], that it was transmitting for
    /// another program: a scan does not move it under that program's transmission, nor in its
    /// turnaround (ADR-0129 §18).
    pub(super) fn keyed_elsewhere_lately(&self, now: f64) -> bool {
        self.radio_reads
            .keyed_elsewhere_at
            .is_some_and(|at| now - at <= KEYED_ELSEWHERE_HOLD_S)
    }

    /// Say once that this keying cannot ask the radio whether it is already transmitting: a
    /// transmission the station starts by itself goes whatever is keyed at the radio.
    pub(super) fn say_radio_unasked(&mut self) {
        if self.radio_reads.said_unasked || self.ptt.inner().reads_transmit() {
            return;
        }
        self.radio_reads.said_unasked = true;
        let keying = self.ptt.describe();
        self.note(
            "radio",
            &format!(
                "{keying} cannot ask the radio whether it is already transmitting: a beacon, a \
                 call or a probe goes whatever is keyed at the radio"
            ),
        );
    }

    /// A background reading, taken at `at` on the station's clock.
    fn keep_readings(&mut self, at: f64, readings: &Readings) {
        let answered = readings.meter.is_some()
            || readings.dial_hz.is_some()
            || !readings.settings.is_empty()
            || readings.transmitting.is_some()
            || readings.power_w.is_some()
            || readings.mode.is_some()
            || matches!(readings.mode_set, Some(Ok(())));
        if answered {
            self.radio_answered(at);
        }
        if let Some(watts) = readings.power_w.filter(|_| readings.asked.power) {
            self.note_power(watts);
        }
        self.keep_mode(at, readings);
        if readings.asked.transmit {
            // an unanswered question forgets nothing: the answer before it ages out
            if let Some(on_air) = readings.transmitting {
                self.radio_reads.radio_on_air = Some((at, on_air));
                if on_air && at >= self.released_at + OWN_RELEASE_S {
                    self.radio_reads.keyed_elsewhere_at = Some(at);
                }
            }
        }
        if readings.asked.meter {
            if readings.meter.is_some() {
                self.radio_reads.meter_misses = 0;
            } else {
                self.radio_reads.meter_misses += 1;
                if self.radio_reads.meter_misses == METER_GIVE_UP {
                    self.note(
                        "recording",
                        &format!(
                            "the radio did not answer {METER_GIVE_UP} questions for its S-meter \
                             in a row; this recording goes on without it"
                        ),
                    );
                }
            }
        }
        if let Some(hz) = readings.dial_hz {
            // fresher than the display's ten-second cadence, and the rules check reads it too;
            // the display need not ask the radio itself, on the run loop, while these come. A
            // reading taken before the dial the station last read or set is stale: one asked
            // just before a scan's move came back with the dial it had left (ADR-0129)
            if self.frequency.read_at_s.is_none_or(|last| at >= last) {
                self.read_dial(hz, at);
                self.frequency.next_ask_s = self.frequency.next_ask_s.max(at + 10.0);
            }
        }
        let Some(recording) = self.recording.as_mut() else {
            return;
        };
        if let Some(meter) = readings.meter {
            recording.meter(at, meter.value, meter.scale);
        }
        if let Some(hz) = readings.dial_hz {
            recording.dial(at, hz);
        }
        for (name, value) in &readings.settings {
            recording.setting(at, name, value);
        }
    }

    /// Mark the running recording: the operator pressed Mark. Kept in the sidecar as a `mark`
    /// event numbered from 1, with `note` after the number when one is given.
    ///
    /// # Errors
    /// When nothing is being recorded.
    pub fn mark_recording(&mut self, note: Option<&str>) -> Result<(u32, f64), String> {
        let now = self.now();
        let state = format!("{:?}", self.engine.state());
        let Some(recording) = self.recording.as_mut() else {
            return Err("nothing is being recorded".into());
        };
        self.radio_reads.marks += 1;
        let mark = self.radio_reads.marks;
        let detail = note
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map_or_else(|| mark.to_string(), |text| format!("{mark} {text}"));
        recording.event(now, "mark", &detail, &state);
        let t_s = recording.time_of(now);
        self.note("recording", &format!("mark {mark} at {t_s:.1} s"));
        Ok((mark, t_s))
    }

    /// What the running recording holds of the radio and the operator, for the panel: the
    /// marks pressed, the S-meter readings, and whether this keying interface reads the meter
    /// at all.
    #[must_use]
    pub fn recording_reads(&self) -> Option<serde_json::Value> {
        let recording = self.recording.as_ref()?;
        Some(serde_json::json!({
            "marks": self.radio_reads.marks,
            "meter_readings": recording.meter_readings(),
            "reads_meter": self.ptt.inner().reads_meter(),
        }))
    }
}
