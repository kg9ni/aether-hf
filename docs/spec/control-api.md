# Aether control API — specification v0.1

Status: **draft**, and implemented in `core/aetherd/src/control/`. It is the contract the
daemon, the panel, the host adapter, the KISS port and third-party tools are built against,
rather than against each other.

Companion documents: `air-interface.md` (what goes over the air), `host-interfaces.md`
(the VARA-compatible host interface and the KISS port, both clients of this one),
`../adr/0001-language-and-stack.md`.

---

## 1. Why this exists

The control API is the modem's own interface: everything a GUI, a script, or a remote web
client needs to configure a station, start a session, move data, and watch what is happening.
It is deliberately *not* the Winlink-compatible TCP interface. That one exists for
compatibility and is constrained by what an existing application already expects; this one is
free to expose SNR, carrier offset, constellations, spectra, device enumeration and PTT
testing, which is what makes a modem debuggable by its operator rather than opaque.

Two design rules follow from the audit and from `COMMUNITY-CONCERNS.md`:

* **PHY-agnostic.** HF and the future FM physical layer differ only in the mode table and a
  handful of capability fields. Nothing in the shape of a method or an event names a
  modulation; where this document names one it is describing today's HF ladder, which a
  client reads from `capabilities`.
* **Nothing hidden.** Every quantity the modem uses to make a decision — measured SNR, the
  mode the rate controller chose and why, buffer occupancy, PTT state — is observable. A
  mode whose behaviour an operator cannot see is one they cannot trust or report a bug
  against.

---

## 2. Transport

| | |
|---|---|
| Primary | JSON over WebSocket, `ws://127.0.0.1:8515/v1` |
| One-shots | HTTP REST on the same port, `POST /v1/<method>` with the same body |
| Encoding | UTF-8 JSON, one object per WebSocket message |
| Default bind | loopback only |
| Panel | `GET /` and the files under it, from `[control] ui_dir` when it is set |
| HTTP status | 200 for `ok: true`, 400 for a refused request (the same error object), 401 without a token that is needed, 404 for anything but `POST /v1/<method>` or a panel file |

**Authentication.** No token is needed on a loopback bind, and a connection from the
loopback address never needs one. Binding to any other interface requires `[control] token`
in the configuration — the daemon refuses a non-loopback bind without one rather than
starting an open one — and a connection from another address must present it as
`Authorization: Bearer <token>`, on the WebSocket upgrade request or on each `POST`; without
it the answer is HTTP 401, code `unauthorised`. The operator chooses the token, and
`config.get` shows it only as `<set>`.

**Versioning.** The path carries the major version. Fields may be added within a version;
existing fields do not change meaning. A client must ignore fields it does not recognise.

---

## 3. Message shape

Request:

```json
{ "id": "7", "method": "connect", "params": { "remote": "KK4XYZ" } }
```

Response, one per request, correlated by `id`:

```json
{ "id": "7", "ok": true, "result": { "session": 42 } }
```

Error:

```json
{ "id": "7", "ok": false, "error": { "code": "not_idle",
  "message": "Cannot probe KK4XYZ: a probe is already out. The answer, or its absence, is reported as a probe event.",
  "retryable": true } }
```

Events are unsolicited and carry no `id`:

```json
{ "event": "state", "data": { "name": "connected", "detail": "KK4XYZ (master)",
  "state": "Connected", "callsign": "W4ODA", "remote": "KK4XYZ" } }
```

What a request sets in motion is sent before its response: a client holding the answer to an
`abort` has already been sent the `disconnected` it caused, so it cannot take that for the end
of whatever it asks for next. What happens later — a call given up on, a session closed in
order — comes when it happens.

A station keyed by its host program (`[ptt] kind = "host"`, ADR-0025) starts nothing while no
host program is attached, since nobody would key the radio: `connect`, `beacon`, `beacon.every`,
`probe`, `test.start`, `tune`, `drive.set`, `ptt.test` and `datagram.send` fail with code
`refused` (retryable) and a message that says so. Stopping — a `0` for a tone, drive bursts or
a repeating beacon — is always allowed.

A request the regulatory policy refuses — a `connect`, `probe`, `beacon`, `test.start`, `tune`,
`drive.set` or `ptt.test` the rules do not allow here — fails with code `regulatory`, a message
that says why in a sentence, and the whole decision in `result.decision` (§4.10). One that an
answer-only station makes none of — a `connect`, `probe`, `beacon`, `beacon.every`, `test.start` or
`datagram.send` — fails with code `refused`, not retryable: the setting refuses it, and waiting
will not change that. `not_idle` (retryable) and `already_connected` are for what a session, a
probe or a test under way holds up. `claimed` is a callsign another program holds, and
`not_owner` a call or session that is not the asking program's (ADR-0106).

**Error messages are written for operators, not developers.** `"The sound device 'USB Audio
CODEC' was unplugged. Reconnect it or choose another in Setup, step 2."` — not a stack
trace, and not `ENODEV`. The `code` is the stable machine-readable field; `message` is
human-facing and may be localised.

---

## 4. Methods

### 4.1 Status and configuration

