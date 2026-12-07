//! A control-API radio lease that parks a scanning host (ADR-0147).
//!
//! `radio.hold` on a WebSocket connection owns the lease; the host adapter hears
//! `PENDING` / `CANCELPENDING` so linbpq (and Trimode) keep the dial still while `RadioPost`
//! works. The lease ends on `radio.release` or when the connection closes.

use serde_json::{Value, json};

use super::{State, Station, beacons::unix_ms};
use crate::{
    control::protocol::{ConnectionId, ConnectionKind},
    ptt::Ptt,
};

/// Who holds the radio lease, when one is held.
#[derive(Debug, Clone)]
struct Lease {
    owner: ConnectionId,
    app: String,
    reason: Option<String>,
    since_ms: u64,
    /// Taken automatically for a control-API session (Gateway inbound/outbound).
    /// Cleared when that session ends so Idle Listening does not keep the dial parked.
    auto_session: bool,
}

/// Lease state and the host PENDING news the run loop publishes.
#[derive(Debug, Default)]
pub(super) struct RadioHold {
    lease: Option<Lease>,
    /// Host news: `true` = say `PENDING`, `false` = say `CANCELPENDING`.
    news: Vec<bool>,
}

/// Why a `radio.hold` was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HoldRefusal {
    /// The engine is in a call or session, or another linbpq HF port owns the radio.
    Busy(String),
    /// The radio is keyed.
    Transmitting,
    /// A host-owned call or session is under way.
    ///
    /// Kept for error-shape stability; Idle + leftover `claims.owner` must not produce
    /// this (see `radio_hold`). Live host sessions refuse as [`Self::Busy`] instead.
    HostOwns,
    /// Another connection already holds the lease.
    HeldBy(String),
}

impl HoldRefusal {
    /// Control-API error code (`busy`).
    #[must_use]
    pub fn code(&self) -> &'static str {
        "busy"
    }

    /// Sentence for the error message.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Busy(why) => format!("Cannot hold the radio: {why}."),
            Self::Transmitting => "Cannot hold the radio: it is transmitting.".into(),
            Self::HostOwns => {
                "Cannot hold the radio: a host program owns the call or session under way.".into()
            }
            Self::HeldBy(app) => {
                format!("Cannot hold the radio: {app} already holds it.")
            }
        }
    }
}

impl RadioHold {
    /// `status.radio` / the `radio` event.
    #[must_use]
    pub fn status(&self) -> Value {
        match &self.lease {
            None => json!({
                "held": false,
                "by": Value::Null,
                "app": Value::Null,
                "reason": Value::Null,
                "since_ms": Value::Null,
            }),
            Some(lease) => json!({
                "held": true,
                "by": lease.owner.id,
                "app": lease.app,
                "reason": lease.reason,
                "since_ms": lease.since_ms,
            }),
        }
    }

    fn take_news(&mut self) -> Vec<bool> {
        std::mem::take(&mut self.news)
    }
}

impl<P: Ptt> Station<P> {
    /// Take a radio lease for `owner` (ADR-0147).
    ///
    /// # Errors
    /// [`HoldRefusal`] when the station is busy, transmitting, a host owns the session, or
    /// another connection already holds.
    pub fn radio_hold(
        &mut self,
        owner: ConnectionId,
        reason: Option<String>,
    ) -> Result<Value, HoldRefusal> {
        if self.transmitting() {
            return Err(HoldRefusal::Transmitting);
        }
        match self.state() {
            State::Idle => {}
            State::Connecting => {
                return Err(HoldRefusal::Busy("a call is under way".into()));
            }
            State::Connected => {
                return Err(HoldRefusal::Busy("a session is under way".into()));
            }
            State::Disconnecting => {
                return Err(HoldRefusal::Busy("a session is ending".into()));
            }
        }
        // Do **not** refuse on lingering `claims.owner` while Idle. That field is kept
        // after a session on purpose ("whose it was, until the next"); `status` hides it
        // when Idle. Treating a leftover Host owner as HostOwns blocked RadioPost
        // `radio.hold` / tune after every linbpq call until aetherd was restarted
        // (KG9NI 2026-12-07). Real host sessions are already Busy above.
        // Another linbpq HF modem (Mercury, data2g, …) may already own the radio.
        if let Some(why) = crate::bpq_share::foreign_hf_busy() {
            return Err(HoldRefusal::Busy(why));
        }
        if let Some(lease) = &self.radio_hold.lease {
            if lease.owner == owner {
                // same connection: refresh reason, stay held, no second PENDING
                let mut next = lease.clone();
                next.reason = reason;
                self.radio_hold.lease = Some(next);
                return Ok(self.radio_hold_status());
            }
            return Err(HoldRefusal::HeldBy(lease.app.clone()));
        }
        let app = self
            .program_name(owner)
            .unwrap_or_else(|| "a program".to_owned());
        let since_ms = unix_ms();
        self.radio_hold.lease = Some(Lease {
            owner,
            app: app.clone(),
            reason: reason.clone(),
            since_ms,
            auto_session: false,
        });
        self.radio_hold.news.push(true);
        let why = reason
            .as_deref()
            .map(|r| format!(" ({r})"))
            .unwrap_or_default();
        self.note("radio", &format!("held by {app}{why}"));
        Ok(self.radio_hold_status())
    }

