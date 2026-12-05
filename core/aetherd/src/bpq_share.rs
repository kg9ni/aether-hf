//! Shared-radio busy check for stations that share one HF radio with linbpq.
//!
//! Aether's own engine state only covers sessions on *this* modem. linbpq may have
//! Mercury, data2g, or another VARA port ATTACHed on the same radio (`INTERLOCK=1`).
//! Those sessions leave Aether Idle, so `radio.hold` / `frequency.set` would still
//! move FLRig and cut the other station off (KG9NI 2026-12-05: KC9MTP on PORT 9 /
//! Mercury on PORT 4 while RadioPost set 7.101 MHz).
//!
//! linbpq's HTTP `/api/ports` reports `State: "In"` while a port is attached. Any
//! foreign HF port In means the shared radio is busy: refuse. PORT 5 (this Aether)
//! is not listed here: a real Aether host session is refused by engine state /
//! `HostOwns`; an INTERLOCK companion may ATTACH PORT 5 while we hold the lease.
//!
//! Enabled when `AETHER_BPQ_PORTS_URL` is set (default on the lease trial:
//! `http://127.0.0.1:8080/api/ports`). Set it empty / `off` to disable. Fail-closed:
//! if the check is enabled and linbpq cannot be asked, refuse.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Deserialize;

/// HF INTERLOCK ports that are *not* this Aether (PORT 5).
const FOREIGN_HF: &[u32] = &[2, 3, 4, 7, 8, 9];

const CACHE_OK: Duration = Duration::from_millis(400);
const HTTP_TIMEOUT: Duration = Duration::from_millis(400);

#[derive(Debug, Deserialize)]
struct PortsDoc {
    ports: Vec<PortRow>,
}

#[derive(Debug, Deserialize)]
struct PortRow {
    #[serde(rename = "Number")]
    number: u32,
    #[serde(rename = "State")]
    state: String,
    #[serde(rename = "ID")]
    id: Option<String>,
}

#[derive(Debug, Clone)]
enum Snapshot {
    Clear,
    Busy(String),
    /// Could not ask linbpq.
    Unknown(String),
}

struct Cache {
    at: Instant,
    snap: Snapshot,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

/// Why the shared radio must not move / be leased, when set.
#[must_use]
pub fn foreign_hf_busy() -> Option<String> {
    let url = ports_url()?;
    let snap = cached_or_fetch(&url);
    match snap {
        Snapshot::Clear => None,
        Snapshot::Busy(why) | Snapshot::Unknown(why) => Some(why),
    }
}

fn ports_url() -> Option<String> {
    // Opt-in: the lease trial sets AETHER_BPQ_PORTS_URL=http://127.0.0.1:8080/api/ports.
    // Unset / off / empty → no check (stock Aether and unit tests stay unchanged).
    match std::env::var("AETHER_BPQ_PORTS_URL") {
        Ok(v) => {
            let t = v.trim();
            if t.is_empty() || t.eq_ignore_ascii_case("off") || t == "0" {
                None
            } else {
                Some(t.to_owned())
            }
        }
        Err(_) => None,
    }
}

fn cached_or_fetch(url: &str) -> Snapshot {
    if let Ok(guard) = CACHE.lock() {
        if let Some(c) = guard.as_ref() {
            if c.at.elapsed() < CACHE_OK {
                return c.snap.clone();
            }
        }
    }
    let snap = fetch(url);
    if let Ok(mut guard) = CACHE.lock() {
        *guard = Some(Cache {
            at: Instant::now(),
            snap: snap.clone(),
        });
    }
    snap
}

fn fetch(url: &str) -> Snapshot {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(HTTP_TIMEOUT))
        .http_status_as_error(true)
        .build()
        .into();
    let mut response = match agent.get(url).call() {
        Ok(r) => r,
        Err(e) => {
            return Snapshot::Unknown(format!(
                "cannot confirm linbpq is idle ({e}); not moving the radio"
            ));
        }
    };
    let body = match response.body_mut().read_to_string() {
        Ok(b) => b,
        Err(e) => {
            return Snapshot::Unknown(format!(
                "cannot confirm linbpq is idle ({e}); not moving the radio"
            ));
        }
    };
    let doc: PortsDoc = match serde_json::from_str(&body) {
        Ok(d) => d,
        Err(e) => {
            return Snapshot::Unknown(format!(
                "cannot confirm linbpq is idle (bad /api/ports: {e}); not moving the radio"
            ));
        }
    };
    for p in doc.ports {
        if !FOREIGN_HF.contains(&p.number) {
            continue;
        }
        if p.state.eq_ignore_ascii_case("In") {
            let label = p
                .id
                .as_deref()
                .filter(|s| !s.is_empty())
                .map_or_else(|| format!("port {}", p.number), str::to_owned);
            return Snapshot::Busy(format!(
                "linbpq has an HF connection on {label} (port {}); connection wins",
                p.number
            ));
        }
    }
    Snapshot::Clear
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foreign_list_skips_aether_port_five() {
        assert!(!FOREIGN_HF.contains(&5));
        assert!(FOREIGN_HF.contains(&4));
        assert!(FOREIGN_HF.contains(&9));
    }

    #[test]
    fn parse_in_port() {
        let doc: PortsDoc = serde_json::from_str(
            r#"{"ports":[{"Number":4,"State":"In","ID":"HF mercury","Driver":"VARA"},
                         {"Number":5,"State":"Open","ID":"HF aether","Driver":"VARA"}]}"#,
        )
        .unwrap();
        let busy = doc.ports.iter().find(|p| {
            FOREIGN_HF.contains(&p.number) && p.state.eq_ignore_ascii_case("In")
        });
        assert_eq!(busy.unwrap().number, 4);
    }
}