| Method | Params | Result |
|---|---|---|
| `status` | — | `state`, `role` (`master` — the station that called, which runs the session's timing — `slave` or `none`; ADR-0069), `callsign` (the callsign in use: the one the call or session under way runs under; when none is, the first a program holds, a program speaking for the station; otherwise the station's own first — never the last session's, ADR-0108), `callsigns` (every callsign the station answers to: its own, then the programs' claims), `own_callsigns` (the station's own, which `callsigns.set` edits), `claims` (each program's claim, ADR-0106: `id` — its connection's, which is also the `owner` of its sessions — `app`, `kind` (`control` for a WebSocket client, `host` for the program on the host interface), `callsigns`, `listening`, `since_ms`), `programs` (each program that said who it is with `hello`, ADR-0114: `id`, `app`, `kind`, `since_ms`; one that also claims callsigns is in `claims` too), `owner` (whose call or session is under way: a claim's `id`, or null for the station's own — and null when idle), `remote`, `session` (its id), `mode` (the rung in use), `uptime_s`, `version`, `transmitting`, `channel_busy`, `queued_bytes`, `compressing` and `compression_saving` (whether this session compresses, and the fraction it saves), `ptt` (what the radio is keyed through) and `ptt_fault` (why it cannot key, when the keying interface would not open), `radio_stuck` (why the radio is still transmitting after the station released it, while it is: a keying that can ask the radio checks each release 50 ms after it and sends it again while the radio says it is transmitting, three in all; past those the release goes again every 2 s until the radio receives, and a `log` event named `release` says each release the radio took only when sent again; null otherwise, ADR-0143), `power` (the radio's power setting against Setup's, where the keying can ask — a Kenwood's or a Yaesu's `PC;`, read every 5 s while idle: `radio_w`, `setup_w` (`[operator] power_w`, null when unset) and `over`, true when the radio is set above it; a `log` event named `power` says when it goes over, changes while over, and comes back; null until the radio has said, ADR-0143), `dial_moved` (the last move of the radio's dial during a call, a probe or a session, which the station never makes then, so another program or the knob did: `from_hz`, `to_hz`, `during` (`call`, `probe` or `session`), `remote` and `at_ms`; seen where the keying can read the dial, which the rules check does before every transmission whose reading is over 2 s old; said once a contact, in a `log` event named `dial`; kept until the next contact begins, null before any, report 24 §6), `radio` (ADR-0147: `held`, `by`, `app`, `reason`, `since_ms` — a control-API radio lease that parks a scanning host with `PENDING`), `audio_fault` (why there is no sound card: it would not open, or it went away; the station runs on silence, transmits nothing — requests that would transmit are refused `refused` — and opens it again by itself every few seconds, ADR-0137), `audio_card` (the card's state, ADR-0137: `fault` as `audio_fault`, `description` of the open streams, `input` and `output`, the devices in use, `moved`, the configured devices in use under Windows' other instance name — each `direction` (`input`/`output`), `configured`, `found` — and `tries` since it failed; null for a dry run, a simulated channel or the harness), `recording` (§4.4), `recordings_dir` (where recordings go, whether or not one runs), `test` (§4.2; null when none runs), `sent` (`pending`, `recent`: §5), `probing` (a probe is out and its answer awaited, or a second about to go — the state stays `idle`), `probe_try` (`[n, of]`: which of the probes asked for is out, `[1, 2]` and then `[2, 2]` when the first went unanswered; null with none out), `closing` (a `disconnect` was asked for and the DISC has not gone yet: the caller is finishing what both stations have queued, or the called station's next answer asks the caller to close; `abort` closes now), `leave_in_s` (seconds until that disconnect stops waiting for what is queued and the caller closes anyway, a minute from when it was asked, ADR-0072; null when none was asked — at the called station a floor, since the caller counts from when it reads the request), `session_rate_bps` and `queue_finish_s` (the rate this station's data has been acknowledged at since the session came up, bit/s after compression, and how long what it still has would take at it, seconds; null until some of its data has been acknowledged for half a minute, and outside a session — ADR-0135's measure; a host program's timer `DISCONNECT` is held only while `queue_finish_s` is under 900, ADR-0134 §6), `supervised` (whether somebody will start the daemon again if it asks), `binary` (the executable it runs from — how the desktop shell tells a daemon of its own installation from somebody else's), `config_note` (set when the configuration file was written by a newer version and this one started from the copy kept before that version brought it forward, saying which, and where the newer file is kept), `frequency_hz` (the dial, when the keying interface can ask the radio), `can_tune` (whether `frequency.set` has a way to: CAT, `rigctld` or FLRig), `radio_mode` (the radio's operating mode, read every five seconds while the station is idle where the keying interface can ask it — CAT, `rigctld`, FLRig: `mode`, the radio's own name for it (`DATA-U`, `USB-D`, `PKTUSB`, `LSB`, `CW`…), `data` (whether it is the data variant, null when the interface cannot tell), `carries` (whether it sends the modem's audio on `sideband`, the declared `[regulatory] sideband`; while it does not, nothing is transmitted and every transmission is refused with the code `radio_mode`), `setting` (`[radio] rig_mode`: `data`, `plain` or `check`), `fixing` (the station is setting the radio back), `refused` (why the radio did not take the last change, null when it did or none was asked; asked again after 30 s), `read_s_ago`; null when the interface cannot ask or before its first answer), `scan` (the scan a program asked for, `scan.start`; null when none runs), `link` (the session's account, §4.8), `host` (`enabled`, the command and data addresses, `connected`: whether a host program holds the port right now, `chat`: whether it said `CHAT ON` — which decides the KISS priority, §4.11, and no longer the link's turn-taking, ADR-0044 — and `disconnect_held_ms`: when the program's last `DISCONNECT` was taken for its inactivity timer and held, milliseconds since the epoch, null while none is held in its session, ADR-0134 §6), `kiss` (the KISS port, §4.11), `datagrams` (`queued` of `limit`, `sent`, `heard`, `incomplete_dropped`: §4.11), `regulatory` (where the station stands with the rules, §4.10), `beacon` (`waiting`: a beacon asked for has not gone yet, and `waiting_for_clear`: a busy channel is what holds it; `every_s`: the repeating beacon's interval, null when none runs; `next_in_s`; `last_sent_ms`: when the last beacon went on the air, repeating or not; `sent` and `skipped` since the daemon started; `form`: how a beacon goes on the air, `rung` (the tone floor's that carries it), `kind` (its name, `tone-24`) and `width_hz` (the width it takes, 400: every beacon goes on the tone floor whatever bandwidth the station runs, and the bandwidth it states is the station's)), `identifier` (the Morse identifier, ADR-0075: `enabled` — whether it is sent at the end of each session for `callsign`, the one the station identifies with now (the session's, or the first of its callsigns when none is up) — `setting` (the operator's `[radio] cw_id`, never rewritten), `forced` and `reason` (the callsign requires it whatever the setting says — a US callsign, `Required for US callsigns (§97.119)` — else `false` and null), `wpm` as set, `sent_wpm` — the speed it goes at, the rules' limit on an automatically keyed identifier when that is lower, 20 wpm under §97.119(b)(1) — `max_wpm` (the rules' limit, null when they set none), `pending` (a session's closing identifier is still to go out) and `setup` (the identifier a call or probe that led to no session still owes, sent on its own once the station has been idle 30 s, ADR-0055: `as`, the callsign it goes as, `in_s`, the seconds until it is due, `after`, what the setup was — `call`, `probe`, `probe answer` or `acceptance` — `waiting`, queued and held for a clear channel, `held_by`, the `id` of the claim whose program turned its answering off after the setup and has not turned it on again (the identifier waits for it to answer calls again, at most nine minutes from the contact's first transmission, ADR-0055 §5), else null, and `latest_in_s`, the seconds that wait has left, null when none, and `dial_hz`, the dial it goes on: the one the setup's transmission went on, read before its key, the first of them when the setup went on several (the identifier goes once on each, the station tuning the radio there where the keying can, and back after the last; a `frequency.set` to that dial is never refused for it, ADR-0055 §6), null when no dial was read; null while none is owed, and while a call, probe or session is under way); a `log` event named `identifier` says so when the rules hold it below the speed set, once at start and once when the callsign changes when a callsign requires it with the setting off, and when a setup's identifier goes out: `identified as <call> in Morse, after a call nobody answered (§97.119)`), `bandwidth` (ADR-0026: `bandwidth_hz` — what the station runs now — `home_hz`, its own `[radio] bandwidth`, `host_hz`, what a program asked for with `bandwidth.set` — the request in force: the latest a program still connected made for its calls or its mode, else the latest made for listening — null when none did, `listening` (whether that request is one for listening), `by` (the name the program gave with `hello`, null when it gave none), `why` — `configured`, `host`, `listening` (a program listening for calls asked for it), `call` or `calling` (a call to a station known to run 500 Hz, or a 2 300 Hz call that four tries had not had answered, carried on at 500 Hz: ADR-0058) — `caller`, the station whose narrower call moved it, `callee`, the station this one called at 500 Hz because it was last heard running 500 Hz (ADR-0035), `moves` since the daemon started, and `mismatch`: the last call or probe to this station in a bandwidth whose calls it does not answer — a wider call or probe to a narrower station — while it still runs the bandwidth it heard it in, else null: `callsign`, `what` (`call` or `probe`), `theirs_hz`, `ours_hz`, `at_ms`, and `sentence`, which names the station, both bandwidths and the fix (ADR-0035); or, with `what` = `version`, a call to this station or an answer to its call in another link protocol, which cannot connect — `theirs_protocol`, `ours_protocol`, both bandwidths this station's, and a sentence saying which of the two needs to update (ADR-0041); or, with `what` = `callsign`, a call or probe in this station's bandwidth to another callsign under the base of one of its own (another SSID or none), which it does not answer, with `called`, the callsign named — a `call` or `probe` mismatch to such a callsign carries `called` too — or, with `what` = `suggest`, a call of this station's that went unanswered while the same operator was heard within 30 minutes under another SSID: `callsign` is the one called, `called` the one heard (ADR-0057); or, with `what` = `program`, a call or probe to `called`, a callsign a program answered for earlier since the daemon started and nobody holds now, the station not answering to it either: the sentence names the program to start again, and nothing offers to answer it here (ADR-0108) — and a call while no external program is attached, to another SSID of the station's callsigns or to a station its external program keys, says so with the host port to check and, for an SSID, the callsigns Aether answers as itself (report 22 §2)), `upload` (the shared zip on its way to the station that asked for it, `share.upload`: `state` — `idle`, `starting`, `sending`, `finishing`, `done` or `failed` — `name`, `sent` and `total` bytes, `error` when it failed, `unreached` when it failed without reaching the upload script, and when done `link`, where the file is, and `to`, the station the upload script names), `debug` (debug mode, ADR-0050: `on` — `[record] send_to_project` — `answered` (the operator has answered debug mode's notice, `debug.answer`; until then nothing goes, and the sessions recorded wait: §7) and `ask` (the panel is to ask: not answered, and not a simulated or dry-run station, whose sessions never go), `waiting` and `sending`, the host program's sessions on their way to the project, each `recording`, `remote`, `started_ms`; `sent` since the daemon started; `last_error`, why the last try failed while it is still to be tried again; a try that never reached the upload script — no internet — counts no try, and what waits goes again every 10 minutes until it does; the queue is kept beside the configuration, `debug-waiting.json`, through a restart; a `log` event named `debug` says each upload, and once a spell that the station is offline), `answering` (whether calls to the station's first callsign are answered: when no program holds it, always under local or remote control and never under automatic control, where only a program answers calls (ADR-0107; probes to it are still answered); when one does, only while it listens — the host program's `LISTEN ON`, `LISTEN CQ` or `CHAT ON`; and not while any program holds a claim and none holds it: a program on either port speaks for the station, ADR-0106, ADR-0108), `not_answering` (why not, in a sentence, null while they are), and `metrics` and `counters` as the event and the sidecar carry them — `counters`: the link's `frames_sent`, `frames_resent`, `frames_received`, `frames_failed`, `harq_rescues`, `bytes_delivered`, `silent_slots` (slots this station granted as the caller in which it read nothing), `forfeits` (slots granted to this station that it read too late to use), `headers_elided` (transmissions of the caller's that went without their header, changing nothing), `left_answered` (frames of a session this station had left, answered with a DISC, ADR-0052), `probes_sent`, `probes_answered`, `probe_replies`, `frames_reencoded` and `frames_split` (stranded frames sent in pieces, their bodies fitting no rung the path carries: ADR-0086), and the station's `dropped_late` (answers the keying gate did not send because they would have started past their slot: ADR-0069 — judged before the key, again once it is up, and by the sound card where the first radiating sample leaves it, ADR-0071 §6), `transmissions`, `frames_detected`, `deferred_for_busy` (transmissions started outside a session — a call, a probe, a beacon — held for a busy channel), `watchdog_trips`, `beacons_sent` (beacons queued, by hand or on the timer), `beacons_heard`, `cw_ids` (Morse identifiers sent: each session's closing one, and a setup's on its own) and `calls_unanswered` (calls and probes to the station kept unanswered because the program holding the callsign called was not listening, or a program held a claim and none held it: ADR-0106, ADR-0108; or, for a call, no program held it under automatic control: ADR-0107), since the daemon started or the last `counters.reset`. `metrics.tx_peak_dbfs` is the largest sample the modem handed the sound card on its last transmission, after the transmit level: the headroom figure no ALC meter can show, because it is measured before the radio |
| `counters.reset` | — | `counters`, every one at zero. Only the tallies are cleared: the session, its account and the settings are untouched |
| `config.get` | — | the configuration, the file it came from, and which keys apply without a restart |
| `config.set` | dotted key/value pairs | which keys changed, and which of them need a restart |
| `config.schema` | — | the settings registry (§4.9): every setting with its `key`, `type`, `default`, `nullable`, `scope`, `live`, and its `min`/`max`/`options` and `why` where it has a bound; `live_keys`; the profile format's name and both schema numbers |
| `capabilities` | — | `bandwidth_hz` (the waveform the station runs now: 2300 or 500 — a host program's `BW` command or a narrower call moves it, ADR-0026, and a `bandwidth` event says so), `bandwidths_hz` (what this version has), the ladder of the running waveform (`modes`, one entry a rung: index, name, payload bytes and net bit rate *of the frame the rung goes out on*, AWGN threshold, `width_hz` — the width a frame of the rung takes on the air: a tone kind's span, 400 Hz on the floor's first two rungs, or the OFDM carriers' — `floor` — whether the rung is the tone floor's (ADR-0013; its fast kinds, ADR-0014, and the 500 Hz four-tone kinds, ADR-0015, included), whose frames are five times as long as an ordinary one; `usable_modes`), whether the PHY reports preambles, the SNR reference, and `beacon` (`program`, `answers`, `position`: what `beacon` takes and says, ADR-0139, ADR-0140 and ADR-0142; absent from an earlier version, which ignores the new members) |
| `diagnostics` | — | everything a bug report needs, in one object (§4.6) |
| `share.prepare` | `hours` (0.25–336, default 3), `remote?`, `audio?` (false) | writes one zip for another operator under `shared/` beside the configuration and answers `path`, `name`, `bytes`, `files` (the names in the zip), `sessions` (recordings that matched), `remote`, `hours`, `audio`, `callsign`. The zip holds `aetherd.log`, `aetherd.prev.log`, the `logs/` runs written to in the period, `[log] file` when one is set, `sessions.json`, `heard.json`, the recordings' sidecars that began in the period — with `remote` only, matched by base callsign (`KE4QCM-1` is `KE4QCM`'s) — their `.wav` too when `audio`, `diagnostics.json` (this method's bundle: the settings without their secrets), the programs' logs offered with `share.include` (under `programs/`) and a `README.txt`. Nothing is sent: the panel opens an email to attach it to. The newest five zips are kept. Refused `bad_params` for a period outside 15 minutes to 14 days, `not_idle` (retryable) for `audio` during a session — the copy runs on the modem's loop — and `io` when the zip cannot be written. A `log` line named `share` records it |
| `debug.answer` | `send` | the operator's answer to debug mode's notice (ADR-0050 §7): `send` true keeps debug mode on, false turns it off. Sets `[record] send_to_project` as `config.set` would and keeps the answer beside the configuration (`debug-answered.json`), so the notice is not asked again; until an answer, the sessions a program runs are recorded and wait, and nothing goes to the project. The panel's dialog sends it; a station with no panel is answered with one `POST /v1/debug.answer`, as its log says at start. Answers `send` and `answered`. Refused `bad_params` without `send`, `unsupported` by a daemon with no configuration file, `cannot_save` (retryable) when the file cannot be written |
| `share.include` | `path`, `app?` | a program offers its own log for the zips `share.prepare` and debug mode make: an absolute path, without `..`, to a file named `*.log` (it need not exist yet). The modem remembers it beside the configuration (`program-logs.json`, eight logs, each forgotten 30 days after its last offer), and every later zip carries it, and the copy beside it named `<name>.old`, under `programs/` when written in the zip's period — after the program has gone too, which is when its log is wanted. A log over 8 MB stays out, and the zip's `README.txt` says so; `README.txt` names the programs' logs it carries. `app` names the program (else its claim's name). Answers `app`, `path` and `logs` (how many are remembered). A program offers at each connection; a new offer is a `log` line named `share`. Refused `bad_params` for another path, `unavailable` by a modem that keeps no files, `io` (retryable) when the list cannot be written |
| `share.upload` | `name` (a zip `share.prepare` wrote), `endpoint`, `code`, `note?` | sends the zip to the station that asked for it, at the address and with the code its request link carries: the address must be a Google Apps Script web app's (`https://script.google.com/…/exec`) — the upload script in `tools/drive_upload/` — and the code is letters, digits, `-` and `_`. The script answers `begin` with a Google Drive resumable upload session for that one file; the zip goes there in 8 MB pieces, carrying on after a dropped connection (six tries in a row before it stops), and `finish` has the script email the station that asked a link to it. Runs on a thread of its own and answers at once with `started`, `name`, `bytes`; `status.upload` follows it. The code may be empty: the project's script needs none and bounds its public address by the day. Refused `bad_params` for another address or a damaged code, `not_found` for a name not in `shared/`, `busy` (retryable) while another upload runs. Nothing secret is in the program |
| `shutdown` | `restart?` | `stopping`, `restart`, `supervised`. A session is ended on the air first — its DISC and, when the station identifies, its closing identifier, the last thing it sends (ADR-0075) — and the daemon waits until nothing is left to send or 22 seconds pass (ADR-0017, ADR-0075; the log says when it stops first); then the transmitter is released. With `restart: true` the daemon exits with status 75 (`EX_TEMPFAIL`), which the desktop shell and the systemd unit (`RestartForceExitStatus=75`) take as "start me again" — the way a setting that needs a restart is applied without the operator having to know. The reply is written before the daemon exits, and so is every other reply already on its way (for up to two seconds); a request that reaches it while it stops is answered `modem_stopped` |

`capabilities` is how a client discovers the mode table rather than hard-coding it, and is
what keeps this document PHY-agnostic. A mode number is a rung of the waveform's **ladder**
(ADR-0013, ADR-0014, ADR-0015): the tone floor's kinds, then the OFDM modes — twenty rungs
at 2 300 Hz (the floor's two and its four fast kinds at rungs 0–5, the fourteen OFDM modes
from BPSK ⅕ at rungs 6–19), fifteen at 500 Hz (the floor's two and its two four-tone middle
kinds at rungs 0–3, then QPSK ⅓ up at rungs 4–14) — and a
mode number means nothing without the `bandwidth_hz` it came with. `[radio] bandwidth` is the station's own waveform
and is live: a change moves the station once it is idle (ADR-0026), as `bandwidth.set` and a
narrower call do; `[radio] answer_only` (live) makes the station take calls and make none: `connect`,
`beacon`, `beacon.every`, `probe`, `test.start` and `datagram.send` are refused (`refused`, §3)
while it is set, and probes are still answered. It does not decide what the rules allow — `[regulatory] control`
does (§4.10) — and under the US profile an automatically controlled station keeps to the
§97.221(b) segments whatever its bandwidth, since no Aether emission is 500 Hz or less by the
wider reading of §97.3(a)(8) (ADR-0018).