    /// Park linbpq for a **control-API** call/session (KG9NI Gateway always-on).
    ///
    /// Unlike [`Self::radio_hold`], this may run once the engine is already Connecting or
    /// Connected when `owner` is that session's owner — Aether otherwise refuses `radio.hold`
    /// after Connecting, which is too late for inbound Gateway sessions beside a scanning host.
    ///
    /// Idle Listening with a claim and **no** call must not call this (no hold).
    pub(super) fn radio_hold_for_session(
        &mut self,
        owner: ConnectionId,
        reason: Option<String>,
    ) -> Result<Value, HoldRefusal> {
        if owner.kind != ConnectionKind::Control {
            return Err(HoldRefusal::Busy(
                "session lease is only for a control-API program".into(),
            ));
        }
        match self.state() {
            State::Idle => {}
            State::Connecting | State::Connected => {
                if self.owner() != Some(owner) {
                    return Err(HoldRefusal::Busy(
                        "a call or session owned by someone else is under way".into(),
                    ));
                }
            }
            State::Disconnecting => {
                return Err(HoldRefusal::Busy("a session is ending".into()));
            }
        }
        if let Some(why) = crate::bpq_share::foreign_hf_busy() {
            return Err(HoldRefusal::Busy(why));
        }
        if let Some(lease) = &self.radio_hold.lease {
            if lease.owner == owner {
                let mut next = lease.clone();
                next.reason = reason;
                next.auto_session = true;
                self.radio_hold.lease = Some(next);
                return Ok(self.radio_hold_status());
            }
            return Err(HoldRefusal::HeldBy(lease.app.clone()));
        }
        let app = self
            .program_name(owner)
            .unwrap_or_else(|| "a program".to_owned());
        let since_ms = unix_ms();
        self.radio_hold.lease = Some(Lease {
            owner,
            app: app.clone(),
            reason: reason.clone(),
            since_ms,
            auto_session: true,
        });
        self.radio_hold.news.push(true);
        let why = reason
            .as_deref()
            .map(|r| format!(" ({r})"))
            .unwrap_or_default();
        self.note("radio", &format!("held by {app} for its session{why}"));
        Ok(self.radio_hold_status())
    }

    /// End an auto session lease when the call/session returns to Idle.
    pub(super) fn radio_release_auto_session(&mut self) {
        let Some(lease) = &self.radio_hold.lease else {
            return;
        };
        if !lease.auto_session {
            return;
        }
        let owner = lease.owner;
        let _ = self.radio_release(owner);
    }

    /// Clear a lease this connection holds. Returns whether one was cleared.
    pub fn radio_release(&mut self, connection: ConnectionId) -> bool {
        let Some(lease) = &self.radio_hold.lease else {
            return false;
        };
        if lease.owner != connection {
            return false;
        }
        let app = lease.app.clone();
        self.radio_hold.lease = None;
        self.radio_hold.news.push(false);
        self.note("radio", &format!("released by {app}"));
        true
    }

    /// A connection closed: drop its lease if it held one.
    pub(super) fn radio_hold_connection_closed(&mut self, connection: ConnectionId) {
        if self
            .radio_hold
            .lease
            .as_ref()
            .is_some_and(|lease| lease.owner == connection)
        {
            let app = self
                .radio_hold
                .lease
                .as_ref()
                .map_or_else(|| "a program".to_owned(), |lease| lease.app.clone());
            self.radio_hold.lease = None;
            self.radio_hold.news.push(false);
            self.note("radio", &format!("released: {app} has gone"));
        }
    }

    /// `status.radio`.
    #[must_use]
    pub fn radio_hold_status(&self) -> Value {
        self.radio_hold.status()
    }

    /// Host PENDING / CANCELPENDING news for the lease (ADR-0147).
    pub fn take_radio_hold_news(&mut self) -> Vec<bool> {
        self.radio_hold.take_news()
    }

    /// Whether a control-API lease is held now.
    #[must_use]
    pub fn radio_held(&self) -> bool {
        self.radio_hold.lease.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ptt::NullPtt;
    use crate::station::{Station, StationConfig};

    fn station() -> Station<NullPtt> {
        Station::new(
            StationConfig {
                callsign: "W4ODA".to_owned(),
                wait_for_clear: false,
                ..StationConfig::default()
            },
            NullPtt::default(),
            1,
        )
    }

    fn control(id: u64) -> ConnectionId {
        ConnectionId {
            id,
            kind: ConnectionKind::Control,
        }
    }

    #[test]
    fn a_connection_holds_and_releases_the_radio() {
        let mut station = station();
        let owner = control(7);
        let status = station
            .radio_hold(owner, Some("RadioPost outbound".into()))
            .expect("idle");
        assert_eq!(status["held"], true);
        assert_eq!(status["by"], 7);
        assert_eq!(status["reason"], "RadioPost outbound");
        assert_eq!(station.take_radio_hold_news(), [true]);
        assert!(station.radio_release(owner));
        assert_eq!(station.radio_hold_status()["held"], false);
        assert_eq!(station.take_radio_hold_news(), [false]);
    }

    #[test]
    fn a_second_connection_cannot_steal_the_lease() {
        let mut station = station();
        station.radio_hold(control(1), None).expect("first");
        let err = station.radio_hold(control(2), None).expect_err("second");
        assert_eq!(err.code(), "busy");
        assert!(err.message().contains("already holds"));
    }

    #[test]
    fn dropping_the_connection_releases_the_lease() {
        let mut station = station();
        let owner = control(3);
        station.radio_hold(owner, None).expect("held");
        let _ = station.take_radio_hold_news();
        station.radio_hold_connection_closed(owner);
        assert!(!station.radio_held());
        assert_eq!(station.take_radio_hold_news(), [false]);
    }

    #[test]
    fn a_session_lease_releases_without_clearing_a_manual_hold() {
        let mut station = station();
        let owner = control(9);
        station
            .radio_hold(owner, Some("manual".into()))
            .expect("manual");
        let _ = station.take_radio_hold_news();
        station.radio_release_auto_session();
        assert!(station.radio_held(), "manual hold must stay");
        assert!(station.take_radio_hold_news().is_empty());
    }
}
