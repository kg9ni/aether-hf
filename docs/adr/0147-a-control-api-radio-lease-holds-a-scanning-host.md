# ADR-0147: A control-API radio lease holds a scanning host

**Status:** accepted on the KG9NI fork `ernie/radio-lease`, 2026-12-05 (field proposal from
KG9NI's issue; Facundo asked to try linbpq `SCANSTOP` first, then pick the lease up if that
falls short). **Wire:** control API only. **Host:** reuses `PENDING` / `CANCELPENDING`. No
configuration key and no schema bump for the lease itself. Phase 2 adds `[ptt] kind =
"flrig_dial"` (schema 18) so VOX stations can set the dial through FLRig without `rig.set_ptt`.

## 1. Context

Aether already shares one station between linbpq on the VARA host port and RadioPost on the
control API (ADR-0106). Inbound calls get a host `PENDING` that parks linbpq's FLRig scan
(ADR-0138). RadioPost's *outbound* connect does not: linbpq kept stepping the dial during
KG9NI's 2026-12-04 calls (7.101 → 14.102 MHz while `Connecting`), and with `[ptt] kind =
"flrig"` Aether's `rig.set_ptt` timed out against linbpq (`Resource temporarily unavailable`).

Hand `RADIO R1 SCANSTOP` parks the dial without code changes. It does not teach RadioPost to
ask, and INTERLOCK still does not see a control-API session. A lease on the control API that
raises the same `PENDING` linbpq already honours closes that gap without a linbpq fork.

## 2. Decision

### 2.1 `radio.hold` / `radio.release`

A WebSocket control client may:

- `radio.hold { reason? }` — this connection holds the radio lease;
- `radio.release` — clear a lease this connection holds.

Refused `busy` when the engine is not Idle, the station is transmitting, another linbpq HF
port owns the radio (`bpq_share`), or another connection already holds the lease. A leftover
`claims.owner` after Idle (status hides it) must **not** refuse hold — that sticky HostOwns
path locked RadioPost out of tune until aetherd restart (KG9NI 2026-12-07). Refused
`unsupported` on a one-shot `POST` (no connection to own the lease). Auto-release when the
connection closes (same spirit as scan ownership, ADR-0129).

`status.radio` and a `radio` event carry `{ held, by, app, reason, since_ms }`.

### 2.2 Host `PENDING` / `CANCELPENDING`

While the lease is held and a host program is attached, the host adapter writes `PENDING` once
(event `radio_hold` `{ "on": true }`), even if `LISTEN` is briefly off mid-scan. `LISTEN OFF`
does **not** cancel a lease PENDING (unlike ADR-0138's arriving-frame PENDING). On release or
connection drop: `CANCELPENDING` once (`radio_hold` `{ "on": false }`), so linbpq resumes
scanning as after a frame that came to nothing.

No new VARA verb. `[host] scans` need not be on for the lines to be written; a non-scanning
host ignores them harmlessly.

### 2.3 Phase 2: dial without keying

`[ptt] kind = "flrig_dial"` (address as for `flrig`) opens FLRig for `rig.get_vfo` /
`rig.set_vfo` only. `key` / `unkey` are no-ops: SignaLink VOX keys from audio. `config.set` of
`ptt.kind` (and related keys) rebuilds the live PTT object so a switch away from `flrig` is
not sticky until restart.

## 3. Alternatives considered

- **Operator-only `SCANSTOP`:** works; not automatable for RadioPost; INTERLOCK blind to the
  session.
- **New host verb (`HOLD`):** would need a linbpq change; `PENDING` is already enough.
- **Reuse the `arriving` event alone:** `LISTEN OFF` cancels it (ADR-0138); a long RadioPost
  session would lose the hold when linbpq toggles `LISTEN`.
- **Aether keeps `flrig` for PTT during the lease:** still contends with linbpq's `PTT FLRIG`.

## 4. Consequences

RadioPost (or a script) can hold → set dial (by hand in Phase 1, or `frequency.set` with
`flrig_dial` in Phase 2) → connect on VOX → release, without restarting linbpq. A second
control client cannot steal the lease. Upstream offer: this ADR, tests, and OptiPlex notes.