`config.get` and `diagnostics` return the configuration **with the secrets taken out**:
`control.token` comes back as the string `<set>` when one is configured. A loopback client
needs no token, so it must not be able to read the one that guards a network bind.

### 4.2 Session

| Method | Params | Result |
|---|---|---|
| `connect` | `remote`, `callsign?`, `keep_bandwidth?` (false), `call_s?`, `tries?` | `session` (the id) and `tries` (how many tries the call makes); then `state` events. With `tries` (a whole number, 1 to 15) the call makes that many in place of `[radio] call_tries`: the host adapter sends a program's `RETRIES` this way (ADR-0126 §12). With `call_s`, the call's tries keep starting for at least that many seconds: the fewest tries, from `[radio] call_tries` (or `tries`) to 15, that do — a call to a station that scans its channels, whose program publishes how long (ADR-0129). `callsign` picks which of the station's callsigns to call as (the first, when absent). From a connection that holds a claim (`claim`, ADR-0106) it is one of the claim's callsigns (its first, when absent), and the call and its session are that program's (`owner`); a callsign another program holds is refused `claimed`, one the claim does not hold `bad_params`. The call goes out in the bandwidth the station runs now (`status.bandwidth`) — except that a 2300 Hz station calling a station last heard running 500 Hz (a beacon, a call, a probe or a probe's answer said so; the stations heard keep it) moves to 500 Hz first and back after, as `status.bandwidth.why` `calling` says (ADR-0035). With `keep_bandwidth` it does not: the caller chose the bandwidth, and a `log` event named `bandwidth` says the call keeps it though the station called was last heard running another. The host adapter sets it for a program that said `BW<n>` (ADR-0102). Either way a 2300 Hz call that four tries have not had answered goes on at 500 Hz (ADR-0058). Refused `bad_params` (no `remote`; a `callsign` not the station's; a `tries` outside 1 to 15), `already_connected` (a session is up, or a call is going out), `refused` (the station is answer-only), `regulatory` |
| `callsigns.set` | `callsigns` (list) | the station's own callsigns from now on (`status.own_callsigns`), the first being the one it calls as, and `applied`: `false` when a session is up, in which case they take effect as it ends. Replaces the configuration's `callsign` for the daemon's lifetime without touching the file. The programs' claims stand beside them (`claim`): `callsigns` in the answer is every callsign the station answers to |
| `claim` | `callsigns` (list; empty to let them all go), `app?` | the callsigns this connection's program answers for and calls as, replacing what it claimed before (ADR-0106); answers `id` (the connection's, the `owner` its sessions carry), `callsigns` (taken), `refused` (each `{callsign, holder}`: another program holds it — the first claim keeps a callsign) and `listening` (false for a new claim). A claim of a callsign of the station's own takes it from the station while the claim lasts. A call or probe to a claimed callsign is answered only while its holder listens (`listen`), and the session is its holder's: every `state` event says so (`owner`). The claim ends with the connection — a program that crashes stops being answered for, and the call or session it owns goes with it: a call stops, a session closes as `disconnect` does (ADR-0107) — so it needs a WebSocket connection: over `POST` it is refused `unsupported`. The host interface claims for its program the same way (`MYCALL`; the station's own callsigns until it says one). While any program holds a claim, on either port, it speaks for the station: the station's own callsigns no program holds are not answered until the last claim ends (ADR-0108). Under automatic control (`[regulatory] control = "automatic"`) a call to a callsign no program holds is not answered at all, and a probe to it is (ADR-0107). `log` events named `claims` say what each program holds and what it was refused, and when a program has gone — with why its connection ended in brackets when the program did not close it (a read or a write that failed, the modem stopping); a connection that held no claim and ended that way is a `log` event named `control`. Refused `bad_params` for a callsign the air cannot carry |
| `hello` | `app` (the program's name, 1–64 characters) | `id` (the connection's) and `app`. The program on this connection says who it is (ADR-0114): `status.programs` lists it and the panel's header names it among the programs using the station, for as long as the connection lasts. It claims no callsign, so nothing about what the station answers changes: a program that only calls out, such as the RadioPost app between calls, holds this connection open so the operator sees it is there. Said again, the new name replaces the old; a `claim` on the same connection that names no `app` goes by it. A `log` event named `claims` says the program is using the station, and that it has gone when the connection ends. Over `POST` it is refused `unsupported`; an empty or longer name `bad_params` |
| `disconnect` | — | accepted (`orderly: true`). A sending station sends what is queued, has it acknowledged, then its DISC — for a minute at most from the request, then its DISC regardless, with a `log` event named `disconnect` saying what it left (ADR-0072); when what is queued could not go within that minute at the rate the session has delivered (judged once its data has been acknowledged for 30 s), it is left at once and the `disconnect` event says how much and why (ADR-0135); otherwise, with something queued, a `log` event named `closing` says how much, the limit and that `abort` closes at once; a receiving station sends its DISC at once, or — when a burst is arriving — in place of that burst's acknowledgement (ADR-0023). `status.closing` is true until the DISC is queued. The session ends with the closing identifiers (ADR-0075): the called station's right behind its `DISC_ACK`, in the time the DISC granted, then the caller's on its own once that slot is over — each the last thing its station sends for the session; `status.identifier.pending` is true until this station's has gone out. During a call it does not stop calling — a call that is answered is then closed at once; `abort` stops calling |
| `abort` | — | accepted (`orderly: false`). From a program that holds a claim, `abort`, `disconnect` and `send` act only on its own call or session, and are refused `not_owner` on another program's or the station's own; a connection with no claim — the panel — acts on any (ADR-0106). Ends the session now: the rest of a burst on the air is cut, the card flushed, and one DISC follows after a pause for the cut frame and the other station's answer to pass (ADR-0017). During a call it stops calling and sends nothing |
| `beacon` | `callsign?`, `ref?`, `within_s?` (1–600), `dial_hz?`, `position?` | accepted; one frame addressed to nobody, on the tone floor — the most robust frame there is, heard by a station of either bandwidth (ADR-0016) — carrying a callsign, the bandwidth the station runs, whether calls to that callsign are answered when it goes (ADR-0140) and where the station is (ADR-0142). The callsign: for a connection that holds callsigns (ADR-0106), its first, or `callsign` when it names one it holds or one with a callsign it holds as its base (`WD5EMA-9`); `claimed` for one another program holds, `bad_params` for any other (ADR-0139). For a connection that holds none, the station's own (`status.own_callsigns`' first, as a call goes when it names none — not the last session's, ADR-0108), or `callsign` as the name a host program gives it (VarAC's `KK4ODA-9`), sent as given when one of the station's callsigns is its base, `bad_params` otherwise (ADR-0024). `ref` comes back in `beacon-sent`. With `within_s`, the beacon waits for a clear channel whatever `wait_for_clear` says, for a call, probe or Test to finish and for a scan to reach its dial, and is dropped after; without, it waits as the panel's does. `dial_hz` is the dial it goes on: the radio's (within 50 Hz), or one of a running scan's, which the scan goes to next and holds while the beacon waits (ADR-0129 §15); `refused` for any other, and when the radio's dial is not known. `position` is `{lat, lon, precision}` (`grid4`, `grid6` or `exact`), sent as precisely as `precision` says; `null` sends none; not given, the beacon carries `[operator] grid` when one is set. Refused `not_idle` (retryable) during a session or while a beacon asked for before is still waiting to go (it goes as soon as the channel is clear), `refused` on an answer-only station and under automatic control (§97.203(d)), `regulatory`, `bad_params` for a member out of range. What becomes of it is a `beacon-sent` event; when it goes on the air a `log` event named `beacon` says `sent` (with the repeating beacon's next, when one runs), how it went and the bandwidth it states: `sent, as rung 0, tone-24, 400 Hz wide; it says this station runs 2300 Hz`; a beacon heard from another station is a `log` event named `beacon`, `heard <call> at <snr> dB`. A beacon, a call or a probe waits while a radio on CAT, rigctld or FLRig says it is transmitting (ADR-0141) |
| `beacon.every` | `minutes` (10–240; `0` or `null` stops it) | `status.beacon` as it now stands. A beacon now and another every `minutes` until stopped or the daemon restarts — nothing on the disk sets a station beaconing on its own. Each waits for the station to be idle (no session, probe or test) and the channel clear, whatever `wait_for_clear` says; one that could not go within two minutes of falling due is skipped and said so (`beacon` log event: `skipped: …`), the next kept to the interval. Refused `bad_params` outside the range and under automatic control, `refused` on an answer-only station — under automatic control because a beacon may be automatically controlled only on 28.20–28.30, 50.06–50.08, 144.275–144.300, 222.05–222.06 or 432.300–432.400 MHz, or on 33 cm and up (§97.203(d)); a station that becomes either while one runs stops it at the next one due |
| `probe` | `remote`, `callsign?` | accepted; one frame on the tone floor asking `remote` whether it hears this station, and how well (ADR-0006, ADR-0016). The answer, or its absence, arrives as a `log` event named `probe`: `<call> hears us at <x> dB, heard at <y> dB` — the SNR the other station measured on the probe, and the SNR this one measured on the answer; tone-floor readings, exact to about +10 dB and a lower bound above (at most 17.5 dB on a clean path, and lower on a dispersive one: 15.5, 12 and 5 dB on ITU Good, Moderate and Poor) — followed, when the answering station runs another bandwidth, by ` — runs <theirs> Hz, this station <ours> Hz` (a probe is answered across bandwidths, ADR-0035: both are tone-floor frames, the same on both airs) — or, when a probe draws no answer after one frame's turnaround, `<call>: no answer, probing again (2/2)` and a second probe, and `<call>: no answer to 2 probes` once that one is unanswered too (a Test's own probe, which goes once, says `<call>: no answer`) (a gateway whose host program cycles `LISTEN` ignores a probe that lands in a gap; `status.probe_try` says which is out). One probe out at a time: refused `not_idle` (retryable) while one is out or a session is up, `refused` on an answer-only station, which answers probes and sends none, `regulatory`. The other end reports a probe it answered as a `log` event named `probed`, with the same ` — runs …` when the prober runs another bandwidth |
| `test.start` | `remote`, `callsign?`, `remote_grid?`, `message_bytes?` (2048), `file_bytes?` (16384), `ladder?` (true), `rung_frames?` (4), `budget_s?` (600) | accepted; the **Test session** of P6-7 with `remote`: a probe, a call, the message (incompressible bytes, timed), the **mode ladder** — a burst pinned at each mode from a rung under the one the message ran at (the rungs below have just carried the message; `results.adjustments`: "ladder from rung N: the message ran at rung M"), its frames small enough to be re-encoded at a slower mode if that mode fails, until three rungs in a row decode fewer than half their frames — then the file, and an orderly disconnect (ADR-0017: the ladder comes before the file, which used to take the whole budget on a slow path). The sizes are ceilings: the SNR the other station reports hearing this one at in the probe's answer (this station's own reading of it when the answer did not say) sizes the message under its ceiling — half a kilobyte below 0 dB, a kilobyte below 6 dB — and the message's measured rate sizes the file to about two minutes' worth of what the budget has left, down to 256 bytes (none below that), and the ladder starts no rung once the time for that file — a kilobyte's worth, at most two minutes, with a minute in hand — is all that is left (`results.adjustments`: "ladder stopped after N rungs: the time left is the file's"); the whole run keeps to `budget_s`, shortening or skipping what would not fit (`results.adjustments` says what), and a transfer or rung that stalls past its time ends the run with an abort, keeping what was learned — except the file, the last thing measured: one the budget runs out under ends there and the run completes, with the bytes it carried (`results.adjustments`: "file: N of M bytes before the budget ran out"). All of it is one recording named `…_test`, with the report under the sidecar's `session.test` and the operator's `[operator]` grid, rig, power and antenna beside it. Progress arrives as `log` events named `test`, and while it runs `status.test` gives `remote`, `step` (`probe`, `connect`, `message`, `ladder`, `file`, `disconnect`), `elapsed_s`, `budget_s` and `remaining_s` (the most the budget leaves — not a forecast), `rungs` (tried so far), `transfer` during the message and the file (`bytes`, `acked`), `ladder` (`total` rungs, `done` — the rungs skipped under the message's counted as done — `testing` and `testing_name` — the rung under test — `frames` per rung, `highest_passed` and `highest_passed_name`, `failures_in_row` of `failures_allowed`, and `last`, the last rung as `results.ladder` has it) and `link` (the `rung` in use and its `rung_name`, and `heard_there_db`, how the other station last said it heard this one). The other station only listens; an answer-only station is a fine partner. Refused `not_idle` (retryable) during a session, a probe or another test, `refused` on an answer-only station, `bad_params` for a `callsign` not the station's, and `regulatory`, with the decision, when the rules do not allow this station to start an exchange here — as a call is |
| `test.status` | — | `running`, and `results` — the running test's, or the last one's until the next starts: `remote`, `started`, `elapsed_s`, `step`, `outcome` (`complete`, or `aborted: <why>`), `bandwidth_hz`, `probe` (`heard_there_db`, `heard_here_db`; null when unanswered), `message` and `file` (`bytes`, `seconds`, `bps`), `ladder` (per rung: `mode`, `frames`, `decoded`, `snr_db` as the other station measured it — null when none of the rung's frames was one it trusted (ADR-0020) — `seconds`), `ladder_rungs` (how many the ladder had to climb), `highest_passed` (the fastest rung that decoded at least half its frames; null when none did, or the ladder never ran), `path` (`my_grid`, `their_grid`, `km` from the two grids) |
| `test.abort` | — | `aborted`: whether one was running. The session is aborted at once (one DISC on the way out), the outcome is `stopped by the operator`, and the report keeps every step that finished |
| `listen` | `enabled` | whether calls and probes to the callsigns this connection claimed are answered (ADR-0106); a claim starts with it off. A `log` event named `listen` says what it comes to, at once and then at most once a minute (a scanning program turns it off and on every few seconds). Without a claim, `true` is answered as what the station does anyway, and `false` is refused `unsupported`: the station's own callsigns are always answered |
| `bandwidth.set` | `hz` (500, 2300, 2750 — which is 2300 — or `null`), `listening?` (false) | `status.bandwidth` as it now stands. The bandwidth a program asks for: a host program's VARA `BW500`, `BW2300` or `BW2750` (the VARA-compatible adapter's client call), or a control-API program's for its call (`RadioPost`'s adapter); `null` withdraws this connection's request. The station moves at once when idle — rebuilding its receiver, filters and busy detector and running the other ladder — and the move is a `bandwidth` event and a `log` event named `bandwidth`. Refused `refused` (retryable) while a session, a call, a probe, a Test or a transmission is under way — the station stays, and the reason says why; `bad_params` for another number. Each request holds while the connection that made it lasts, the latest in force; when it closes — the program leaving, or crashing — the station goes back to the request before it, or its own, once idle (ADR-0026). With `listening`, it is the bandwidth calls are to be answered in while the program listens: `RadioPost`'s adapter asks for 2300 Hz while its program listens, because a 2300 Hz station answers calls in either bandwidth. Such a request is never refused, is in force only while no other request is — a host program's `BW500` outranks it — and the station moves to it now when idle, else once idle |
| `send` | `data` (base64), `ref?` (1–64 printable ASCII characters, no spaces) | `accepted`: bytes accepted into the queue, and `ref` when one was given. A message sent with a reference is followed: a `sent` event says when the other station has all of it, in order — from the link's acknowledgements, so after every byte before it too — or that the session ended first. Refused (`not_connected`) with no session up; a bad reference is `bad_params` |
| `rate.pin` | `rung` (a rung of the ladder the station runs, or `null`) | `pinned`: the rung, or null. **For the benches only** (the scenario harness's `pin_rung`, `tools/session_matrix.py`; the rate controller's review): this station's own new data goes at that rung whatever the other station recommends, until unpinned or the daemon restarts. The other station's recommendation still arrives, and is still what a stranded frame is re-encoded at; a Test's ladder measures its own rungs as before. Nothing on the panel sets it, and nothing on the disk keeps it. `bad_params` for a rung the ladder has not |

