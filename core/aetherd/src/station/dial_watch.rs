// SPDX-License-Identifier: MIT OR Apache-2.0
//! The radio moved during a call, a probe or a session, by another program or at the radio.
//!
//! The station never moves the radio while a contact is under way (`dial_movable`), so a dial
//! reading that changes then is someone else's doing. KG9NI's linbpq scanned its channels through
//! `FLRig` while `RadioPost` called on 3.590 MHz (2026-12-05, report 24 §6): 3.5 s into the first
//! try the radio went to 7.1013 MHz, then to two other channels, and the call's tries went out on
//! all of them with no word of it. The rules check reads the dial before every transmission whose
//! reading has aged (`DIAL_FRESH_S`, 2 s) where the keying can ask (CAT, rigctld, `FLRig`),
//! whatever the rules, so a move is seen before the station keys on the new dial: it is now said
//! once a contact, in the log and on the panel.

use super::{State, Station};
use crate::ptt::Ptt;

/// A move of the radio during a contact, as the panel shows it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct DialMoved {
    pub(super) from_hz: u64,
    pub(super) to_hz: u64,
    /// `call`, `probe` or `session`.
    pub(super) during: &'static str,
    pub(super) remote: String,
    /// When it was seen, milliseconds since 1970: what the panel's × is kept against.
    pub(super) at_ms: u64,
}

/// What the station watches of its dial during a contact.
#[derive(Debug, Default)]
pub(super) struct DialWatch {
    /// When the contact under way began, as the watch first saw it; `None` between contacts.
    contact_since: Option<f64>,
    /// The last move seen, kept for the panel until the next contact begins.
    pub(super) moved: Option<DialMoved>,
}

impl<P: Ptt> Station<P> {
    /// Whether a call, a probe or a session is under way: the station keeps the radio where it is
    /// for it, so a move is another's.
    pub(super) fn in_contact(&self) -> bool {
        self.engine.state() != State::Idle || self.probing()
    }

    /// Called every pass: a contact that has begun clears the last move, and one that is over
    /// lets the next be said.
    pub(super) fn advance_dial_watch(&mut self, now: f64) {
        if self.in_contact() {
            if self.dial_watch.contact_since.is_none() {
                self.dial_watch.contact_since = Some(now);
                self.dial_watch.moved = None;
            }
        } else {
            self.dial_watch.contact_since = None;
        }
    }

    /// A reading of the dial that differs from the last one, during a contact: said once a
    /// contact, in the log and in the status.
    pub(super) fn note_dial_moved(&mut self, from_hz: u64, to_hz: u64, now: f64) {
        if !self.in_contact() {
            return;
        }
        if self.dial_watch.contact_since.is_none() {
            self.dial_watch.contact_since = Some(now);
            self.dial_watch.moved = None;
        }
        if self.dial_watch.moved.is_some() {
            return;
        }
        let during = match self.engine.state() {
            State::Connected | State::Disconnecting => "session",
            State::Connecting => "call",
            State::Idle => "probe",
        };
        // a probe's remote is the operator's probe's, when the engine is not calling
        let remote = match (&self.probe_try, self.engine.state()) {
            (Some(probe), State::Idle) => probe.remote.clone(),
            _ => self.engine.remote_call.clone(),
        };
        let mhz = |hz: u64| hz as f64 / 1e6;
        self.note(
            "dial",
            &format!(
                "the radio was moved from {:.4} MHz to {:.4} MHz during the {during} with \
                 {remote}, by another program or at the radio: what the station sends goes out \
                 on {:.4} MHz now",
                mhz(from_hz),
                mhz(to_hz),
                mhz(to_hz)
            ),
        );
        self.dial_watch.moved = Some(DialMoved {
            from_hz,
            to_hz,
            during,
            remote,
            at_ms: super::beacons::unix_ms(),
        });
    }

    /// The last move of the radio during a contact, for the panel: `null` when there was none
    /// since the last contact began.
    #[must_use]
    pub fn dial_moved_status(&self) -> serde_json::Value {
        self.dial_watch
            .moved
            .as_ref()
            .map_or(serde_json::Value::Null, |moved| {
                serde_json::json!({
                    "from_hz": moved.from_hz,
                    "to_hz": moved.to_hz,
                    "during": moved.during,
                    "remote": moved.remote,
                    "at_ms": moved.at_ms,
                })
            })
    }
}
