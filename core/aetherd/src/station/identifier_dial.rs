// SPDX-License-Identifier: MIT OR Apache-2.0
//! The identifier of a contact that went no further than its setup goes on the dial the setup
//! went on (ADR-0055 §6).
//!
//! A call nobody answered, or a probe no call followed, is identified on its own once the station
//! has been idle 30 s (ADR-0055 §4). The station kept when the setup went and as which callsign,
//! not on which dial. On 2026-12-05 three of KG9NI's seven such identifiers went out on another
//! band and two on another channel of the call's band: linbpq's scan, or `RadioPost` tuning for its
//! next listen, had moved the radio meanwhile. At 01:28:28Z a program's tune back to the call's
//! dial was refused, because the identifier waiting held whatever dial the radio was on (report
//! 24 §7). §97.119(a) asks for the identifier on the transmitting channel.
//!
//! Now each setup transmission's dial is kept as the rules check read it before the key (one
//! within [`KNOB_TOLERANCE_HZ`], at most [`SETUP_DIALS_MAX`]). The identifier goes once on each,
//! the station tuning the radio there where its keying can, and after the last the radio goes
//! back where it was. A tune to the queued identifier's dial is never refused for it. Where the
//! radio cannot be tuned, the identifier goes where the radio is, and the log says the dials
//! differ.

use std::collections::VecDeque;

use super::scan::KNOB_TOLERANCE_HZ;
use super::{Outgoing, Station};
use crate::ptt::Ptt;

/// The most dials a setup's identifier goes on: a call's tries on more dials than that were
/// scanned under it, and four identifiers are already half a minute of the radio's time.
pub(super) const SETUP_DIALS_MAX: usize = 4;

/// Where the setup's identifier goes.
#[derive(Debug, Clone, Default)]
pub(super) struct IdentifierDials {
    /// The dials the contact's setup transmissions went on, in the order it first went on each.
    pub(super) setup: Vec<u64>,
    /// The dials still to identify on, once the identifier fell due.
    left: VecDeque<u64>,
    /// The dial the identifier queued now goes on; `None` when no dial was read for the setup.
    pub(super) on: Option<u64>,
    /// Where the radio was before the station tuned it for the identifier: put back after the
    /// last.
    return_to: Option<u64>,
    /// The log has said the queued identifier goes elsewhere than its dial: said once an
    /// identifier.
    elsewhere_said: bool,
    /// The station is to tune the radio for the identifier and waits for another program's
    /// transmission on it to end (ADR-0129 §18): the identifier waits with it.
    pub(super) waiting_to_tune: bool,
}

impl IdentifierDials {
    /// A setup transmission went on `hz`: kept if it is a dial the setup had not gone on.
    pub(super) fn went_on(&mut self, hz: u64) {
        let known = self
            .setup
            .iter()
            .any(|&dial| dial.abs_diff(hz) <= KNOB_TOLERANCE_HZ);
        if !known && self.setup.len() < SETUP_DIALS_MAX {
            self.setup.push(hz);
        }
    }

    /// Whether `hz` is the queued identifier's dial.
    pub(super) fn is_on(&self, hz: u64) -> bool {
        self.on
            .is_some_and(|dial| dial.abs_diff(hz) <= KNOB_TOLERANCE_HZ)
    }
}

/// A dial in megahertz, as the log writes it.
fn mhz(hz: u64) -> String {
    format!("{:.4} MHz", hz as f64 / 1e6)
}

impl<P: Ptt> Station<P> {
    /// The identifier falls due: it goes once on each dial the setup went on, the first now.
    pub(super) fn queue_setup_identifier(&mut self) {
        let dials = &mut self.identifier.dials;
        dials.left = std::mem::take(&mut dials.setup).into();
        dials.on = dials.left.pop_front();
        dials.elsewhere_said = false;
        dials.waiting_to_tune = false;
        self.pending.push_back(Outgoing::Identifier);
    }