`disconnect` is orderly: what this station has queued is sent and acknowledged first.
`abort` is not. The distinction matters to an operator watching a transfer and is why both
exist.

### 4.3 Devices and calibration

| Method | Params | Result |
|---|---|---|
| `devices.list` | — | `devices`: each audio device's `name`, whether it can capture (`input`) and play (`output`), and the sample rates it runs at (`input_rates`, `output_rates`); `serial_ports` as `{name, description}` — the description is what the driver says is behind the port, which is how an operator tells a radio's CAT port from the one that keys — and `gpio_interfaces` as `{path, name}`: the CM108-class interfaces that key through their codec's GPIO pin (`[ptt] kind = "cm108"`). The daemon lists on a thread of its own — at start, and again at each `devices.list` — and answers with the last listing, waiting only for the first; a new listing that differs from what the clients were given is a `devices` event. Refused `audio_unavailable` (retryable) when the platform cannot list its audio devices, or the first listing is not done |
| `ptt.test` | `duration_s` (0.2–5) | keys the radio with no audio for that long, so the operator can watch the rig and the interface's PTT light. Refused during a session |
| `tune` | `duration_s` (0.5–10, or 0 to stop) | keys and plays a steady tone at the transmit level — what an antenna tuner needs, and **not** how to set drive (use `drive.set`). `audio.tx_level` is live and is applied as audio leaves, so the level can be moved while the tone plays; `0` cuts it short, and only an operator's own test transmission is ever cut |
| `drive.set` | `bursts` (1–10, default 4, or 0 to stop) | keys and sends that many real bursts at the fastest mode the station is allowed, so the rig's ALC is shown the peaks traffic will actually present it with. A tune tone is a sine and the daemon scales the waveform to the tone's RMS, so the waveform's peaks land about 6 dB (floor mode) to 7 dB (fastest) above anything the tone reaches — drive set on the tone is that far into limiting on traffic. The bursts carry filler, not protocol: a station that decodes one finds a data frame for a session it does not have and ignores it. `0` stops them, as for `tune` |
| `audio.level` | — | the last three seconds of received audio: RMS and peak in dBFS, clipping fraction, and a sentence of advice |
| `spectrum` | — | the last window of captured audio transformed: `bin_hz`, `bins_db` (dBFS per bin from 0 Hz to 4 kHz; empty until a window has been heard), `passband_hz` (the modem's nominal channel: its centre ± half the bandwidth it runs), `transmit_hz` (how far this station's widest transmission reaches, low and high edge in audio hertz: every rung up to `max_mode` with the control frames, measured, by the wider reading of §97.3(a)(8) — the edges `status.regulatory` judges as `occupied.widest`; null on an air nothing is measured for), `transmitting`. Polled, not streamed: it costs one transform per call and nothing otherwise |
| `constellation` | — | the last frame's equalised symbols as `points` (`[i, q]` pairs, thinned to at most 1024) and the `frame` they came from, as the `frame` event describes it |

These exist because setup, not propagation, is what defeats most new users of an HF data mode
(`COMMUNITY-CONCERNS.md`). A modem that can key on demand and say whether its input is
clipping can lead the operator through setup instead of leaving them to guess.

`ptt.test` keys at once — an SSB transmitter keyed with no audio radiates nothing, and an
operator watching a PTT light cannot be told "accepted" and kept waiting. `tune` and `drive.set` are
transmissions: refused during a session, by the rules (`regulatory`), and — with
`[radio] wait_for_clear`, the default — while the channel is busy or the busy detector is still
learning the noise floor (refused, not deferred, because a transmission that starts on its own
a minute later would surprise the person holding the drive control). The refusal's message says
what holds the channel: the busy detector's reason in the words of `metrics.busy_reason`'s lamp
(`the channel is busy (the level rose 21 dB over the noise floor)`, `(a narrowband signal is in
the passband)`, `(a frame decoded)`), or a session between other stations heard moments before,
which holds the channel a few seconds with `channel_busy` false, and for how long. Neither can measure whether the *radio* keyed — only the operator can see
that — which is why they exist: to let the operator look. `audio.level` is always on; it
reports `settled: false` and "Still listening." until it has heard enough to mean anything,
rather than a number that does not. `devices.list` also reports the sample rates each device
will run at, so a panel can say "this device is at 44.1 kHz" before the daemon refuses it.

### 4.4 Recording and the stations heard

| Method | Params | Result |
|---|---|---|
| `record.start` | `name` (optional), `notes` (optional) | `path` of the WAV being written |
| `record.stop` | — | `wav`, `sidecar`, `seconds`, `frames` found, `decoded` |
| `record.mark` | `note?` | `mark` (numbered from 1 in each recording) and `t_s` (seconds into the recording): the moment kept in the running recording's sidecar as a `mark` event whose detail is the number, then `note` when one is given — the panel's **Mark** button, in place of a stopwatch. `refused` when nothing is being recorded |
| `record.notes` | `notes` | accepted; kept for the next recording that starts on its own. Without one, an automatic recording carries the standing `[record] notes` from the configuration (a live key) — what an unattended station has to say about its band and antenna |
| `heard.list` | — | `stations`: every station heard, most recent first — `callsign`, `first_heard_ms` and `last_heard_ms` (Unix milliseconds), `count`, `snr_db` (last) and `best_snr_db`, `frequency_hz` (when the radio could say), `mode`, `activity` (`beacon`, `calling`, `probing`, `answering`, `connected`, `datagram`), `detail` (whom it was calling, probing or answering), `connected` (whether a session with it has ever been up from here), `beacons` (how many of its beacons were heard: a station that beaconed and then called is one line whose activity says `calling`, and its beacons are counted here) and `last_beacon_ms`, `bandwidth_hz` (the bandwidth it runs, as the last of its frames that states one said — a beacon, a call, an answer, a probe or a probe's answer; null until one has, and in a list written before ADR-0035), `answering` (its last beacon's word on calls to it being answered, ADR-0140; left out until one says), `position` (where its last beacon that said so placed it, ADR-0142, as the `frame` event has it; left out until one says); `limit` (200) and the `path` of the file the list lives in |
| `heard.clear` | — | `cleared`: how many were forgotten |
| `sessions.list` | `remote?` | `sessions`: the session history, newest first, one entry per session — only those with `remote` when it is given: `remote`, `started_ms` and `ended_ms` (Unix milliseconds), `duration_s`, `role` (`caller`: this station called; `called`), `bandwidth_hz`, `frequency_hz` (when the radio could say), `bytes_sent` (handed to the link), `bytes_acked` (acknowledged by the other station, after compression), `bytes_received`, `end` (in the link's words: `closed`, `closed (no DISC_ACK)`, `peer disconnected`, `link timeout`, `no response`, `aborted`), `snr_db` and `best_snr_db` (frames decoded from the other station), `heard_there_db` (how it last said it heard this one), `top_rung_sent` and `top_rung_heard` (the fastest rung of data each way; null when none went), `test` (a Test session's), `recording` (the file name, when it was recorded); `limit` (500) and the `path` of `sessions.json`, beside the configuration. The stations heard keep one entry per callsign; this keeps one per session |
| `sessions.clear` | — | `cleared`: how many sessions were forgotten; the file is written at once. Recordings are not touched |
| `frequencies.list` | — | `memories`: the remembered dials, by frequency — `hz` and `name` (the operator's name or comment) — starting as the frequency plan's proposals, a gateway dial per band (named `<band> gateway, automatic control (proposed)`) and a P2P dial where the band plan has room (`<band> P2P, attended (proposed)`); an entry still named as a proposal was before they were split takes its new name; `limit` (200) and the `path` of the file the list lives in (`frequencies.json` beside the configuration) |
| `frequencies.set` | `memories`: `[{hz, name}]` | the list replaced whole, written to its file, and returned as `frequencies.list` would; a frequency given twice keeps its last name, names are trimmed and at most 60 characters, `bad_params` for a frequency no radio has a dial for |
| `frequency.set` | `hz` | `hz`: the radio tuned there, over CAT (`FA`, or CI-V `05`, checked by reading the dial back or by the Icom's acknowledgement) or `rigctld` (`F`); `refused` while a transmission is on the air, during a session, while a call, a probe or a Test is under way, or while something that belongs to this dial is queued — an answer, the Morse identifier after a session, a tuner tone, drive bursts or a keying test (their answers would come back to a dial the radio has left; the panel tunes on a pick from its dial list, where a pick is easy to make by accident). A beacon or a KISS program's datagram waiting for a clear channel does not hold the dial: it goes on the new one, judged by the rules there, or with a keying interface that cannot tune (a serial line, a CM108 codec, none) — `status.can_tune` says which in advance. The next `status` reads the dial from the radio again within two seconds. A tune that goes ends any scan (`scan.start`): the operator wins (ADR-0129) |
| `scan.start` | `dials` (2 to 4 dials in hertz, the first the home dial) | the scan as `status.scan` has it: `owner` and `app` (the program's connection and name), `dials`, `at_hz` (the dial the radio is on), `dwell_s` (how long it listens at least on a dial where it notices nothing: a move's deafness and long enough to hear a sync block of any try on the air) and `dwell_jitter_s` (the most each dwell is drawn longer, at random, so a round of the dials never keeps in step with a caller's tries) and `linger_s` (how long it stays where it noticed a call under way: the longest gap between two tries' starts before a call's pause, with the most a try can be moved past a frame heard arriving and a move's deafness), `scan_s` (how long a caller's tries must keep starting to be read: a round of the dials at their longest dwell and two lingers; what the program publishes, and a caller passes as `connect`'s `call_s`), `held` (what keeps the radio on its dial now, in a sentence, or null), `radio_silent_since_ms` (when the radio stopped answering anything, its moves and the station's questions alike, or null: the scan keeps its dials and waits, and goes on when the radio answers again, ADR-0129 §19), `lingering_until_ms`, `hops`, `dropped` (dials left out of the scan: `hz`, `why` — the radio refused it, or left three moves to it in a row unanswered while it answered other questions; a move it does not answer keeps the dial, and the scan asks again after a dwell, ADR-0129 §13), `since_ms`. The station moves the radio over the dials itself, a dwell on each, and answering stays on: it never leaves a dial while a frame is announced and not yet decoded or refused, a session, a call, a probe or a Test is under way, something that belongs to the dial is queued, or the identifier is owed there; nor, for as long as a visit may last (the longest call and a dwell), while a datagram is waiting to go out on the dial the radio is on, so a program's answer to a broadcast goes where it was heard (ADR-0129 §14); a datagram that names another of its dials (`datagram.send`'s `dial_hz`) takes it there next once its visit is over (§15); a move starts the receiver again, at once and once the radio's change has come through the card; it leaves a dial where it noticed nothing after its dwell, and lingers for the caller's next try where it noticed a try under way (an arrival announced, or a frame reported that did not decode, 1.1 or more over its threshold), after a probe it answered, after a piece of a datagram it decoded (a broadcast's copies, ADR-0129 §14), and after a session or a call (ADR-0129 §11). The scan belongs to the connection that asks: a new `scan.start` from it replaces it, and it ends when the connection closes. Refused `unsupported` (the keying interface cannot set the dial), `bad_params` (too few or too many dials, a zero, one given twice), `claimed` (another program's scan runs), `regulatory` (a dial where the rules would refuse this station's answer, named in the message) |
| `scan.stop` | `stay?` | `stopped`: whether a scan stopped. The owner's stop sends the radio to the home dial once nothing holds it where it is, or leaves it where it is with `stay: true` (ADR-0129 §18); a connection that holds no claim — the panel — stops any program's scan as the operator, and the radio stays where it is |
| `radio.hold` | `reason?` (string) | `status.radio` as it now stands: `held`, `by` (this connection's id), `app`, `reason`, `since_ms`. This connection holds a radio lease (ADR-0147): while it does, a host program attached hears `PENDING` and keeps its FLRig scan parked, as for a call arriving. Refused `busy` when the engine is not Idle, the station is transmitting, a host-owned call or session is under way, or another connection already holds; `unsupported` on a one-shot `POST` (no connection to own the lease). The same connection may call it again to refresh `reason` without a second `PENDING` |
| `radio.release` | — | `released` (whether this connection held one) and `status.radio`. Clears a lease this connection holds; the host hears `CANCELPENDING` and may resume scanning. Dropping the WebSocket clears it the same way |

A recording is a mono 16-bit WAV at the modem's 48 kHz of everything the sound card
delivered, and a JSON sidecar of what the modem made of it: every frame the receiver found
(`t_s` — when it was reported —, `start_s` and `end_s` — where it lay, from beta.76 —, `kind`, `mode`, `rv`, `snr_3k_db`, `cfo_hz` — null when the acquisition was a probable noise trigger — `confidence`, `detect_confidence`, `decoded`, `bytes`), every event with
every frame the station **sent** (`sent`: `t_s`, `kind`, `mode`, `rv`, `floor`, `bytes`), every change of the busy state as a `busy` event whose detail gives, in a fixed order, the level, the floor, their difference, the margin, the threshold, the change and why (`-19.8 dBFS | floor -27.2 | delta +7.4 dB | margin 6.0 | threshold -21.2 dBFS | OFF -> ON | energy over the threshold for the attack`; the reason may also be `a frame decoded (acquired at 1.72)` or `the passband is peaked (18.3 dB over its median)`, and `ON -> OFF … | hangover ran out with the energy under the threshold`),
every event with the modem's state, when the transmitter was keyed and released, a
`tx_peak` event after each transmission carrying its peak in dBFS — so a burst nobody
decoded can be read against how hard the transmitter was being driven for it — and from
beta.76 the turnaround (ADR-0037): a `tx_end` event beside each release (`played <s> drains_at
<s> tail <s> latency <s> deaf_for <s>`, `latency` being what the sound card reports of its own delay, `-` when it reports none, `cut` when it was cut short; `watchdog` or `abandoned` for a release
forced by either), an `rx_trace` event every 50 ms for 3 s after it (`after <s> power <dB> level
<dB> floor <dB> busy 0|1 deaf 0|1`: the block's own baseband power and the busy detector's
reading) and a `preamble` event for every frame announced (`ago <s> frame_s <s> tone 0|1
confidence <x> heeded 0|1`); `tools/turnaround_plot.py` draws them. The counters
at the end,
the `notes`, and `frequency_hz` when the keying backend can ask the rig (CAT, `rigctld` or FLRig; a
serial keying line or a CM108 codec cannot, and the field is null rather than a guess). Times are seconds from the
start of the file by the station's audio clock.
The sidecar's `radio` holds what the radio said of itself while the recording ran, read in the
background over CAT, `rigctld` or FLRig and only while the station was idle — no session, call,
probe or Test, nothing queued and not transmitting, so a reading never stands on the keying port in
front of a key: `meter` — `scale`, what the numbers are on (`Yaesu SM0, 0-255`; `Kenwood SM0, the
radio's own steps`; `Icom CI-V 15 02, 0-255 (S9 at 120 on most)`; `Hamlib STRENGTH, dB over S9`;
`FLRig 0-100, S9 at 50`; null when none was read) and `readings`, `[t_s, value]` four times a
second; `dial`, `[t_s, hertz]` for the first reading and every change, read once a second; and
`settings`, `{t_s, name, value}` for the first reading of each and every change, read every five
seconds — on a Yaesu over CAT `agc` (as it runs: `OFF`, `FAST`, `MID`, `SLOW`, `AUTO-FAST`,
`AUTO-MID`, `AUTO-SLOW`), `mode` (`USB`, `DATA-U`, …), `width` (the CAT manual's width-table
index; its hertz depend on the mode), `rf_gain` (0–255), `attenuator` and `preamp` (`IPO`,
`AMP 1`, `AMP 2`), the FTDX10's published `GT`, `MD`, `SH`, `RG`, `RA` and `PA` commands; none on
other radios. A radio that leaves eight S-meter questions in a row unanswered is not asked for it
again in that recording, and a log line says so. The sidecar's `format` is `aether-hf-session/5`
(the `radio` object and the `mark` events are additions a reader of an older one may ignore; `/5`
differs from `/4` only in what a 500 Hz frame's `mode` 4 names: tone4x100-93 where it was QPSK ⅓,
ADR-0081).
`status` carries `recording` while one runs — its `path`, `seconds` so far, `marks` pressed,
`meter_readings` kept and `reads_meter`, whether the keying interface reads the S-meter at all. With `[record] auto = true` every session records itself
from connect to disconnect, one file each, named `YYYYMMDD-HHMMSS_<mycall>_<remote>`.

`aetherd --replay <wav>` runs a recording back through the receiver and, with the sidecar
beside it, fails if fewer frames decode than did on the day; `field/` is where the ones worth
keeping live, and `core/aetherd/tests/field.rs` replays them all on every test run.

The stations heard are every frame that carried a callsign — a beacon, a probe or its
answer, a datagram, a connect request or its answer overheard between any two stations — and
every frame of a session with the station at the other end. One entry per callsign, at most 200, the one heard longest ago
making room for a new one; kept in `heard.json` beside the configuration and written a few
seconds after it changed, so a station left listening overnight can say in the morning who
was on. Each change goes out as a `heard` event.

---

## 5. Events

| Event | When | Key fields |
|---|---|---|
| `state` | a session came up or ended | `name` (`connected`, `role`, `disconnected`, `identified`); `detail` (for `connected` the other station and this one's role, `KK4XYZ (master)`; for `role` the role it holds for the whole session, `master` (it called) or `slave` (it was called), ADR-0069; for `disconnected` how it ended, in the link's words — `closed`, `peer disconnected`, `no answer`, `aborted`, …; for `identified` what became of the session's closing identifier — `the closing identifier went out as <call>`, or why it was not sent — said once nothing more of the session is to go on the air, ADR-0075); `identifier_pending` (with `disconnected`: whether this station's closing identifier is still to go out, so an `identified` follows — the host interface tells its program `DISCONNECTED` after that one); `state` (the modem's state after it, as the log writes it: `Idle`, `Connecting`, `Connected`, `Disconnecting`); `remote`; `callsign` (the one this session runs under: a station that answers to several is addressed by whichever was called); `owner` (whose call or session it is: the `id` of the claim that placed the call or holds the callsign called, or null for the station's own, ADR-0106 — how a program knows its own sessions). A call being placed is not an event: `status.state` reads `connecting` |
| `metrics` | every 500 ms while a client listens | `mode`, `queued_bytes` (the application's own bytes still to send or not yet acknowledged, counted before compression — what a host program's `BUFFER` says; `status` has the same), `noise_floor_db` and `level_db` (the busy detector's readings, null until it has settled), `excess_peak_db` (the largest level-over-floor the detector tested since the last reading — the decision is made forty times a second on a 50 ms quantity, so the excursions that cross the threshold are the ones a sampled reading almost never lands on), `shape_db` (the passband's highest spectral bin over its median bin, per 200 ms: flat noise reads about 6 dB, a narrowband signal — FT8, CW, PSK — 15 and up, and a receiver's AGC cannot compress it), `radio_gain_db` (how far the radio's AGC holds its gain down, read from the noise across its whole audio passband, when 6 dB or more; null otherwise — the busy detector's floor follows it, ADR-0078), `channel_busy`, `busy_reason` (`level` when the threshold last marked it, `shape` when the passband's spectrum did, `frame` when a decoded frame did, null if never — an acquired preamble alone never marks the channel busy: on a real band acquisition confidence overlaps between a phantom and a weak real frame, and only a decode is evidence), `transmitting`, `receiving` (a burst is arriving), `audio` (as `audio.level`), `snr_db` and `cfo_hz` (null when the last frame was a low-confidence non-decode) and `last_frame_s` (the last frame the receiver found), `peer_snr_db` (what the other station reports hearing this one at: from its acknowledgements, and since ADR-0021 from its polls, turns and disconnects too), `rate_snr_db` and `missed_there` (the rate controller's smoothed reading of how the other station hears this one, which it chooses this station's rung by, and how many frames of this station's last transmission the other said it never detected — null before it has said, or when it could not count them; ADR-0099), `throughput_bps` (payload bytes the other station acknowledged and payload bytes received from it, as the link carries them — after compression — over the last 30 s, or since the session began when that is shorter), `sending_rung` and `receiving_rung` (the rung of the session data this station last sent and last heard from the other station — decoded, or filed by the link engine in its session though it did not decode, so a fade does not blank it (report 22 §5) — in the same window; null where no data moved that way — what the panel's speed chart draws its rate lines from, since the rung this station would send at moves nothing while it only answers; ADR-0073), `receiving_control` (`"floor"` or `"ordinary"`: the family of the last control frame decoded from the session's other station in the same window, null when none — what the panel's Mode tile says on its Receiving row while no data arrives but the other station answers, since 0.2.0-beta.178), `tx_peak_dbfs` (the last transmission's peak, as `status` describes it), `clipping` (`share`, the share of the audio heard over the last 10 s at full scale, and `clips`, whether that is over 0.1 %), `link` (§4.8) |
| `frame` | every frame the receiver finds, decoded or not | `t_s`, `kind` (`data`, `measure` — a measurement frame of the Test's ladder, decoded (ADR-0077) —, `control`, `beacon`, `connect`, `answer`, `probe`, `probe-answer`, `datagram`), `mode`, `rv`, `snr_db`, `cfo_hz` (null for a low-confidence non-decode — the correlator on noise, not a real offset), `confidence` (the mode read off the pilot chips, which only an OFDM DATA frame carries — a CONTROL frame and a tone-floor frame always report 1.0), `bandwidth_hz` (the bandwidth the frame says its sender runs: a beacon's (ADR-0024), a call's, an answer's, a probe's or a probe answer's (ADR-0035); null for any other frame), `answering` (a beacon's word on calls to its callsign being answered now, ADR-0140; null when it does not say), `position` (where a beacon says its station is, ADR-0142: `lat`, `lon`, `precision` and, for a square, `grid`, its centre worked in 24ths and 48ths of a degree; null when it does not say), `follows` (how many more frames of its burst an ordinary data frame said follow it, 0–3, ADR-0041; null for control and tone frames), `detect_confidence` (how far above its acceptance threshold acquisition saw the preamble, 1.0 being exactly at it: defined for **every** frame type, so this is what tells a real connect, poll or acknowledgement from a noise trigger), `echo` (what of the path's echo a tone frame of the floor's own kinds — tone-24, tone-36 and the floor's control frame — showed, ADR-0087: about 0 on a path without one and on ITU's Good, Moderate and Poor paths, near 0.01 on a 7 ms disturbed-NVIS path; null for every other frame), `decoded`, `bytes`, `from` and `to` (the callsigns, when the frame carries them or the session implies them), `control` (a control frame's fields spelled out) |
| `heard` | a station was heard | the entry as `heard.list` reports it |
| `sent` | a message sent with a `ref` was settled | `ref`, `bytes`, `delivered` (the other station has all of it), `reason` (how the session ended, when it ended first). `status.sent` has the references still waiting (`pending`) and the last 32 settled (`recent`), for a client that missed the event |
| `session` | a session ended | the entry as `sessions.list` reports it |
| `datagram` | a datagram was heard and joined (§4.11) | `source` (the sending station), `frame_type` (0 AX.25, 1 AX.25 with eight-byte addresses, 2 unformatted), `data` (base64: the frame, byte for byte), `bytes`, `snr_db` and `rung` (of its last piece), `dial_hz` (the radio's dial when it was heard whole, null when the station cannot read the dial: where an answer to it belongs, ADR-0129 §15) |
| `beacon-sent` | a beacon went on the air, or will not (ADR-0139) | `ref` (the `beacon`'s, or null), `callsign`, `sent`, `dial_hz` (the radio's dial it went on; for one that did not go, the dial asked for), `reason` (why not: its window ran out, a session started, the rules refused it, taken off the queue), and for one that went `rung`, `kind` and `width_hz`, as `status.beacon.form` says |
| `datagram-sent` | a datagram sent with a `ref` has left, or will not | `ref`, `sent` (all of it went out), `reason` (why not: refused by the rules, cut short, dropped when the KISS port closed) |
| `regulatory` | the regulatory gate refused a transmission — or, with `log_permitted`, allowed one an automatically controlled station made (§4.10) | the decision as §4.10 describes it, with `callsign` and `session` (the state it was judged in) |
| `bandwidth` | the station moved to its other bandwidth, or back (ADR-0026): a host program's `BW` command, a narrower call answered, a call to a station known to run 500 Hz (ADR-0035), the end of any of them, or `[radio] bandwidth` changed | `status.bandwidth` as it now stands. `capabilities` then describes the other ladder |
| `mismatch` | a call or probe to this station in a bandwidth whose calls it does not answer, a call to another SSID of its callsign, or an unanswered call while another SSID of the station called was heard lately — at most once a minute per station and kind (ADR-0035, ADR-0057) | `status.bandwidth.mismatch` as it now stands. A `log` event named `mismatch` carries the same sentence |
| `profile` | the settings, the dials or the profiles changed | what `profile.list` answers: `active`, `name`, `dirty`, `profiles` — so a panel's mark by the profile's name is never stale, whichever client made the change |
| `devices` | a listing of the devices, begun by `devices.list`, found something other than what the clients were given — a device plugged in or taken away | what `devices.list` answers |
| `hostapps` | a find of Winlink's programs, begun by `hostapps.find`, finished, or a copy begun by `hostapps.copy` begun or finished (ADR-0133) | what `hostapps.find` answers |
| `dial` | a reading of the radio's dial differs from the last: a knob turned at the radio, a tune, a pick from the dial list. Read once a second while the station is idle, over CAT, rigctld or FLRig | `frequency_hz`. `status` then has the rules' verdict at the new dial |
| `scan` | a scan started, changed (a dial the radio would not take was dropped) or ended (ADR-0129) | `scan` (as `status.scan`, null once it has ended) and `why` it ended: `asked` (its owner stopped it, or replaced it), `connection closed`, `tuned by another program` (a `frequency.set`; the radio stays there), `knob` (the radio's dial was moved at the radio), `operator` (the panel stopped it) or `radio` (fewer than two of its dials are left that the radio will take). Each move is the `dial` event too |
| `radio` | a control-API radio lease was taken or released (ADR-0147) | `status.radio` as it now stands |
| `radio_hold` | the same lease, for the host adapter only: `on` true or false | what becomes `PENDING` / `CANCELPENDING` on the VARA host port; LISTEN OFF does not cancel it |
| `audio` | the sound card went away, came back, or was found under another name (ADR-0137) | `fault` and `card`, as `status.audio_fault` and `status.audio_card` |
| `data` | payload received | data (base64) |
| `ptt` | transmit starts or stops | on |
| `log` | anything else the modem reports | `name` (what it is about: `beacon`, `probe`, `probed`, `test`, `identifier`, `busy`, `bandwidth`, `listen`, `regulatory`, `recording`, `tune`, `tx`, `watchdog`, `ignored`, `error`, …), `detail` (the sentence), `state`, `callsign`, `remote`. The daemon's own log lines (`control`, `kiss`, `audio`, …) are not events: `diagnostics.log` has them — except the host adapter's warnings, a `log` event named `host` with `level` `warn` (a host program replaced or refused, a `CONNECTED` said without its acceptance's `PTT ON`, a program's CQ the station refused and told `WRONG`, with the station's reason), since the operator is looking at the program. A Test session reports every step as a `log` event named `test`: the probe's answer, `connected`, each transfer's bytes and seconds, each rung as `rung <m>: <decoded>/<frames> decoded at <snr> dB` (`? dB` when the other station measured none of its frames) or `rung <m>: timed out`, and `complete` or `aborted: <why>` |

There is no `busy` event: a change of the busy detector's mind is a `log` event named `busy`,
with the detail §4.4 gives, and `metrics.channel_busy` carries the state. Devices are not
watched: each `devices.list` begins a new listing, and a `devices` event carries it if it differs.
Listing is slow — every device is opened through the platform's audio API — so it never runs on
the daemon's loop: a profile switch, save or import checks against the last listing, and so does
the diagnostic bundle.

`metrics` is the operator's window into the link. `snr_db` is referenced to 3 kHz, like every
SNR in this project; `mode` is the index into the table returned by `capabilities`. Every
reading is the modem's own — the receiver's per-frame estimates, the rate controller's
state, the acknowledgements' reports — never something a client re-derived from audio.

The two displays that would be high-rate streams — the spectrum and the constellation — are
methods to poll (`spectrum`, `constellation`, §4.3) rather than events to subscribe to: a
client that draws them asks at the rate it draws, and a client that does not never pays
for them, with no subscription state for the daemon to keep. (An earlier draft of this
section promised a `subscribe` method; polling turned out to need nothing it would have
added.)

### 4.8 The session's account

`link` is null while no session is up, and otherwise `started_s` (station time), `seconds`
(how long it has been up), `remote`, `bytes_sent` and `bytes_received` — application bytes
before compression and after decompression, which is what the operator handed over and got,
not what went on the air. It is carried by `status` and by every `metrics` event.

---

## 6. State machine

```
        idle ──connect──► connecting ──► connected ──disconnect──► disconnecting ──► idle
         ▲                    │              │                                         ▲
         └────── failed ──────┘              └──────────── abort / link loss ───────────┘
```

`connected` additionally carries a role — sending or receiving — which changes without
leaving the state. A client should render the role, because on a half-duplex link it explains
why the modem is not currently transmitting the data it was given.

---

### 4.5 Changing settings

`config.set` takes dotted keys — `{"radio.max_mode": 8, "audio.input": "USB Audio CODEC"}` —
and answers with `changed` and `restart_required`.

Four rules, because a settings interface that gets any of them wrong is worse than none:

* **A refused change changes nothing.** The merge happens on a copy, the result is validated,
  and only then does it replace what is running. A half-applied configuration would leave a
  station in a state its operator never chose.
* **The file is replaced atomically** — written beside the target and renamed over it. A
  configuration half-written by a machine that lost power is a station that will not start,
  and its operator would have no way to know what it used to say.
* **A change of `ptt.kind` takes the old kind's fields with it.** `port` and `line` belong to
  a serial port, `address` to `rigctld`; a client cannot remove a key, only say which kind it
  wants now, so the merge drops what the new kind has no use for.
* **What needs a restart is stated, not guessed — and done, when somebody can.** A sound card
  is opened once and a socket is bound once. `config.get` returns `live_keys`, and `config.set`
  reports which of the keys it just changed are not among them. A setting that silently does
  nothing until the next restart is worse than one that says so. When `status.supervised` is
  true a client may then ask `shutdown {"restart": true}` and the daemon is back on the new
  file in a few seconds; the panel does exactly that, and from a terminal, where nobody would
  start it again, it says what to restart instead.

### 4.9 Profiles

A profile is the station's settings as one portable file: everything the settings registry
does not mark as this computer's, under a name, with the dial memories beside it. The
daemon keeps them in `profiles/` beside the configuration, one `<name>.aetherprofile`
each (JSON), and `profiles.json` says which is active. The configuration file stays what
the daemon runs from; a profile is applied *to* it. `docs/adr/0011-profiles.md` is the
design.

| Method | Params | Result |
|---|---|---|
| `profile.list` | — | `active` (the id, or null), `name`, `dirty` (whether the running settings have moved from what the active profile says — null with no active profile), `profiles` (`id`, `name`, `created`, `modified`, `aether_version`, `path`, and `error` for a file that cannot be read), `dir`, `extension` |
| `profile.save` | `name?` | the running settings written to the active profile; with `name`, to a new profile that becomes active (`conflict` if the name is taken, compared without regard to case). Answers as `profile.list`, plus `saved` |
| `profile.load` | `id` | the profile applied: the file written, live keys taken on at once, the profile made active. Answers as `profile.list`, plus `loaded` and a `report`: `changed`, `restart_required`, `unknown` (settings this version does not have — a newer version's, or a typo — left out), `ignored` (this computer's own settings the file carried, kept as they were), `invalid` (values that failed their rule, each with `key`, `value`, `reason`; the default was kept), `missing_hardware` (devices this computer does not report: `key`, `name`, and `suggestion` — the one device with the same description behind it, when there is exactly one; offered, never chosen). `refused` when the settings will not work *together* — nothing is changed then |
| `profile.create` | `name`, `preset?` | a new profile of the defaults, keeping the callsign and the operator's details, written and loaded; answers as `profile.load`. With `preset` (an `id` from `profile.presets`), the running settings instead, with the preset's `changes` merged over them, so the devices, levels, rules and dials stay the station's; answers as `profile.load`, plus `preset` (`id`, `name`, and `note`: what the operator still has to do, the keying when the preset has Aether key the radio and the station keys nothing or by an external program; null otherwise). `not_found` for a preset this version does not have, and nothing is written |
| `profile.presets` | — | `presets`: the starting points that ship with this version (`core/aetherd/data/presets.json`), each `id` (stable), `name` (the profile's name to offer), `program`, `description`, `aether_keys` (true when Aether keys the radio by the station's own keying, so the preset names none) and `changes` (dotted keys, as `config.set` takes them, every one a profile's). Read-only, answered without a configuration file too |
| `profile.rename` | `id`, `name` | the file moves with the name, and so does the active mark |
| `profile.duplicate` | `id`, `name` | a copy under the new name, not made active |
| `profile.delete` | `id` | the profile's file removed; nothing else changes (the running settings are the configuration's). Answers as `profile.list`, plus `deleted` (the id), and every client gets the `profile` event. Checked in this order: `not_found` for a profile that is not there (one another client deleted, a stale list), whatever the active mark says; `refused` for the active profile (switch first: the running settings and `dirty` are measured against it); `refused` for the last profile, so the store is never emptied — which bites only with no profile active, since otherwise the last one is the active one. A file that cannot be read (listed with `error`) can be deleted |
| `profile.export` | `id?`, `name?` | `text` (the file's contents), `filename`, `path`; without an id, the running settings as a profile would hold them, under `name` or the callsign |
| `profile.import` | `text`, `name?`, `replace?` | the file parsed, brought forward, checked against the running settings and this computer's devices, and written to the store — **not loaded**: the answer carries `imported` and the same `report` a load would give, so a client can say what it found before switching. `bad_params` for a file that is not a profile or was written by a newer version; `conflict` for a name in use unless `replace` is true |

Four rules, the ones `config.set` keeps and one more:

* **What a profile holds is decided in one place.** The settings registry
  (`core/aetherd/src/settings.rs`) is derived from the configuration's own structure —
  every leaf of it — and a short table of rules says which are *portable*, which name
  *hardware* (portable, but checked against the machine on load), which are this
  *machine*'s (`control.*`, `log.file`, `record.dir`, `sim.*`, `regulatory.dial_hz`,
  `kiss.bind`) and which are *secret*
  (`control.token`). A setting added to the daemon is in the next profile saved without
  anyone listing it; only a setting that must *not* travel needs a rule.
* **A load is transactional.** The profile is applied to a copy of the running
  configuration, one setting at a time, and the whole is validated as the file would be;
  only then is anything written or taken on. A single bad value is reported and its
  default kept, so the rest of the profile still loads; a rule between two settings that
  fails refuses the whole load, and the station runs on as it was.
* **A profile means the same station wherever it is loaded.** A portable setting the
  profile does not name gets its default, not the running value — otherwise switching
  profiles would carry settings from one to the next. This computer's own settings are
  kept from the running configuration, whatever the file says.
* **A device the computer does not have is named, not replaced.** The profile's device
  names are applied as they are and reported; the daemon runs receive-only or silent on a
  device it cannot open, as it always has, and says so. A serial port with the same
  description behind it is *suggested* when there is exactly one.

The first start after the upgrade that brought profiles adopts the running configuration
as the profile *Default* — nothing in the file changes — so every existing station has a
profile from the first day. `dirty` is computed, not tracked: it is whether loading the
active profile again would change anything, so it is right after any client's change.

**VarAC in one step.** A VarAC profile is a copy of `VarAC.ini` named `VarAC_<name>.ini` in
VarAC's folder, which its *Switch profile* lists (VarAC's manual). These methods write one,
`VarAC_Aether.ini`, from one of the operator's profiles with only the settings VarAC starts
and reaches its modem by changed — `VaraModemType`, `VarahfMainPath` (Aether's application),
`VarahfMainHost`, `VarahfMainPort`, `VarahfEnableKissInterface`, `VarahfMainKissPort`, an
empty `VarahfMonitorPath`, and `VarahfLaunchOnModemConnect` when it is made — keeping every
other byte, and make the Aether profile *VarAC default*: the station's settings (or the
profile's own, when it is there) with the host interface and the KISS port on and, when the
VarAC profile's `RigPTTControlType` says VarAC keys the radio (anything but `VOX` or
`NONE`), keying by the host program with no rules profile. Nothing of VARA's is read or
written. `varac.json` beside the configuration remembers the folder, the offer dismissed and
the profile's template number; it is not a setting.

| Method | Params | Result |
|---|---|---|
| `varac.status` | `folder?` | `supported` (Windows), `app` (Aether's application, or null), `folder` (VarAC's: the one asked for, else the one remembered, else `C:\VarAC` or under the program folders, when its `VarAC.ini` is there; null otherwise), `asked`, `sources` (the profiles a new one can be made from, `VarAC.ini` first), `keying` (`program`, `modem` or `unknown`: who keys the radio in the VarAC profile, or in `VarAC.ini` before it is made), `profile` (`file`, `exists`, `differences`: each setting it says differently from what this version would write, with `key`, `now`, `wanted`), `aether_profile` (`name`, `id`, `active`, `template`, `current_template`), `offer` (`setup`, `update`, `template` or null), `offer_key` and `show_offer` (the offer, unless that one was dismissed) |
| `varac.setup` | `folder?`, `source?` (`VarAC.ini`), `load?` (false) | the VarAC profile made from `source`, or brought up to date (only the settings that differ; the old file kept as `VarAC_Aether.ini.bak`), the Aether profile made or brought up to date (its own sound card and levels kept), both remembered, and with `load` the station switched to the Aether profile. Answers as `profile.list` (as `profile.load` with `load`), plus `varac` (the status), `written` (`path`, `created`, `changed`, `backup`), `aether_profile` (`entry`, `created`, `changed`) and `keying`. `not_found` without VarAC's folder, `unsupported` without Aether's application, `cannot_save` (retryable) when a file cannot be written — a folder under Program Files needs an administrator. A `log` line named `varac` says what was done, never the profile's contents |
| `varac.dismiss` | — | the offer shown now is not shown again; a different one (a later version's change) is. Answers as `varac.status` |

**Winlink's programs** (ADR-0133). Aether finds every install of Winlink Express, RMS Trimode
and RMS Packet on the computer — in the folders their installers use, the registry's uninstall
entries, the Start menu's and the desktops' shortcuts, the programs running now, and folders the
operator added (`hostapps.json` beside the configuration; not a setting) — and reads each one's
settings files (only the keys a profile needs; never an address, telephone, position, e-mail or
password). Each install has one *setup* per thing a profile is made of: one for a Winlink
Express install, whatever its callsigns (they share its TNC and radio: ADR-0133 §9), named for
the callsign in use; one for a Trimode gateway; one per RMS Packet channel. Each install has a
`name` of its own: the program's and what sets its folder apart from the installer's
(*Winlink Express TS480* for `C:\RMS Express_TS480`, *Winlink Express* for `C:\RMS Express`),
then the folder it is in, then a number, when that is what tells two installs of a program
apart. A setup becomes a profile of the install's name: the station's settings (or the
profile's own, when one of that name was made before) with the callsign in use, `host.enabled` (or `kiss.enabled` for a
KISS TNC), `radio.bandwidth` (500 for 500, 2300 for 2300 and 2750), `host.bind` when the program
points at another port on this computer, `regulatory.control = "automatic"` and `radio.wait_for_clear` for a gateway, and the keying: `program` (the default whenever the
program keys the radio: `ptt.kind = "host"`; the rules check stays on, `regulatory.sideband =
"usb"`, and the plan's `dial_hz` — the program's one channel less 1.5 kHz — is declared as
`regulatory.dial_hz` when the station is switched to the profile; a program scanning several
channels gets `regulatory.profile = "none"` instead) or `aether` (Aether keys by CAT on the
program's port, speed and protocol, or by its RTS/DTR line; the program's PTT turned off —
Winlink Express's `PTT Port=EXTERNAL`, Trimode's `Use CAT PTT` and `Use Serial Port PTT` False —
and on a shared port its radio set to Manual — `Model=Manual`, and Trimode's
`Control Port=None`). A program that keys by VOX or controls no radio leaves the keying as it is.
A setup is set up in one step by `hostapps.setup` (ADR-0133 §8): the program's own files written
with the settings its plan's `program_changes` name (a VARA HF TNC's address and port when on
another computer, Winlink Express's *Auto Launch Vara*, the program RMS Trimode starts as its
VARA, and with the `aether` keying the program's keying and, on a shared port, its radio
control), the profile made or brought up to date, and with `switch` the station switched to it.
`hostapps.restore` goes back to VARA: the settings Aether wrote are put back, those still as it
set them, once no other setup of the install is set up (a record of a setup the install no
longer has — a Winlink Express callsign's row before §9 — counts as none, and is forgotten with
the rest; an install of one setup is set up when any record of its folder says so). A program's files are never written
while it runs, and each file written is kept first as it was beside it (`<name>.aether.bak` when
set up, `<name>.aether-undo.bak` when put back). What Aether wrote, with each setting's value
before, and which setups are set up are kept in `hostapps.json`. Finding and copying run off the
run loop.

| Method | Params | Result |
|---|---|---|
| `hostapps.find` | `add?` (a folder to look in every time: refused `not_found` when it holds none of the programs), `forget?` (a folder added before) | begins a find and answers with the last one: `supported` (Windows), `finding` (one under way: a `hostapps` event follows), `found` (a find has finished), `took_ms` (the last find's stages in milliseconds: `shortcuts`, `registry`, `processes`, `reading`), `added` (the folders added), `aether` (`host_port`, `kiss_port`), and `installs`, each `program` (`winlink_express`, `rms_trimode`, `rms_packet`), `program_name`, `name` (the install's own, which its profile takes), `folder`, `exe`, `found_by` (`usual`, `registry`, `shortcut`, `running`, `added`), `running`, `version`, `callsigns`, `points_at_aether`, `notes`, `going_back` (what `hostapps.restore` would do now: `put_back`, each `file`, `section`, `key`, `from` — the value now —, `to` — the value before Aether set it, empty when the file had none —, `why`; and `left`, the settings changed since Aether set them, which stay), `copy_to` (where `hostapps.copy` would copy a Winlink Express install, or `null`) and `setups` (empty for an install with nothing to set up; its `notes` say why): `name` (the program's own: the callsign in use, a gateway's base callsign, a channel), `callsigns` (the one in use first), `session` (the program's words for its mode, `Vara HF P2P`), `bandwidth_hz` (the program's figure), `frequency_hz`, `channels_hz` (every channel's centre, for a program that scans several; empty when `frequency_hz` is the only one), `gateway`, `radio` (`rig`, `cat_port`, `cat_baud`, `icom_address`, `ptt`: `{kind: none\|cat\|serial\|other, port?, rts?, dtr?, said?}`), `tncs` (`kind`: `vara_hf`, `vara_fm`, `ardop`, `kiss`, `agw`, `other`; `said`, `host`, `port`, `serial`, `program`, `launches`, `params`, and `pointing`: `aether`, `other_port`, `other_host`, `serial`, `not_served`) and `plans`, one per keying the setup allows, the default first: `profile` (its name), `keying`, `keyings`, `changes` (dotted keys, as `config.set` takes them), `program_must` and `notes` (each `what`, a few words, and `why`), `pointing`, `dial_hz` (the dial declared for the rules check at a switch to the profile, or `null`), `program_changes` (what setting it up with this keying would write into the program: each `file`, `section`, `key`, `from` — `null` when the file lacks it —, `to`, `why`; empty when the program reaches Aether as it is) and `refused` (why no profile can be made: above 30 MHz, or only VARA FM or AGW — they wait for Aether FM); and `set_up` (`folder`, `setup`, `profile`, `keying`, `at`) when the setup is set up for Aether, else `null`. The answer also has `copy`: the copy under way or last made (`from`, `to`, `state` — `copying`, `done` once it is copied and found, `failed` —, `error`, `files`, `bytes`), or `null` |
| `hostapps.setup` | `folder`, `setup`, `keying?` (`program` or `aether`; the default when left out or not allowed), `switch?` (false) | sets one setup up for Aether: the program's settings its plan's `program_changes` name written, and nothing else — refused (`refused`) while the program runs (the system is asked again) and for a setup that cannot be made a profile; `not_found` for an install or setup not in the last find — then the profile made or brought up to date (its sound card and levels kept), validated as `profile.save` validates, both remembered; with `switch`, the station switched to it and the plan's `dial_hz`, if any, declared as `regulatory.dial_hz`. Answers as `profile.list` (as `profile.load` with `switch`), plus `set_up` (`folder`, `setup`, `profile`, `id`, `created`, `changed`, `keying`, `dial_hz`, `switched`, `pointed` — `changes` and `written`, each `path`, `backup` — and `by_hand`, the advice Aether could not carry out) and `hostapps` (what `hostapps.find` answers, the install read again). A `log` line named `hostapps` says what was written and made |
| `hostapps.restore` | `folder`, `setup` | goes back to VARA: the setup is no longer set up and, when no other setup of its install is, the settings Aether wrote are put back as they were — those changed since are left — refused (`refused`) while the program runs; `not_found` for a setup not set up here. The profile stays. Answers `folder`, `setup`, `profile`, `others` (the install's setups still set up: nothing in the program changes while there are any), `put_back` and `left` (as `going_back`), `written` (each `path`, `backup`) and `hostapps` |
| `hostapps.copy` | `folder` | copies a Winlink Express install — its folder and everything in it, mail included — to a new folder beside it (`<folder> Aether`, then `<folder> Aether 2`…), off the run loop, then finds again with the new folder added (remembered as an added folder); a `hostapps` event says when its `copy` is `done` or `failed`, and the copy is then set up as any install is. Refused (`refused`) for RMS Trimode and RMS Packet (a second copy of a gateway would publish its channels again), while the program runs, and while another copy is under way. Answers as `hostapps.find`, plus `to` |

### 4.10 The rules

The daemon judges every transmission against a regulatory profile before the radio is keyed
(ADR-0018, `docs/user/fcc-regulatory-controls.md`). What it decided, and what it would decide, is
data a client can show.

| Method | Params | Result |
|---|---|---|
| `regulatory.check` | any of `dial_hz`, `control` (`local`, `remote`, `automatic`), `license_class`, `sideband` (`usb`, `lsb`), `direction` (`originate`, `respond`, `operator`), `rung` — each in place of the station's own | `decision` (for the station's waveform up to `rung`, or its fastest mode), `safe_dials` (every dial range where that waveform fits), `ceiling` (the fastest rung allowed, and the decision that stops the next), `situation` (the facts it used). A "what if" — nothing is changed |
| `identifier.check` | `callsign?` (the one the station identifies with now when absent) | what the Morse identifier would be for that callsign with the station's settings, as `status.identifier` gives it for its own: `enabled`, `setting`, `forced`, `reason`, `callsign`, `wpm`, `sent_wpm`, `max_wpm`. The station's one rule decides (ADR-0075: a US callsign identifies whatever the setting says, judged by where the station operates — `W4/G4ABC` and `G4ABC/W4` do, `VE3/KK4ODA` and `KK4ODA/VE3` do not); the panel asks it of a callsign typed in Setup. Nothing is changed |
| `regulatory.profile` | — | `profile` (the profile in force, whole: bands, segments, privileges, the automatic-control segments, 60 m, power limits, the band plan, each with its citation; null without one) and `known` (the profiles this build carries: `id`, `name`) |

`status.regulatory` is where the station stands now:

* `policy`: `rules` (a profile applies), `none` (the operator chose none, and checks every
  transmission), `unset` (none chosen: nothing is transmitted) or `broken` (the profile would
  not read: nothing is transmitted; `error` says why); `profile`: `id`, `name`, `authority`,
  `rules_as_of`, `source`, `bandwidth_reading`;
* `situation`: `dial_hz` and `dial_source` (`radio`, read over CAT, `rigctld` or FLRig, or `declared` by
  the operator), `sideband`, `control`, `license`, `itu_region`, `margin_hz`, `band_plan`,
  `power_w`; `direction`: who would begin the exchange of a transmission now;
* `indicator`: the decision for the station's widest transmission — every rung up to its
  fastest mode with its control frames — at the dial it is on: what the panel shows as Legal,
  Warning or TX blocked. When the link is held to its narrower rungs here it is a `warning` that
  says which;
* `ceiling`: `rung` (the fastest rung the rules allow; null when none is), `name`, `of` (the
  ladder's length) and `limit` (the decision that stops the next rung);
* `last`: the last decision the gate made — `t_s`, `age_s` and the `decision`;
* `occupied`: the audio edges of the `widest` waveform and of the tone `floor`, both readings of
  §97.3(a)(8); `safe_dials`: the dial ranges where each fits.

A **decision** is `verdict` (`legal`, `warning`, `blocked`), `code` (the reason in a word:
`permitted`, `automatic_segment`, `automatic_response`, `sixty_channel`, `sixty_segment`,
`no_rules`; or a refusal: `no_profile`, `profile_broken`, `region`, `no_control`, `no_license`,
`no_sideband`, `no_dial`, `unmeasured`, `out_of_band`, `too_wide`, `outside_data_segment`,
`no_data_here`, `privilege`, `automatic_excluded`, `automatic_bandwidth`, `automatic_originate`,
`automatic_outside`, `sixty_emission`, `sixty_channel`, `sixty_off_channel`, `radio_mode`: the
radio reads a mode that does not send the audio on the sideband), `rule` (its
citation), `summary` and `detail` (the reasoning in words, with the RF range), `what` (the
transmission, in words), `kind` (`data`, `cw`, `test`, `nothing`), `direction`, `dial_hz`,
`dial_source`, `sideband`, `control`, `license`, `audio_low_hz`/`audio_high_hz` and
`rf_low_hz`/`rf_high_hz` (the edges the reading decides by), `bandwidth_hz`, `margin_hz`, `band`,
`segment` and `segment_rule`, `automatic_segment`, `guidance` (the voluntary band plan's word) and
`notes` (power limits, 60 m's sharing).

The settings are `[regulatory]` in the configuration, all live: `profile` (`""`, `none`,
`us-fcc-part97`), `control`, `license_class`, `sideband`, `itu_region`, `edge_margin_hz`,
`band_plan`, `dial_hz` (for a radio that cannot report its dial; this machine's, not a profile's)
and `log_permitted`.

### 4.11 Datagrams and the KISS port

A **datagram** is another program's frame — an AX.25 frame from an APRS or packet program —
sent outside any session with no acknowledgement, and handed to the programs of every station
that decodes it (ADR-0019; the frame format is in `air-interface.md`). The daemon's KISS port
(`host-interfaces.md` §8) is a client of these methods, as the VARA-compatible adapter is of the
session ones.

| Method | Params | Result |
|---|---|---|
| `datagram.send` | `data` (base64: the frame), `frame_type?` (0, 1 or 2; 0), `ref?` (reported back by `datagram-sent`), `rung?` (the rung to send at; tone-36, rung 1), `wait_for_clear?` (true), `persistence?` (0.25) and `slot_s?` (0.1): the client's channel access; `dial_hz?` (the dial it belongs on, an answer to a datagram heard there: a scan that has the dial goes there to send it, next once its visit is over; with no scan, or a dial the scan has not, it goes where the radio is; ADR-0129 §15) | `accepted`, `queued` (datagrams waiting, this one included) of `limit` (16), `fragments`, `bursts` (keyings: each fits the key limit), `air_s` and `rung`. The datagram carries the station's own callsign as its sender (`status.own_callsigns`' first, ADR-0108). Refused `queue_full` (retryable) when sixteen are waiting — the KISS port stops reading its client until there is room — `bad_params` when the frame is empty (it would carry nothing a receiver keeps), of an unknown type, or longer than sixteen fragments at the rung, or with a `dial_hz` that is not a whole number above 0, and `refused` on an answer-only station |
| `kiss.status` | — | the KISS port as `status.kiss` has it |
| `kiss.disconnect` | `client?` (an `id` from `kiss.status`) | `disconnected`: how many connections were closed — that one, or every one. The programs may connect again; refused `not_listening` when the port is not open |

A datagram waits in a queue of its own and goes only while the station is in no session and has
nothing else to send: the session's turn-taking has no room for a stranger's burst. Then it
waits for a clear channel (when `wait_for_clear`) and draws p-persistence each slot, as a KISS
TNC does, and reaches the air through the regulatory gate like every other transmission — as
*originated* by this station (§4.10). A datagram whose rungs the rules do not allow is reported
by `datagram-sent` with the decision's words.

`status.kiss` is `enabled`, `bind`, `rung`, `wait_for_clear`, `ignore_dcd` (a host program said
`IGNOREKISSDCD ON`), `listening`, `address`, `exposed` (the address lets other computers in),
`error` (why it is not listening, when it should be), `paused` (why frames from programs are
not being sent — a host program holds the VARA-compatible port without `CHAT ON`), `frames_in`,
`frames_out`, `malformed`, and `clients`: one entry per connection with `id`, `peer`, `app` (a
guess from what it sends, for display only), `since_ms`, `frames_in`, `frames_out` and
`dropped`.

The settings are `[kiss]`, all live: `enabled` (false), `bind` (`127.0.0.1:8100`; this machine's,
never carried by a profile), `rung` (1),
`wait_for_clear` (true), `max_clients` (4, 1–16) and `trace` (log each frame's command, type,
length and fate — never its contents).

### 4.6 The diagnostic bundle

`diagnostics` answers the questions a maintainer asks first — what version, on what, with
what settings, doing what — in one object, so a panel can offer a single "copy" button and an
operator can paste the result into an issue from wherever they are:

| Key | Contents |
|---|---|
| `version`, `platform` | the daemon's version; `os`, `arch`, and `cpus` (the threads the machine can run at once) |
| `generated`, `started` | RFC 3339 UTC timestamps for the bundle and for the daemon's start |
| `config`, `path` | the running configuration (secrets redacted) and the file it came from |
| `status`, `capabilities` | `status` and `capabilities` as the methods return them — the daemon's own fields (`host`, `kiss`, `supervised`, `audio_fault`, `config_note`, `binary`) included, since whether a host program or a KISS program was attached is often the first question a report raises |
| `devices` | the audio devices and serial ports the machine reports |
| `audio` | how the sound card described itself; `dropped_samples`, captured samples the modem has dropped for falling behind; `starved_samples`, samples of silence the card had to play *inside a transmission* because the modem had not handed it the next ones — holes on the air, which the log also reports as they happen; and what the capture stream's own timestamps say it lost between callbacks — `capture_skips`, `capture_skipped_ms`, `capture_largest_skip_ms` — or delivered twice — `capture_repeats`, `capture_repeated_ms` — which the queue cannot see and the receiver hears as a splice (ADR-0071 §3; a report only: the station's clock is not moved by them); and what the playback stream's own timestamps say it skipped *inside a transmission* — `playback_skips`, `playback_skipped_ms`, `playback_largest_skip_ms`, `playback_repeats` — a hole or a slip on the air the other station may not decode across (a report only) |
| `keying` | how long this station takes from deciding a transmission to its first sample leaving the card (ADR-0071): `lead_ms`, the silence after the key; `card_ms`, the card's reported output latency; `key` and `render`, the radio's keying command and the render of a transmission, each as `typical_ms`, `least_ms`, `most_ms` and `count` of the recent ones; `engine_latency_ms`, what the link engine is told; and `late`, the transmissions of the link's that went on the air 50 ms or more after their slot opened, or within 100 ms of their limit, by the station's own reckoning at the key — each also a `keying` log line saying what took the time (ADR-0073) |
| `loop` | the run loop's slowest pass so far (`slowest_ms`), which phase it spent the time in (`slowest_phase`: `commands`, `capture` — the receiver — or `playback`), `stalls`, how many passes exceeded a quarter second, `scan_restarts` and `scan_restart_slowest_ms`, the passes in which a scan started the receiver again after a move (the new receiver fed the longest tone frame of silence, ADR-0129 §12), counted apart from the stalls and their slowest, and `machine_late_ms`, the latest a thread that only sleeps woke during such a pass — near the pass's own time the machine was starving every thread, near nothing the time was the modem's. A whole burst is queued at the sound card the moment it is rendered (ADR-0010), so a slow pass no longer puts a hole in a transmission; it still says the modem is slow, which is the receiver's cost per block |
| `log`, `log_forgotten` | the most recent log entries (§4.7), oldest first, and how many older ones have scrolled off |

It contains no traffic: a `send` is logged with the *length* of its payload, never the bytes.

### 4.7 The log

Every line the daemon writes carries a UTC timestamp with milliseconds, a level (`info`,
`warn`, `error`), an event name a machine can group on, the detail a person reads, and the
modem's state at the time. On a terminal it looks like

```
2026-09-14T11:11:25.900Z info  ptt: keyed (Idle)
```

and with `[log] format = "json"` in the configuration each line is one object with the keys
`ts`, `level`, `event`, `detail` and `state`, for a journal or a log shipper. `[log] file`
appends the same lines to a file — a packaged desktop daemon has no terminal, so without it
nothing the daemon says survives the session. The last `[log] keep` entries (default 500)
are held in memory for `diagnostics`.

What is logged: the daemon's start and stop; what the audio and keying are running on; every
*mutating* control request with its outcome (reads are not logged — a panel polls, and the
ring would hold nothing else; `datagram.send` and `kiss.disconnect` are not either, the KISS
port logging its own lines); every keying and release of the transmitter; every session
event the modem reports; dropped audio; and anything that failed.

---

## 7. Open items for v1.0

* `config.set` cannot reopen a sound card or rebind the control or host sockets; those keys
  are written and reported as needing a restart (the KISS port restarts in place).
* A capability flag for the FM PHY's differences.
* Rate limiting and back-pressure rules for `send` on a slow link.