    /// Called every pass: the next dial's identifier is queued once one has gone, and after the
    /// last the radio goes back where it was. A contact that begins meanwhile takes the radio
    /// where it is. The radio is put on a queued identifier's dial as it starts
    /// ([`Self::identifier_to_its_dial`]): what is queued starts from the playback path too,
    /// between passes.
    pub(super) fn advance_identifier_dial(&mut self, now: f64) {
        if self.in_contact() {
            let dials = &mut self.identifier.dials;
            dials.left.clear();
            dials.on = None;
            dials.return_to = None;
            dials.waiting_to_tune = false;
            return;
        }
        let queued = self
            .pending
            .iter()
            .any(|next| matches!(next, Outgoing::Identifier));
        let on_air = self.transmitting || !self.playback.is_empty();
        if queued || on_air {
            return;
        }
        // the last identifier went, or was dropped: the next dial's, or the radio back
        if let Some(next) = self.identifier.dials.left.pop_front() {
            let dials = &mut self.identifier.dials;
            dials.on = Some(next);
            dials.elsewhere_said = false;
            self.pending.push_back(Outgoing::Identifier);
            return;
        }
        self.identifier.dials.waiting_to_tune = false;
        let Some(back) = self.identifier.dials.return_to else {
            self.identifier.dials.on = None;
            return;
        };
        // not under another program's transmission, nor while something else holds the dial
        if self.keyed_elsewhere_lately(now)
            || self.radio_on_air(now)
            || self.dial_movable().is_err()
        {
            return;
        }
        let here = self.frequency.value;
        let dials = &mut self.identifier.dials;
        dials.return_to = None;
        let left_alone = here.is_some_and(|hz| dials.is_on(hz));
        dials.on = None;
        if !left_alone {
            // moved again since, by another program or the knob: left where it was put
            return;
        }
        match self.ptt.inner_mut().set_frequency_hz(back) {
            Ok(()) => {
                self.restart_receiver();
                self.read_dial(back, now);
                self.frequency.next_ask_s = now + 2.0;
                self.refresh_ceiling(true);
                self.note(
                    "identifier",
                    &format!("the radio back on {} after the identifier", mhz(back)),
                );
            }
            Err(error) => self.note(
                "identifier",
                &format!(
                    "the radio would not go back to {} after the identifier: {error}",
                    mhz(back)
                ),
            ),
        }
    }

    /// Put the radio on the dial of the identifier at the head of the queue, where the keying can
    /// tune it, before the gate judges it; otherwise say once that it goes elsewhere. Tried once
    /// an identifier: one the radio would not tune for goes where the radio is.
    pub(super) fn identifier_to_its_dial(&mut self, now: f64) {
        if !matches!(self.pending.front(), Some(Outgoing::Identifier))
            || self.in_contact()
            || self.identifier.dials.elsewhere_said
        {
            self.identifier.dials.waiting_to_tune = false;
            return;
        }
        let (Some(dial), Some(here)) = (self.identifier.dials.on, self.frequency.value) else {
            self.identifier.dials.waiting_to_tune = false;
            return;
        };
        if self.identifier.dials.is_on(here) {
            self.identifier.dials.waiting_to_tune = false;
            return;
        }
        let what = self.identifier.setup_what;
        if !self.ptt.can_tune() {
            self.identifier.dials.waiting_to_tune = false;
            self.say_identifier_elsewhere(&format!(
                "goes out on {}, where the radio is: the {what} went out on {}, and this keying \
                 cannot tune the radio",
                mhz(here),
                mhz(dial)
            ));
            return;
        }
        // never under another program's transmission on the radio, nor in its turnaround
        if self.keyed_elsewhere_lately(now) || self.radio_on_air(now) {
            self.identifier.dials.waiting_to_tune = true;
            return;
        }
        self.identifier.dials.waiting_to_tune = false;
        match self.ptt.inner_mut().set_frequency_hz(dial) {
            Ok(()) => {
                // nothing heard on the dial left is answered on this one
                self.restart_receiver();
                self.read_dial(dial, now);
                self.frequency.next_ask_s = now + 2.0;
                self.refresh_ceiling(true);
                let back = *self.identifier.dials.return_to.get_or_insert(here);
                self.note(
                    "identifier",
                    &format!(
                        "the radio tuned to {}, where the {what} went, for the identifier; back \
                         to {} after",
                        mhz(dial),
                        mhz(back)
                    ),
                );
            }
            Err(error) => self.say_identifier_elsewhere(&format!(
                "goes out on {}, where the radio is: the {what} went out on {}, and the radio \
                 would not tune there ({error})",
                mhz(here),
                mhz(dial)
            )),
        }
    }

    /// Said once an identifier.
    fn say_identifier_elsewhere(&mut self, line: &str) {
        if !self.identifier.dials.elsewhere_said {
            self.identifier.dials.elsewhere_said = true;
            self.note("identifier", line);
        }
    }

    /// The dial the identifier owed or queued goes on, for the panel: `None` when none was read.
    pub(super) fn identifier_dial(&self) -> Option<u64> {
        self.identifier
            .dials
            .on
            .or_else(|| self.identifier.dials.setup.first().copied())
    }
}
