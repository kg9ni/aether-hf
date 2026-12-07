# Aether HF — working notes for Claude Code

## What this is
Open-source HF ARQ data modem (VARA-HF-class) for amateur radio. Read in this order:
`docs/AUDIT.md` (what was wrong at the start), `docs/ROADMAP.md` (the plan and the phase task
IDs), `docs/COMMUNITY-CONCERNS.md` (what users will judge us on), `docs/adr/` (decisions).

## Layout
- `model/aether_model/` — Python reference model: `channel.py` (calibrated HF simulator),
  `waveform.py` (ADR-0002 numerology), `fec/` (TS 38.212 LDPC, CRC), `phy/` (constellations,
  OFDM, preamble, sync, receiver, passband, streaming, pipeline), `frame/` (modes, codec),
  `hal/` (audio backends). `protocol/` and `host/` plus `constants.py` are **legacy stubs**
  replaced in Phases 2–3; do not extend them.
- `model/tests/` — pytest, all strict. A known defect gets an `xfail(strict=True)` naming
  the finding (marker `audit`) and loses the marker in the PR that fixes it. **Never** loosen
  an assertion to make a test pass — add an ADR if a target genuinely changes.
  `test_vectors.py` pins the transmitter bit-exactly to `vectors/`.
- `tools/audit_probe_*.py` — frozen evidence scripts from the audit; excluded from lint, and
  they only run at `8874dae`, the last tree with the modules they probe (not in CI).
- `core/` — the shipped Rust workspace (ADR-0001). `aether-fec` is done and is **bit-exact
  with the model**: `cargo test` in `core/` runs both its own tests and the cross-validation
  against `tests/data/fec_vectors.json`. Regenerate those vectors with
  `python tools/make_fec_vectors.py` **only** when the model deliberately changed — a
  mismatch otherwise is a bug in the core, not stale vectors. The LDPC base-graph tables are
  generated from the model's JSON by `build.rs`, so there is one source of truth.
- `app/` (Tauri) arrives in Phase 4 per ADR-0001.

## Commands
```
python -m uv sync                 # or `uv sync` if uv is on PATH
python -m uv run pytest           # ~15 s; `-m "not slow"` for the quick set
python -m uv run ruff check . && python -m uv run ruff format --check . && python -m uv run mypy
python -m uv run pre-commit install
```
CI (`.github/workflows/ci.yml`) runs exactly those on Windows + Ubuntu, Python 3.12 and 3.13.

**GitHub Actions on the author's account (2026-11-06).** The plan is GitHub Pro: $18 of included
compute a month (about 3,000 Linux minutes) and **2 GB of Actions storage for the whole account**
(the billing page's figure; GitHub's docs table says 1 GB for Pro), shared with Packages. The
billing page counts aether-hf's public-repository minutes against the $18 and then waives them
(November's first six days: $204.55 used, $204.54 discounted, under a cent billed), so the compute
meter reads full within a day or two of every month and is not a cost: CI and releases kept
running with it full. What it does change is the private repositories, whose minutes are billed
once it is full (pennies) or blocked under a $0 budget. Storage has no public exemption in the
docs. November's first six days on aether-hf: 18,455 Linux, 1,776
Windows and 835 macOS minutes and about 9 GB of artifacts held on average. So: a push that changes
only notes runs no CI (`paths` in `ci.yml`: Markdown, `docs/research/`, `docs/adr/`, except the
manual and `docs/spec/`); the nightly and the release's scheduled build run only when master moved
since their last scheduled run (the `changed` job, which runs in every run that builds and
decides only for the schedule: GitHub skips every job after a skipped one, whatever their own
`if` says, and with the guard skipped on tags beta.136's first run built nothing past `plan`;
**never write the release workflow's dry-run marker, the word in square brackets, in a commit
message that is not meant to start one**: the fix's own message quoted it and its push to master
built every installer);
artifacts are kept days, not weeks (3–7), and a
published release deletes its run's copies; Installer hooks no longer runs on version bumps. Start
the Rate oracle (about 2 hours of runner time a run), the weekly (about 4, 6.5 with the gateway's
day) or the nightly (about 2) by hand only when the answer is needed, and keep audio out of
artifacts unless a run failed. **Two safeguards hold that:** started by hand, those three run only
with their `confirm` input ("I need this answer") ticked — unticked, every job skips and the run
costs nothing, and the weekly's gateway day is off unless asked for — and `.claude/settings.json`
makes a session ask the author before it starts or re-runs any workflow (the GitHub tool's
`actions_run_trigger`, `gh workflow run`, `gh run rerun`, a `dispatches` call). Ask first, with the
run's cost, and pass `confirm: true` only after the author says yes.

## Conventions
- SNR is referenced to a **3 kHz** noise bandwidth; Doppler spread is the ITU-R F.1487
  **2σ** value; fading has unit mean power and is never normalised per block.
- Every impairment in the simulator is a streaming process: block-splitting must be
  bit-exact (`complex_normal()` interleaves real/imag draws for that reason).
- Waveform numbers come from `WaveformParams`, never typed into prose or tests by hand.
- Performance claims only with a committed benchmark curve behind them.
- Design from public standards (3GPP, IEEE, ITU-R, MIL-STD) and open literature; never
  from VARA internals. Host-interface compatibility uses VARA's *published* command set.
- **VARA is a black box in every file** (the author's rule, 2026-10-30): cite its published
  documents (the TNC command list, the KISS notes, the quick guide, the published
  specification) and nothing else — never an analysis of its signal, its timing on the air or a
  recording of it, and never a design argued from what it seems to do. `VERSION` answers with
  Aether's own name, always, on a bench too.
- Conventional Commits; short-lived branches, **fast-forwarded** into `master` (no squash:
  the release notes are generated from the commits by git-cliff). Push after each commit.
- Code style: ruff (line length 100), mypy strict for new modules, docstrings explain *why*.
- **The author's standing instruction (2026-09-27):** after every push to a working branch,
  fast-forward it into `master` and push `master`; after significant changes to the app (the
  daemon, the panel, the shell, the link or the PHY), cut a beta release — `tools/release.py bump`
  to the next `-beta.N`, commit, tag, push `master` and the tag (see *Cutting a release* below).
  Checks green first, always.
- **The manual is part of the application (the author's rule, 2026-10-11).**
  `docs/manual/manual.md` is the operator's manual (since 2026-11-15: illustrated, in Parts,
  RadioPost's manual's twin; `docs/user/manual.md` is now only the page that says where each old
  section went, kept for old links). Any change to what an operator sees or sets — a tab, a box,
  a button, a setting or its default, a banner, a reading, what a host program is told — updates
  the manual (and the `docs/user/` guide covering it) in the same commit: its words, a change-log
  row with the header's Version and Updated, and the screenshot (`node tools/manual/screens.mjs`,
  the real panel fed made-up data) or schematic (`tools/manual/figures.py`) that shows it.
  `python -m uv run python tools/manual/build.py update` rewrites its contents and the rung
  tables (read from the model); `model/tests/test_manual.py` (CI) holds contents, tables,
  figures, pictures, links and versions; `build.py xref` checks the links to and from RadioPost's
  manual (network, not CI); `build.py pdf` prints it through Chrome and the release attaches it.
  The version it names (the header's **Describes** row) is a `tools/release.py` site, so `bump`
  moves it and `check` (CI) holds it. Write user-facing prose plainly: short sentences, no
  filler, the operator's words.
  **The one-pagers** (`docs/user/one-page-varac.md`, `one-page-winlink-express.md`, linked at
  the top of the README as PDFs beside them) are held to the same rule: a change to what they
  say is reprinted in the same commit with `python tools/manual/onepage.py print` (Chrome or
  Chromium, `$CHROME`), which refuses a second page; `test_manual.py` fails when a source no
  longer matches the SHA-256 in `docs/user/one-page.json`.
- **Explain the work to the author** (the author's rule, 2026-12-02, as for RadioPost: "I want
  to be educated about the inner workings"). A reply that reports a change or a finding ends
  with a short explanation in simple terms: what went wrong or was missing, which parts of
  Aether take part (the signal on the air, the receiver, the link that decides who transmits
  when, the rate controller, the daemon, the panel, the radio's keying, a host program such as
  Winlink Express or VarAC) and what each does there, and what the change makes them do now. It
  assumes no knowledge of the code: a name from the code is explained the first time it
  appears, or left out. Numbers and facts stay exact; only the words get simpler.

## How to write

The author's rule for everything written here: replies, documents, code comments and commit
messages. It joins the humanizer skill's checks with the author's own habits, drawn from his
letters and reviews. The aim is plain, exact prose in which every sentence adds a fact the reader
did not have. It governs new writing; older text is changed only when it is being edited anyway.

**Lead with the answer.** The first sentence says what was found, decided or done. The evidence
follows. A long text says the verdict again at its end.

**Be exact.** A number, a name or a path does the work of an adjective: "1309 bit/s", not "fast";
"fails 2 of 8 draws", not "unreliable". Say what was not checked.

**Take a position.** One qualifier at most, and only where the evidence calls for it. No stacked
hedges, and no balancing pairs ("on the one hand ... on the other").

**Short sentences.** Most under 20 words. A run of long sentences that carry evidence ends in a
short one that carries the verdict. Use the active voice and name who acts.

**Plain words.** Prefer "is", "has" and "uses". Do not write: delve, leverage, robust (outside
statistics), comprehensive, holistic, nuanced, underscore, showcase, testament, crucial, pivotal,
seamless, key (as an adjective), landscape or navigate (figurative), "it is important to note".

**State; do not stage.** No "not X but Y" and no "not only X but also Y", unless the reader really
believed X. No one-line closer that repeats its paragraph ("That is the real win."). No
"Importantly", "Notably" or "Here's the thing". Do not answer an objection nobody raised.

**Write about the subject, not the document.** A heading names its content ("Study design and
sample totals"), never the document's own structure ("How the three parts fit together"), and
never takes the form "X, and why Y". Do not open a section by counting what follows ("Three things
to note"), narrate the reader's path ("as we saw above") or comment on your own reasoning. The
test: delete the headings, and the text must still read.

**Punctuation.** No em or en dashes between clauses: use a period, comma, colon or parentheses.
Hyphens in code, paths and ranges stay. Oxford comma. No arrows in prose. Straight quotes.

**Formatting.** Bold only for words on a screen and for labels a reader scans for, never for
emphasis. Sentence-case headings, no emoji. A list only for real items; reasons go in prose.

**Rule of three.** Three items only when there are three. Two or four are fine.

**Criticism** is aimed at a claim, a method or a result, never at a person.

**Contractions** are fine in chat and in short guides. Leave them out of specifications, the manual
and formal letters.

**In chat.** No greeting, no praise of the question, no recap of what the user said, no "I hope
this helps". Ask a question only when the work needs the answer. End on the last fact, or on the
one decision left to the user.

## Current phase
Phases 0–5 are done and on `master`, **releases are flowing** (`v0.2.0-beta.2` through
`beta.88` on 2026-09-14…10-07, signed: `TAURI_SIGNING_PRIVATE_KEY` is set; the author runs
the beta channel and updates in place), and **Phase 6 (field validation) is in progress** —
its tooling is built (P6-1…P6-5), Pat and Winlink Express pass the bench, and sessions with
other stations on the air (W4TGA, ND1J, KE4QCM from 2026-09-23) are what drives the work now
(P6-6); the paragraphs below run in date order.

* **P3-1/P3-2** — the whole modem is ported and cross-validated. `aether-fec` (CRC, LDPC,
  rate matching), `aether-phy` (waveform, constellations, modes, frame codec, OFDM, preamble,
  transmitter, receiver, acquisition, the 48 kHz audio front end, the impulse blanker, the
  streaming receiver and ADR-0004 peak reduction) and `aether-link` (frame formats, rate
  control, the ARQ engine, a lossy-pipe two-station simulator).
* **P3-3** — `core/aetherd/`: cpal audio behind an `AudioIo` trait, serial RTS/DTR and
  `rigctld` keying, the key-time watchdog, a busy detector, and the run loop. Two stations
  complete a session over real 48 kHz audio in the test suite.
* **P3-4** — the control API of `docs/spec/control-api.md`, JSON over WebSocket and
  `POST /v1/<method>`; `config.get`/`config.set`, `ptt.test`, `tune`, `audio.level`,
  `diagnostics`, `shutdown`.
* **P3-5/P3-7** — the VARA-compatible host interface (`core/aetherd/src/host/`, spec in
  `docs/spec/host-interfaces.md`), a *client* of the control API. Unverified in the field.
* **P3-6** — deflate above the ARQ (negotiated by the connect capability byte), Morse
  identification, beacons. **P3-8** — the gateway kit (`deploy/`, `docs/user/`).
* **Phase 4** — `app/ui/` (the panel: no build step, ADR-0005, served by the daemon),
  `app/src-tauri/` (the shell: supervises the daemon, attaches if one is running, asks it
  to stop on close), the setup wizard, structured logging (`core/aetherd/src/log.rs`) and
  the diagnostic bundle, accessibility and error-message passes.
* **Phase 5** — `tools/release.py` (one version number; `check` in CI, `bump` for a
  release), `tools/stage_daemon.py` (the daemon as a Tauri sidecar), the release pipeline
  (`.github/workflows/release.yml`: tags → installers, gateway tarballs, SBOM, checksums,
  notes; nightly on a schedule; `[dry-run]` in a commit message builds without publishing),
  configuration `schema_version` with a migration chain and fixtures under
  `core/aetherd/tests/data/config/`, the updater (`app/src-tauri/src/update.rs`: channels,
  signed manifests, kept installers for going back), and `tools/bench_gate.py`.
  **Cutting a release:** `python tools/release.py bump X.Y.Z[-beta.N]` (rewrites every
  version site including `uv.lock` — the gate job runs `uv sync --locked`, and beta.1
  failed on exactly that), commit, tag `vX.Y.Z`, push `master` and the tag, watch the
  Release workflow. Notes cover the commits since the previous tag. A `-beta.N` tag is a
  GitHub pre-release and also refreshes the rolling `channel-beta` release, whose
  `latest.json` is what a `[update] channel = "beta"` installation reads — never delete
  it. Stable uses GitHub's own *latest* release, which excludes pre-releases. The updater's
  private key is at `~/.tauri/aether-hf.key` on the author's machine, *not* in the
  repository. **The channel follows the build** (beta.56): unset, a pre-release follows
  `beta` (`UpdateChannel::for_build`, the shell's `channel_for_build`); configuration schema 5
  (`betas_follow_betas`) turned a beta station's `stable` into `beta` once — the panel had
  written `stable` into nearly every file, and a tester on it was told the beta in hand was
  the newest; the shell reads the channel at every check (a Setup change needs no restart),
  reads a pre-schema-5 `stable` as the migration will leave it, and says *no stable release
  yet* (`Phase::NoStableYet`) to a beta that chose stable. **Going back across a schema
  change** (beta.57, after a tester restored beta.52 over a file beta.56 had brought to
  schema 5): the shell's `SCHEMA_HISTORY` says which schema each release reads (a test holds
  its last line to `config::SCHEMA_VERSION` — a schema bump adds a line), and a restore to a
  version that reads less puts back the daemon's `station.toml.bak-v<n>` first, keeping the
  current file as `station.toml.newer-v<m>` (`plan_settings`, `swap_settings`), or refuses when
  no readable copy exists; a daemon that meets a newer file starts from the newest backup it
  can read (`Config::load_noting`), keeps the newer file as `.newer-v<m>` and shows the note
  on the panel (`status.config_note`); the startup error for a newer file no longer advises
  a restore.
* **Phase 6** — session recordings (`core/aetherd/src/record.rs`, `[record]`), replay
  (`replay.rs`, `aetherd --replay`, `field/sessions/` + `tests/field.rs`), the simulated
  channel (`sim.rs`, `[sim]`; `tests/two_daemons.rs` runs two real daemons through a
  session), `tools/compare_air.py`, `docs/user/field-test.md`, `field/LOG.md`. The
  two-daemon test found two engine bugs (`PhyTiming.tx_latency_s`; `on_tx_done` retries a
  burst) — fixed in the model first, then the port. `tx_level` is a sine amplitude; the
  waveform's RMS is `tx_level / √2`. **The bench** (`docs/spec/host-interfaces.md` §7):
  Pat 1.0.0 and Winlink Express 1.8.5.0 each complete a P2P B2F session with a 6 kB
  attachment over two daemons joined by `[sim]`. Winlink Express found that `MYCALL` had
  never reached the modem — the engine now answers to a list of callsigns
  (`set_callsigns`, `connect(…, as_call)`, model first), the control API has
  `callsigns.set` and `connect` takes `callsign`. VarAC talks to the adapter but needs a
  500 Hz waveform (P7-0, ahead of FM). Host programs are driven by hand: scratch copies
  only, never the author's real installs, and never the proprietary `VARA.exe`.

* **The first on-air attempt** (a video of the rig's scope, 2026-09-14) found two bugs the
  bench cannot: the key was released while the sound card still held the last quarter
  second of the burst (the tail now covers the playback lead; `the_key_outlasts…` test),
  and a burst held back by the busy detector left the engine's timers running, so retries
  went out in pairs (`on_tx_delayed`, model first; the station also stays deaf to its own
  tail for a lead after unkey). A second video confirmed both fixed: clean burst ends,
  single frames, the widening backoff. The wideband flash the FTDX10's scope shows after
  every transmission is the rig's receiver recovering from its own RF — it follows a plain
  tune tone too and not a silent keying — so it is not a modem artefact; do not chase it.
  Lesson: the simulated channel carries audio whether the radio is keyed or not, so
  anything about keying, latency or the busy detector needs a real rig or a paced loopback.
* **The busy detector's floor and the rig's AGC** (beta.17): a two-minute idle-band
  recording through the FTDX10 on AGC AUTO showed the floor drawn as square pits — seven
  gain dips of 4–18 dB (a step down in a millisecond, ~100 ms hold, a 40–55 dB/s ramp back,
  triggered outside the audio passband: no spike, no zeros), each held by the plain
  five-second minimum for the whole window, so the busy threshold sat a decibel above the
  noise 9 % of the time. `busy.rs` now takes the minimum only over *steady* blocks (raw
  block powers within 3 dB over 200 ms; hold the last floor when none) — noise and a
  signal's gaps are steady, a gain transient never is. `tools/floor_trace.py` replays a
  recording through the detector and lists every dip; the field notes say AGC FAST/AUTO or
  OFF (SLOW ramps slowly enough to pass the gate). Recordings made from the Session tab's
  Record button land in `%APPDATA%\aether-hf\recordings\` on the author's machine.
* **The panel's appearance** (`app/ui/style.css`) is a token system, dark by design and
  independent of the OS theme; semantic status colours carry meaning only. **Light**
  (2026-11-07, the author: dark is hard to read in sunlight) is the header's button:
  `app/ui/theme.js`, a plain script in the head of `index.html` and `signal.html`, sets
  `data-theme="light"`, keeps `aether.theme` in `localStorage` (the undocked window follows by
  the `storage` event), fires `aether-theme` (the panel redraws its charts) and asks the shell
  for a matching title bar; the light tokens are high-contrast for glare and its lit lamps are
  filled blocks. **Since the 2026-10-10 redesign** it is a radio instrument in
  graphite: colour only for state (green RX/OK, red TX/error, amber busy/caution, blue session
  up), the primary action a light neutral key (`--accent` is no hue), plots drawn in `--trace`
  with state colours on top, sentence case everywhere (no `text-transform: uppercase`, no
  tracking), numbers in the interface face with tabular figures (`--numerals`, `--display` for
  readouts) and `--mono` only for callsigns, the log, the configuration and paths; panels are
  flat plates, readings are meter-bridge cells with hairlines, not boxes in boxes. The one
  bold element is the header's display well (`#strip`: `#strip-state`, `#dial`, `#strip-rung`,
  `#strip-snr`, the TX/RX/Busy lamps), filled by `setState`/`applyMetrics`; `#lamp-link` is the
  *Modem* lamp, quiet when up and red when down. Compact is the well on its own row over the
  four link readings. The artwork is `Logos/Aether HF Icon.svg` (2026-11-05: an A whose
  crossbar is a wave, `#dde0e3` on the `#16181b` tile); `tools/make_icons.py` draws the
  bundler's icons, the panel's mark and favicon, and the splash's `mark.svg` from it. The shell starts
  the daemon `CREATE_NO_WINDOW` and asks Tauri for a dark title bar. The panel's tabs are
  Status (readings, chart, counters as pills), Session (call, keying and drive, record,
  send/receive), Setup (one numbered flow: callsign, radio interface and modem devices,
  receive level, misc modem settings, application settings, save), Log and Help; the
  desktop shell's native Help *menu* keeps updates and the version restore. The author's
  wording rule: plain names ("Modem devices", "Counters"), never "the three devices the
  modem uses". Keying is a serial line (RTS/DTR/both), **CAT on the radio's own port**
  (`[ptt] kind = "cat"`: Yaesu `TX1;`/`TX0;` — `TX2` is a status the rig reports, not a command, and an FTDX10 ignores it — Kenwood `RX;` and, asked `ID;` at open, `TX1;` (DATA SEND, the data input) on a TS-480/590S/590SG/890S/990S or `TX;` on anything else — `TX;` is SEND, the microphone, and a TS-2000's `TX1;` is its sub band (2026-11-21: a TS-480 on a Digirig keyed silent); CAT puts RTS and DTR down at open —, Icom CI-V `1C 00` at
  the rig's address; `CatProtocol` in `ptt.rs` is pure and tested), or `rigctld`; CAT and
  rigctld also put the dial frequency into recordings. Phase 8 (`docs/ROADMAP.md`) is
  Aether on a phone: a Pi-sized box the phone drives over Bluetooth/Wi-Fi first, then the
  app, then the modem in the phone — one application over the control API for all three
  (back burner). **Releases:** every tag so far is a `-beta.N` pre-release, and GitHub
  gives the "Latest" badge and `releases/latest` only to a non-pre-release — which is
  deliberate (`prerelease`/`make_latest` in `release.yml` keyed on the channel), because
  `releases/latest/download/latest.json` is what a stable-channel installation reads and
  it must never point at a beta. The first `vX.Y.Z` tag gets the badge; do not mark a beta
  as latest by hand.
* **The dashboard, the stations heard and the updates window** (beta.14, after a benchmark
  against VARA HF / VARA Chat's public feature set): the Status tab reads the modem's own
  telemetry — `metrics` grew `snr_db`/`cfo_hz` (the last frame), `peer_snr_db` (what the
  other station reports hearing us at, from its ACKs: `LinkEngine::peer_snr_db`, model
  first), `rate_snr_db`/`margin_db`, `receiving`, `throughput_bps` (bytes acknowledged
  or delivered, `LinkStats::bytes_acked`, model first) and `link` (the session's account);
  a `frame` event per received frame (`FrameReport` in `station.rs`: kind, mode, RV, SNR,
  CFO, confidence, decoded, and the callsigns a beacon/connect/answer carries or the
  session implies); `spectrum` and `constellation` are *polled* methods (`spectrum.rs`,
  rustfft on the last 4096 captured samples; the last frame's equalised symbols) so nobody
  pays for a display they are not looking at; `heard.rs` is the bounded (200) stations-heard
  list, persisted to `heard.json` beside the configuration (`heard.list`/`heard.clear`,
  `heard` events); `status.host` says whether a host program is attached. The panel
  gained Stations and Diagnostics tabs and a Compact toggle. The updater is a window of the
  shell's own (`app/ui/update.html`, `update.rs` `Phase`/`View`, `update_*` commands,
  `capabilities/updater.json`, `withGlobalTauri`); on Windows the NSIS installer relaunches
  the shell, so "complete" is shown by the next start from `update-note.json`. Found on the
  way: a DATA body one byte short of a full frame cannot be encoded (partial needs two
  length bytes) — the engine now leaves that byte for the next frame (model first;
  `a_message_one_byte_short_of_a_full_frame_still_crosses` in both suites). Not built,
  by decision: a probe frame (built the next day as P7-1, ADR-0006), a registration
  display (nothing to register), and VarAC-style chat features (the host program's job).

Run the Rust tests with `cargo test --release --workspace` — acquisition is ~20x slower in a
debug build — and `cargo clippy --all-targets --all-features -- -D warnings`; the shell is a
separate package (`cd app/src-tauri && cargo clippy --all-targets -- -D warnings`). To try
the panel: `aetherd --config <file> --dry-run` with `[control] ui_dir` pointing at `app/ui`,
then open `http://127.0.0.1:8515/`.

**Priorities (decided 2026-09-15, `docs/ROADMAP.md` §13 "Priorities" and §14):** the modem
first, and the **500 Hz waveform first of all** (P7-0: model numerology and curves →
bandwidth in the connect handshake → port, `BW500`, answer-only unattended mode → VarAC on
the bench and the air) because P2P contacts and VarAC's calling frequencies are 500 Hz and
on-air testing with other stations needs it. **P7-0a/b/c are done** (2026-09-15, betas
.15): the model first, then the port —
`frame/modes.py` has `AirInterface` (`WIDE`, `NARROW`; `air_interface(params)`), the
narrow table (ten modes from QPSK ½ — the slowest that carries a 7-byte control frame on
8 data carriers; mode 0 reaches −5 dB like the wide floor because 12 carriers carry
≈ 6.8 dB more per carrier), 32 chips × 40 sequences at |ρ| ≤ 0.25, acquisition threshold
0.56 (noise max 0.549 at 500 Hz vs 0.348 wide), the same SC seeds (orthogonal at length
6), the bandwidth bits (1–2) of the capability byte checked in the handshake, and
`PhyTiming.mode_threshold_db` so the engine steps whichever table the PHY hands it;
`tests/test_narrow.py`, spec §2.3/§4.1 (`make_spec.py` blocks `waveform500`, `layouts500`,
`modes500`), ADR-0002 amendment, `bench_phy.py --bandwidth 500` →
`bench/baselines/phy_fer_500.csv` (measured: QPSK ½ at −5.2 dB on AWGN = the wide floor;
≈ 2 dB worse on ITU Good, the top modes never clean on Poor — a fifth of the frequency
diversity; P9-5 is the answer), `update_rate_table.py --bandwidth 500`. **The port:**
`aether-phy/build.rs` compiles one `Tables` per waveform from `preamble_tables.json`
(`tools/make_phy_tables.py` exports both) and everything looks its layouts, modes, chips
and threshold up through `modes::air_interface(params)` (`WIDE`, `NARROW`); the narrow
frames are bit-exact with the model (`phy_vectors.json` carries narrow cases);
`aether-link` reads thresholds from `PhyTiming.mode_threshold_db` (empty = wide) and
checks the handshake's bandwidth bits (`frames::with_bandwidth`, `bandwidth_code`);
`aetherd` has `[radio] bandwidth = 2300|500` (restart; `RadioSection::params()`,
`fastest_mode()` clamps `max_mode` to the table) and `answer_only` (live: `connect` and
`beacon` refused), `capabilities` reports the running table and `bandwidth_hz`, the host
adapter answers `BW<n>` `OK` only for the bandwidth the station runs (learned from
`capabilities` at connect) and reports it in `CONNECTED`, sidecars carry `bandwidth_hz`
and replay uses it; `two_daemons.rs` completes a 500 Hz session; the panel's Setup step
4 has the bandwidth and the answer-only rule. Positions in a Rust `decode_buffer` are
72 samples behind the input (the band filter's group delay) by design. **P7-1, the
link probe, is done** (ADR-0006, beta.16): `PROBE`/`PROBE_ACK` DATA kinds 4/5 with a
sixteen-byte body (both callsigns, the CONTROL frame's SNR byte — `snr_byte` /
`snr_from_byte` in `frames.rs` — and the capability byte), one frame and one answer,
no retries, answered only by an idle station addressed in its own bandwidth;
`LinkEngine::probe(remote, as_call)` (model first), events `probe:<call> hears us at
<x> dB, heard at <y> dB` / `probe:<call>: no answer` / `probed:<call> at <y> dB`,
stats `probes_sent`/`probes_answered`/`probe_replies`; `aetherd` refuses `probe` on an
answer-only station (answering is a §97.221(c) response and stays allowed), reports
`probe`/`probe-answer` frames, lists a prober as `probing`; control API `probe
{remote, callsign?}`; the panel's Probe button beside Beacon shows the modem's own
sentence. **The VARA adapter has no PING**: a web search found no public source for a
VARA `PING`/`PINGACK` command (that vocabulary is ARDOP's), and VarAC's ping is a short
session over `CONNECT`. **P7-0d is done** (2026-09-15, beta.18): two VarAC copies
(`C:\Dev\AetherBench\varac-a`/`-b`, plain callsigns — VarAC's ping is a `CONNECT` to
`<call>-T`, and it strips the SSID from its own alias) ping and connect over `[sim]` at
500 Hz. The adapter needed six things, found one attempt at a time and recorded in
`host-interfaces.md` §7: `SN` per decoded frame *and before* `CONNECTED` (frames are now
published before the state they produce), `TUNE ?` → `TUNE <dB>`, `BUFFER 0` on attach,
`BUSY OFF` for the life of a session (VarAC honours DCD; Mercury does the same),
`PENDING` before and `ENCRYPTION DISABLED` after `CONNECTED`. VarAC's own debug mode
(`DebugMode=ON` in its INI) shows its message-queue decisions and is the tool for the
next such stall. **The faster climb** (ADR-0007, 2026-09-16, model first): the rate
controller's learned margin now decays at an accelerating rate after the sticky bursts
(`decay_growth` ×2 per clean burst, capped 1 dB) — the VarAC 16 kB transfer had sat a mode
and a half low for its whole length after one collision. `tools/bench_link.py` has
`--bandwidth 500` and `--rate k=v,…` (and `LinkConfig.rate` overrides) for A/B runs;
rejected on the bench: "a lone failure is an accident" (−11 % Moderate 16 dB). The link
bench's lossy pipe (logistic 1.2 dB⁻¹) is softer than the modem's FER cliffs — settle
threshold-level questions on `--backend phy`. **The faster start** (ADR-0008, same day,
model first): the CONNECT_ACK body has a 17th byte, the SNR the request arrived at
(CONTROL-frame byte; a 16-byte body from an earlier version reads as "not measured");
both engines `seed` their rate controller from the connect frame they decoded, and the
caller's first burst goes out at `first_mode(snr)` = the fastest fitting mode less
`first_mode_back` (2 — one step cost +17 % on Poor 8 dB narrow and made a 64-QAM first
burst on the ~50 dB loopback decode nothing; open question for P9-1). `initial_mode` is
the floor under it. 2 kB sessions −24 % (wide) / −9 % (narrow); real modem at 12 dB
29 → 15 s. A worktree at HEAD (`git worktree add C:/Dev/aether-before HEAD`) plus
`python -m uv run --project model python C:/Dev/aether-before/tools/bench_link.py …` is
how a "before" number is taken without stashing. **The floor** (ADR-0009, P9-4, same day,
model first then the port): the narrow air has a *floor frame family* — `NARROW_FLOOR_LONG`
(8 preamble symbols + 128 data, 4.2 s) and `NARROW_FLOOR_SHORT` (8 + 64, 2.2 s), eight
identical symbols of the family's own PN sequences (`FLOOR_SC_SEEDS`, drawn on *all twelve*
carriers: a data symbol correlates with a six-carrier reference at up to 0.75 once the bank
has searched over CFO, half that with a twelve-carrier one), 128 chips over sixteen pilot
symbols, ±3-symbol pilot smoothing — and a thirteen-mode table: 0 QPSK 1/10·floor (19 B),
1 QPSK ⅕·floor (41 B), 2 QPSK ⅓·LONG (15 B), 3 QPSK ½·LONG = the control/connect/beacon/
probe mode (`control_mode_index`), 4–12 the old 1–9. The detector runs both passes on the
full statistics — the ordinary one exactly as before, the floor one on the seven-window
averaged *floor statistic* (threshold 0.32 from the noise maximum, coherent sub-grid timing
refinement, seven-lag repetition check) — and settles a candidate of one family inside
the other's frame by evidence (`FLOOR_OVER_ORDINARY` = 0.85 of the ordinary peak keeps the
floor one); carrier-energy tests, preamble-length signalling and a half-symbol check on
ordinary candidates were tried and rejected (see the ADR). Link layer: `PhyTiming` carries
`floor_data_frame_s`/`floor_control_frame_s`/`floor_modes` and `frame_s(frame)`; `TxFrame`
and `SoftFrame` carry `floor`; control frames go in the family of what the station sends
(ISS) or last decoded (IRS); one family per burst (the other family's retransmissions go
alone); HARQ buffers remember their mode; a connect request alternates families (from the
first try on the floor since ADR-0016); `usable_modes` compares bytes per *second*; the codec refuses the all-zero
block and session ids are 1–255. Measured through the real modem: floor frame acquired
19/20 at −12 dB, decoded 20/20 at −11; a session completes at −10 dB AWGN (nothing
connected below −5.5 before). Tools: `tools/bench_floor.py` (acquisition/decode/genie per
frame). **Live only since 2026-09-23 (ADR-0009 §8):** those numbers were offline; the
streaming receiver never held a whole floor frame in its search region, so the family never
decoded on the air. Now a floor candidate is final once the input is
`floor_settle_samples` (18 symbols) past it — nothing still to come can claim it, so the
decision is offline's — the lookback is `stream_lookback` (10 symbols narrow), a candidate
not usable yet still claims its span (its own early sidelobes, 0.47–0.58 up to four symbols
before the true start, were being taken), `detect_streaming` returns the not-yet-final ones
as `arriving` and `take_preambles` announces them at ~8 symbols (the link's
`preamble_detect_s` budget is 10), and an ordinary pending frame an arriving floor frame
would settle away is held at harvest. Streamed = offline at blocks 160…4096 in both suites;
`two_narrow_stations_connect_and_carry_a_message_on_the_floor` runs at −9 dB; the 500 Hz
recording `20260923-151317_KK4ODA-1_KK4ODA-2` replays a mode-1 floor frame at −8.1 dB that
the live receiver had missed.
Found on the way: `test_the_first_mode_keeps_a_step_in_hand` had been red on
master since ADR-0008 (CI was failing) — fixed to `first_mode_back`. Next:
P9-1 the A/B bench against the
author's registered VARA (`tools/channel_cable.py`, to be written; runs are the author's),
P9-3 pilots/prefix/2750 Hz, P9-5 time diversity — each only with a curve on Good, Moderate
and Poor. The air (P6-6) runs alongside: cable → ground wave now at 2300 Hz, P2P after
P7-0; twenty logged sessions in `field/LOG.md`. **Back burner by decision: the phone (Phase
8); Aether FM (Phase 10) until 2026-11-13, when it started (see that day's paragraph).**
**P6-7, on-air crowdsourcing** (added 2026-09-16, order
open): a Test session (probe, 2 kB, 16 kB, a mode ladder pinned per mode) as a control-API
method and panel button, sidecar fields for grid/rig/power/antenna/path, *Contribute this
session* (GitHub issue or email; audio opt-in), `tools/field_ingest.py`, and
`bench_link --replay <sidecar>` — every volunteer contact becomes a sidecar the bench
replays; per-class penalties and the SNR estimator get checked on real paths. Human
items still open: three
external hams through the wizard, Authenticode signing. BPQ32 was out of scope from
2026-10-07; the author reopened it for linbpq on 2026-12-02 (`docs/research/linbpq/`). Small: CM108 keying, the panel's
SNR history across a reload.

**Betas .21 and .22 (2026-09-16 afternoon).** The author's panel fixes: Setup steps 4 and 5
get their mark (`checkModemSettings`/`checkAppSettings`), Compact asks the shell to fit the
window (`fitShellWindow` through `window.__TAURI__`; `capabilities/panel.json` grants the
main window four window-size permissions to the panel's origin — an older shell ignores the
call), the footer is sticky, the waterfall has floor/gain/speed/palette controls kept in
`localStorage`. To try the checkout's panel: a `--dry-run` daemon from
`core/target/release/aetherd.exe` on another port with `[control] ui_dir` pointing at
`app/ui` — the author's daemon on 8515 serves the *installed* panel. **The community kit:**
`docs/MAINTAINING.md` (forks need no review; the PR playbook and the ten rules a change is
held to), `CODE_OF_CONDUCT.md`, `.github/CODEOWNERS`, the PR template, CONTRIBUTING (branch
from `master`, rebase-merge). Repository settings set with the author's approval: rebase
merging only, head branches deleted on merge, Discussions on, a ruleset on `master` (no
deletion or force-push, pull requests with the eight CI jobs green; repository admins
bypass, which is what keeps direct pushes working), the Sponsor button
(`hasSponsorshipsEnabled` had to be switched on — `FUNDING.yml` alone shows nothing) with
the author's PayPal.Me link. **macOS:** the release matrix builds an Apple Silicon
`dmg` and the updater bundle (`bundles: app,dmg` — `dmg` alone produces no `.app.tar.gz`),
renamed in the collect step to the versioned name the manifest keys `darwin-aarch64` on,
plus the daemon for the same target; CI's core and app jobs run on macOS. Untested on a
Mac with a radio; signing and notarization wait for an Apple Developer account. Since
2026-12-06 the app is ad-hoc signed (`tauri.conf.json`'s `bundle.macOS.signingIdentity`
`"-"`), so macOS offers *Open Anyway* in Privacy & Security; with no signature at all
(0.2.0-beta.193 and earlier) Gatekeeper on Apple Silicon called it damaged, found by a
RadioPost tester. `hardenedRuntime` is `false`: Tauri adds `--options runtime` to every
program it signs, which would block `aetherd`'s Core Audio input without the
`com.apple.security.device.audio-input` entitlement, and only notarization needs it
(`docs/user/install.md` has *Open Anyway*, and the `xattr` step for older builds).
`app/src-tauri/Info.plist`, which Tauri merges into the app's, gives
`NSMicrophoneUsageDescription`: macOS counts every sound card as a microphone and refuses audio
input to an app that gives no reason, and `aetherd` runs inside the app, so the reason is the
app's. The sim's pacing test now measures the
clock instead of trusting its sleeps: a loaded three-core mac runner stretched 350 ms of
sleeps past a second.

**CM108 keying and P6-7's Test session (2026-09-16 evening).** `[ptt] kind = "cm108"`
(`GpioPtt` in `ptt.rs`: the CM108 data sheet's five-byte HID output report through the
pure-Rust hidapi backends — no libudev; `--list-ports` and `devices.list` list the
interfaces; untested on hardware, though the author's machine shows a CM108B-class codec).
The panel keeps ten minutes of readings in `localStorage`. **P6-7 (b), (c), (d) are built:**
the engine (model first) has `pin_mode(mode, body_bytes)` and `LadderRung`s, `last_probe`,
`probing`, `all_acknowledged`, and re-encodes a frame stranded `max_combines` transmissions
at a mode the path cannot carry at the slowest mode down to the recommendation that fits
its body (`frames_reencoded`) — the "stranded frames" item ADR-0009 left open; `[operator]`
(grid, rig, power_w, antenna; live keys; Setup step 1) goes into every sidecar;
`core/aetherd/src/grid.rs` turns two locators into kilometres;
`core/aetherd/src/station/fieldtest.rs` is the Test session (`test.start/status/abort`,
the Session tab's button, `log` events named `test`, `status.test`): probe → call →
message → file → the mode ladder (a small-bodied burst pinned at each mode up to
`max_mode`, three failing rungs in a row stop it) → disconnect, recorded as `…_test` with
the report under `session.test`; `tools/field_ingest.py` folds a sidecar into
`field/LOG.md`, `field/paths.csv` and `field/ladders.csv`; `tools/bench_link.py --replay
<sidecar>` fits the AWGN-table penalty that explains the ladder (or the data frames) and
runs the engines on the recorded SNR trace. **Found by the ladder on the clean loopback:**
modes 12 and 13 (64-QAM) decode short at a reported 24–26 dB (2/3 and 0/3 of a rung) —
ADR-0008's open question made a number; the `fieldtest` unit test excuses those two rungs
and says so; P9-1's business. The two-daemon test runs a Test session over `[sim]`
(`max_mode = 5` keeps it to six rungs).

**The dial memories and the tooltip rule (2026-09-17):** `core/aetherd/src/memories.rs`
keeps the remembered dials (`frequencies.json` beside the configuration; the frequency
plan's proposals until edited; `frequencies.list`/`frequencies.set`), `Ptt::set_frequency_hz`
and `can_tune` tune a radio over CAT (`FA…;` / CI-V `05`, verified by reading back or by the
Icom's FB) or `rigctld` (`F`), `Station::tune_to` refuses it in a session or while keyed,
`frequency.set` is the method and the Session tab's Dial row (select, Tune, Add, Remove;
the select follows the radio's dial when it changes) is the panel. **Rule: every control
and indicator in the panel carries a `title` tooltip** — `index.html` has one on every
id'd element, reading card and table heading, `app.js` sets `.title` on what it builds;
a new one without a tooltip is not done (CONTRIBUTING §8, MAINTAINING rule 11). The
callsign note says an SSID or a `/` suffix is fine and a host program's MYCALL is
answered to; the 500 Hz option no longer names 30 m (2.3 kHz signals are used there too).

**Gateway and P2P dials (2026-11-29, the author's choice of six P2P dials).** The dial list's
proposals (`memories::defaults`) are two kinds, named for which: nine *gateway, automatic control*
dials inside the §97.221(b) segments (the old *Aether calling* ones) and six *P2P, attended* dials
outside every segment, inside the ARRL band plan's data area and clear of FT8, FT4, JS8, WSPR,
PSK31 and VarAC's published calling dials: 3.5825 (500 Hz only), 7.082, 14.090, 21.084, 28.110,
50.710 MHz. 30, 17 and 12 m have no room for one. A list from before gains them once through
`offered`, and an entry still named as an old proposal on its own dial takes the new name
(`NAMED_BEFORE`, in `tidy`, so a profile's list too). A test in `regulatory/tests.rs`
(`every_proposed_dial_carries_its_air_where_its_name_says`) holds every proposal to the rules; the
frequency plan §3,
the printable guide (`tools/make_frequency_guide.py` §4 and §6) and `screens.mjs` carry copies.
VarAC's own calling dials sit on the 17 m and 12 m gateway dials (18.107, 24.927): the segments
have no room apart from them.

**P9-1's tool (2026-09-16 evening):** `tools/channel_cable.py` runs the model's `HfChannel` in
real time between virtual audio cables (48 kHz audio ↔ 8 kHz complex baseband around
1500 Hz, a 0–3.4 kHz passband, the SNR against `--signal-dbfs` or `--auto-level`, noise on
whether or not anything is sent; `CableChannel` is the testable core, `sounddevice` the
streams — `uv sync --extra audio`). Four cables are needed (two per direction); the author's
machine has one VB-Cable, so the runs wait on the A+B and C+D packs. The protocol is
`bench/ab/README.md`; results go to `bench/ab/results.csv`, `tools/ab_summary.py` tabulates.
The Status tab's charts were redrawn that evening (channel-and-activity bars, the SNR chart
with its unit), the README has screenshots, and one bench run dropped after station B's
audio clock fell seven seconds behind the wall clock (`C:\Dev\AetherBench\sim\drop-2311`,
unexplained; the control server is per-client-threaded).

**The hole at the start of every burst (2026-09-19, ADR-0010, `field/TX-ONSET-FINDINGS.md`):**
two videos of the FTDX10's scope during *Set drive* bursts (the rig monitors its own
transmission through its receiver, so its AGC setting changes the picture) showed the
signal vanish for 85–375 ms about a quarter second after the audio started. It was a real
hole, and the modem's: the run loop is one thread, it kept only 250 ms queued at the sound
card, the card's callback played silence uncounted when the queue was empty, and the
receiver costs ~115 ms *per call* (the timed replay: 5–6× real time on 20 ms blocks and
1.15× on 100 ms blocks — `--block-ms` — with blocks of 300–370 ms when a frame decodes),
so a pass that decoded the candidate picked up just
before keying overran the queue. The truck's OTA-2 recordings have the same 70–90 ms
holes 250–290 ms into the base's bursts — the "choppy" audio. Now a whole burst is handed
to the card the moment it is rendered (the queue holds `max_key_s` + 2 s), the key is
released against the card's own clock (`AudioIo::played`; `Station::device_played`; a
harness that reports none releases on drain as before), starvation is counted and logged
(`audio: the sound card ran dry …`, `diagnostics.audio.starved_samples`), slow passes are
logged with their phase (`loop:`, `diagnostics.loop`), `[record] tx_audio = true` keeps
every transmission's exact audio under `tx/` with an envelope sidecar, `aetherd --replay`
prints the receiver's cost per block, and `tools/tx_envelope.py` gives the same envelope
numbers for any WAV. The waveform itself was measured clean (preamble at the data's power,
at level within 20 ms, no holes); Mercury renders whole bursts, keys, writes the buffer once
and holds the key by an absolute deadline — the shape adopted. Open: a preamble drawn to the
data's crest. **The receiver computes each bank row once** (2026-09-23, ADR-0010 §6): the
streaming receiver used to re-run the correlation bank over `block + 2·lookback` on every
20 ms block, repeating ~90 % of its work, and a mini PC at 50 % CPU fell 10–20× behind real
time mid-session — late ACKs, holes in its own bursts. Rows are now cached by absolute
position (`StreamingReceiver::rows`, `FrameDetector::bank_row`/`detect_with`) and the
unchanged peak-picker sees the same window, so acquisition is identical; the phantom-storm
session replays at 0.79× real time (was 10.4×), the idle listen at 0.18× (was 0.55×). The
residual cost is the 500 Hz floor detector's false alarms (OTA-2 item 2). **The mirror at the
burst's end** (2026-09-20, ADR-0010 §5): a captured block
is muted only up to where the card's clock says this station's transmission ended, not
whole — a slow pass had muted the start of the peer's reply with the tail, which CI saw as
the mode ladder losing the first frame of a burst at 25 dB — and the simulated channel now
delivers a card's latency late (`DEVICE_LATENCY_S`, in `audio.rs`), as the keying tail
assumes. **Where the card drains** (2026-09-26, ADR-0010 §7): the key came up once the card's
clock had moved, since the reading before `fill_card`, by what was handed over — but the burst
is rendered and the radio keyed after that reading while a real card plays silence and counts
it, so the key and the end of the deafness came early by the render and key time (passes of
255–366 ms on the `[sim]` bench; the simulated clock counts no silence, so it never showed).
`fill_card` now reports `AudioIo::drains_at` (`played() + queued()`) once it has handed over
(`Station::device_drains_at`: the first report after a handover counts, and until it comes the
key stays down, so a harness that reports the clock reports this too), and `set_playing`
follows `Station::handing_over`, not the key — a card run dry after the last of a burst is at
its end, not in a hole. A two-daemon test that fails in CI leaves its daemons' logs and
sidecars as the `two-daemons-<os>` artifact. WSL with a user-prefix ALSA
(`apt-get download libasound2-dev`, `dpkg-deb -x`, `PKG_CONFIG_PATH` at its `alsa.pc`) and `taskset -c 0` is how a Linux CI
timing failure is reproduced on the author's machine.

**Profiles (2026-09-19, ADR-0011):** `station.toml` stays what the daemon runs from; a
profile is its *portable projection* under a name — `core/aetherd/src/settings.rs` is the
settings registry (every leaf of `Config` enumerated from a template, plus a short table
of rules: scope portable/hardware/machine/secret, bounds, options, the *why*; `validate()`
runs the registry's bounds, so a range is written once, and `config.schema` serves it),
`profile.rs` is the file (`profiles/<name>.aetherprofile`, JSON, `profiles.json` names the
active one; envelope migrations of its own, the settings through `config::MIGRATIONS`),
the transactional per-key `apply` (unknown/ignored/invalid/missing-hardware reported, the
default kept for a bad value, the whole validated before anything is written, a missing
device left as named and *suggested* by description never chosen) and the `Store`;
`control/profiles.rs` the `profile.*` methods and the `profile` event (dirty = "loading
the active profile would change something", computed). The first start adopts the running
file as *Default*. **A new setting is in profiles unless it gets a rule**; an `Option`
field needs a line in `settings::TEMPLATE` or a test says so. The waterfall's controls
moved into `[panel.waterfall]` (live). The panel's Profile bar is at the top of Setup;
`PROFILES`/`wz-profile` in `app.js` are the older *interface presets*, not profiles.
Fixtures: `tests/data/profiles/`. To try it: the dry-run daemon on another port with a
scratch `station.toml` under `C:\Dev\AetherBench\`.

**The first 10-mile test (2026-09-23) and what it found.** The busy indicator sat on with
nothing on the air: the shape path judged a narrowband peak against the passband's own
median, which the band filter's skirt bins drag toward zero, so a station's own faint spur
(present with the antenna off, 42 dB "peaked" at −52 dBFS) latched it on any dial. The peak
is now weighed against the *learned floor* too (`SHAPE_PEAK_FLOOR_MARGIN_DB`, `busy.rs`): a
real signal's peak stands at or above the floor even under an AGC, a spur sits ~12 dB below
it. Measured on recordings: antenna-off and the 7076 kHz listen dropped from 100 % to
1–3 % shape-busy, FT8 stayed ~70 %. The operator could not tell when the stations
connected: the panel now has a session banner across every tab (`#session-banner`, big
type, green up / amber calling / red ended-with-reason) and a two-note chime on connect and
disconnect (Web Audio, unlocked by the first click; the *Chime* box on the Session tab,
kept in `localStorage`). Lesson: a fixed narrowband artefact is invisible on a waterfall
(it auto-scales it away) and inaudible over RDP; the antenna-off recording is the test.

**The weak-signal plan (2026-09-23/24, `docs/ROADMAP.md` "The weak-signal plan").** Started
from the author's VARA HF P2P experience (VARA starts slow and climbs). **P9-6** trustworthy
benches: the link bench's fading pipe (`aether_model/link/fading.py`, EESM β calibrated per
frame class, `bench/baselines/fading_pipe.csv`). **P9-7** holding the link (ADR-0012,
beta.50): starting lower bought nothing on the calibrated bench; the link timeout spans four
whole exchanges at the family in use, an unanswered burst steps the mode down two, and the
ACK waits for the frame its preamble announced. **P9-8 the tone floor** (ADR-0013): 16-FSK,
40 ms symbols, 25 Hz spacing, 400 Hz span, one tone at a time with continuous phase — a
constant envelope sent 5.5 dB above the OFDM average (equal peak) and detected by energy;
three eight-symbol Costas sync blocks (start, after 45 % of the data, end) name the kind and
RV; the OFDM codec chain ends in four Gray bits a tone. Kinds: `tone-control` (7 B, 3.2 s),
`tone-24` (36 bit/s) and `tone-36` (54 bit/s), 5.36 s — **rungs 0–1 of both ladders**: a
link-level "mode N" is now a rung (`AirInterface::ladder`, `Rung`), the wide OFDM modes sit
two rungs up, the narrow ladder skips OFDM modes 0–1 (ADR-0009's OFDM floor is gone). Gate
passed by 6.0/7.7/8.5/11.5 dB at 36 bit/s (AWGN/Good/Moderate/Poor); 2 300 Hz sessions now
complete down to −14 dB. Consequences: link protocol version 2 (a call of another version is
ignored, and said so), `max_mode` default 15, the configuration's **schema 2** (its first
migration: a wide station's `max_mode` +2; profiles go through it), sidecars
`aether-hf-session/2` (`field_ingest.sidecar_rung` maps `/1`), `PhyTiming.floor_margin_db`
(1 dB wide, `WIDE_FLOOR_MARGIN_DB`) and the "once" boundary rule (both removed by ADR-0093), the
ISS's ACK wait sized for
the burst it sent. Port: `aether-phy/src/tone.rs` (codec, detector, `ToneStream`),
`Received::{Ofdm, Tone}`, the streaming receiver keeps the longest tone frame and announces
arrivals as `PendingFrame { tone }` (trusted without the OFDM gate); beacons went at
`control_rung()` (they had been going out at rung 0; since ADR-0016 they go on the floor). A wide station hears a narrow station's
floor calls — the frames are the same — and ignored them by the bandwidth bits (since ADR-0026
it moves to 500 Hz and answers).
**P9-9 fast tones** (ADR-0014, beta.53; the author's "phase 4"): the floor's frame with its
data at 50 and 100 Bd (two or four data symbols a slot, 800/1 600 Hz, 2 300 Hz only) —
`tone50-51`, `tone50-75`, `tone100-105`, `tone100-153` (76–228 bit/s) are rungs 2–5 of a
twenty-rung wide ladder (OFDM mode *m* = rung *m* + 6; BPSK ⅕ at rung 6 is beaten on both
counts and kept only as the ordinary family's robust mode); `ToneKind.data_num`/`speed`,
25 Costas patterns (the seeded search carried on), one detector (`ToneDetector::for_kinds`: the
narrow air never looks for the fast kinds). Link protocol 3 (control byte 6: mode in five
bits, counter in three), configuration schema 3 (`fast_rungs`: a wide `max_mode` from 2 up
+4), `max_mode` 19, sidecars `aether-hf-session/3`. Two stream rules: a candidate is not
taken while an announced frame starts inside it with a first block ≥ its statistic (the early
reading after a station's own silence, with fast data under its end block, passed
confirmation), and a stronger first block inside an arrival, not at its block positions,
replaces it. The fading pipe fills an unmeasured rung from its own family's penalty.
Gate: 5.2/5.5 dB over BPSK ⅕ on Good/Moderate at a higher rate; sessions 2–3× faster from −6
to −2 dB on the fading classes, nothing slower; the 1 dB floor-boundary cap still paid on the
pipe (removed by ADR-0093 on the air's evidence). Owed:
tone floor and fast tones on the air (beta.52 and beta.53 do not connect: protocol 2 vs 3).
**P9-10 the 500 Hz middle kinds** (ADR-0015, beta.54; the author's "phase 4 at 500 Hz",
done before P9-5 on request): `tone4x100-51` and `tone4x100-75` (76 and 112 bit/s) are the
floor's frame with 440 data symbols on **four** tones 100 Hz apart (±50, ±150 Hz, the floor's
32-sample glide) — rungs 2–3 of a fifteen-rung narrow ladder (OFDM mode *m* at rung *m* + 2);
`ToneNumerology` `QUAD100`, `TONE_NARROW`, `ToneKind.data.tones` everywhere the data's tones
are counted (the port: `ToneKind::data_tones`/`data_bits`, `MiddleTones::{Fast, Quad}` in
place of `fast_tones`). Sync patterns 25–32 from the same seeded search, now batched
(`permuted` rows = successive `permutation` calls) and vectorised (the cross bound as a
triangle table): the first 25 in 0.45 s in CI, all 33 in the slow set. Link protocol 4,
configuration schema 4 (`narrow_middle_rungs`: a 500 Hz `max_mode` from 2 up +2; fixture
`0.2.0-beta.53-narrow.toml`), sidecars `aether-hf-session/4`. **Contradicted sync symbols**
(both airs): each air's detector now misses the other's middle kinds, and a strong one was
taken for a frame of another kind at a part-symbol offset (12–14 of 24 hits: the pattern
bound holds at whole offsets only); a sync symbol whose strongest tone is another, ≥ 12× the
noise and ≥ 4× that tone's median over the sync symbols (a steady carrier is not one),
contradicts the frame, and `confirmed` allows two — ghosts had 8–12, real frames ≤ 1. It
also refuses ADR-0014's early reading by itself. Cross-air *arrivals* remain (the stream
announces on clipped ratios). Gate: 4.2/6.9 dB over QPSK ⅓ on Good/Moderate; 500 Hz sessions
1.3–1.7× faster from −8 to 0 dB, nothing slower; no floor-boundary cap at 500 Hz (tried: it
costs the fading classes). Owed: the air at 500 Hz (beta.53 and beta.54 do not connect).
**P9-5 time diversity is paused** (2026-09-24, the author's decision): a nice-to-have, to be
built — if at all — as an experimental opt-in mode, off by default; the first look (a burst
interleaver: 10–40 % faster sessions in most fading regimes on the pipe, at the cost of the
burst becoming the unit a receiver decodes) is in the roadmap's P9-5 row. **Now: field testing
of the daemon as it is.**
**P9-11 calls, probes and beacons on the tone floor** (ADR-0016, beta.55; from the author's
question whether the start was still optimistic): a call's first try is on the floor and the
tries alternate (`_connect_floor`: even tries); probes and beacons go on the floor
(`robust_mode(true)`, public in the port) and a probe is answered in its own family
(`_peer_floor`); the ISS waits for an acknowledgement in the longer of its burst's family and
the one the IRS last heard (the IRS answers in the latter when it decoded none of the burst);
a caller or prober that hears a frame arriving (`on_preamble` while `Connecting`/probing)
moves its next try or deadline past it — a connected called station whose acceptance was lost
answers the caller's undecodable next try on the floor, and the try after that ran into it;
the sims now announce control frames' preambles too, as the daemon does. **The floor's SNR
reading is a lower bound** (`tools/bench_tone_snr.py`, `tone_snr_reading.csv`): the glide
between tones caps it at 17.5 dB on AWGN, the echo at 15.5/12/5 on Good/Moderate/Poor, so
`RateController.seed(snr, lower_bound)` (the family of the connect frame) re-seeds, upward
only and once, from the first clean ordinary burst reading more than `reseed_margin_db` (3 dB)
above it. Sims: `floor_reading_cap_db` / `with_floor_reading_cap`; `bench_link.py
--floor-cap` (`FLOOR_READING_CAP_DB`); `tools/bench_calls.py` (`--tree` runs a worktree's
model). Measured: probes answered down to −12 dB (none below −4 before), weak calls 20 → 11 s,
strong calls 3 → 11 s — a 2 kB session at +24 dB 8 → 21–23 s, the handshake's price; the
re-seed takes Poor +24 dB 36 → 23 s. The daemon tests that took a call's, beacon's or probe's
frame for OFDM measure the tone frame (RMS `tone::gain_db()` above, SNR > 15 on the wire, no
constellation) and check OFDM on the call's second try and the session's ACKs. Not taken:
answering a strong floor call in OFDM (asymmetric paths). No protocol change: beta.54 and
beta.55 interoperate. **Option on the roadmap (P9-12):** a spread-tone floor on the
2 300 Hz air — the floor's tones across the passband for frequency diversity, the constant
envelope kept — built only if the air shows the 400 Hz floor losing to selective fading.

**The ND1J tests and ADR-0017 (2026-09-25, beta.58).** Three Test sessions with ND1J
(ND1J in Senoia ↔ KK4ODA near Northlake Mall, Atlanta: 40 m and 80 m at 2 300 Hz, 80 m at 500 Hz) read as a ladder that would
not climb ("0 rungs"). The ladder step had never run — the order was probe → call →
message → file → ladder, and the transfers ate the budget — and the link *had* climbed
(2 300 Hz: rung 7 → 3, which failed → 2, 9/9; 500 Hz: rung 5, 6/6 → 7) before its own
transmitter pinned it to the tone floor: six 5.36 s tone frames are 32 s against the 30 s key
watchdog, and the cut frame counted as a failure (7, 6 and 6 watchdog trips in the three
sessions; since beta.52 — the sims had no key; sidecar `counters` are daemon-lifetime). ADR-0017, model first:
`LinkConfig.max_burst_s` / `_burst_capacity` (`TwoStationSim(key_limit_s)`, `with_key_limit`
in the port; a cut frame arrives undecodable); the daemon's `burst_limit_s(config, with_id)`
= `max_key_s` − lead − tail − 1 s, less the Morse ID only on bursts shaped within
`ID_LOOKAHEAD_S` (60 s) of it falling due (`refresh_burst_cap`), and an ID that would still
overrun waits for the next transmission. `abort()` drops the rest of the burst (flush,
`cut_short`) and puts a `Pause` before the DISC; every session's end is identified exactly
once (`IdentifierState`, `Outgoing::Identifier`); a stopping daemon aborts and waits up to
`WIND_DOWN` (12 s) for the DISC and ID (`wound_down`); the shell asks before closing when
`close::interruptions(status)` names something (`CloseRequested`, `close_confirmed`; its kill
timeout is 20 s); `status.probing`. The Test runs probe → connect → message → ladder → file →
disconnect, sizes the message from `heard_there_db`, and `status.test` carries the progress
the panel draws (`renderTestProgress`: step of six, a bar, the rung under test, the highest
passed, failures in a row, the link's rung; no countdown). Also new: the session history
(`sessions.rs`, `sessions.json`, `sessions.list {remote?}`/`sessions.clear`, `session`
events, the Stations tab's Sessions list and each row's **Sessions** button — the stations
heard stay one line per callsign), the Sent pane (`localStorage` `aether.sent`, 200), and the
uninstaller's questions (`app/src-tauri/windows/hooks.nsh` via `installerHooks`: settings and
caches → profiles, logs and history → recordings, each defaulting to keep; skipped for
`/UPDATE`, passive and silent; compile-checked against the Tauri template with the NSIS in
`%LOCALAPPDATA%\tauri\NSIS` and the generated `target/release/nsis/x64/installer.nsi` —
never run). Found on the way: a second top-level `function clock` in `app.js`, an ES module,
would have stopped the panel loading; `node --check` on a `.mjs` copy catches that, a `.js`
one does not. Open: author → ND1J measured about 0 dB (+5 the other way), and rung 3
(tone50-75) failed at about 0 dB on 80 m NVIS — the next runs with this build will say more.

**The Send box (beta.59, the author's design).** What the operator sends stays in the Send
box, above the line being typed — the time, the text in the accent colour, and … / ✓ / ✗ — and
the empty line waits with a blinking block cursor (`.composer` in `style.css`; `renderSent`,
`fitComposer`, `focusComposer` in `app.js`; `prefers-reduced-motion` stops the blink). The ✓
means the other station has all of the message, in order: `send {data, ref}` →
`Station::send_tracked` records where the message ends in the session's stream of link bytes
(`link_sent`, after compression) and `note_arrivals` compares it with `link_sent −
LinkEngine::tx_undelivered_bytes()` — the queue plus every frame from the lowest
unacknowledged one up, since a frame acknowledged past a hole still waits for it (model
first); the `sent` event and `status.sent` (`pending`, `recent`) carry the verdict, and a
session that ends first marks the rest undelivered with its reason. The typed line is taken
the moment it is sent and put back only if the send is refused — cleared after the reply, a
quick typist's next words were glued to the last message. beta.58's separate SENT box is gone.

**The regulatory gate (beta.60, ADR-0018, `docs/user/fcc-regulatory-controls.md`).** Nothing
is keyed without the policy's leave: `Station::gate` judges the head of the queue
(`transmission_of` → `Policy::authorize`), `playback()` spends the `Authorization` before
`ptt.key()`, and a Morse identifier appended inside a burst is judged as CW in `append_cw_id`.
The rules are data (`core/aetherd/data/regulatory/us-fcc-part97.json`, e-CFR as of
2026-09-23; `profile::KNOWN` lists profiles); what each rung occupies is measured
(`tools/make_occupancy.py` → `core/aetherd/data/occupancy.json`, both readings of §97.3(a)(8),
the wider decides — every Aether emission is over 500 Hz that way, so an automatic station is
confined to the §97.221(b) segments). `[regulatory]` is configuration schema 6 (profile, control
local/remote/automatic — never inferred —, license_class, sideband, edge_margin_hz, band_plan,
dial_hz for a radio that cannot report its dial, log_permitted); unset, nothing transmits. The
link is capped by `set_ceiling` (model first). A `[sim]` daemon is judged only if its file names
a profile — the bench pair in `C:\Dev\AetherBench\sim` now has local/extra/USB and a declared
dial. Control API: `status.regulatory`, `regulatory.check`, `regulatory.profile`, the
`regulatory` event, error code `regulatory`. MAINTAINING rule 13: a new way to key the radio goes
through the gate and gets a test.

**The panel's redesign (beta.60).** `style.css` opens with the design system (type scale, spacing,
radii, 30/24 px control heights, card padding; `.card`/`.card-head`, `.badge` with
`data-verdict`, `.chip`, `.live`, `details.hint`, `.disclosure`). The constellation, spectrum and
waterfall are one card built by `app/ui/scopes.js` (markup, drawing, waterfall controls) and used
by the Diagnostics tab and by `signal.html`/`signal.js`, the undocked window: under the shell the
panel asks through events (`panel-signal` undock/dock/state → `signal-window {open}`;
`app/src-tauri/src/signal.rs`), in a browser it is a named pop-up that announces itself on the
`aether-signal` BroadcastChannel. The panel's capability grants events and window sizing only,
never commands. Help / About reads the updater's view (`panel-update` view/check → `update`,
`View.checked`) and its Check for Updates runs the Help menu's own check. Speed is the Status
tab's first chart (`aether.chart`, written only on a click; the old `aether.statuschart` is
dropped). Keying and drive is a folding card under the call row with its numbers and buttons in
its head. The log is one entry a row with tags and filters (`log(message, level, tag)`). CI's
"panel parses" step checks every `app/ui/*.js` as a module. The rules UI: the header's verdict
badge and its reasoning panel (`reg-detail`), the Session tab's chip and *Dial is at* row, the
Setup-needed banner, Setup step 1's rules fields, and the Diagnostics tab's Rules card.
**The Session tab (redesigned 2026-09-25):** five boxed areas, each titled inside its box in the
`.card-title` style — the dial (`#op-card`: readout, LEGAL chip, the dial list's `.tool-row`, the
add-dial and *Dial is at* inset rows), the call (`#call-card`: callsign, two `.btn-group`s,
Chime, probe/test results and progress), keying and drive, the conversation (`.workspace`: two
`.pane`s with head and foot strips — it takes the window's spare height through
`main:has(> #panel-session:not([hidden]))`, and stacks under 900 px), and the recording. Help is a
small `?` (`details.help-pop`, a popover closed by an outside click or Escape: `wireHelpNotes`);
utility buttons are `button.quiet`. `#dial-reading` is kept for the script and not shown (the
readout says it). Headless Chrome over the DevTools protocol (a Node script) is how the panel was
screenshotted at chosen sizes when the browser pane was hidden.
**The other tabs, the same way (2026-09-25, after beta.66):** every tab is boxes titled inside
(`.card-title`), explanations behind `details.help-pop`, and the tab's one main thing given the
window's spare height (`.panel.fills` on Status, Session, Stations and Log). Status: the Link
and Channel readings as `.tiles` in two cards on the left, the History card (Speed/SNR tabs in
its head, both charts) on the right growing — the charts are drawn at `chartHeight(id)`, the
canvas's own height, and redrawn on resize — and Counters below; Compact hides all but the
link tiles. Stations and Diagnostics' frames are `.table-pane`s (a `.pane` with a head strip,
the table scrolling under a sticky header); Stations has All/Beacons/Worked filters and a
Beacons column. Setup: each step a card with a numbered circle (`.step-num`, green when
done), a step index (`.stepper`, `.step-link`, kept by `markStep`), the save as a sticky bar,
the running configuration and mode table folded (`details.fold-card`). Log: one pane, filters
(Beacons added) and tools in its head, tags coloured by kind. Help: About across the top, then
two columns including a Beacons card.

**ND1J's beacon and Morse questions (same day).** Beacons: a beacon going on the air is a
`beacon` log event `sent` (`is_beacon` at render), one heard is `heard <call> at <x> dB`; the
heard list counts `beacons` and `last_beacon_ms` per station (serde defaults: older files
read); `beacons_sent` is a counter; `beacon.every {minutes}` (`station/beacons.rs`) repeats one
every 10–240 min — idle station and clear channel whatever `wait_for_clear` says, skipped after
`BEACON_WINDOW_S` without catching up, runtime only (a restart stops it), refused under
automatic control (§97.203(d)) and on answer-only; `status.beacon`; the Session tab's Repeat
list beside Beacon and the line under the buttons. Morse ID: his ID measured exactly 20 wpm —
the US profile's cap on an automatic identifier (§97.119(b)(1)), applied silently; now
`identifier_wpm`/`note_identifier_speed` (said at start and on change), `status.identifier`,
Setup's note beside the speed, and `radio.cw_id*` are live keys.

**The KISS port (ADR-0019, `docs/user/kiss.md`, `host-interfaces.md` §8).** Programs set up for
VARA HF's KISS port work unchanged: `core/aetherd/src/kiss/` — `framing.rs` (FEND/FESC, partial
and joined reads, 2 048-byte limit, malformed frames counted), `dialect.rs` (the type byte as
VARA reads it: 0 AX.25, 1 AX.25 with eight-byte addresses — VarAC —, 2 data; TXDELAY and P are
told from types 1 and 2 by carrying exactly one byte; P/SLOTTIME set the client's access,
TXDELAY/TXTAIL/FULLDUPLEX/SETHARDWARE/RETURN are ignored; ACKMODE `0x0C` honoured; port ≠ 0
refused), `server.rs` (a control-API client like the host adapter: `datagram.send`, the
`datagram`/`datagram-sent` events; several clients; `queue_full` → stop reading the socket,
retry every 250 ms; ACKMODE acks from `datagram-sent`). `HostFlags` (attached, `CHAT ON`,
`IGNOREKISSDCD ON`) are shared with the host server: a host without `CHAT ON` holds KISS frames
back — VARA's Winlink priority. On the air a frame is a **datagram** (model first:
`aether_model/link/datagram.py`, `DataKind.DATAGRAM = 6`; seq = index|last nibbles, session =
datagram number 1–255; body = sender's callsign + type + frame; ≤ 16 fragments; reassembly
120 s, keep 8); `OUTSIDE_SESSIONS` kinds are never session data (the engine's `_accept`, both
suites). `station/datagrams.rs` queues 16, feeds one only when the queue is empty and the
engine idle, applies the client's DCD and p-persistence (not the generic busy hold), bursts
within `burst_limit_s`, judged by the gate as *originated*. `[kiss]` is live (`sync_kiss`
restarts it in place — since 2026-11-19 only for a new `bind` or `enabled`, the rest retunes in
place, `KissServer::retune`; a port that would not bind is retried every 10 s): `enabled` (false),
`bind` (`127.0.0.1:8100`; `Scope::Machine`, never in a profile), `rung` (1, tone-36: both
bandwidths hear it), `wait_for_clear`,
`max_clients` (4), `trace` (never contents). Panel: Setup step 5 *KISS programs*, the header's
`apps-chip`, the Diagnostics *KISS* reading, "KISS frame" among the stations heard.
Configuration **schema 7** (`kiss_port`, a step that changes nothing): beta.60 cannot read a file
with `[kiss]` (every table refuses unknown keys), and the bump is what sends it — and the shell's
restore — to `station.toml.bak-v6`; adding a key is a new shape going back.
`tools/kiss_test_client.py` (stdlib) drives any KISS port by hand; the bench pair's KISS ports are
8110/8111. `two_daemons.rs` carries a frame from one daemon's KISS port to the other's client.

**What a failure says (ADR-0020, from ND1J's Test on 7.082 MHz at 500 Hz, 2026-09-25).** The link
ran at a quarter of the path (73/86 bit/s against ~350 from `bench_link --replay`); the
receiver's rate controller had learned from junk. Now, in `_send_ack`/`send_ack` (model first):
a burst's SNR is that of the frames that decoded or that the PHY trusts (`SoftFrame::trusted`,
default true; the daemon's `trusted_measurement` is the rule `reported_cfo` used — a noise
trigger read -11 dB and took the recommendation from rung 4 to 1); a failure counts when the
frame is trusted and at RV 0 or 3 (`SELF_DECODABLE_RVS`) or was combined (`combined`) — a lone
RV 1/2 retransmission decodes 6-10 % against 75 % at RV 0, and is how the copy of a frame the
receiver already has arrives after a lost ACK; a failed burst whose every frame is faster than
any rung the station has asked for in the session (`_asked`/`asked`) feeds only its SNR
(`observe_snr`) — the Test's pinned ladder had held the margin at 12 dB for the file. Judging
against the last recommendation, or the burst's most common rung, broke
`test_transfer_survives_a_slow_snr_ramp` (retransmissions keep their first rung). Bench-neutral
(the pipe's frames are real and decode at any RV — a fidelity gap); the day's bursts replayed
open loop keep the margin at 2-6 dB and rungs 7-10. Not built: a trial climb off the tone rungs
(no evidence yet). Tools: `aetherd --replay` decodes frame by frame, so RV 1/2 "failed" there is
normal; the *other* side's recording decodes this station's ACKs, which carry the recommended
rung — how a receiver's rate decisions are read after the fact.

**Heard there, both ways (ADR-0021).** Every control frame other than an acknowledgement
carries the SNR of the last frame of the session its sender decoded from the other station
(`_heard_peer_db`), and a receiver takes it as `peer_snr_db`; the session's report still goes
at its end, and the one it ended with is kept as `ended_peer_snr_db`, which the daemon's history
takes first — so a station that was called and only received learns from the caller's
disconnect how it was heard. The panel's history says "none sent" / "not said" in words where a
direction had no traffic. Setup step 2's Interface list fills the fields in only when picked,
shows Manual unless the fields are exactly an interface's, and never overrides them on Save.

**The end of a session waits out the identifier (ADR-0022, ND1J chat, 2026-09-25).** KK4ODA-1's
DISC retries went out over ND1J's DISC_ACK and Morse identifier: his `wait_for_clear` held the
answer 2 s (the session had ended, so `channel_clear` no longer passed it, and the DISC it
answered had marked the channel busy), and a false detection of the identifier as data armed an
ACK, which for a leaving station is another DISC. Now (engine, model first) a disconnecting ISS
takes no data frames and a heard preamble moves the DISC retry past the frame; (daemon,
`held_for_busy`) a DISC_ACK is a response, never held by `wait_for_clear`, and the end of a
session waits out the other station's identifier up to `OTHER_ID_WAIT_MAX_S` — a DISC or
DISC_ACK for non-frame busy (the answer after listening `ANSWER_LISTEN_S`), the closing
identifier for any; `append_cw_id` moves the engine's timers by the identifier plus the busy
hangover. Open: the ten-minute identifier mid-session (needs a frame field). The author's
station has `cw_id = false`; ND1J identifies and waits for clear — a recording's sidecar
`session.wait_for_clear` says which.

**6 m, leaving, handing over, and unsaved Setup (2026-09-25 night, the author's four items).**
*6 m*: the US profile has the band (50–54 MHz), its data segment 50.1–54.0 (§97.305(c)(4)),
Technician-and-up privileges (§97.301(a)), all of it an automatic-control segment (§97.221(b)),
1.5 kW (§97.313(b)), and the band plan's non-voice area 50.6–50.8 with avoids (beacon sub-band,
50.62 packet calling, 50.8–51.0 radio control); a data segment may carry its own
`max_bandwidth_hz`/`bandwidth_rule` (6 m: 2.8 kHz under §97.307(f)(2), (5)), used by
`judge_data`, `safe_dials` and `Segment::data_limit`. The dial list proposes 50.690 MHz; a list
written before carries no `offered` field and gains the 6 m proposal once (`OFFERED_BEFORE_6M`),
and one the operator removes stays removed. Every 6 m value was read from the e-CFR text; the
beacon rule is §97.203(**d**) (it had been cited as (g)). *ADR-0023* (model first, both suites):
a receiving station's Disconnect sends the DISC between bursts (it waited for a next burst that
on the KE4QCM path never came — five sessions ended with Abort); the TURN's wait covers the
longest first frame (the floor's) and moves past a frame heard arriving — a one-frame OFDM wait
repeated the TURN over a 5.4 s tone-floor answer until both stations held the turn; a called
sender that hears a poll yields and asks for the turn back, the caller keeps it; WANT_TX counts
frames in flight. Simulators: `unheard` / `with_unheard` (a frame never detected). Daemon:
`status.closing`. Panel: Disconnect reads *Stop calling* while calling and aborts; `#closing-note`.
*Unsaved Setup*: a baseline of `formChanges()` (less the transmit level) is taken when
`loadConfig` fills the form and re-settled by the late lists until the operator edits; any
difference marks the Setup tab (dot), the step and its index link (amber), the save bar (names,
Discard) and every other tab (`#unsaved-banner`, Review / Discard).

**The documentation review (2026-09-26, after beta.68).** README, the user guides, the three
specs, the roadmap, the contribution and maintenance guides, the templates and the core/app
READMEs brought up to date; the spec audits found no wire change, only prose that had fallen
behind (protocol version 4, the connect body's rung, the tone SNR ceilings, RV 3 decodes alone,
re-encoding, one family per burst, the key-time cap). `tools/make_frequency_guide.py` (the
printable Region 2 guide, `uv run --with reportlab`) carries its own copy of the frequency
plan's tables: edit both. Every Aether signal measures over 500 Hz by the wider reading, so
`answer_only` is no §97.221(c) allowance — an automatic station keeps to the (b) segments at
either bandwidth, and the docs and the example file now say so. Found on the way: three Rust
string literals whose `\` line continuation had been lost to a shell heredoc (the Morse-speed
note, the busy transition's log line, a test message) — **write edit scripts to files, never
through a heredoc, when they contain backslashes**. The same day the 21 on-air sessions
since 2026-09-17 with W4TGA, KE4QCM and ND1J went into `field/LOG.md` (`field_ingest.py`, one
note per path naming the ADR that analysed it) with the author's classes: W4TGA 40 m Good;
ND1J's Tests 40 m/2300 Good, 80 m/2300 Poor, 80 m/500 Moderate; ND1J 40 m/500 Moderate; both
KE4QCM paths Moderate. Recording names are UTC. Sessions with no frames are left out.

**Aether as a drop-in for VARA HF (2026-09-26, beta.69; the author's direction).** The
author's first VarAC tests (VarAC's *Log VARA commands* file, `C:\VarAC Cluster\` on his
machine) and a review against VARA's published TNC commands. Three parallel sessions fixed:
the host adapter says `DISCONNECTED` for every call it placed that ends without a session, and
`DISCONNECT` while calling stops the call (the daemon now publishes what a request set in
motion before its reply); answer-only refusals are `refused`, a rules-refused Test is
`regulatory`; `datagram.send` refuses an empty frame; the diagnostic bundle carries the
daemon's status; a repeated connect acceptance carries its request's SNR, and a request heard
again no longer re-arms a stray ACK (model first; ADR-0018 §2.7 reworded: the ceiling caps what
a station follows, not what it recommends); the passband monitor samples only a whole window
of quiet (`BusyDetector::attack_s`), so a tone frame's start is no longer taken for a ~650 Hz
receive filter. Then: a heard beacon reaches the host as `CQFRAME <name> <bandwidth>`;
`BW2750` is OK on a 2300 Hz station; `LINK REGISTERED` after `CONNECTED`; `MISSING SOUNDCARD`
to a host attaching to a daemon whose card would not open. **ADR-0024:** VarAC's CQs and
beacons are `CQFRAME KK4ODA-9 500` (the suffix is VarAC's); `beacon {callsign?}` sends the name
when one of the station's callsigns is its base (`BEACON_NOT_OURS` otherwise, and the adapter
falls back to the plain beacon), the BEACON body gains a capability byte with the sender's
bandwidth (additive: `unpack_callsign` reads seven bytes), the `frame` event of a beacon carries
`bandwidth_hz`, and no beacon goes under automatic control at all
(`BEACON_UNDER_AUTOMATIC_CONTROL`). **ADR-0025, the host program can own the radio** — the
author chose VARA's model over Aether serving the radio on a Hamlib port: `[ptt] kind = "host"`
(`lead_ms`, 150, 50–1000; `ptt::HostKeyed`; `key_lead_s` from it), keying is the host
interface's `PTT ON`/`PTT OFF` (VarAC: RIG tab PTT and Frequency Control on CAT), the panel's
Setup step 2 choice *host program* sets the rules to None (the author's option 1: Aether can
read no dial; the daemon does not force it), a host-keyed station with no host attached refuses
the panel's and KISS programs' transmissions (`NO_HOST_TO_KEY`), and the Session tab hides the
dial list and the declared dial (`hostOwnsTheDial`). Keying and rules are profile settings, so
"Standalone" and "VarAC" profiles switch the two. Configuration **schema 8** (`host_keying`, a
no-op step; fixture `0.2.0-beta.68-cat.toml`; `SCHEMA_HISTORY` gains beta.69 — the shell's test
compares the package version, so the schema line ships in the release push). The shell runs one
instance (`tauri-plugin-single-instance`: a host program launching `aether-hf.exe` while it
runs brings up the window). `docs/user/host-programs.md` is the setup guide for both ways.
Winlink Express keys the radio on the modem's `PTT ON` only when its Radio Setup names a PTT
port; set to radio *Manual*, COM port *None* (the author's mobile, 2026-10-24) it leaves keying
to the modem, so it runs with Aether owning the radio — one keyer, never both.

**Tier 2 of the drop-in (2026-09-26, after beta.69; the author: "pursue all the items that do not
need my intervention").** VARA's published command list (EA5HVK, *VARA Protocol Native TNC
Commands*, 13 Feb 2022; its text in `docs/spec/host-interfaces.md` §1 by reference) settled what
the adapter had guessed: `BW<n>` sets the modem's mode, `LISTEN OFF` is the default and turns
answering off, `CHAT ON` includes `LISTEN ON`; `CLEANTXBUFFER`, `DRIVELEVEL` and `CWID` are not in
it, and its callsign grammar (3–7 characters, then `-1`…`-15`, `-T` or `-R`) excludes VarAC's
`KK4ODA-1-T` too. **ADR-0026:** the engine moves between airs between sessions
(`LinkEngine.set_air`, and `set_max_mode` — a live `max_mode` had never reached the engine; model
first); `station/bandwidth.rs` rebuilds the receiver, modems, band filters, busy detector,
occupancy and engine while idle (`move_to`; `rx_origin` keeps frame times in the station's
clock); a host's `BW500`/`BW2300`/`BW2750` is `bandwidth.set` (OK once moved, WRONG when busy
unless already satisfied; held while the host is attached); a 2300 Hz station answers a 500 Hz
connect request to it at 500 Hz (`narrower_call`, before the engine sees it) and goes back after
`RETURN_QUIET_S` (20 s) of quiet — never the other way; `[radio] bandwidth` is live;
`status.bandwidth`, `status.answering`, the `bandwidth` event (the adapter refetches
`capabilities` on it), the panel's `#bw-chip`; recordings carry an `air` event and
`replay_expecting` rebuilds the receiver there. `station/host.rs`: while a host is attached the
station answers calls and probes only after `LISTEN ON`/`CQ`/`CHAT ON` (`HostFlags.listening`,
`HostPresence`, `calls_unanswered`). The end-to-end test is `two_daemons.rs`'s
`a_host_moves_its_station_to_500_hz_and_a_wide_station_answers_the_call`. **ADR-0027**
(measured on `tools/bench_chat.py`, model first): under the host's `CHAT ON`
(`HostPresence.chat` → `LinkEngine::set_chat`) an IRS with a line to send asks for the turn
with an unasked ACK carrying WANT_TX once the channel is quiet (`reaction_s`, the `Request`
timer, `stated_want`), an idle chat ISS takes it and hands over, and holds its keepalive past
a frame heard arriving; −36 % median latency a line, no more drops. `TwoStationSim::send_at`
types a line at a moment. The panel's own Send box does not turn it on (the author's call).
**ADR-0029** (ADR-0027 §7(2), model first): a station holding the turn answers a TURN heard
again (`_answer_turn`); the TURN's sender keeps offering, up to `max_retries`, while the last
frame it heard since its first TURN was one it could not read, and otherwise takes the turn back
after `turn_retries` as before (`_turn_unread`, `_turn_offers`) — offering on silence too timed
a climbed link out in a fade that carries no data (ADR-0023's case; a test says so); an IRS that
reads an ACK withdraws the ACK its preamble armed. Chat bench drop run: on ADR-0027's engine the
handover candidates' drops 72 → 17, 66 → 18 of 1 800; with ADR-0030 "no response" 10 → 2
(`bench/baselines/turn_offer.csv`, ablations included); latency unchanged. No config key and no schema bump:
**a new config key has to ship with a release** (the shell's `SCHEMA_HISTORY` test ties the
schema to the package version), so work that adds one waits on a branch for the release.

**ND1J's five sessions and what they found (2026-09-26 evening).** The Test run ended because
VarAC, attached with the host program keying the radio, had been told `CONNECTED` for the
panel's Test and its idle timer disconnected it; the other four failed on the drive — the
Default profile's `tx_level` 0.025 against the VarAC profile's 0.158, 16 dB apart and shown
nowhere in Setup. Now the host adapter reports only the program's own sessions (a call it
placed, or a call answered while it listens): a session the panel started gets no
`CONNECTED`, none of its payload, no `BUFFER`, and the program's `DISCONNECT`/`ABORT` end only
its own session or call — what it writes on the data port waits for one
(`a_session_the_panel_started_is_not_the_programs`); it still keys the radio for the panel's
session. Setup step 2 shows the transmit level (`#setup-tx-level`, a button to Keying and
drive), and a profile switch says what it changed with values (`profileChanges`: level in dB,
keying, bandwidth, devices, callsign, rules). **A profile switch took 8–16 s**: `profile.load`,
`save`, `import`, `devices.list`, `diagnostics` and every start listed the audio devices on the
run loop, and cpal 0.15's WASAPI `supported_*_configs` tries ~65 rate-and-format pairs a device
through the audio engine (0.1–11 s a device) — the modem stood still ("the modem is behind"),
and the panel's 10 s call timeout fired while the switch went on. Now Windows reports the
default format's rate, the only one shared mode runs at (`audio::rates`); the daemon lists on
a thread of its own at start and at each `devices.list` (`devices.rs`: `DeviceList`;
`DaemonState::inventory` waits only for the first listing, `FIRST_WAIT`), a listing that
differs from what the clients were given is a `devices` event the panel refills from, keeping
what is chosen (`fillDevices`; the lists' handlers are wired once, `wireDevices`), and the
first-start adoption lists only when it will adopt (`Store::will_adopt`). Measured on the
author's machine under load (`C:\Dev\AetherBench\profile-switch\time_switch.py`): a switch
8.4–9.4 s → 0.03 s, `devices.list` 8.9 → 0.08 s, the start 19.6–23 → 1.2 s (the old code's
listing took 2.9 s on a quiet machine, 16.6 s in the morning's measurement); the old and new
listings are identical, twelve devices at the same rates. The host adapter's BUSY reads ON for
the whole of a session the panel started, so a program waiting for a clear channel waits for its
end.

**FLRig keying and beta.70 (2026-09-26 night).** `[ptt] kind = "flrig"` (`address`,
`127.0.0.1:12345`) keys the radio and reads and sets the dial through FLRig's XML-RPC server with
its published methods (`rig.set_ptt`, `rig.get_vfo`, `rig.set_vfo`; `FlrigPtt` in `ptt.rs`):
FLRig holds the CAT port and serves several programs, so a host program tunes through it while
Aether keys there and the rules check keeps reading the dial — the FLRig counterpart of sharing the
radio through `rigctld` (`docs/user/host-programs.md`). Configuration **schema 9** (`flrig_keying`,
a step that changes nothing; fixture `0.2.0-beta.69-host.toml`), with the shell's `SCHEMA_HISTORY`
line `("0.2.0-beta.70", 9)`. beta.70 carries it with the evening's fixes (the host told only of its
own sessions, the devices listed off the run loop, the transmit level in Setup), the sim clock,
ADR-0028…0033 and ADR-0010 §7 (the key comes up where the sound card drains, not early by the
time the burst took to render and key — the cloud session's fix).

**ADR-0034 (after beta.70; model first, no wire change).** The chat bench's trial 184: a station
answers any frame whose preamble it hears, in the family it last read the sender in, so after a
floor poll every ordinary POLL and TURN was "answered" on the floor unread, the sender took that
for an answer, and the other station read nothing for 45 s. The sender already has the evidence —
any acknowledgement after a TURN (a TURN read is answered with a burst or a poll), or a floor
acknowledgement to an ordinary poll (929 on the drop run, none read) — and now sends the frame again
a turnaround later, on the floor; POLLs and TURNs stay there until a poll is answered in its own
family or the turn changes hands. Data rungs are untouched. Chat drop run 7 → 5 (all five the
−12 dB Good slow fade), lines lost 61 → 35, keyed time +1.4–2.1 % at 0 dB, `bench_link` identical.
Rejected: treating it as ADR-0032's silence (lost 40/40 fades), the receiver recommending the floor
(+11 % keyed), the answer's family alone (lost trial 120). A "not read" flag in the acknowledgement
is the complete answer, for the same-family case too, but needs a protocol bump: look for that
case in field recordings (an asymmetric path like ND1J's 0/+5 dB) before deciding. ADR-0030's
`a_poll_is_not_repeated_over_its_answer_arriving` now expects the sender's polls to alternate
ordinary and floor — its precondition, made exact; its assertions unchanged.

**ADR-0035, the bandwidth trap (after beta.70; model first, no wire change).** KK4ODA's log for
2026-09-27 01:08–06:36Z: KK4ODA-1 at 500 Hz and WC4Y at 2300 Hz ignored each other's 9 probes and
5 calls "in another bandwidth" for five hours, and KK4ODA's 3 probes went unanswered. A probe is
now answered across bandwidths (PROBE/PROBE_ACK are tone-floor frames, the same on both airs; the
answer always goes on the floor), `ProbeResult.bandwidth_hz` comes from the answer's capability
byte, and the `probe`/`probed`/ignored-call events end `— runs 2300 Hz, this station 500 Hz`. The
daemon learns every station's bandwidth from any frame that states one (beacon, call, answer,
probe, probe answer: `FrameReport.bandwidth_hz`; `learn_bandwidth`, seeded at start from
`heard.json`'s new `bandwidth_hz`, serde default, no schema bump), and a 2300 Hz station calling
one known to run 500 Hz moves there first (`move_for_call`, `Why::Calling`,
`status.bandwidth.callee`, back after `RETURN_QUIET_S`); a callsign not heard itself is known
through its other names (`base_callsign`: SSID, `-T` and `/P` off) when they all agree. A wider call or probe to a narrower
station is a `Mismatch` (`note_mismatch`: once a minute per station and kind;
`status.bandwidth.mismatch`, the `mismatch` event and log line), shown as the panel's
`#mismatch-banner` on every tab with *Setup step 4* and *Dismiss* (`aether.mismatchDismissed`);
the Stations list has an *Hz* column (`td.bw-other`, amber, when not this station's). Tests:
`…probe_across_bandwidths…` in both suites, `a_wide_station_probes_a_narrow_one_and_calls_it_at_500_hz`,
`two_daemons.rs` `a_narrow_and_a_wide_daemon_probe_each_other_and_connect` (its probe helper waits
for `counters.probe_replies`: the heard list already knows a prober from its own probe).

**The dial list tunes on a pick (2026-09-27, ND1J: "you have to click TUNE to change freqs,
which no other digital software requires").** The Session tab's `#memory` select calls
`frequency.set` half a second after the last change (`pickDial`, `DIAL_PICK_DELAY_MS`: arrowing
through a closed select changes it at every step on Windows), snaps back to the radio's dial on a
refusal, and is held (`updateDialList`, `dialHeld`) while a session, call, probe, Test or
transmission is under way; `Station::tune_to` refuses the same (`movable()`). The Tune button is
gone, and the antenna tuner's tone is *Tuner tone*. A radio that cannot be tuned keeps a plain
list. The Stations list's *First heard* is a short stamp (time today, "Sep 26" otherwise; the full
one in the tooltip) and its cells have 10 px sides, so its twelve columns fit 1280 px.

**ND1J's log of 2026-09-29 (beta.71).** The log asked for (why his station answered nobody on
the 27th) was gone: the shell overwrote `aetherd.log` at each start and kept one
`aetherd.prev.log`. What it showed instead: two beacons pressed on a busy channel sat queued,
unsaid, and the dial list then refused to move him off it — "the station is transmitting",
which it was not (beta.71's `tune_to` used `movable()`). Now `tune_to` refuses only for a
transmission on the air, a session, call, probe or Test, or a queued item that belongs to the
dial (`holds_the_dial`: an answer, the identifier, a tuner tone, drive bursts, a keying test); a
beacon or datagram waiting for a clear channel goes on the new dial. A second beacon while one
waits is refused (`BEACON_ALREADY_WAITING`, `not_idle`), `status.beacon` has `waiting` and
`waiting_for_clear`, and the Session tab's beacon line says so. The shell keeps every run's log
as `logs/aetherd-<UTC start>.log` beside the configuration for 30 days (`app/src-tauri/src/logs.rs`:
`KEEP_DAYS`, at least `KEEP_AT_LEAST` 10, at most `KEEP_AT_MOST` 500; ten runs alone lost the
evening of WC4Y's 2026-10-05 sessions to beta updates), `aetherd.prev.log` as before. The shell builds and tests in the cloud container after
`apt-get install libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev
libxdo-dev` and `python tools/stage_daemon.py --no-build`.

**Files from the other side (2026-10-05, after KE4QCM's failed contacts and beta.72).** Five
calls from KE4QCM on 3.590 MHz at 500 Hz: his calls decoded here at 1–6.5 dB, this station's
acceptances mostly did not reach him (he called again after being accepted; a probe went
unanswered; no "heard there" in any session), and in the last his data read as rung 14 at
−3 dB — unexplained from this side. Asking for his files meant a PowerShell line in an email,
so: `share.prepare {hours, remote?, audio?}` (`core/aetherd/src/share.rs`: `gather`, a
hand-written zip per PKWARE APPNOTE §4 — stored `.wav`, deflated text, `flate2` for the deflate
and CRC; `shared/` beside the configuration, newest five kept; the diagnostic bundle and a
README inside; audio refused during a session), and the Log tab's **Send files…** form
(`#share-form`: *Send my files* writes the zip, reveals it and opens a `mailto:`; *Ask a station
for its files* writes a request whose link `http://127.0.0.1:8515/#share?to=…&station=…&hours=…`
opens the other panel's form filled in — `shareFromLink`; remembered addresses
`aether.shareTo`/`aether.myEmail`), and an **Ask for files** button on each session row. Also:
clippy 1.99 (2026-09-28) added `assert_is_empty`, and CI's stable lint failed on 63 test
assertions — each now prints what it found; the shell's kept logs are named from their own
first line (Windows file-system tunnelling had dated every copy 2026-09-14).

**The answer gap (ADR-0036, beta.75, 2026-10-05).** VARA connects KE4QCM and WC4Y to this
station at 35–50 W; Aether's acceptances did not reach KE4QCM, whose SignaLink holds its key for
its DLY time after the audio stops — Aether keys at the decode of a call (acceptances, probe
answers) or 0.25 s after a frame (ACKs), into that hold. `[radio] answer_gap_ms` (0–2000,
default 0, live; Setup step 4 *Answer gap*) holds anything that radiates until the gap after the
end of the last frame heard (`heard_end`, `held_for_busy`, `deferred_for_gap`); the other
station's waits hold for a frame heard arriving, so a late answer is still taken. Configuration
schema 10 (`answer_gap`, a no-op step; fixture `0.2.0-beta.74-flrig.toml`). Rejected the same
day: ignoring OFDM detections within 4 % of the threshold (the model puts real −8 dB frames
there). The drive was ruled out: ALC just moving, the tone floor at 75 W on PO; an OFDM burst
reads ~30 W on an averaging meter at the same drive.

**The turnaround, measured (ADR-0037, beta.76).** A 147 s video of the rig during one of the
author's Winlink sessions (FTDX10 AGC AUTO), timed by the speaker's mute: the FTDX10's scope
shows a passband-shaped noise hump 85–170 ms after every unkey for 40–80 ms, early and late; the
speaker (receive audio) shows none, and Aether's 53 releases in the WC4Y recordings come back in
50 ms and flat within ±1 dB — the flash is the scope's, not the audio's. No recovery window.
Fixed: `BusyDetector::skip` kept the attack votes and shape window from before the station keyed
(busy on stale votes after a release).
Recorded now: `tx_end`, `rx_trace` (3 s after a release, every 50 ms), `preamble`, frames'
`start_s`/`end_s`, releases on the watchdog and abandon (`forced_release`);
`tools/turnaround_plot.py` (sidecar or `--detect` for any recording of the radio). Next: does a
frame with its first 0.1–0.3 s lost still decode (KE4QCM's SignaLink works with other modems).

**ND1J's two sessions (ADR-0038, beta.77).** 3.590 MHz, 500 Hz, ND1J calling: session 1 faded
+10 → −1 dB under his idle polls and his next frames went at rung 12 for 100 s; session 2 he heard
this station at −3 to −5 dB and lost its short acknowledgements. Kept: a frame the peer measured
further under its rung than `max_combines` copies make up (10·log10 + 1 dB) is re-encoded after 2
(`_hopeless`; bench neutral, −0.3 % at −6/−3 dB); a beacon/probe/datagram/other session's frame
is no part of a burst (no failure, no acknowledgement); the keyed tail = `key_tail_s` + the card's
reported delay (cpal timestamps, `output_latency_s`, `device_latency`) + 30 ms, 50 ms–0.25 s;
a beacon waiting when a session starts is dropped. Measured and not kept: tracking the
recommendation from polls (slower after a fade: failures already step it down where answers
arrive) and floor answers by the peer's report (no gain on a lopsided path). The real fix is the
other station reading the answers: ADR-0032/0034 on a current build.

**ND1J's messages (ADR-0039, beta.78).** "The disconnect button does not work": a sender's
Disconnect waited for its queue to be acknowledged, which a path whose acknowledgements are lost
never does; now it leaves after `disc_patience_exchanges` (2) whole exchanges (`_exchange_s`, shared
with the link timeout) or `disc_patience_s` (20 s) with nothing new acknowledged, reporting
`disconnect: <n> bytes not acknowledged`. "Why 709 Hz and not 500?": the FCC occupied bandwidth
(26 dB, the wider reading) of the 500 Hz OFDM rungs; the summary now says "occupies 709 Hz by the
FCC's 26 dB measure". The banner across every tab now shows every action under way, from the
polled status (`bannerFor`): calling, connected, disconnecting (both phases), Test and step,
probing, beacon waiting or going, transmitting; ended stays up its 15 s and says what was left.

**Both sides of one session (ADR-0040, beta.79).** ND1J's Test of 2026-10-06 01:58Z, recorded at
both ends (his sidecar has no audio; `recordings/*_test.json` is his): of KK4ODA-1's ordinary control
frames he decoded 38, detected 8 more and never detected 22 — 21 of those keyed while *he* was
transmitting. A burst carries no length, the receiver infers its end from silence, and the last frame
of his bursts arrived faded: announced at confidence 1.00–1.27, under `DETECT_CONFIDENCE_TRUSTED`
(1.3), and ignored in 17 of the 21. Now an untrusted ordinary arrival is heeded as a long frame when
the engine owes an acknowledgement (`LinkEngine::acknowledgement_at`) and it begins within
`FOLLOW_ON_EARLY_S` before to `FOLLOW_ON_WINDOW_S` (0.6 s) after `heard_end`; counted as
`follow_on_heeded`, recorded `heeded 2`. Replayed on the session's announcements: 17 of 21 held, 2
delivered answers a second late. To match two stations' sidecars: offset = the difference of their
`started`, then each sent frame against the other's frames within its length; the peer's `ptt`
events say when it was keyed. ND1J runs an IC-7300 (CI-V keying, its USB codec) at 40 W.

**The burst countdown (ADR-0041, beta.80, link protocol 5).** Each ordinary DATA frame says how many
frames of its burst follow it (0–3, `MAX_FOLLOWS`) by turning its mode chips `j^f` — outside the
codeword like the RV, so retransmissions still combine; the receiver picks (mode, RV) by magnitude
as before and reads `f` from the phase (`follows_turn`/`follows_of`, `ReceivedFrame.follows`,
`Received::follows`). The sender counts its burst (`_send_burst`); the receiver's acknowledgement
waits `f` frame lengths first (`_ack_after`/`ack_after`, believed from a decoded or trusted frame).
Tone frames carry none. `TxFrame.follows`, `SoftFrame.follows` (trait default `None`),
`data_burst_following`/`rung_burst_following`, the `frame` event, frame reports and sidecar frames
carry it; `TwoStationSim::without_countdown`/`collisions` (Rust) compare. `tools/bench_follows.py`:
3 615 of 3 615 counts read right wherever mode and RV were, −6…+6 dB, all classes, both airs.
beta.79 and beta.80 do not connect. A protocol change is announced, not offered: the Release workflow's
`tools/protocol_notice.py` opens the notes with "Update required" against the previous `v*` tag,
the manifest carries `link_protocol` (`make_update_manifest.py`), the shell's `LINK_PROTOCOL`
(`update.rs`, test-held to `frames.rs`) titles such an offer "Update required", and a call or
answer in another protocol fills the panel's mismatch banner (`what` = `version`, `note_version`).
**A protocol bump changes `LINK_PROTOCOL` in the shell too** (the test says so). The splash and
Help / About credit KK4ODA and the on-air testers (ND1J, WC4Y, KE4QCM, W4TGA, KQ4SAX, KO4WX).

**The scenario harness (ADR-0042).** `aetherd --channel HOST:PORT` takes its audio from a channel
server in lockstep (`channel_link.rs`: the playback clock is the server's, silence counted; keys
nothing, rules unchecked unless a profile is named); `tools/channel_server.py` runs the A/B bench's
`CableChannel` each way plus `aether_model.qrm` (VARA-class wide ARQ, PACTOR, RTTY, atmospheric
crashes; streaming, seeded, block-exact) and the radios (0.25 s card latency, `tx_delay_ms`,
`vox_hold_ms`, `rx_recovery_ms`, silence while keyed), and reports collisions;
`tools/session_matrix.py` drives two daemons through `bench/scenarios/*.toml` (README there; a Test
starts from idle — it makes its own call) and judges connect/deliver/Test/clean end/collisions;
`--daemon-b` runs the other station on another build. 2.5–5× faster than the air. CI runs
`--tag quick`; `nightly.yml` the 80 m/40 m set. Its first runs found: a receiving station's DISC
(sent in place of the acknowledgement) held two seconds by ADR-0022's identifier rule while the busy
detector still held the burst it answered (`answers_burst` in `held_for_busy`); and an untrusted
frame re-arming the acknowledgement for its own end over an earlier frame's countdown (`_burst_end`
/ `burst_end`, the latest announced end of the burst; model first). A field report becomes a
scenario first.

**The stress scenarios and ADR-0043 (after beta.81).** Fourteen 80/40 m scenarios tagged `stress`
(`--tag stress --jobs 4`; not all expected to pass), with the channel server's new path keys
`level` (a schedule in dB), `cfo_drift_hz_per_s`, `sro_ppm`, a radio's `agc`, a station's own
`bandwidth` and `[expect] idle`. They found: narrowband QRM trusted — the receiver now weighs each
data carrier by its own slicing error against the median carrier's (`per_carrier_noise`, both
suites) and reports SNR without the pilots an interferer sits on (`OUTLIER_PILOT`), RTTY at the
signal's power 1/12 → 10/12 frames, nothing changes without QRM; and retransmissions went RV 0,
1, 2, 3 though RV 1/2 never decode alone and RV 3 only on some rungs — now `RV_SEQUENCE` 0, 0,
2, 3 (no wire change). A/B against beta.81 on the same seeds: the 500 Hz scenarios 1.4–2.2×
faster, the RTTY contest's Tests complete at rungs 12–13 instead of 5–6. Not fixed, in the ADR:
the B2F turnaround (13 s, 3.5 s with ADR-0027's request — the author's call), 7 ms NVIS beyond the
5 ms prefix (P9-3), a strong CW off the carrier grid, 500 Hz on fading (P9-5), the climb.
**ADR-0044 (the author's decision, same day):** the turn request (ADR-0027) is on in every
session, not only under a host's `CHAT ON` — Winlink-shaped scenarios (`*-winlink-exchange-*`)
24–25 % shorter; `set_chat` stays for benches (`bench_chat.py` `base` = off). Harness runs of one
build are not identical (daemon threads): judge a single difference against a second run.
**ADR-0045 (the author: "3.5–6 s sounds high"):** that number was a reply's whole delivery; the
silences between transmissions are a median 0.11 s. A burst whose latest frame said 0 follow is
acknowledged after the turnaround only (`_burst_closed`), the request's quiet uses the family in
use, and the runner polls every 20 ms (`POLL_S`; at 0.25 s it had been costing the Winlink
exchange a third of its time).
**ADR-0046 (protocol 6):** the countdown counts in pairs and never short (`countdown_of` =
⌈n/2⌉ capped 3, `most_following` = 2c; the burst ends by the tightest believed bound); the
sender waits a frame more for bursts of two or more. **ADR-0047 (protocol 7, beta.85, the
author's decision):** a burst that empties the sender's queue ends with a TURN carrying `OFFER`;
a receiver with data answers with an ACK carrying `TAKEN|WANT_TX` and its own burst in the same
transmission (`send_burst_after`/`_send_burst(prefix)`, `offer_turn` default on, stats
`turn_offers`/`turns_taken`); an offering sender that misses the ACK reads the turn as taken from
a trusted data frame (`turn_taken_unread`). The link bench saw nothing (it charges no keying);
the harness: Winlink-shaped sessions −13.5 % at 40 m, −9 % at 80 m/500 Hz. The A/B found and
fixed: a failed frame lying under the station's own keying is kept from the engine
(`frames_under_own_tx`, `aetherd`); a decoded frame's countdown wins over a failed one's, which
bounds the burst only when nothing of it decoded (`burst_end`; a rule keyed on the rung asked for
cut the Test ladder's pinned bursts short); a frame that did not decode
and began before the station's last transmission starts no burst (`answered_already`,
`tx_started`). To A/B an engine default on the harness: build the daemon twice with the
default flipped in the source, copy each binary out, and run both through the same scenario
seeds (a scenario file with `seed = N` and a `-sN` name per seed).
**Files by upload (beta.85; no codes since beta.88, the author's choice):** `tools/drive_upload/` is a
Google Apps Script web app in the author's account — `begin` checks the day's limits
(`DAILY_UPLOADS` 20, `DAILY_BYTES` 2 GB, under a script lock; `today` logs them) and hands out a
Drive resumable upload session for one file, `finish` emails the owner; the daemon uploads the
zip (`share.upload`, `upload.rs`: `ureq` with rustls, 8 MB pieces, resumes after a dropped
connection, its own thread, `status.upload`; the code is optional). Only
`https://script.google.com/…/exec` addresses are accepted; nothing secret is in the program. The
address is built into the panel (`PROJECT_UPLOAD_URL`, `PROJECT_CALL` in `app.js`), so the
script is changed by *Manage deployments → New version* (same address), never a new deployment.
**Send files…** is four choices, each showing only its own fields (`shareMode`, `SHARE_FIELDS`):
*Send my files to the Aether project* (the default once the address is set), *Email my files to
someone*, *Ask a station to send me its files* (the link carries `&project=1` from the owner's
station, `&to=<email>` otherwise; an older link's `&up=…&code=…` still works, `uploadTarget`), and
*Report my last test as a GitHub issue* (`reportTestSession`, `contributeUrl`). Codes
(`makeCodes`) remain in the script, optional, for old links. `try_upload.py` checks a deployment.
The Session tab's card is just **Recording** (Record, notes, folder), and *Copy diagnostic
bundle* is gone (the bundle is in every zip; the `diagnostics` method stays).
A/B: `git worktree add <dir> HEAD`, build with its own `CARGO_TARGET_DIR`, and
`session_matrix.py --daemon <that>/release/aetherd`.
**WC4Y's two Tests (2026-10-05, issues #2 and #3; beta.86).** Read from both stations' sidecars
and his audio (`field/LOG.md`): KK4ODA-1's acceptances reached him clean but *slipped* — about
40 ms more audio inside the frame, so the end sync block sat a symbol late and its own tones
counted as contradictions. **ADR-0048:** a caller that reads an acknowledgement of its own
session is accepted when it offered no compression (`_accepted_unread` / `accepted_unread`,
stat `acceptances_inferred`, event `accepted`). **ADR-0049:** a tone frame whose two best sync
blocks each have 7 of 8 hits and no contradiction stands whatever the third holds
(`CLEAN_BLOCK_HITS`, `clean_block_hits` through `preamble_tables.json`); the fixed daemon
decodes both acceptances in his recording, and a 1 920-frame false-detection run found no
difference between the rules. Rejected the same day: a per-family fading margin. The model puts
rung 3 (tone4x100-75) several dB *below* OFDM rung 4 on ground+NVIS and Moderate alike, so the
air's reversal is not the channel. It was collisions: this station's own 01:02 recording shows
KK4ODA-1 keying acknowledgements over WC4Y's four-frame rung-3 bursts, armed by a noise detection
(a failed ordinary frame at rung 14), which beta.72 let replace frame 2's announced deadline; today's
engine arms the acknowledgement only from decoded frames, and a simulated rerun never collides.
Slips are real but rare (1 of 28 frames in his 01:02 audio). No wire change: beta.85 and beta.86
interoperate. A shared Drive file over the Drive tool's 10 MB limit downloads directly with
`curl -L "https://drive.usercontent.google.com/download?id=<id>&export=download&confirm=t"`.

**Debug mode (ADR-0050, beta.89; the author's decision: on by default, said once, audio
included).** For the coming trials of Winlink through the author's RMS gateway on Aether:
`[record] send_to_project` (default `true`, live, `Scope::Machine` — never in a profile; schema
11, `debug_mode`, a no-op step; fixture `0.2.0-beta.88-gateway.toml`) records every session a
host program runs (`Session.host`: a program attached when it came up; `record_host_sessions`,
`recording_session`) and a minute after it ends (`debug::QUIET_MS`, idle, not over the
operator's own upload, six a zip) uploads its recording *with the audio*, the logs and the
diagnostic bundle to `upload::PROJECT_ENDPOINT` (the panel's `PROJECT_UPLOAD_URL`; a test holds
them equal), the zip written on the upload's thread (`upload::Job.zip`); retried after 30 and 60
min, then left in the recordings folder; `status.debug`, `debug` log lines; not the panel's own
sessions nor Tests. The panel says so once (`#debug-banner`, *Keep it on* / *Turn it off*,
`aether.debugNoticeSeen`); Setup step 5 *Debug mode*; a headless daemon logs it at start. The
script's day is 80 uploads / 8 GB and a refused email no longer fails an upload — **the author
pastes `Code.gs` and deploys a New version** for that.
**Asked in a window since 2026-11-23 (ADR-0050 §7; the author: a dialog at first start, nothing
before the answer, every station asked once):** `#debug-dialog` opens over every tab while
`status.debug.ask` (unanswered, not a bench) and debug mode is on, says what goes, when and to
whom, and takes *Keep it on* / *Turn it off* (`debug.answer {send}`: sets `send_to_project`, writes
`debug-answered.json` beside the configuration — state, not a setting, so no schema bump); the
banner and its `localStorage` key are gone. `DebugUploads::due` is false until answered: sessions
recorded meanwhile wait in the queue. A headless station logs at start how to answer (`POST
/v1/debug.answer`).

**The host benches of 2026-10-07 (beta.90 and after; `host-interfaces.md` §7 has every number).**
*RMS Trimode + RMS Relay over `[sim]`* (`C:\Dev\AetherBench\trimode\`, README there): a scratch
Winlink Express client completes a B2F session through an Aether-fed Trimode; Trimode scans
(`LISTEN` on/off every ~3.5 s, ~0.5 s deaf, on one channel too) and ignores a `CONNECTED` that
lands while its `LISTEN` is off, so the adapter holds an answered call's `CONNECTED` until the
host listens again (ADR-0051, beta.90); the scratch pair is firewalled off the Internet so it
cannot re-publish the real gateway's channels. *Winlink Express P2P at 500 Hz on the current
engine* (`wlx-p2p-500\`): `BW500` from its session setting comes back `OK` after its opening
`BW2750`, three 6 kB messages crossed byte-identical at rungs 11 → 14, and a daemon whose own
bandwidth was set to 2300 Hz live (`config.set`) moved to 500 for the program's session and back
when its window closed. Winlink Express takes a registered callsign or a tactical address as its
own and **proposes nothing to an SSID** (an ini-edited `KK4ODA-2` connects, the SIDs cross, `FF`/`FQ`,
the message stays in the outbox), so the two ends were KK4ODA and the club callsign WD5EMA; its
1.8.6.0 autoupdate installs on its own after a countdown (*Remind Me Later*). *VarAC at 500 Hz
on the current engine* (`varac-500\`): ping, a chat session with the turn handed over at every
line, a 6 121-byte file at rung 14, and a CQ that goes out as a beacon under `WD5EMA-11` and
reaches the other copy as `CQFRAME`; a VarAC copy keeps the callsign of its last run and the
modem answers only to what `MYCALL` named; VarAC never sends `CLEANTXBUFFER` or `DRIVELEVEL`.
Driving the scratch copies from a session: the computer-use grant for "Winlink Express"
resolves to the *real* install — grant the running scratch copies by exe basename
(`rms express.exe`), and never print a program's message headers or ini sections (they hold the
author's address and phone). (BPQ32 was out of scope then; linbpq is in since 2026-12-02.)
*VarAC's broadcasts over KISS* (the same pair, `[kiss] enabled = true` at 8100/8101,
`VarahfEnableKissInterface=ON` in each copy's INI): ten type-1 datagrams both ways — to `ALL`, a
*Broadcast reply* to a callsign with the automatic `<R+13>` SNR report back, one written to the
port during a session and held until it ended, two long ones to make the channel busy — every
one delivered shown intact in the other VarAC with its SNR (+13); nothing to fix in the port or
the frames' path. One counter was: `status.datagrams.incomplete_dropped` stood at 0 three
minutes after the collision, because the reassembler expired stale pieces only when the next
piece of anything arrived — `feed_datagram` now calls `Reassembler::expire` every pass (a
station test). Learned: VarAC says `IGNOREKISSDCD ON` at *every* start whatever its *Ignore
DCD* box says, and senses the channel itself from the `BUSY` lines (box clear: holds a broadcast
until 5 s after `BUSY OFF`; ticked: hands over at once, the port keys over the other station and
both frames are lost) — kiss.md had tied the command to the box. VarAC greys *Broadcast* during a
session; its `DebugMode=ON` log shows every KISS packet in hex. The computer-use grant for a
scratch copy is by the exe's *full path* (`C:\Dev\AetherBench\varac-a\VarAC.exe`); the bare name
resolves to the real install, and the two copies need a grant each. **The next morning:**
*Re-Broadcast* passes (the identical frame again). *Relay notifications* could not be reached:
the VMail parks at the relay (from the outbox, *Relay now through connected station*, off the
calling frequency; one addressed to the connected station is delivered to it instead), but VarAC
notifies only on hearing the addressee's *beacon*, and that day VarAC's *Send beacons* sent Aether
nothing (no host command, no KISS frame, on or off the CF) while *Call CQ* sent `CQFRAME`; a
`CQFRAME` without a slot suffix, `-0` or `-0I` is read as a CQ. "The silent beacon is VarAC's
own" was wrong: VarAC was holding it (2026-11-17, below), and the notification passes
(2026-11-18, below). A debug build is useless for
host-program benches (passes of 30–100 s). Also: the
scratch VarAC copies had `PSKReporterUpload=ON`/`SelfReport=ON` from the real install and spotted
KK4ODA and WD5EMA on 14.105 MHz during the benches — both INIs now say OFF. Owed on the air: all
of them.

**The harness, made hostile (2026-10-08, ADR-0052; the author: "I'd rather discover them here
than on the air").** `tools/session_matrix.py` now judges every run on invariants whatever
`[expect]` says (a daemon that exits or panics, a key held over 32 s, a host told `CONNECTED`
while not listening), reserves all ports at once (`reserve_ports`), never lets a bench daemon
upload (`send_to_project = false`; the daemon itself never sends a simulated or dry-run
station's sessions: `DaemonState::simulated`), and has steps for what goes wrong mid-session —
`send`, `message?`, `outage S` (the channel server's `--command-file`), `wait_idle`,
`wait_clear`, `abort`, `disconnect b|both`, `continue_on_failure` — and a host-program
emulator (`Host`: `host a client`, `host b trimode` scanning LISTEN in air time, `host-connect`,
`host-send/-reply`, `host-disconnect`). The channel server has `delay_ms` (DX travel time),
`echo` (long path behind short) and an `ft8` QRM kind (`aether_model.qrm.Ft8Station`, slot-timed
8-FSK; `count`, `spread_hz`). New scenarios: the gateway/robustness set (`*-gateway-*`,
`*-abort-*`, `*-leave-*`, `*-long-attachment-cwid-*`, `*-trimode-*`; the Trimode one is `quick`)
and the 20 m/15 m `band` set (DX offset and drift, polar Doppler, a 90 ms long-path echo,
equatorial flutter, an opening closing, FT8 beside the passband, a 70 Hz old-rig offset at
500 Hz). `tools/soak.py` draws seeded random scenarios judged on the invariants alone (nightly,
24 a night, seeded by the run number). **Found and fixed (ADR-0052, model first):** the engine's
send queue outlived its session — a vanished client's next call opened with the dead session's
18 kB, to whoever it called — and an abort's one DISC, lost to the other's acknowledgement, left
the other station in the session until its link timeout (144 s); now `_end_session` clears the
queue, a session left unheard (`LEFT_UNHEARD`) is remembered for a link timeout and its frames
are answered with a DISC (`_answer_left`, `_left_data` after a burst), and an abort's DISC is
said again on the floor up to `LinkConfig.leave_repeats` (3) times (`Timer::Leave`; stat
`left_answered`). Harness faults found on the way: a 10 s socket timeout in the emulator, and
calls made inside an outage. Lesson for scenario writing: a dozen QRM sources at the session's
level clip the simulated card — calibrate against what a radio's AGC would allow. Full set after
ADR-0052: 35 of 36 pass; soak seed 1, 24 of 24 hold every invariant. **The 36th**
(`40m-good-2300-rtty-crashes`, fixed after beta.91): the Test sized its file from the message's
rate, measured before the ladder (502 bit/s at rungs 9–11); a static crash took a frame of a
ladder rung below the one the receiver had asked for — a real loss (ADR-0020), so the margin
widened — the link left the ladder at rung 7, and a file sized for two minutes needed four.
`file_rate_bps` now scales the message's rate by the bytes a second of air carries at the rung
the link runs at after the ladder against the message's (`message_rung_rate`), never up. Eight
seeds 5/8 → 8/8; `80m-asymmetric-500` six seeds 4/6 → 5/6 — its remaining failure (seed 4) is
the path: a 1 kB file at 0 dB Moderate 500 Hz went at under half the message's rate, with the
four tone-floor rungs of the ladder taking 106 s of the 600 s budget.
**The wider soak (same day):** seeds 2–4, 72 scenarios, 71 held every invariant; the one
(`soak-40022`) was a race the ADR-0051 hold left open — a `CONNECTED` written just before a
scanning host's `LISTEN OFF` crossed it on the wire, so the host took itself to be deaf when it
arrived. The adapter now learns a scanning host's beat from its own `LISTEN` commands (`Scan` in
`host/server.rs`: two windows make a beat) and holds an answered call's `CONNECTED` in the last
quarter of a listening window for the next `LISTEN ON`. `soak.py` deletes a passing run's audio
(`--keep-passing` keeps it): a run records both stations, and the first wide soak filled the disk.
**Several clients through one gateway (same day):** the channel server runs any number of
stations (`[stations.c]`, …; each receiver hears its main peer through the noisy path and the rest
through noise-free paths at their own SNR over the same floor), and the host steps name the client
(`host-connect c`, `host-call c` / `host-wait c`); `40m-gateway-three-clients-2300` and
`40m-gateway-busy-when-called-2300` (`quick`). **ADR-0053:** the three-clients runs showed a weak
client's first reply at exactly 23 s — three tone-floor control frames to change direction
before the gateway's greeting. A caller with nothing to send now offers the turn in its first poll
(`OFFER`, no version change), and the gateway takes it with its first burst. On the way:
`BusyDetector::mark_frame` now clears the attack votes — the decoded frame's own blocks had named
the channel energy again, and a `DISC_ACK` waited out the hangover of the `DISC` it answered,
into the `DISC`'s retry (beta.93 too). Three clients: first replies 4.6/7.9/19.9 → 4.0/5.9/14.0 s.
**KE4QCM's three sessions (2026-10-09, beta.94 → beta.95/96).** 3.590 MHz, 500 Hz, −2…−13 dB both
ways, his FT-100 keyed by VOX: both Tests' probes went unanswered (no audio dropped then — not his
PC), an acceptance was lost, and the first Test's kilobyte message timed out. beta.95: a Test whose
probe went unanswered sizes its message from the call (`message_snr_after_call`), and a slow pass of
the run loop is logged with how late a thread that only sleeps woke (`Heartbeat`; diagnostics
`loop.machine_late_ms`, `platform.cpus`) — his station fell 0.3–27 s behind where the receiver costs
0.08–0.10× real time here on noise and every QRM model. **ADR-0054:** each station's answer gap is
learned from its asking again after an answer (`station/gaps.rs`; 250 ms a step to 2 s, eased 25 ms a
clean session, kept in `heard.json` as `answer_gap_ms`); `80m-vox-caller-learned-gap-500` 0/4 → 4/4.

**The sessions of 2026-10-10 (WC4Y, KE4QCM, KO4WX; after beta.95).** KO4WX's panel had saved
`max_mode = 0` (a save while the mode list was refilled took the browser's first option —
`configuredMaxMode` in `app.js` now holds it). ADR-0055: no call, acceptance, probe or probe answer
carries the Morse identifier (`sets_up_contact`); the ten minutes count from a communication's first
transmission (`communication_began`), and a setup that led nowhere is identified on its own after
`SETUP_ID_WAIT_S` (30 s) idle (`advance_identifier`). ADR-0056 (model first): an ordinary call under
`floor_answer_margin_db` (12 dB) above the control threshold is accepted on the floor, and a call from
the session's own peer under a new session number ends the session and is answered
(`_called_again`/`called_again`, reason "<call> called again"). ADR-0057: a call or probe to another
SSID of the station's callsigns is a mismatch `what` = `callsign` (`called`; the banner's *Answer as
… too* → `callsigns.set`), the bandwidth warning covers those names, and an unanswered call suggests a
kin callsign heard within `KIN_HEARD_S` (`suggest`, *Call …*). ADR-0058 (model first: `move_call`,
`connect_tries`, `connect_due`): a 2 300 Hz call unanswered after `NARROW_AFTER_TRIES` (4) to a station
not known to run 2 300 Hz goes on at 500 Hz just before its next try (`Why::Unanswered`);
`40m-wide-calls-narrow-unprobed` 0/4 → 4/4. Panel: tone frames' constellation caption, the speed
chart on a log scale, the dial list's *Radio at X MHz — not in the list* line.
**ADR-0059 (after beta.96, model first), from WC4Y's Test:** KK4ODA-1's short ordinary
acknowledgements reached him 7 in 15, its floor ones 14 in 14 (a lopsided path). A burst whose decoded
frames are all blocks already had (`_RxRecord.new`/`RxRecord::new` false) says the acknowledgement was
lost, and the receiver's acknowledgements go on the floor for the rest of the session
(`_note_ack_lost`, `acks_on_floor`, event `acks`). Harness `80m-lopsided-acks-500`: acknowledgement
timeouts 12.3 → 3.5 a run.
**After beta.97 (WC4Y's Test of 2026-10-10 13:30Z).** A request for files "of the sessions with"
a station left out every Test sidecar (`session.remote` is null there; `share::with_station` now
reads `session.test.remote` and the file name), and the panel's audio box starts ticked (links
carry `audio=0` only when unticked). KK4ODA-1's loop took 17.5 s in one capture pass during
broadband RFI (15.5 s of audio dropped; the replay of the same audio runs at 0.08× real time):
CAT keying now runs on a thread of its own (`ptt::ThreadedPtt`: bounds 1.2 s key/release,
0.3 s dial — the last reading after —, 2.5 s tune; a release is always queued; `fault()` while
stuck), and a slow pass names what it waited on outside the modem (`waits.rs`: radio, recording,
sound card).
**ADR-0060 (after beta.99, model first), from both sides of that Test with WC4Y's audio:** WC4Y's
second message burst (five tone4x100-75 frames at −2 dB) was announced and never decoded — a weak
phantom whose last block was the first frame's first block was taken and kept it out, the first
frame's middle block was then announced as a frame, and each frame's middle block refused the next
(`announced_inside`). Any burst whose first frame starts under the receiver's mute (`deaf_for`
0.75 s) lost the whole burst this way, every tone kind on both airs. Now a candidate whose own
first block stands (`first_stands`) is not refused by an arrival at its own middle or end block,
and a stronger frame overlapping a weaker taken one by at most a sync block wins
(`overlaps(span, statistic)`); the replay recovers 4 of the 5. That Test's one stall (20 s, keyed,
in RFI) is the CAT hang beta.98's `ThreadedPtt` answers.
**ADR-0061 (after beta.102, model first), from WC4Y's Test of 2026-10-11 00:57Z, both sides with
audio:** the "PTT hiccup" the operator saw was KK4ODA-1 releasing and keying again 9 ms later — two
floor acknowledgements in one keying, the first 0.34 s over the end of WC4Y's burst. A false
ordinary detection inside his last tone frame re-armed the acknowledgement for its own end over the
deadline that frame's preamble had set. The engine now remembers announced arrivals not yet reported
(`_arriving`/`arriving`, accounted for by any frame reported at their start) and `_burst_end` is no
earlier than the end of one still on the air. The Test's ladder starts under the fastest rung the
message was acknowledged at (`top_acked_mode`), not the recommendation at its end (two lost retries
had stepped it 3 → 1 and the ladder re-climbed rungs 0–3 for 105 s).
**ADR-0062 (rejected) and ADR-0063, the same day on the harness:** acknowledgements on the floor
from the start when the peer hears this station weakly (`ack_floor_margin_db`, the ADR-0056 test)
were built and reverted — +8 % air time at 12 dB, noise-level at 6 dB with twice the collisions.
A sender that took an offered turn as taken on an unreadable frame (ADR-0047's
`_turn_taken_unread`; a detection at threshold 40 Hz off the session's CFO) and then reads an
acknowledgement without TAKEN gives the turn back (`_took_unread`, `_give_back_turn`): left
receiving, both stations waited until the link timed out. The first-frame failure of that Test
was a 5–9 dB fade inside the frame, not the receiver.
**ADR-0064 (same day, from the nightly run):** `15m-old-rig-offset-500` (70 Hz off, drifting
0.3 Hz/s) lost its session's end: past ~120 Hz the tone detector (±100 Hz) missed the floor's
DISC and answer while OFDM (±300 Hz) still decoded. `tone.MAX_CFO_HZ` = 150 (the
`preamble_tables.json` value, edited by hand — regenerating it churns last digits); noise: 4
announcements in 30 min against 3, no false frame; 4/4 seeds pass. The nightly had been red since
10-07 on `40m-good-2300-rtty-crashes` (file timeouts), which passed on 10-11's build. Following
the peer's offset is the open step. beta.104 also fixed SIGTERM (ctrlc `termination` feature) and
the systemd unit (hidraw, ttyACM, plugdev, `ReadWritePaths=/etc/aetherd`).

**The nightly, made to notice (2026-10-11, after beta.104; the author's "yes, start").** Three
draws of every scenario side by side (`session_matrix.py --seeds N` / `--variant K`: the
scenario's seed, +1000, +2000, named `-s<seed>`; `--drop-passing-audio`); `tools/scenario_trend.py`
compares their medians (air time, Test rates over passing runs, pass count) with
the range of the baseline's own runs in `bench/baselines/scenarios.csv` (`*_lo`/`*_hi`) and fails
on a step (15 % and 30 s past the longest, a rate 15 % under the slowest, a third fewer passing;
the first night compared medians at 30 % and flagged five scenarios on a build with no daemon
change — `rtty-crashes` alone runs 226–364 s on one daemon) — `--update` rewrites the baseline when a change is meant to alter timing;
the nightly's `mixed` job runs the scenarios tagged `mixed` between this build and the newest
release's daemon both ways round (`tools/mixed_pair.py`, downloaded from the public release page;
skipped with a note when the link protocol differs); a failing night opens or comments on the
issue labelled `nightly` and a passing one closes it (`tools/nightly_report.py`). **The nightly
fails only for what is serious** (the author's rule, 2026-11-14: no email for one hard draw):
the build or full tests, a run that broke an invariant (`session_matrix.py --fail-on
invariants`, the CSV's `invariants` column), a scenario failing all its draws or a quarter of
them slower or failing (`scenario_trend.serious`), a soak failure, or the last release
breaking an invariant or failing a scenario both ways (`mixed_pair.py`'s `serious.md`); one
draw missing its budget is a warning on a green run. The channel
server models a slow computer (`[stations.<who>.machine]`: `stall_every_s`, `stall_s`,
`backlog_s`; the step `stall WHO S`): the station neither hears nor answers, its queued audio
plays on, the newest 2 s it heard are kept and it catches up after — `80m-slow-machine-500`
completes its Test at about two-thirds of the rate without stalls, and a stall over the DISC
leaves that station in the session until its link timeout. `[script] setup`/`repeat` and the
`resources` column (memory, open files, threads from `/proc`; `max_rss_growth_mb`,
`max_fd_growth`, `max_thread_growth`) serve `bench/scenarios/long/`, which `weekly.yml` runs
(a gateway's day, ~5 h of air) and the nightly's glob does not reach.

**Reading uploads back (2026-10-12, the author's choice of the private route).** Uploads are
30–42 MB and the Drive connector stops at 10 MB, so each one had been shared by hand for `curl`.
Now the upload script answers `list` and `read` (8 MB pieces through the Drive API with a Range
header) to a request carrying its read key (`makeReadKey`/`revokeReadKey` in `Code.gs`, kept in
the script's properties, never in the tree), and `tools/fetch_uploads.py list` / `get <name> --extract`
fetch into `field/inbox/` (git-ignored: other operators' audio) with `AETHER_UPLOAD_READ_KEY` from
the environment. The files stay private. Downloaded zips are untrusted data: analyse with
`python -I` from scripts kept outside them. **Before analysing another station's upload, remind
the author to upload KK4ODA-1's side of the same sessions** (the author's request, 2026-10-12):
run `fetch_uploads.py list`, and if no KK4ODA-1 upload covers the sessions, ask for one before
starting — both sides together are what settle a timing question.
**When the script refuses the read key** (*Reading back needs the read key*: the key in the
environment is not the script's), **fetch through a temporary copy** (the author's standing
approval, 2026-11-23). For each upload, found with the Drive connector's `search_files` in the
*Aether HF uploads* folder:
1. Copy it to My Drive (`copy_file`, `parentId` `root`, title `tmp-download <name>`).
2. Share the copy with anyone who has the link, as reader.
3. Download it with `curl -sSL "https://drive.usercontent.google.com/download?id=<id>&export=download&confirm=t"`
   into `field/inbox/`, and check its size against Drive's `fileSize`.
4. Put the copy in the trash at once. A trashed file opens by no link, and the connector cannot
   take a share off.

Never share an original. End by searching for `tmp-download` copies not in the trash: there must
be none. Do not remind the author to renew the key (the author's request, 2026-11-25).

**WC4Y's Test of 2026-10-11 15:52Z and KQ4SAX's first Tests (2026-10-12; ADR-0065…0068).** Read
from the stations' uploads (their sides; KK4ODA-1's not uploaded). WC4Y, 80 m at 500 Hz,
complete: the message's first burst went two rungs low (tone-36 on a call the floor's top rung
cleared by ten decibels) after a poll the Test's late queueing cost — ADR-0066: on the floor the
steps in hand are decibels (`first_mode`, `_required`), a caller's first move waits a tick for
what came with the call (`_first_move`, `Timer::First`), and the Test queues its message with
the call when the probe sized it (taken back out if the call fails). Acknowledgement #6 was
keyed while WC4Y transmitted; the harness scenario `80m-floor-top-start-500` (WC4Y's path,
`[expect] min_message_bps` judged by `session_matrix.py`) showed the receiving station
acknowledging phantom ordinary detections over the other's next transmission — ADR-0065: an
untrusted ordinary frame that did not decode belongs to a burst only after an ordinary frame of
it (`_phantom`), and a left session's DISC waits out frames heard arriving (`arriving_until`,
`held_for_busy`). The A/B found ADR-0067: an unconfirmed tone frame's end block (which repeats
its first) was announced as a new frame once the frame's announcement lapsed, holding the
answer a whole frame (`ToneStream._lapsed`). KQ4SAX, 40 m at 500 Hz at 01:51Z over ~18 km:
nothing of KK4ODA-1 in his audio — the night skip zone, and his drive at −32 dB. **The author's
question (are we too complicated?)**: about half of the 51 decisions since ADR-0017 adjust when a
station answers or decides a burst is over, and fixes repair earlier fixes; ADR-0068 (proposed,
not built) would have every frame state exactly how many follow and answer only at the time a
readable frame stated — link protocol 8, judged on the link bench and the harness first. The
author's answers (2026-10-12): a protocol break is acceptable now; the OFDM count goes the most
robust way with the least complexity; and **field builds hold still — no beta with link changes —
until ADR-0068 is final**, so ADR-0065…0067 wait on `master` for it. P9-1 runs meanwhile
(`bench/ab/`, ready-made daemon configurations `aether-a.toml`/`aether-b.toml` off an installed
station's ports, and its step-by-step section). Modem73 has
no ARQ, no rate adaptation and no published curves: not a like-for-like comparison.
**KK4ODA-1's side, uploaded the same afternoon, corrected two inferences:** WC4Y's lost
acknowledgement #6 was not keyed over him but 0.35 s after his release — an *ordinary* answer to
a station that read this one's floor answers at −7.8/−9.2 dB, under the 500 Hz ordinary control
frame's −6 dB threshold (his third Test in a row to lose exactly its first ordinary answer); and
KQ4SAX was heard here throughout (probe and five calls at −14.8…−17.5 dB, every call accepted)
while he heard nothing — a one-way path, not the skip zone. It also found a defect: a call from
the session's own peer under a new session number (ADR-0056) made the ended session's Morse
identifier due, and it went out 10 ms behind the new acceptance, over the caller's first move —
now a session ended that way continues the communication (ADR-0055 §4, `session_ended`;
`80m-called-again-cwid-500`, whose harness step `abort a` waits for the caller alone). **ADR-0068
is accepted for building** with those answers: every frame states exactly how many frames of its
burst follow, in slots of the burst's data frame, 0–3 (bursts of at most four: 0.9–1.4 % of
goodput on the link bench) — OFDM in the chips' quarter turn read exactly (no PHY change), tone
frames in the middle sync block (the kind's pattern for RV `(rv + count) mod 4`; start and end
keep naming kind and RV, so copies still add parity — the pattern-as-count alternative, every
tone frame at RV 0, lost decodes after three or four copies: tone-24 113→74 of 120 at −22 dB AWGN,
tone-36 96→5 after four), control
frames in the body; the answer at the stated time only; the sender's exact slot; the answer on
the floor unless the peer's report clears the ordinary control threshold by 3 dB (replacing
ADR-0034/0059's switches); the Morse identifier never after a burst's frames. Model first behind
`LinkConfig.stated_answers`, then the port and PHY, judged on the link bench and the harness.

**The architecture review and granted slots (2026-10-13, ADR-0069, accepted for building).**
The author asked for an independent review of the link protocol, not another patch
(`docs/research/link-architecture/`, research code in `research/link_arch/`: an adversarial
simulator driving the real model engines, TLA+ models in `research/link_arch/tla/`, two
prototype engines). Finding: the right to transmit was each station's private belief, acted on at
times of its own choosing — ADR-0068 fixed *when a read burst is answered* (early answers gone)
but left the receiver's unsolicited turn requests, answers sent late (`max(now, due)`, after the
daemon's holds) and a turn that a lost TAKEN/TURN splits (TLC: both ISS with perfect carrier
sense). The author's decision: **granted slots** — the caller is the master for the whole session
and the only station that keys on its own initiative; every master transmission (a header, up to
six data frames with ADR-0068's exact counts) grants the other one slot; the slave keys only in a
slot granted by a frame it decoded in time to start it, and the keying gate refuses a late start
(the forfeit); only decoded content changes protocol state; no turn, no TURN/OFFER/TAKEN/POLL,
no turn request. ADR-0068 is superseded except its exact counts (§2.1). The cost is accepted
(≈ ×1.10 protocol 7's completion time in the simulator's field profile, 9–13 % of bulk goodput at
+12 dB) as the price of no collisions; **nothing ships before it — built the best way, not the
fastest; field builds hold still.** The spec is `04-formal-spec.md` (rules R1–R12, invariants
I1–I5, assumptions S1–S7); the gated steps are ADR-0069 §5 / `06-recommendation.md` §4: (0)
the harness made able to classify its collisions (transmission tags, radiated mask, overlaps split
guard/VOX/radiated), (1) the model engine beside `LinkEngine`, not a switch in it, (2) the port and
the daemon's gate, (3) the harness A/B with pre-registered criteria, (4) hardware in the loop and
the air, (5) delete the turn machinery. A failing criterion stops the step; it is explained as a
broken assumption or rule, with a trace, before anything changes. A new rule must name the
invariant it restores and must not move a deadline on undecoded evidence. Port bug found on the
way: `"closed (no disc ack)"` is not the spelling `LEFT_UNHEARD` holds in `engine.rs`.
**Steps 0 and 1 (2026-10-13, `08-steps-0-and-1.md`).** Step 0: the daemon tags every keying
(`Action::Transmit.cause`, channel message type 5), the channel server splits overlaps into
radiated/VOX/guard, `tools/air_account.py` names each radiated one; protocol 7 vs the ADR-0068
build on the 43 scenarios, one draw each: radiated overlaps 23 vs 8 (the old counter said 29 vs 28).
Measured for its gate (§1.3–1.4): decode latency ≤ 0.157 s for both families on both airs, so
`D_ORD` = `D_FLOOR` = 0.30 s (`research/link_arch/latency.py`; the 0.65 s was the OFDM floor's);
`KEY` stays 0.35 s and the port renders a slot's data frames ahead (render: four tone frames up
to 0.18 s, invisible to the lockstep harness). Repeatability (`repeatability.py`): 8 of 12
scenarios replay to the millisecond on one seed; the rest part where a runner step (a call, an
abort, a host program's call, a Test's start — its bytes are seeded from the audio clock) lands a
20 ms block apart, then drift like another seed. Air-time stepping is not built (in-band commands
would be needed); the A/B judges distributions, and protocol 7's 10-seed baseline runs with it in
Step 3. Step 1: **`aether_model.link.granted.GrantedEngine`** (frames:
`GrantFrame`, the 19-byte protocol 8 `ConnectBody`, capability level bits) with the full daemon
interface; `TwoStationSim` has the station model behind arguments (key lead, decode latency, rx
recovery, phantoms, the gate's `not_after`, `radiated()`/`overlaps()`); `model/tests/test_granted.py`;
the research arm `granted` (`granted_f<n>` sweeps `family_readings`); `bench_link.py --engine
granted`. Gate passed on the review's simulator: 0 radiated overlaps in 5 040 sessions and 224
adversarial ones, field ×1.093/×1.089/×1.036 of protocol 7 (bulk/exchange/chat), completion no
lower in any cell; the zero-keying link bench ×1.17/×1.16, 112/112 both airs.
`answer_floor_margin_db` swept 0–3 dB (`granted_a<x>`): 3 dB stays (smaller margins win a steady
channel at the boundary — the bench's 500 Hz AWGN −3 dB cell, ×1.69 — and lose on fading paths). Building it found (07 §12):
a frame that does not decode counts only on its transmission's stated grid (phantoms had stepped
the rate down the floor); the control family goes by the weakest of the last 3 readings (one
peak reading had stalled asymmetric sessions); a floor-only slave says so in `data_floor` with no
data after it; an idle master grants an answer after `keepalive_s` (10 s) of silence; a header is
left out only when no data frame is lost by it. **Step 2, the port and the daemon
(`09-step-2.md`):** frames (`GrantFrame`, `GrantKind`, the 19-byte connect body,
`with_level`/`level_of`) in `frames.rs` with vectors; `PROTOCOL_VERSION` is 8 (what a station
speaks and the shell's `LINK_PROTOCOL` is held to), protocol 7's `LinkEngine` reads
`TURNS_VERSION` until Step 5; `aether_link::granted::GrantedEngine` (`granted.rs`), a rule-by-rule
port whose draws are the model's (`Draws`, SplitMix64 in both); `Action::Transmit` gained
`not_after` and `identifier_s` (protocol 7 sets none). It is checked by **trace replay**:
`tools/make_granted_vectors.py` runs the model's engines through 20 sessions (clean, weak,
fading with the station model, outages, phantom storm, aborts, probes across bandwidths,
identifiers, the ladder, stranded frames, the HARQ limit, VOX turnarounds) and records every
input and drained action; `tests/granted_vectors.rs` hands the port the same inputs, answers
its decodes from the record (checking the HARQ buffer it combines with) and compares every
action and, after every input, state/role/session/level/rung/queues/deadline/counters. Planted
bugs in the port were caught, and where one survived a session was added for it. Model changes
before the port: the link timeout re-checked on expiry against the exchanges in use (found by
the new draws on the ack-lost scenario), and a transmission split evenly between two rungs is
judged at the slower (Python's set order is not portable); and **render-ahead** — an answer
is decided as soon as what it says is final (every frame its header stated reported) and handed
over with `Action::Transmit::not_before`, its slot's start, so the daemon renders it in the
~0.2 s the decode budget leaves and keys it to radiate there (campaign: 0 overlaps, field ×1.084,
hostile 1.5–3.5 % faster). **The daemon runs it** (`station.rs`): the engine's
transmissions are `Outgoing::Link` (frames, `KeyWindow`, `identifier_s`), and only they reach
`on_tx_done(now, frames_end)` (the release less the tail plus the card's output latency) or
`on_tx_dropped`; the keying gate (`within_window`) holds a rendered answer until `not_before`
and drops it past `not_after` (`stats.dropped_late`); `held_for_busy` holds only what a station
starts outside a session (the answer gap's hold, ADR-0022's DISC waits, `answers_burst`,
ADR-0065's abort wait and ADR-0040's follow-on heed are gone); the engine's `tx_latency_s` is
`radiation_latency_s()` (lead + card output latency); the identifier is placed by the engine
(`advance_link_identifier` → `set_identifier_due`, `refresh_identifier_length` →
`set_identifier_s`, `link_identifier` renders exactly its time ahead of the frames, silence if
the rules refuse it, owed again if the gate drops it); roles are `master`/`slave` (the host
adapter reads `(slave)`); counters `silent_slots`, `forfeits`, `headers_elided`,
`left_answered`, `dropped_late`. Found by running every scenario once on it (`09-step-2.md`
§2.2–2.3) and fixed: a transmission cut short (abort, watchdog, failed transmitter) is reported
as ending where its frames would have (`KeyWindow::whole_end`) — the other station anchors the
slot on what the header stated, and a leaving DISC had keyed into it; engine transmissions are
reported done/dropped in the order handed over; captured audio a backend lost moves the
station's clock on (`AudioIo::capture_gap`, `Station::skip_captured`; the channel server tells
an `AEC2` daemon with `MSG_GAP`), or a station that fell behind answered late past a gate on the
same slipped clock; and (model first) a called station's Disconnect closes without the caller's
own queue (ADR-0023's receiving station; `80m-leave-together-500`). **Schema 12**
(`09-step-2.md` §3; the version bumped to `0.2.0-beta.106` for it): `[radio] turnaround_ms` (0–1500, live; Setup step 4
*Turnaround*) is declared in the call and acceptance; `answer_gap_ms` stays for a peer slower
than it declares, the larger of it and the learned gap (ADR-0054) handed to the engine each pass
(`set_answer_gap`, model first): the master keys no sooner than the gap after the slave's
frames, the slave asks for the level that covers it — never a hold of the daemon's. The harness
writes each daemon the schema its build reads (`schema_of`, from `--example-config`), and its
VOX radio keys on audio, not on the daemon's silent lead and tail (the "29 collisions" of
`80m-poor-500-pactor-signalink` were that). Step 3 judges radiated overlaps and frames keyed into
a deaf receiver, not `max_collisions`. Owed: the capture path's input latency (measure in Step
4).
**Step 3, the harness A/B (`10-step-3.md`; 2026-10-13/14).** Criteria registered before the runs
(§1: C1a no radiated overlap, C1b no frame keyed into a receiver keeping S4, C2 completion per
scenario ≥ protocol 7's, C3 air time ≤ ×1.15 a class and ×1.10 pooled, C4 Test rates ≥ ×0.85),
judged by `research/link_arch/step3.py` (`collect`, `judge`) on 44 scenarios × 10 seeds an arm.
First run: protocol 7 245 radiated overlaps in 82 of 440 runs, protocol 8 17 in 8 — all a third
station's call into a session or a slow station keying after a stall — and four scenarios short
on C2. Fixed (§5): the keying gate judges the slot on the air's clock (`CaptureLag`: the card's
playback clock's lead over the station's, beyond its steady value); only calls and probes wait
for a clear channel (`starts_an_exchange`); a header cut before 40 % of it grants nothing
(`on_tx_cut_unread`, `HEADER_UNDECODABLE_SHARE`, model first); floor answers while any of the last
4 slots went silent (`floor_answer_memory`); frames whose answer went unheard wait for an answer,
not a blind resend, for one silent slot (`hold_unknown`); and a session heard holds this
station's own calls (`station/reserve.rs`, NAV-like: 4 s past a frame, 7.5 s past a DISC, the
longest gap learned, until a `DISC_ACK` or 45 s). Rerun: 438/440 completed (protocol 7 418), one
overlap — a count read short off a frame HARQ rescued in a headerless transmission, so a count
is now believed only from a copy that decoded alone (both roles, model first; R2 amended;
`TwoStationSim(count_misread=…)`; the replay's `rescued-count` session;
`research/link_arch/count_reading.py`: 0 of 2 939 counts wrong when the frame decoded alone, 65
of 3 721 when it did not) — and the PACTOR scenario 9/10 against 10/10, its message 225–298 s
against 195–264 s on a 300 s budget, which **the author ruled the accepted cost** with no third
run; C3 ×1.000 pooled, C4 ×1.03/×1.02. `bench/baselines/scenarios.csv` is protocol 8's (the
rerun's runs). **v0.2.0-beta.106 is the first protocol 8 build** (link protocol 8: protocol 7
stations cannot connect to it, and its notes say "Update required"). **Next: Step 4** — hardware
in the loop on the mini PC at the radio (capture latency, slow passes), then the air with the
testers; then Step 5 (delete the turn machinery). Also owed: the Test's deadlines counted from
the transmission (§3.7, both protocols), and the 500 Hz fading scenarios (`80m-flutter-500`'s
message ×0.77).
**Step 4's first air session (2026-10-15, `11-step-4-first-air.md`):** WC4Y's Test to KK4ODA-1
of 2026-10-14 23:59Z, 80 m at 500 Hz, both sides with audio. No overlap (0.61 s the least clear
air), no forfeit, no late drop; answers reached the air 76–197 ms after their slots' starts,
≥ 153 ms inside SLACK — the CAT round trip (`ThreadedPtt::key` blocks: Yaesu 19 ms, CI-V at
9 600 Bd ~45–65), rendering an answer decided at the last moment (30–80 ms on the mini PC) and
the radios' audio paths (~65–70 ms a station) are not in `radiation_latency_s`, so S2 holds by
margin, not construction. Decode ≤ 155 ms on both machines. Seven silent slots, each with no
grant decoded (five on elided headers, four of them on the Test's pinned ladder rungs). Found:
the mini PC's capture lost 35 and 40 ms unreported (the sound-card backend ignores cpal's
capture timestamps; one frame lost); the stream refuses a tone frame whose first sync block
faded, on an arrival at its own middle block (the probe; strict xfail in `test_tone.py`). The
two stations' recordings go on one clock by the envelope of a signal both heard — atmospherics
at 2.7–3 kHz, or another station — with `tools/two_sides.py` (offset, its steps, handover delays,
loop latency, gaps on the air, each answer against its slot). `bench_link --replay` now honours
`--engine`. Scenario `80m-local-rfi-ladder-500` is this path with the local RFI. The report's
§12 ranks the changes; the protocol-rule ones (4, 5) wait on the author and more sessions.
**Changes 1–3 made (2026-10-15, the author's go; no protocol rule, no wire change, beta.106
interoperates).** ADR-0071: the daemon learns its radio's keying command (timed around
`ptt.key`) and each engine transmission's render (on the card's playback clock either side of
`Station::render_pending`, which `fill_card` calls first), the last nine of each to the
millisecond (`station/latency.rs`; under half a millisecond is none, so `NullPtt` and the lockstep
harness learn nothing); the engine is told lead + card + both medians (`engine_latency_s`); an
engine transmission without a `not_before` gets one at the engine's reckoning (queued now + that
latency: never early); the gate holds until the fastest recent key would not be early, refuses
what the typical one would put past `not_after`, and once the key is up judges the start with the
wait measured — past `not_after` the key goes down with nothing played (`dropped_late`; S2 by
construction); a `keying` log line, the bundle's `keying`, `tx_end`'s `key`/`render`. The capture
callback reports jumps of its capture timestamps ≥ 10 ms (`audio::CaptureSkips`: a warn line,
recording event `capture_skip`, the bundle's `audio.capture_*`) — a report only, not fed to
`capture_gap` until a two-sided recording shows the skips mark real losses. ADR-0070 (model
first): a tone candidate refused only by arrivals at its own middle or end block, its first block
not standing, is taken when its two best blocks are clean (`two_clean_blocks`, ADR-0049's
condition); ADR-0014's early reading has one clean block. The probe's case passes in both suites,
and a burst's first frame begun under the receiver's mute is found and decodes (ADR-0060's test
now says so). Harness, ten scenarios × 3 seeds (the quick set, 500 Hz weak, floor-top, local-RFI
ladder, QSB, VOX, PACTOR, the polar path): 30/30 pass, no RF overlap, nothing slower than the
baseline. The same audio through both rules (a scratch bench, ADR-0070 §3): 1 622 frames
after noise, silence or the mute found 796 → 1 183 (the mute's 400: 0 → 384), 768 with the first
block faded 6–30 dB 365 → 751, no false detection in either, and 40 minutes of noise none.
**ADR-0072 (2026-10-15, after beta.107; the author: cap it, but tell the operator, or Disconnect
looks broken, and say Abort closes now).** The nightly soak (run 33) left three sessions open on
slow paths (12–31 bit/s, 6–15 kB queued): ADR-0039's patience restarts at every acknowledgement,
so a path that still delivered never closed. Model first: `GrantConfig.disc_drain_s` (60 s) from
the request — the caller's own, or when it decodes the called station's `flag` — then the DISC at
the next `proceed`, with a `disconnect` event saying what was left (`_say_left`: "<n> bytes not
delivered; …", "the other station's last <m> frames not received; …", "closing <t> s after the
disconnect was asked"); `leave_by()`; liveness L6 in `04-formal-spec.md`. Port and the replay's
`slow-drain` session. Daemon: a `closing` log line when Disconnect is pressed with data queued
("… for at most 60 s; Abort closes at once"; "about" at the called station), `status.leave_in_s`.
Panel: the banner and the line under the call buttons count it down; the ended banner says what
was left (kept red, as every ended session). **The benches lift it** (`bench_link.py` and the
research campaigns send and disconnect at once, so the wait is their transfer: `disc_drain_s =
inf`). Harness: `80m-disconnect-slow-drain-500` (`send b N` queues at the called station); the
three soak seeds end idle, air 1065/1153/1083 → 572/665/583 s.
**Step 4's second report (2026-10-15, `12-two-paths-80m.md`):** ND1J's three Tests to KK4ODA-1
on 80 m at 500 Hz (last night beta.106, both mornings beta.108; ND1J runs an FTDX101MP on Yaesu
CAT, not the IC-7300), both sides with audio. No overlap, forfeit or late drop; 21 of 22 silent
slots were headerless transmissions at the Test's pinned ladder rungs (report 11's change 4); the
low rates were the learned margin at its cap (night), the 7.8 dB gap between narrow rungs 3 and 5
(morning 1) and R9's silence step on leftover ladder retransmissions (morning 2). The lopsided
signal is the codec's zero padding on the four-tone kinds (no scrambler). The Morse between the
morning sessions was ND1J's ADR-0055 setup identifier after a hand probe. Proposals ranked in the
report's summary (details §12; §12.1 the second look: keep the header where no frame can decode
alone — R7 and R2 together made 8 silent slots certain —, no silence step above the
recommendation, no 500 Hz rung 4; a filler for the zero padding decodes no better). Tools: `two_sides.py --from-loops` (the offset from the loop
latencies, its steps and drift), `air_account.py --sidecars MASTER SLAVE`, `bench_link.py
--rung` (a hypothetical rung for counterfactual replays), `tools/ladder_table.py` (each air's
ladder, thresholds and gaps, read from the model), and `fetch_uploads.py` resumes; the upload
script answers one request at a time, so run one `get` at a time.
**ADR-0073 (the author's go on report 12's changes 1, 3, 4, 5; model first, no wire change):**
R7 leaves a header out only when a data frame is an RV 0 copy (`READABLE_ALONE_RVS`): RV 1–2
never decode alone, so a count R2 believes could not come from them and such a transmission
granted nothing; `usable_modes` weighs a rung by the data after the DATA header, which drops the
500 Hz rung 4 (QPSK ⅓, 91 bit/s against tone4x100-75's 107) and leaves 2 300 Hz unchanged.
`test_a_count_rescued_with_its_block_places_no_end`'s check that it would see the hazard turns
both rules off for 500 Hz slave side, which ADR-0073 alone now guards. Outside the protocol: a
`keying` line when a transmission goes on the air ≥ 50 ms after its slot opened or within 100 ms
of its limit (`note_slow_keying`, `keying_late` in recordings, `late` in the bundle's `keying`),
and `metrics.sending_rung`/`receiving_rung` (`Station::data_rungs`) for the speed chart's two
rate lines (*sending at* in the TX colour, *receiving at* in RX; goodput both ways). Harness
scenario `80m-weak-both-ways-ladder-500` (ND1J's second morning). v0.2.0-beta.109 carries it;
**a cloud session's GitHub access refuses tag pushes (HTTP 403)**, so a release tag cut there is
the author's to push.
**ADR-0074 (the author's decision on report 12 §21, in place of change 2):** the Test runs probe →
call → message → file → **ladder** → disconnect, so its message and file rates are the link's
own; the file leaves the ladder `LADDER_RESERVE_S` (150 s), the ladder starts no rung with under
`LADDER_RUNG_LEFT_S` (60 s) left and starts under the fastest rung the transfers were
acknowledged at (`start_ladder`), and the run moves to the disconnect at the last rung's answer
(`TestRun::ladder_over`), the leftovers going within the disconnect's drain; `file_reserve_s`,
`file_rate_bps` and `message_rung_rate` are gone. Engine (model first, no wire change): a frame
sent at a pinned rung is re-encoded at the recommendation after its first copy (`_TxRecord.pinned`,
`TxRecord::pinned`) — the copy was the measurement. R9's silence step is unchanged. ADR-0073's
header test now makes its RV 2/3 copies with a fade of the session's data, not the ladder.
Harness A/B, 14 Test scenarios × 3 draws against beta.109: 42/42 pass, no overlaps, silent slots
295 → 211, message ×1.00, file per-scenario median ×1.30 (lower where the old ladder had warmed
the link up before the file). Found on the way: a Test that ended its session on a crawling
file's deadline lost its report from the sidecar — the run is out of `Station::test` while it
steps, so the session's end closed a record-every-session recording first; `test_stepping`.
**ADR-0075 (the author's decision as licensee, after beta.108: identify as VARA HF does).** Each
station's Morse identifier is the last thing it sends for a session, once, at the end; nothing
in a session, no beacon and no datagram carries one, and `cw_id_interval_s` is gone
(configuration **schema 13**, `identifier_at_the_end`; fixture `0.2.0-beta.110-identifier.toml`).
Engine, model first, no wire change: the slave's identifier goes behind its DISC_ACK in the time
every DISC grants (`_send_disc_answer`), the master's alone after that slot (`ident` timer at the
DISC_ACK's end + the slave's declared identifier, or `end_max`); the slave holds its own
initiatives to the master's identifier's latest end (`_closing_hold`); a slave's DISC is answered
by the master's DISC (`_peer_left`); with no closing exchange each identifies alone with
`Transmit.listen_first` (`_id_listen`: a slave, an owed-again identifier, a master after "no
response", a link timeout or every DISC unanswered), and a slave that timed out waits an exchange
and the master's declared identifier first (it cannot hear the master; 24 of 96 band-closing
model sessions overlapped without it); "called again" drops it. Per-callsign lengths
(`set_identifiers`), `identifier_owed`; `set_identifier_due` is gone. **A US callsign always
identifies** (`cwid::required_for`: AA–AL, K, N, W, by where the station operates — `W4/G4ABC`
and `G4ABC/W4` US, `VE3/KK4ODA` and `KK4ODA/VE3` not; SSIDs, `-T`, `/P` ignored), whatever
`cw_id` or a host's `CWID OFF` says; `cw_id` is never rewritten; `status.identifier` has
`setting`/`forced`/`reason`/`pending`, `identifier.check {callsign}` serves the panel's greyed box
and its note *Required for US callsigns (§97.119)*. The host adapter holds `DISCONNECTED` for the
`identified` state event (150 s at most). A third station's reserve after another session's
DISC_ACK lasts until the channel has been quiet 4 s (`Reservation::channel`, at most 40 s). The
stop's wind-down is 22 s, the shell's kill 30 s, systemd's 30 s. Harness: `identifiers_last` in
`[expect]` and the identifier invariants on every schema-13 station (`identifier_faults`),
scenarios `40m-closing-identifiers-2300` (two US callsigns) and `-ve3-` (one non-US, ID off): five
endings each, and `80m-varac-chat-and-ping-500` (a `host a varac` emulator and `host-ping`).
Three draws of all 50 scenarios: 150/150, no radiated overlap; the closing costs a median 8.4 s
(3.6 % of air, ×1.042 against beta.110); the nightly baseline is these runs. **Those identifier
checks never ran** from d0c813a until 2026-10-20: `config::EXAMPLE` still said `schema_version =
12`, the harness's `schema_of` reads it, and `identifier_faults` and `Host._check_identified`
skip a station under 13 — the 150/150, the mixed pairs and every nightly were unjudged on them.
The example says 13 now and `the_example_file_says_the_schema_this_version_writes` holds it to
`SCHEMA_VERSION` (**a schema bump updates the example**). Rerun with the checks on: the three
identifier scenarios 9/9 over three draws, the quick set 4/4, all 54 scenarios 54/54; 157
identifiers judged, no fault. Mixed pairs against
beta.108: 14/14 both ways; with both IDs on, a beta.108 slave that aborts keys its identifier
over the master, as two beta.108 stations do. Residual: on a path neither station hears, a
timed-out slave's identifier can fall on the master's last retries. Harness fixes: the host
emulator waits for the host port, and the air clock survives a torn read of `channel.progress`
(it had timed steps out at once). The tests' stations have US callsigns, so their sessions end
with both identifiers; none needed a non-US callsign to keep its timing. Regulatory (reported, nothing changed): nothing in Aether identifies a
session between its call and its end; `fcc-regulatory-controls.md` *What identifies a long
session* says so.
**Step 4's third report (2026-10-17, `13-wc4y-beta111.md`):** WC4Y's Test to KK4ODA-1 of
2026-10-17 02:05Z, 80 m at 500 Hz, beta.111 at both ends, both sides with audio. Complete
(message 72, file 74 bit/s at rung 3: report 12's 3 → 5 gap), no overlap (0.622 s), answers
81–111 ms after their slots; ADR-0072's drain, ADR-0073's header and ADR-0074's order all ran as
written. Both Morse identifiers went at exactly 20 wpm (timed from key and release: a recording
stops at the session's end, before them), in ADR-0075's order, 0.7 s apart; "KK4ODA-1" is 105
dits, 2.3 s of it the SSID. Found: KK4ODA-1's capture skipped audio inside two of WC4Y's rung-3
frames at −1 to −4 dB (reported 66 of 134 ms lost; one frame not detected, one failed) — the
mini PC's skips (279 since 2026-10-16 10:38Z, evening-heavy) — located by the symbol timing along
the four-tone data (a scratch method, §5); delivering the ladder's 10-byte leftovers at rung 3
(one family per burst, so each batch alone) took about 93 s of 435; at 500 Hz one OFDM frame in
five was lost to acquisition on this path, as `phy_fer_500.csv`'s Moderate rows say; the busy
detector's floor learned the other station's signal at both ends (tone frames are steady, under
the 6 dB margin, and evidence until decoded; the quiet after a frame falls in the frame hold), so
the panel's floor, threshold and "Signal above noise" read signal over signal in a session; the
Mode tile shows the station's own sending rung, not the sender's as the manual says; the ladder
records a silent rung's SNR from the next poll; the ladder still pins 500 Hz rung 4; the `keying`
late line fires for calls and probes held for a busy channel. Eleven changes ranked in its §14.
**ADR-0076 (the author: "yes to all"; no wire change, beta.111 interoperates):** the ladder
climbs only `usable_modes` (`fieldtest::ladder_rungs`: skips 4 and 8 at 500 Hz, 6 and 13 at
2 300 Hz; `skipped_rungs` starts a rung under the top acknowledged *on that ladder*; "the
transfers reached rung N"); a ladder rung whose slot went silent records no SNR
(`_ladder_unheard`/`ladder_unheard`, model first); R7 keeps an ordinary header on data above the
recommendation (`GrantConfig.header_above_recommendation`; `04-formal-spec.md` R7; the
rescued-count test turns it off with ADR-0073's guard to show the hazard); the Test closes with
`disconnect(drain_s=0)` / `disconnect_within(Some(0.0))` (`close_test_session`); the busy
detector takes every announced or reported frame's span out of the floor
(`BusyDetector::explain`, from `heed_preambles` and `absorb`) and a frame's hold no longer keeps
the quiet after it out (`signal_until`); a frame a reported capture skip falls inside is not
trusted and its record says `capture_skip` (`Station::note_capture_skip`, called by `main.rs`);
the `keying` late line skips `slotless` transmissions (calls, probes, listen-first identifiers);
a recording runs on past the session until the closing identifiers have gone (`RecordingTail`,
`peer_identifier_s` in both engines; slave: the master's declared identifier + 2 s; at most
30 s — tests that read a sidecar wait for `recording` to close: `wait_for_recordings_closed` in
`two_daemons.rs`); the identifier sends `cwid::sent_as` (no SSID, `-T`/`-R`; `/` parts kept;
`identifier.check` gains `sent_as`); the panel's Mode tile and well rung show the rung the data
moves at (`applyRung`), the well keeps the callsign in `#strip-who`, the speed chart leaves a
gap outside a session. Vectors: the `ladder-unheard` session.
**ADR-0077, link protocol 9 (report 13's change 10; the author: "it does not matter if changes
modify what goes in the air", three users):** the Test's ladder measures with frames of their
own — DATA kind `MEASURE` (7, the last free value), filler the rung's full size (`measure_body`,
SplitMix64 from session and index), `seq` the index in its transmission, no sequence number,
never delivered or resent. `measure(mode, frames)` (both engines; `measuring`; `take_ladder`
returns the reports): alone in a transmission once nothing of the station's data is
unacknowledged, no new data behind an asked one, as many as the transmission holds. The control
frame's byte-2 bit 6 is `measure` in a header and an answer (protocol 8's in-session identifier
request, dead since ADR-0075 — `_slave_id_due`/`Slot.ident_s` gone; `ident` stays the DISC's),
set on every control frame until the report, and none carries data; a measurement's header is
never elided. The report is an acknowledgement with bitmap bit 0 set (`REPORT`; bit `i+1` = frame
`i`; `received()` then acknowledges only below `base`), sent in every acknowledgement until the
measurer's data comes again. The receiver, learning of a measurement (the bit or a decoded
`MEASURE`), clears its HARQ buffers (an unread measurement's sit under the seqs the next data
takes) and keeps none for its failed frames. A silent measurement slot steps no rung; a dropped or
unread-cut measurement is asked again (`_ask_again`). ADR-0074's `pinned` re-encode is gone;
`pin_mode` stays for benches and tests. `GRANTED_VERSION` (8) is where the connect body's two
bytes begin; `PROTOCOL_VERSION` and the shell's `LINK_PROTOCOL` are 9. The daemon: `fieldtest.rs`
calls `measure` and starts the next rung at a report (`body_bytes` and `ladder_over` gone), frame
reports have kind `measure`, `data_kind()` in `frames.rs`. Vectors: `measure-unread` (an unread
measurement's buffers dropped before the data combines), and the `ladder`, `ladder-unheard` and
`late-station` sessions measure. Harness A/B against beta.112, the 14 Test scenarios × 2 draws:
28/28 both arms, no radiated overlap, Test air 10 318 → 8 563 s (−17 %), every scenario shorter;
the rungs themselves took the same time (166 in 1 997 s, 172 in 2 016 s), the saving is the
leftovers.
**The installer's hooks (2026-10-18, after beta.113; a tester's *Failed to kill Aether HF* on
two Windows 11 PCs, by the updater and by hand).** Tauri CLI 2.12.0 (bundler 2.10, 2026-09-26),
taken unannounced through `@tauri-apps/cli@^2`, made the installer's running-app check one
Restart Manager `RmShutdown` that aborts at the first refusal: an update's installer races the
exiting shell (tauri#16277), and a file anything else holds (an antivirus, a copy run as
administrator, a process stuck exiting) cannot be closed that way at all.
`app/src-tauri/windows/hooks.nsh` has PREINSTALL/PREUNINSTALL hooks that run before it, for the
shell and the modem: wait (20 s unattended, 2 s with someone there), close the shell through
the Restart Manager (asking first when someone is there), ask the modem to stop with `curl.exe`
`POST /v1/shutdown` (never by force: a killed daemon can leave a CAT-keyed radio on the air),
rename what is still held to `<name>.old` (`.old2`…`.old9`), and name the holders in the details
pane; POSTUNINSTALL deletes what was set aside. The shell stops the modem on `RunEvent::Exit`
(`stop_on_exit`: tao raises it on `WM_ENDSESSION`, which the Restart Manager and a Windows
shutdown send; before, a shell closed that way left the daemon running) and deletes `*.exe.old*`
beside itself at start (`aside.rs`). `release.yml` pins `TAURI_CLI` (2.12.3): bump it on
purpose, and try an update across the bump on Windows. `tools/installer_hooks/` tests the hooks
under Wine with a fake `rstrtmgr.dll` (NSIS loads plugins' DLLs from System32 only, so it goes
in the prefix's `syswow64`) and, with `--installer`, the real installer the pinned CLI builds from
placeholder binaries (`tauri bundle --target x86_64-pc-windows-msvc --no-binary-patching` works
on Linux with `nsis` installed); `installer-hooks.yml` runs it when the hooks, the tool or
`release.yml` change. Under Wine the old installer reproduces the abort in 0.3 s. An update
never runs the old uninstaller; a manual upgrade that chooses *Uninstall before installing*
runs the old build's, with the old build's hooks.

**The busy detector under an AGC (2026-10-19, ADR-0078; after beta.114).** The author's panel showed
an idle 3.590 MHz channel busy by level for ~70 s, the floor slid to −47 dBFS: an AGC held the gain
down for a strong signal, the floor learned the turned-down noise (quiet, steady, low: evidence),
and when the gain came back no block was evidence until the 60 s hold ran out — 57 such spans in 108
h of KK4ODA-1's logs, 36 of them 69–73 s. `docs/research/busy-detection/` is the investigation:
`00-recording-plan.md` (what the author is asked to record), `01-survey.md`,
`02-measurements.md`, `03-candidates.md` (criteria registered before the runs, seven runs, a
held-out draw). Now the station hands the detector the radio's whole 48 kHz audio
(`BusyDetector::hear_passband`, skipped while deaf; `skip` clears the reference's averages), and
`PassbandReference` reads the radio's gain from it: each 40 Hz bin of 300–2700 Hz (Blackman–Harris;
the channel ± 280 Hz left out at 500 Hz, every bin read at 2300 Hz — `includes_channel`) against its
own level on quiet (the bin's 25th percentile over a two-second warm-up, then a 25 % quantile
tracker that learns only from uncut readings at evidence blocks), the 25th percentile of the
differences over bins within 10 dB of the channel's, the median of three readings. The floor is the
median of `power / gain` over evidence, drawn at the gain of the moment (`draw`: never above 0 dB; a
2 dB dead band, a one-second ease; at 2300 Hz up only once within 3 dB of 0, so a wide signal in the
channel under a cut stays visible; the hold's expiry, and only it, rebases — the reference by the
reading, over 0 dB as well as under it). `GainHandling::Plain` is the floor
before, kept for `aetherd --busy-trace WAV [--expect] [--bandwidth] --busy-variant plain` (the
detector over a recording, block by block, as CSV); `tools/floor_trace.py` lists every AGC event in
a recording (depth, ramp, cause, busy after); `tools/busy_corpus.py` (183 labelled clips, `--seed N`
for another draw) and `tools/busy_eval.py` (`--judge`: §2.2's criteria clip by clip) are the bench.
The Diagnostics busy line and the busy log line say *radio gain −N dB* when ≤ −6 (`radio_gain_db`).
Corpus: after a strong signal outside a 500 Hz channel the channel reads clear within ~1 s (40–70 s
before); at 2300 Hz within the AGC's ramp (≤ 5.9 s with a slow AGC); what still fails the criteria
is traced in `03-candidates.md` §3. Harness (10 scenarios × 3 draws against beta.114):
`80m-agc-carrier-outside-500` (`quick`) and `-slow-` (a carrier at 700 Hz for 30 s, then `clear a
4/6` and a call) fail 6/6 on beta.114 and pass 6/6; 30/30 against 24/30, no radiated overlap,
nothing slower. The channel server has `kind = "carrier"` and `windows = [[start, end]]` for any
QRM; the harness has the steps `at T`, `clear WHO S` and `busy WHO S`. No wire change, no config
key. **The author's first recordings** (2026-10-18, 40 m, AUTO/FAST/SLOW; `02-measurements.md` §9,
ADR-0078 §5) confirmed the premise on the FTDX10 (the channel's noise falls by the reading within
2 dB; the radio's audio noise 49–54 dB under the band's) and the presets' bracket (release FAST
40–150, AUTO 49–74, SLOW 25–27 dB/s), and found a defect: joined end to end, a 26 dB rise of the whole
passband made at the radio left the reference 23 dB over its levels on quiet (the rebase went only
down), every later cut read as none, and the old failure came back for the session. Now the hold's
rebase moves the reference both ways, and a bandwidth move keeps the radio's levels on quiet
(`keep_levels_from`, `for_channel` in `move_to`); joined, busy 64 → 8 % on the slow-AGC recording,
20 s+ spans six → one (the rise itself, 68 s, by design). Join a batch's recordings end to end
(as one daemon hears them) as well as replaying each alone: each alone starts its reference afresh.
Open: 80 m at night (the original case), MID and OFF, a radio filter narrower than ~1 kHz at 500 Hz
(no bins to read: the floor behaves as before), a daemon started under a cut that returns within
every minute (FT8 with a strong station every other period: as before ADR-0078), the S-meter as a
witness. **The recording tools (2026-10-20, the author's go; no wire change, no config key):** a
recording keeps what the radio says of itself — `Ptt::s_meter` (Yaesu/Kenwood `SM0;`, Icom CI-V
`15 02` as BCD, rigctld `l STRENGTH`, FLRig `rig.get_smeter` 0–100 with S9 at 50; each scale named),
`Ptt::settings` (Yaesu only: `GT0` AGC as it runs — AUTO's pick too —, `MD0`, `SH0`, `RG0`, `RA0`,
`PA0`, from the FTDX10 CAT manual) and the dial — read in the background: `Ptt::request_readings` /
`take_readings`, a second, low-priority queue on `ThreadedPtt` that its thread serves only when the
run loop has asked for nothing, never while keyed, one question out at a time (a key waits at most
behind one reading on the wire). rigctld and FLRig keying now run on that thread too.
`station/radio_reads.rs` asks only while recording and idle (`movable()`: no session, call, probe,
Test, queue or transmission) — S-meter every 0.25 s, dial 1 s, settings 5 s, on their own beat
(`next_due`); eight unanswered S-meter questions stop it for the recording. The sidecar's `radio`
(`meter` {scale, readings [t, v]}, `dial` [t, Hz] changes only, `settings` changes only). **Mark**:
`record.mark {note?}` → a numbered `mark` event (`Station::mark_recording`), the Session tab's
button beside the record button, `status.recording` gains `marks`, `meter_readings`, `reads_meter`.
`tools/floor_trace.py` lists them (the S-meter beside each AGC event). First use (beta.115, 80 m at dawn, `02-measurements.md`
§10): the FTDX10 answers every read (`AUTO-MID` in DATA-U, S-meter 4/s); its two signals were weak
(~2 dB cuts, no AGC event), so the night case is still owed; a signal on the 500 Hz channel's top
edge read busy 21 % on the fixed floor (it follows the radio's short dips) and 0 % on the old one.

**ADR-0069 Step 5, protocol 7 retired (2026-10-20).** Protocol 8 shipped in beta.106 and held
through beta.114, so the turn engine went in both suites: `LinkEngine` (`engine.py`,
`engine.rs`), its control frame (`ControlFrame`/`ControlKind`/`ControlFlags`), `TURNS_VERSION`,
the countdown's pairs (`countdown_of`/`most_following`), the Rust `TwoStationSim` (`sim.rs`) and
the tests that drove it (`protocol.rs`, `stated.rs`, `test_stated.py`, most of `test_link.py`,
which keeps the frame and rate-controller tests), `request_break` (a no-op), and the daemon's
`FOLLOW_ON_*`, `fragment_of_own_tx`, its muted spans and `frames_under_own_tx`. What the granted
engine shared with it (`State`, `Action`/`Transmit`/`Deliver`/`Event`, `LadderRung`,
`ProbeResult`, the RV and left-session constants) lives in `granted.py`/`granted.rs`; the crate
re-exports them as before. The model's `TwoStationSim` and `harness.py` drive `GrantedEngine`
alone; `bench_link`, `bench_calls` and `compare_air` run it (no `--engine`), and `bench_chat`
keeps its workload with `GrantConfig` policies. A `ConnectBody` is protocol 9's unless it says
otherwise; a call of another version is still read, refused and said so (the crafted-call test).
Moving the left-session list found the model spelling it `closed (no disc ack)` against its own
end reason `closed (no DISC_ACK)` (the port had it right; fixed, with a test). The granted
vectors regenerate byte for byte. **`research/link_arch` is frozen at `b0d422c`**, the last tree
with `LinkEngine`, excluded from lint like the audit probes (`git worktree add ../aether-research
b0d422c`). `docs/spec/air-interface.md` §3.2, §7 and §9 now describe protocol 9 (granted slots,
the exact counts, the control frame, measurement frames); they had described protocol 7.

**Three timing debts (2026-10-20, after Step 5).** *The Test's deadlines*: the probe's and the
call's own timeouts count from the transmission, not from the step's start: a station that
waits for a clear channel holds them meanwhile (`Station::held_total_s`, `TestRun::held_at_step`,
`step_elapsed_s`), and the Test's ten minutes still bound a channel that never clears ("aborted:
out of time, the channel busy N s"). *The keying gate after the key* (ADR-0071 §6, report 12
change 6): at the key a transmission with a `not_after` gets a limit on the wall clock; at the
run loop's next report of where the card drains the station hands the card where its first
radiating sample sits on the card's clock (`OnsetGuard`, `take_onset_guard`,
`AudioIo::guard_onset`), and the playback callback that holds it places it by its own timestamps
and, past the limit, empties the queue unplayed; the run loop reads the drop
(`AudioIo::take_onset_drop`, `read_card`) and the station releases the key and drops it as the
gate does (`card_dropped_late`). Only the sound card holds anything to it: the lockstep channel
and `[sim]` keep no wall-clock time. *Following a station off frequency* (ADR-0079, ADR-0064's
open step; model first): the receive mixer has an offset (`AudioToBaseband.offset_hz` /
`set_offset_hz`, bit-exact at 0, the `baseband_moved` vector); `station/centre.rs` moves it onto
the session's station, by what its last decoded frame measured, only at this station's own key
(deaf), by 10 Hz or more, only in `Connected`/`Disconnecting` (a call goes from the dial), and
back on the dial once idle and nothing is arriving; frame offsets are reported true (measured +
the mixer's where the frame began); `receiver` log lines; `rx_offset` recording events, which the
replay follows (`CentreMove`). The test harness's `Air::with_rig_offset` shifts one rig's audio
through the wide chain. Scenario `40m-drifting-rig-500` (weak, on the floor, 100 Hz off drifting
0.4 Hz/s) is ADR-0079's measurement.

**The 500 Hz rung between rungs 3 and 5 (2026-10-20, P9-13; ADR-0080, ADR-0081, beta.117).** Report
12 §18.4 asked for 130–150 data bit/s from about −1 dB on Moderate and −2 on Poor; it needed no
new waveform. *ADR-0080* (receiver only, no wire change): a twin of the simulator's fading gave
each tone's true gain, and with it in the metric the four-tone kinds gained 0.5–6 dB on the fading
classes — the one sync-block level for every tone was wrong for most symbols (the tones 100 Hz
apart fade apart; the blocks are 2.4 s apart). `tone_levels` (model, then `tone.rs`) reads each
tone's level where it was probably sent (the posterior under the sync blocks' level, weighted
energy over `TRACK_WINDOW` = 25 symbols, silent symbols out), pulls it toward the sync blocks'
level by an empirical-Bayes factor (without it AWGN at −12 dB lost 6 of 33 frames), and the
metric is each tone's own `−s + log I0(2√(E·s))`; only kinds with ≤ `TRACKED_TONES` (4) data
tones — sixteen are sent too seldom to read. **The first build failed on ITU flutter** (10 Hz:
tone4x100-93 12/60 at 0 dB against 60): the known level's `−s` term turns an instant's fade of a
tone with a high window mean into a confident error. No bench had a flutter class; the harness's
`80m-flutter-500` (10 % slower) gave it away. Now `fade_wobble` measures the sync tones' spread
about a line through each block (≈ 0 AWGN/Good, 0.2–0.4 Moderate/Poor, 0.7–0.8 flutter) and
`tracked_metrics` uses the Nakagami-m energy-detector likelihood of order `m = 2/wobble`
(`FADE_SCALE`, half rounds up; known level above `FADE_ORDER_MAX` 8; m = 1 is Rayleigh), a muted
symbol 0 for every tone; `phy_vectors.json`'s `tone_faded` cases (deterministic envelopes, orders
4, 3, 1) hold the port to it, and `test_a_four_tone_frame_on_flutter_reads_as_well_as_the_sync_blocks_level`
guards it. **Bench a receiver change on flutter too.** Rung 3 through the detector: −3.6 / −6.2 / −7.2 dB
on Good / Moderate / Poor (was −3.2 / −4.9 / −5.7), AWGN unchanged. *ADR-0081* (link protocol
10): `tone4x100-93` (93 bytes, rate 0.87, 139 bit/s; ADR-0015 had dropped it for its fading
cliff) takes the 500 Hz rung 4 from QPSK ⅓ — −11.1 / −0.7 / −2.2 / −3.8 dB; the ladder keeps 15
rungs, the floor is rungs 0–4, OFDM modes 3–12 are rungs 5–14 (modes 0–2 on no rung), so
`max_mode` keeps its meaning and there is **no schema change**. Sync patterns 33–36 are the search
carried on (the 37th at 21.3 million draws; `search_sync_patterns` defaults to 25 million);
the 500 Hz detector's noise maximum did not move. The occupancy table was remeasured whole
(`make_occupancy.py`: the random payloads are one stream, so a new rung moves the later rungs'
edges by 1–3 bins, and `test_occupancy.py` holds the committed table to a fresh run); sidecars
`aether-hf-session/5` (`record::READS` lets the replay read `/4`; `field_ingest.sidecar_rung`
maps a `/4` 500 Hz rung 4 to no rung). The fading pipe was refitted (`calibrate_fading.py`): the
unmeasured 500 Hz OFDM rungs moved 0.3–0.45 dB up, their fill no longer averaging QPSK ⅓'s
penalty. Link bench (`link_narrow_rung4.csv`): nothing slower than beta.116, 8–20 % faster at 0
and +2 dB on the fading classes, `bench_link --rung 4=93@-11.1~3` within a few bit/s of the real
rung; Poor at −6 dB 2 % slower than the receiver alone (the climb by AWGN thresholds onto a rung
with a larger fading penalty; a per-class threshold is not built). Found on the way: on 10 Hz
flutter the 500 Hz OFDM receiver's SNR reading stays near −3.4 dB whatever the SNR (QPSK ½ data
still decodes 20/20, ordinary control frames 16–17/20), which is what holds `80m-flutter-500`
low — a reading for fast fading is the open item, not the family rule; and a 5 s OFDM frame at
500 Hz loses 4 dB on Good to its two-symbol preamble through the detector. To bench a kind not yet
on the air: append its patterns to `M.SYNC_PATTERNS` and give `bench_tone`'s `KINDS`/`AIRS` an
entry (an air-like namespace with `tone_control`/`tone_data`); `bench_tone` keeps its rows in
memory until it ends, so a long run belongs in the background with a two-hour timeout, or in a
driver that appends each point as it finishes.

**Fast fading and partial failures (2026-10-20, P9-14; ADR-0082, ADR-0083, ADR-0084; no wire
change).** The three items ADR-0081 left open. *ADR-0082*: the OFDM receiver's three-symbol pilot
average (a third each) had averaged a flutter channel that turns over in three symbols, and its
own error was the frame's noise. Now `FrameReceiver._motion` reads the noise from the full pilot
symbols' second difference across frequency (over six) and the motion from the comb pilots' second
difference in time (`D2`, the median over symbols, so impulses are not motion), and where
`D2 − 6·noise` ≥ `MOTION_SHARE` (0.1) of the pilots' power and `w = 2·noise/D2` ≤
`MOTION_WEIGHT_MAX` (0.2) it re-estimates with `[w, 1 − 2w, w]` (`_follow`), scales the noise
figures to `noise·(5/3 − 2w)` (never above the steady estimate's) and reports the SNR against
that; `ReceivedFrame.motion_weight`. A steady frame is received bit for bit as before (the chips
are read from the steady estimate first). 500 Hz flutter +10 dB: 16-QAM ½ 6 → 18 of 20, reading
−3.2 → +2.0 dB; 2 300 Hz follows from ~+10 dB. The OFDM receiver had no model vectors below the
payload: `phy_vectors.json`'s `ofdm_receive` (SplitMix64 noise, `ofdm_rays` with delay and
Doppler beating, both branches, both airs) holds `rx.rs` to the model's weight, offset, SNR,
symbols and noise. The peak reduction (ADR-0004) puts a −15…−20 dB floor in the full pilot symbols
on 2 300 Hz: it is in both second differences and cancels in the motion. *ADR-0083*: a tone frame
all three of whose sync blocks hold it (`FADED_BLOCK_HITS` 5 of 8) counts only contradictions at
`CONTRADICTION_SHARE` (0.5) of its own sync level or more (`confirmed`; `_block_contradictions(…,
share)`, `block_contradictions_in(…, share)`; both constants through `preamble_tables.json`):
flutter's faded sync tones leave leakage at a tenth of the level, a ghost's contradictions are a
real frame's tones at its level, and ADR-0014's early reading (contradicted at a fifth by a fast
kind's data) has an empty first block. Four-tone frames on flutter +3 … +9 dB 52–58 → 60 of 60; no
new false frame in 1 152 strong transmissions. *ADR-0084*: thresholds per channel class, measured
first with the class known (the fading pipe's 10 % FER points), lost 5–47 % on the link bench —
HARQ's operating point is not a 10 % FER point. The cost was the controller's reaction to one lost
frame of six (the margin 3 → 6 dB, rung 3 → 1). `RateController.partial_share` (0.5): a burst
that decoded some and lost fewer than half widens the margin by the share lost (the jump's cap
too), keeps its rung unless the SNR no longer carries it, and resets the clean run; not on the
first OFDM rung (`_at_edge`; the 500 Hz air's only until ADR-0093 made it both airs'), where the floor is the
better exchange. Link bench (`bench/baselines/link_partial_failures.csv`, `partial_share=0.0` is
beta.117): AWGN identical; 500 Hz up to +15 % (1 kB) / +30 % (8 kB), 2 300 Hz +11 % / +59 %; the
longer the session the more, because the margin used to ratchet up on every partial failure.
Tried and not built: a per-rung offset (no effect), an exchange-priced ladder (−12 % AWGN 0 dB).
Open: Poor −6 dB at 1 kB (+0.6 %; a ladder capped at rung 3 would be +7 %). *ADR-0085* (found
by the harness A/B, model first, no wire change): `80m-agc-carrier-outside-500`'s own draw (ITU
NVIS, 10 dB, 500 Hz, `quick`) lost its message in 2 of 8 runs where beta.117 lost 1 in 10.
Frames stranded at the first OFDM rung were re-encoded at the recommendation, rung 4
(tone4x100-93, whose 10 ms symbols a 7 ms echo smears), and went four more copies there (86 s).
Every data frame of a family is the same length, so `_reencode_target` / `reencode_target` now
take the most robust *usable* rung (`RateController.modes`) of the recommendation's family,
below the frame's rung, that the body fits: tone-36 for a 22-byte body. Never into the floor
under an OFDM recommendation. Seed 31: 11 of 12 runs, message median 259 s (beta.117 9 of 10,
286 s); the link bench identical (the fading pipe seldom strands a frame). Open: a body that fits
no slower rung (72 bytes at rung 3, which this path decodes 2 in 20) is stranded for good on
either build; splitting it needs a wire change. *On the harness* (ADR-0084 §3): ADR-0082…0085 against beta.117,
56 scenarios × 2 draws, 112 of 112 pass, no radiated overlap, air −6.5 %, Tests' file rate
×1.14; a third draw 56/56, and `bench/baselines/scenarios.csv` is the three draws (build
`83eabd0`). Two draws ran slower (`20m-dx-500` s1058, `40m-winlink-exchange-2300` s1031): one
followed frame each set the session on another course (a scratch daemon logged 6 and 1 frames
followed, all at w 0.14–0.20); offline, the cap leaves 4 of ~1 350 ITU frames followed at 500 Hz
and none of ~1 500 at 2 300 Hz, none with a changed decode (ADR-0082 §3). To isolate one change
on the harness, build the daemon with it switched off in the source and run the same draw
(`--variant K`) on each build.

**A stuck frame in pieces (2026-10-21, ADR-0086, link protocol 11; the author's "let the sender
split a stuck frame").** beta.118's release commit failed CI twice on `80m-agc-carrier-outside-500`
seed 31: on that ITU NVIS path the 500 Hz air carries rungs 0–2 only, and 72-byte bodies at rung 3
(or 50 at an OFDM rung) fit no rung below, so ADR-0085 left them at their rung for good. Model
first: a DATA frame's flags gain `FRAGMENT` (0x02) with two header bytes (offset 12 bits, `last`
1 bit) before a partial frame's length; `frames.pieces(body, capacity)` cuts full frames' worth
(a last piece one byte short of full goes as two). A stranded frame is re-encoded whole only at a
rung **up to** the recommendation (`_reencode_target`: `mode <= to_mode`; above it the frame
strands again), else split at the usable rung of the recommendation's family up to it that cuts
the body into the fewest pieces, the most robust of those (`_split_rung(body_len, …)`: the pieces
are the air, every frame of a family being as long), **only below the rung the other station
itself last recommended** (`_peer_rung`/`peer_rung`, set in `_take_ack`) — on R9's silence steps
alone, OFDM frames split onto the floor made each try 25 s and the master outlasted the timed-out
slave's reckoning: the two closing identifiers overlapped
(`test_a_band_that_closes_ends_with_the_identifiers_apart`) — and only after `max_combines` + 1
copies, or `reencode_early_after` when hopeless: the receiver combines the fifth copy with the
four it holds before starting over, and split after four, a rung-4 frame's fifth copy, which
would have decoded, never went (seed 31 lost its message in 6 runs of 24).
Pieces go in transmissions of pieces alone (`_piece_frames`), always RV 0 (never combined), each
piece of a block once before any again (`piece_sends`); a split block stranded again under a
lower peer recommendation is split again at other boundaries. The receiver places pieces by
offset (`_Pieces`/`Pieces`), acknowledges the sequence number once whole, and infers no sequence
number for a transmission's undecoded frames once a piece decodes in it (`_pieces_heard`: their
HARQ buffers dropped) nor while a block is incomplete. `frames_split` counter (stats, `counters`,
the replay). Port: `Piece`, `DataHeader.piece`, `pieces()`, `split_rung`, `piece_frames`,
`block_of`; `keep()` sets the record's payload before `accept` so `pieces_heard` skips it as the
model does. Vectors: `link_vectors.json` `pieces`, the granted replay's `split` session, and
`harq-limit` now gives its sender `max_combines = 8` (`_pair(sender=…)`) so the receiver's
combining limit still comes before the split. The shell's `LINK_PROTOCOL` is 11. Measured: the
model's path that refuses rungs 3 and up delivers 1 kB in 430 s (nothing in 900 s before);
seed 31 12 of 12 runs, message median 266 s (ADR-0085 11 of 12); the link bench identical at
every point (the pipe never strands such a body); the harness, 56 × 2 against beta.118's code,
112/112, air +0.3 %, one run split a block, whole re-encodes 39 → 7, nothing outside
`scenarios.csv`'s ranges (the baseline stays). No local run took CI's own course (rung 3 refused
all session): CI's runner is its test.

**The rate controller on an NVIS path (2026-10-21, P9-16, ADR-0087; the author's "tackle the
rate controller on the NVIS path"; no wire change, no config key).** On ITU's disturbed NVIS (two
rays 7 ms apart, 1 Hz) the floor's 40 ms symbols carry and the faster rungs do not: at 500 Hz
rung 2 decodes about half its frames, rung 3 a tenth, rung 4 none, OFDM a quarter, at any SNR,
and the floor's reading saturates near −3 dB — what a quiet −3 dB path reads, where rung 4 is
right. The cost was the start (1 kB 256 s against 206 s held at rung 2; at 4 kB the controller
already matched rung 2). Now the tone receiver reads the echo on the floor's own kinds
(`tone.echo_share` / `tone::echo_share`: the neighbouring symbols' tones inside a symbol, both
sides, two bins or more from its own, over its own, each less the noise; `ECHO_SPACING`; `None`
for a fast kind; `ToneFrame.echo`, `Received::echo`, `SoftFrame.echo`), the engine feeds every
decoded session frame to the controller (`_heard`; the call or acceptance first), and
`RateController.observe_echo` (EWMA `echo_weight` 0.4, frames under `echo_min_snr_db` −6 dB
ignored) keeps off the rungs whose limit the echo exceeds (`_echo_out` in `_fits` and
`first_mode`; the climb stops under them). A triple with a bin another signal holds is left out
(`interfered_bins`: a bin's energy where no tone of the frame put any, more than `ECHO_QRM_SHARE`
0.01 of the tones' energy above the median bin's — an echo raises every bin together): the
harness's RTTY contest had read 0.01–0.18 and held a +12 dB 2 300 Hz path at rung 4. Harness,
56 × 2 against beta.118's code: 112/112, no radiated overlap, air −1.1 %, the NVIS eight −4.4 %
(the four-draw NVIS set −5.5 %, Test message ×1.35, file ×1.45), nothing outside the baseline's
ranges (it stays); seed 31 of `80m-agc-carrier-outside-500` 12/12, message 213 s. Limits (`ECHO_LIMIT`, `NARROW_ECHO_LIMIT`, through
`PhyTiming.echo_limit`): 500 Hz rungs 3–4 above 0.0038, 2 300 Hz rung 5 above 0.0073, from
`tools/bench_echo.py` (`bench/baselines/echo.csv`, 704 points; `--limits`: a rung is refused on a
path when a slower rung delivers more there at every SNR, the limit the lowest refusing path's
median echo less a tenth if it stands a quarter above every carrying path's, monotone within a
family, drawn on ITU-R F.1487's conditions and the 1 Hz delay sweep — the 0.1/10 Hz probes stay in
the file and would have set 0.0083); `test_bench_tools.py` holds the tables to the CSV. Readings:
≤ 0.0003 AWGN/Good/Moderate/Poor, 0.0028 at 4 ms, 0.004–0.006 at 5, 0.012 at 7, flutter 0.001–0.0016.
Real-PHY link bench (`bench_link.run_point` `phy`, continuous): 500 Hz NVIS 1 kB 256/254/253 →
213/211/210 s at 5/10/15 dB, 4 kB −2.6/−4.0 %; 2 300 Hz 4 kB −8.4/−10.0 %; the fading pipe
identical (its frames carry no echo), and 72 real-modem sessions on the other ITU paths never
ruled a rung out (smoothed echo at most 0.0020). The `frame` event and sidecar frame records carry `echo`.
Vectors: `phy_vectors.json` `tone_receive` echo and `tone_echo`, `link_vectors.json`
`echo_traces` and the tables, `granted_vectors.json` frames' echo, digests' `echo` and the
`echo-path` session (appended last so the blob table's indices stay). Found on the way: the data's
own timing matters (rung 2 at 7 ms 19/20 a quarter of the echo after the first ray, 12/20 at the
detector's), but a search by the data's energy concentration did no better than the detector.

**Step 4's fourth report (2026-10-22, `14-wc4y-beta118.md`):** WC4Y's Test to KK4ODA-1 of
2026-10-22 00:29Z, 80 m at 500 Hz, beta.118 at both ends, both sides with audio. Complete in
342.8 s (message 74, file 104 bit/s, both at the new rung 4), no overlap (0.643 s), answers
87–132 ms after their slots, no ladder leftovers. Found: KK4ODA-1's capture skipped 2 × 28 ms
inside one of WC4Y's frames, never detected; the loops' clock offset stepped by the loss, and
**28 ms of silence inserted at each reported skip makes the replay decode the frame** — ADR-0071's
condition for acting on the skips (change 2: pad them in the capture callback). **KK4ODA-1's busy
floor sat at WC4Y's signal from 60 s into the session**: a slave's gaps all fall inside its 0.75 s
deafness after a release or the 0.75 s level hangover, so the window holds no noise, the 60 s hold
runs out, and `settle_floor` takes the median of every block, explained frames included (change 1:
do not take it while half the window or more is explained frames; a plain filter fails, since a
tone frame is announced half a second in; both tried in a scratch build, the report's §7.2).
`aetherd --busy-trace` had assumed 0.3 s of deafness after a release and could not show it; it now
uses `DEVICE_LATENCY_S + CAPTURE_LAG_ALLOWANCE_S` (0.75 s, `tx_end`'s `deaf_for`). WC4Y's call
waited 10.2 s for clear: a third station's FSK (1252/2002 Hz) for 3 s, then 7.6 s on a live floor
the replay does not reproduce (his live floor sank to −50 dBFS during the probe's answer; his
daemon starts busy for a minute every time, its gain reference learned before the dial was set) —
change 3 records the detector's state so a trace can start from it.

**Report 14's changes (2026-10-22, the author's "yes to changes 1–6"; ADR-0088, ADR-0089,
ADR-0090; no wire change, no configuration key, no schema bump).** *ADR-0088, the busy detector*:
each window block remembers a frame covered it (`Block::framed`, set by `explain` too), and when no
block is evidence the floor is **not taken while half the window or more is framed** — a session,
not the environment — and taken without the framed blocks otherwise; a first floor no evidence has
confirmed (`confirmed`) is taken again every block, not held a minute; nothing is heard in the
capture's first second (`START_LISTEN_S`, the floor and the gain reference alike); a dial move of
10 kHz or more that the station learns of (`Station::read_dial`: `frequency.set`, the display's
poll, the rules check, a recording's reads) calls `BusyDetector::retune` (window, reference and
attack cleared, a second unheard, a frame's hold kept). A call or probe after a start or a dial move
waits about 3.5 s (the second, then `settled`). A recording's sidecar keeps `busy.state`
(`BusyState` at its start, on its clock) and `busy.readings` (`[t, level, floor, drawn, gain,
busy]` at 4 Hz on a beat); `aetherd --busy-trace WAV --expect SIDECAR` restores the state at its
time (`BusyDetector::restore`) and explains every `preamble` announcement as the station did
(`replay::Announcement`); `tools/floor_trace.py` lists where the trace parts from the live readings
(`live_report`). KK4ODA-1's session floor, traced: −22.3 → −32.5 dBFS (noise −31). *ADR-0089,
capture skips put back*: the capture callback pads a forward timestamp jump of 10 ms–0.5 s
(`PAD_MAX_S`) with zeros before the callback's samples (`capture_into`; `CaptureSkips::note`
returns the pad; `padded`/`padded_s`); a longer jump or one back stays a report; a frame a skip fell
inside stays untrusted; recording event `lost x padded y`, bundle `capture_padded_ms`. The harness
models it: `[stations.<who>.machine] skip_every_s`/`skip_ms`, `MSG_SKIP` (7) to a daemon greeting
`AEC3`, `channel.json` `capture_skips`; scenario `80m-capture-skips-500`. With a skip every 8 s:
spliced 0/4 sessions, padded 4/4 — **the splice costs the station's clock, not just the frame**
(the station falls up to 1.3 s behind the air and the keying gate drops its answers as late).
*ADR-0090, rejected*: the master's header on the floor after one silent slot instead of two
(`floor_header_after`, built and reverted) — 56 scenarios × 2 draws, 112/112 both, the fading runs'
silent slots 156 → 156, their air ×1.014 (Poor ×1.185). Panel and manual: *Signal above noise* is
in Aether's channel, *Receive level* the radio's whole passband (≈ 7 dB more on noise alone at
500 Hz); a negative value is noise under the floor. **Harness lesson:** the channel's fading and
noise are seeded on the air's clock, so a change that moves when a session starts (here the
listening second: first key 2.75 → 3.75 s) puts every session on another stretch of them — each
scenario becomes another draw, and per-scenario differences say nothing about the change. Run one
at a time, a build repeats itself to the tenth of a second; to tell a draw from a behaviour change,
build the daemon with the start change taken out and check it repeats the old air times
(ADR-0088 §5: 82.1 and 256.2 s, exactly). The restart of a cloud container stops the detached
harness runs: each finished run keeps its `result.json`, so rebuild the CSV from the runs and rerun
only the missing ones, and never start a second resume of an arm while the first still runs.

**The busy detector: no more patches (the author's decision, 2026-10-22).** It has been patched
about eight times (beta.17's steady blocks, the spur gate, ADR-0037, ADR-0053, ADR-0076, ADR-0078
and its amendment, ADR-0088) and is ~1 600 lines with 26 tuning constants, while since granted
slots its only job is "is someone else on this frequency?" before a call, probe or beacon, and the
panel's line. ADR-0088 is the last patch: watch the next few sessions (beta.120's recordings carry
`busy.state` and `busy.readings`; check each report's busy floor against the noise and its clear
time against the channel). If it needs fixing again, **do not patch it: do the full review** —
the job in plain words, the simplest design that does it, judged on the recordings and the harness
before it replaces anything, as ADR-0069 did for the link. And generally, the author's concern:
simplicity matters, the work must not be piecemeal — a part that needs a third fix gets a review,
not a patch, and every change says what it removes as well as what it adds.

**Step 4 at 2300 Hz (2026-10-23, `15-wc4y-2300-beta120.md`):** WC4Y's Test to KK4ODA-1 of
2026-10-23 00:52Z, 80 m at 2300 Hz, beta.120 at both ends, both sides with audio — the first
2300 Hz session on the air under granted slots. Complete (message 55, file 61 bit/s), no overlap,
answers 89–134 ms after their slots. The link sent at rung 7 (BPSK ⅓) where the floor carried: of
58 rung-7 frames KK4ODA-1 never detected 20, decoded 7 alone and 9 by combining two to four
copies; every tone frame decoded alone. KK4ODA-1 recommended rung 7 for 135 s: the 2300 Hz air
caps rung 7's margin at 1 dB against the floor (`floor_margin_db`, ADR-0013 §4) and leaves it
only after two failed bursts in a row, a burst HARQ rescued counts as clean, and a frame never
detected counts for nothing. The link bench's fading pipe, which argued for the cap (ADR-0014 §4),
detects every frame and adds 3 dB a copy: judge rate control at the floor boundary on the harness.
Scenario `80m-weak-wide-test-2300` (the draw that repeated it: 80/95 → 173/171 bit/s with the cap
off). Also found: KK4ODA-1's repeating beacon keyed 10 ms after its own closing identifier, over
WC4Y's (a beacon or datagram the daemon queues does not ask the engine's closing hold); the ladder
credited a rung whose slot went silent with the previous rung's report (rung 9 "3/4", really 0/4).
Busy detector: KK4ODA-1's floor at the noise all session (ADR-0088 held); WC4Y's gain reference
learned the IC-7300's silent first seconds and read +13…+26 dB all session — no patch, a count
toward the review. A slave's recommendations can be read after the fact from the master's audio:
decode its control frames with the model (`Modem.decode_buffer`, `GrantFrame.decode`). §5.6:
rung 7 spread the power over 2.3 kHz at about the noise in each hertz, where the tone rungs put it
in one tone at a time and every tone frame decoded. Changes ranked in its §11, the author's call.

**Report 15's changes 1, 3, 4 and 6 (2026-10-23, the author's "go ahead with 1-4"; no wire
change, no configuration key, no schema bump; beta.121).** *ADR-0093*: the first OFDM rung is
held to the learned margin on both airs — the 2 300 Hz air's 1 dB cap against the floor
(`floor_margin_db`, `WIDE_FLOOR_MARGIN_DB`) and "once" (`_boundary_failures`) are gone, and
ADR-0084's edge rule (`_at_edge`) is both airs'; a call read at −0.3 dB now starts at rung 5, not
7. A deletion, model first. The harness judged it, not the link bench (the pipe detects every
frame and adds 3 dB a copy): `80m-weak-wide-test-2300`'s draw that repeated the air went 80/95 →
173/171 bit/s, every 2 300 Hz scenario passes, six faster; `40m-closing-identifiers-2300` runs
about 100 s longer in two draws of three, all in its dead-path ending, where the slave's
controller is on the floor and its link timeout counts floor exchanges (silence, no overlap).
`test_frames_whose_answer_went_unheard_are_not_resent_blind` runs eight seeds (four tied at
2 300 Hz without the cap; twelve give `hold_unknown` 20 % less time). *ADR-0091*: a beacon and a
datagram wait out the engine's closing hold (`GrantedEngine.hold_until`, model and port;
`held_for_busy`; `advance_beacons` queues no repeating beacon before it) — KK4ODA-1's repeating
beacon had keyed 10 ms after its own identifier, over WC4Y's. *ADR-0092*: a measurement whose
slot went silent is measured again, once (`_measurement_unheard`, `_measure_again`); silent
twice, the rung is recorded 0 decoded, no SNR — the report after a silent slot may be the
previous rung's (WC4Y's rung 9 "3/4"). ADR-0076's no-SNR rule stays for an answer without a
report. Granted vectors: `ladder-unheard` and `measure-unread` change, `measure-silent` added.
*"Held for busy"* (`deferred_for_busy`) counts each transmission held once, not each loop pass.

**The rate controller: no more patches (the author's decision, 2026-10-23).** It has been adjusted
eleven times (ADR-0007, 0008, 0012, 0013, 0014, 0016, 0020, 0066, 0084, 0087, 0093): thresholds, a
learned margin, hysteresis, a dwell, a decay schedule, a cap at the floor and its removal, partial
failures, re-seeding, echo limits. Report 15 showed what it cannot see: a frame never detected
counts for nothing, a burst rescued by combining counts as clean, and the link bench it was tuned
on detects every frame and adds 3 dB a copy. ADR-0093 is the last patch. The rule covers
`rate.py`/`rate.rs` and what the engine feeds it or puts in its place (what counts as a failure or
a clean burst, the SNR it is given, the first rung, the re-encode and split targets). A defect
where the code does not do what its ADR says (a crash, the port disagreeing with the model) is
still fixed as a bug; a change to how it judges a path is the review's. Until then, **more
sessions, read for the review**: for each rung a session used, the frames sent, never detected,
decoded alone and decoded by combining, the data per second of air it delivered, and what the
rungs either side would have delivered on the same trace (`bench_link --replay`, `--rung`). If the
sessions show it choosing rungs that deliver less than a neighbour would, **do the full review**:
the job in plain words — pick the rung that delivers the most data per second of air on this path,
counting a frame never heard as lost — the simplest design that does it, judged on the field
recordings and the harness, not the link bench's fading pipe, before it replaces anything, as
ADR-0069 did for the link; it says what it removes. Already owed to it: the frames never detected,
the rescued bursts, a slave's link timeout on the floor on a dead path (ADR-0093 §3), and Poor
−6 dB at 1 kB, where a ladder capped at rung 3 would be 7 % faster (ADR-0084). **The review's
brief is `docs/research/rate-control/00-brief.md`** (written 2026-10-23, after report 16 met the
rule's condition): gates 0–6, instruments first, criteria registered before the runs, the old
controller deleted at the end.

**The rate controller waits for the air (2026-11-17, the author's decision).** Three reviews (the
first two days each) tuned it on the harness, and two things kept them from settling it. The
harness's noise (a ten-draw median regret moves ten points between runs) was as large as the
differences judged. And a scenario set grown from bug hunting — RTTY contests, thunderstorms,
polar and equatorial paths, disturbed NVIS — counted as much as the paths operators work, with
criteria (F3, K1) that let any one of them veto a change. The oracle breakdown
(`docs/research/first-burst/02-oracle-breakdown.md`) shows the paths pulling opposite ways
(fast fading and QRM too low, NVIS too high): no one setting is best on all of them, so do not
look for one. **No fourth review on the harness, and no change to the controller, until on-air
sessions show which paths to optimize for.** Collect two-sided sessions with audio, ordinary use
(mail, P2P) as well as Tests, across bands, hours and bandwidths (`docs/user/field-test.md` §3b);
give each a path class from what it measured, and read it with `rung_reading.py`,
`c1_replay.py` and `two_sides.py`. Reopen only when the same common-case loss shows in several
sessions. A review then has two tiers: the typical paths, weighted by how often the field meets
them, are optimized; the hostile paths are a survival test only (completes, no overlap, no worse
than a generous bound), never a veto. And it is sized to its effect: decide the smallest gain
that matters, and run enough paired draws to see it. ROADMAP P9-21.
**Reopened for the start (2026-12-04, the author's decisions).** Four on-air sessions show one
loss: a weak 2300 Hz RadioPost caller cuts its opening into rung-5 blocks (tone100-153) from a
−2 to −9.6 dB reading, and they fail for minutes before a split (2026-11-12, report 19's session 4,
KG9NI's two of 2026-12-04, which never delivered). The fourth review is scoped to the first rung on
the 2300 Hz air and how soon a stuck block is moved or split: `docs/research/rate-control-4/00-brief.md`
(the bar: weak fading paths' opening ≥ 25 % sooner, strong paths ≤ 5 % longer, any hostile scenario
≤ 25 % longer; a link protocol bump allowed; field builds hold still for rate changes until its ADR;
it closes ADR-0128 either way). Gate 0 (`01-evidence.md`): on ITU Good, Moderate and Poor rung 5
is the best or within 16 % from −12 to 0 dB with HARQ; on NVIS at −12 dB it delivers 3 blocks in
16, and at −1 dB the start's rung 8 is a poor first rung. Its first verdict, a 7 ms echo, fell
to KK4ODA-1's audio of KG9NI's frames (§7): a 1–5 ms spread, no 7 ms ray, no clock drift, no
impulse noise, and a path that delivered less than ITU Poor at its readings at rung 1 as at rung 5,
which no harness path reproduces. A decoded frame made again and fitted to the audio
(`scratch/delay_profile.py`) gives a path's delay profile from a recording. **Closed the same
day with no change (ADR-0145, the author: "close it, gather").** The start stays C1's; ADR-0128
is closed and its switch deleted (model, port, tool, test, vectors; they run at `5d15b51`).
`safe_first_mode` and the four channels' penalty tables stay for ADR-0144's slave room, which
they size toward tone frames; the link vectors' controller traces hold them (`penalties`,
`safe_first`). The review reopens on two-sided recordings with audio of a weak 2300 Hz path (KG9NI's
side beside KK4ODA-1's): first a harness path that delivers what the recorded one did at its
readings, then candidates judged on it. Waiting for it: a stuck block keeps its rung four copies,
and the start's rung 8 at −1.5 to −0.25 dB.

**ND1J's two Tests at 500 Hz (2026-10-23, `16-nd1j-500-beta121.md`).** ND1J's Tests to KK4ODA-1
at 16:04Z and 16:07Z, 80 m, beta.121 at both ends, both sides with audio — at **500 Hz** (his
station runs 500; KK4ODA-1, set to 2300, moved down to answer each). Complete, files at 413 and
579 bit/s, the fastest 500 Hz Tests yet; no overlap (0.585 s), answers 71–110 ms after their
slots, every frame detected and decoded at its first copy below rung 14. The first reading under
the rate controller rule: the controller re-run on KK4ODA-1's readings repeats its answers —
Test 1 settled at rung 11 and Test 2 at rung 12 at the same 8–10 dB readings, because the call
read 6.2 against 13.4 dB and climbing needs the next rung's threshold + 1.5 dB minimum margin +
1.5 dB step-up headroom (9.9 dB for rung 12, 11.8 for 13); rung 13 decoded 12 of 12 on the
ladders (+13 % over 12, +54 % over 11). With report 15 that meets the rule's condition for the
review; when is the author's call. `bench_link --replay` on a Test sidecar runs the reverse
direction's SNR trace (222/229 against 413/579 bit/s): the review's reading takes both sidecars.
Also found: ND1J's receiver took a noise detection (acquisition 1.04) 0.44 s before KK4ODA-1's
answer and reserved its span, hiding the answer — one in about 130 answers over five two-sided
sessions, at the rate the 500 Hz threshold (at the noise maximum) allows; ADR-0092 measured the
rung again as built; no change yet. KK4ODA-1's busy floor sat at ND1J's signal for most of
Test 2 after the bandwidth move rebuilt the detector (panel readings only; the second count
toward its review; no patch). `two_sides.py` had placed that answer on the phantom
(`rf_start_of` now places a transmission heard only as phantoms by its key). KQ4SAX called on
7.082 MHz while KK4ODA-1 sat on 3.590 MHz; his FT-710's USB link dropped the moment he first
keyed (RF into the USB cable).

**The rate controller's review, Gate 0 (2026-10-23; `docs/research/rate-control/00-brief.md`,
`01-evidence.md`; the author: field builds hold still for rate changes until the decision ADR,
fixes outside the controller may ship).** The instruments, before any design. `tools/rung_reading.py`
reads both sidecars of a session into each rung's account — frames sent, never detected,
failed, decoded alone, delivered by combining (sequence numbers reconstructed from the sends and
the acknowledgements: the engine's order, the RV sequence, a re-encode starting over and taking
the transmission's family), the air each rung spent and the data per second of it, the
recommendations over time, the ladder both ways, the neighbours' measured delivery and the
regret; a `/4` sidecar is read with the old 500 Hz ladder, `--tree` with the model of the build
the session ran (a worktree of its tag), `--timeline` lists every transmission. `--replay` runs
that build's own `RateController` as the engine feeds it: 208 of 208 slave and 129 of 129 master
recommendations reproduced over the nine two-sided sessions in hand (2026-10-14 … 10-23), once
four things were right — the engine's own controller (beta.120's cap), re-encodes resetting the
RVs, phantoms before the first decoded frame of a headerless transmission counted as the engine
counts them, and the sender's-choice rule by the *slowest* rung read. The bench-only `rate.pin`
(`Station::pin_rung`, `GrantedEngine::pinned_mode`; spec §4.2), the harness's `pin_rung` /
`--pin`, and `tools/rung_oracle.py` (every scenario at each fixed rung, the regret against the
best in hindsight; the measure the largest message's rate or the Test's file rate) are the
oracle: over two passes (14 scenarios, one draw, 8–11 rungs each) a fixed rung beat the
controller in eleven — +110 % on `80m-strong-moderate-500` (rung 13 against the controller's
7–9), +107 % on `15m-equatorial-flutter-2300`, +73 % on `quick-awgn-2300` (the climb on 3 kB) —
within 4 % on the air's `80m-weak-wide-test-2300`, and the controller beat every fixed rung on
the two weakest 500 Hz Tests. What the sessions show: the climb stops below what the ladder
decodes (three sessions, 15–77 % left at the top), the first OFDM rungs chosen where the floor's
top carried more (four sessions, up to 4×), a strong session walked from rung 12 to 5 at steady
+8 … +13 dB readings, a third of rung 7's frames never detected on 2300 Hz; seven of the eleven
adjustments rested on the fading pipe, four on it alone. The uploads live in `field/inbox/`
(git-ignored, `python -I`; `fetch_uploads.py get`, one at a time).

**What a recording says from beta.122, and Gate 1 (2026-10-24; the author's "go ahead with
Gate 1, add, wait for Gate 2").** No wire change, nothing the controller decides. A sidecar's
`sent` data frames carry `seq` (and `measure`, `piece`); its received data frames carry `seq` (the
header's, or the one the engine filed a failed copy under), `measure`, `combined` and `rescued` —
what the engine made of the frame, which it now says itself (`GrantedEngine.last_data` /
`last_data()`, `DataHeard`, model first; `granted_vectors.json`'s digests compare it at every
input, a planted fault fails them); every control frame a station decides records a `rate` event
(`snr S margin M`, `Station::record_rate`). `rung_reading.py` takes the recorded numbers when every
data frame has one (and still reports how many the reconstruction numbers alike), the receiver's
word on combining, and with `--replay` checks the controller's *state* at each step. Checked on
three harness sessions: the reconstruction numbered every frame as sent, and the replay matched
rung and state at every step inside the session — after three fixes the field had not exercised
(a failure judged at the RV read off the chips; a frame neither decoded nor trusted is nothing,
its misread rung included; strays only from inside the session) and one the harness forced:
**a harness recording's `started` stamp is wall-clock and the harness runs 2–5× faster than the
air**, so the tool now guesses the clock offset from the master's control frames the slave
decoded (`heard_offset`) when the stamps disagree by over a second. The nine field sessions read
exactly as before. **The survey** (`02-survey.md`, read in three passes, reading level per
source): cellular OLLA, HARQ-aware MCS (Wu and Jindal: with IR the first-copy error should be
"quite large"; Sassioui: the switch between rates at PER ≈ 1 − R_{l−1}/R_l, 10–36 % between
Aether's neighbours), EESM/MIESM, Wi-Fi (SampleRate, Minstrel-HT's free single-try probe, RRAA's
derived thresholds, CHARM/SGRA calibration, SoftRate, unimodal bandits), HF (MIL-STD-188-110's
penalty growing 5 → 10 dB with rate, 141's HDL incremental redundancy, STANAG 5066 Ed4's sender
choosing on the receiver's advice, Kille's skywave measurement: SNR averaging beat FER stepping
88–95 % against 59–76 % of achievable, Schulze's per-rate table, ARDOP, FreeDATA, Mercury's
carousel goodput argmax with silence scored as loss); VARA: nothing published found. The current
controller's margin balances at 4–8 % frame error (simulated from its rules) and its climb needs
the next rung's 10 % AWGN point + margin (≥ 1.5) + 1.5 dB — a 0 % target on AWGN. Ranking: choose
by measured delivery per rung with an SNR prior and exploration on frames sent anyway; a soft
per-frame reading as the prior; derived thresholds if a threshold rule survives. Next: Gate 2,
the candidates and criteria (`03-candidates.md`, registered before any run; the oracle's three
draws with it).

**Gate 2 and the start of Gate 3 (2026-10-24; the author agreed the criteria, and "if we have a
case that is close to the rules, we might consider it on a case by case basis").**
`03-candidates.md`: five candidates — C0 the current controller with its hysteresis, dwell,
stride, decay schedule, re-seed, steps in hand and partial rule taken out in turn; C1 choose by
measured delivery (per rung, data delivered per second of the air its frames took, frames never
detected included, an SNR prior, tries of the rung above); C2 one offset per family toward a
target error rate derived from the rungs' rate ratios; C3 each at the receiver and at the sender
(**the sender may send one frame of a transmission faster than the receiver recommends**, the
author's answer); C4 the start; C5 a soft reading, only if an instrument check passes — and seven
criteria K1–K7 (§3). A narrow miss goes to the author with its trace, case by case; it does not
pass by rule. The baseline, beta.122's daemon, three draws (seeds s, s+1000, s+2000): **the
current controller's median regret against the best fixed rung is +45.2 %** over 20 scenarios
(K1(a) asks +22.6 % or less; on draws alone the statistic moves +36…+50 %), and **it fails start
independence (K3) in two draws of three** on the new pair `80m-start-low-reading-500` /
`-high-` (Moderate 9 dB, the call heard 4 dB under and over; the better call settled two rungs
lower). The oracle's runs are kept in the session's scratchpad, not the tree. **Gate 3** began the
same day: `model/aether_model/link/rate_review.py` (bench-only, `GrantConfig.controller` =
`current` | `delivery` | `delivery-s` | `olla`; the default unchanged, the granted vectors byte for
byte), the engine handing a prototype each frame's outcome with frames never detected
(`_outcomes`), `bench_link --link controller=NAME`, `tools/rate_k6.py` (K6, the field replay, open
loop: a choice the session never measured is not judged); results in `04-results.md`. Found on the
way: on the real modem the optimistic prior (the AWGN curve 3 dB under the reading) beats the four
channels' mean, though the mean predicts the field's ladders better — a rung above found wanting
costs one measured transmission, a rung under the path's best every wait for a try; and an
open-loop replay judges a learning controller's untried choices as if it never learned. **Never
`pkill -f` a pattern from a Bash call whose own command line contains it** (it kills the call's
shell: exit 144); bracket the first letter (`pgrep -f "[i]terate.py"`).

**Five Tests from both sides (2026-10-24, `17-five-tests-beta121.md`).** KQ4SAX's two Tests of
2026-10-23 21:08Z/21:18Z, 40 m at 2300 Hz — the first complete ones with KK4ODA-1, files at 727
and **1309 bit/s**, the fastest yet; WC4Y's of 10-24 00:20Z, 80 m at 2300 Hz — 154/161 bit/s at
rung 5 against report 15's 55/61 at rung 7, ADR-0093 on the air; ND1J's two of 10-24 15:55Z/16:00Z,
40 m at 500 Hz, ND1J at 200 W on beta.122. No overlap in any (0.611 s the least clear air), no
forfeit or late drop, answers 77–155 ms after their slots, identifiers last. Found, each the
author's call (§11): **the panel saves `max_mode = 14` at 2300 Hz** — `fillModes` builds *Fastest
mode* from the running ladder (0–14 at 500 Hz), the bandwidth handler only hides entries, so a
Setup save at 500 Hz, or within seconds of a profile switch, writes 14 with `bandwidth = 2300`;
KQ4SAX, WC4Y and KK4ODA-1 all ran that way, and in KQ4SAX's second Test it held the link on rung
14 while KK4ODA-1 asked for 15 (the daemon clamps `max_mode` itself, so 19 is right at either
bandwidth; the handler's comment that a higher value "would be refused" is wrong). **A Test's
call does not move to 500 Hz** for a station its own probe found there — `movable()` refuses
while a Test runs, so ADR-0035's `move_for_call` is skipped and only ADR-0058 moves it before
the fifth try (WC4Y's call took 74 s until the author switched KK4ODA-1 by hand; reproduced in a
scratch station test). Report 16's **hidden frame twice in one exchange** of ND1J's Test 1 — a
weak detection (1.04) 0.26 s before ND1J's header took its span at KK4ODA-1, and a phantom
(1.12) 0.34 s before KK4ODA-1's answer did the same at ND1J (`--replay` repeats it; 18 s); all
three cases so far came 0.29–0.46 s after the receiving station's release, report 16's bench is
now due. **ADR-0054 misread a Test's probe**: ND1J probed by hand, heard the answer, then
started a Test, whose probe raised his gap at KK4ODA-1 650 → 900 ms (and 10-23 the same way), so
every slot of both Tests was at level 1, +0.5 s an exchange (~5 %); proposal: a Test reuses a
probe answered in the last minute. For the review: three slow climbs back after a fade (rung 10
for 106 s in ND1J's Test 2 where 11 carried 24 % more); K6 with C1 at the sender 1.057 on these
five (worst 0.919); the reconstruction numbered all 253 of ND1J's frames as recorded and the
replay matched his controller's state at every step (Gate 1 on the air). Capture skips: five
frames with a padded skip inside, all decoded (ADR-0089). Tool fixes: `two_sides.py` judges a
call's acceptance at its try's gap level (`call_levels`), and `rung_reading.py` skips an
acceptance keyed late in its slot.

**The hidden-frame bench (2026-10-24/25, `docs/research/hidden-frames/`; beta.123 carries
report 17's three small fixes).** `tools/bench_hidden.py` (`field`, `synth`, `traffic`, `noise`;
`--rule`) on the model's stream, behind bench-only switches (`StreamingReceiver(weak_spans_hide=,
strongest_wins=, end_guard=)`, keyword-only; the defaults are the rule as built). The criteria were
registered before the runs, with two amendments (`00-plan.md` §4a, §4b). Found: **two faults in
the stream's span test**, shared by the port's `known()` (`start < b`). A weak false candidate
hides a real frame after it (five cases on the air now). And because a burst's frames go back to
back, a frame whose timing locked on a later ray puts the next frame's start a few samples inside
its span; that frame is hidden and its copy a symbol late is taken and fails. The second fault
costs a sixth of the decodable frames on ITU Poor at either bandwidth. **R3h** (a known frame
under 1.3 that has not decoded does not hide a candidate at 1.3 or more, plus a half-symbol guard
at the span's end; one symbol admits the next frame's early sidelobe) passes K1, K3, K4 and K5:
133 more frames on 7 467 of traffic, none lost, no false frame, noise unchanged. It misses K2
(91/94 %) only where the false candidate reads 1.3 or more, which noise never does (≤ 1.07). R2
(strongest wins) and the guard alone each fail. Six of report 15's 26 frames "never detected"
were hidden by the span rule: for the rate review, "never detected" is partly the receiver.
**ADR-0095 (the author's choice of R3h, K2's miss accepted):** the model's and the port's stream
take the rule (`_hidden`/`hidden()`, `_inside_decoded`/`inside_decoded()`, a half-symbol
`end_guard`; the port's finished frames keep `Known { decoded, confidence }`), the bench's switches
are gone from the receiver and `bench_hidden.py` rebuilds every rule it measured in
`BenchReceiver` (R0 the rule before), and `TRUSTED_CONFIDENCE` is `aether_phy::stream`'s, the
daemon's `DETECT_CONFIDENCE_TRUSTED` that one number. Through the port, 16 recordings: 850 → 859
decoded, none lost. The bench labels a data frame by its OFDM mode index (`m<n>`), the port's
replay by its rung. Harness, 60 scenarios × 2 draws on each daemon: 120/120 both, air −4.3 %
(500 Hz −5.4 %, 2300 Hz −0.9 %), Test rates ×1.00, five 500 Hz scenarios past the baseline's
fastest run, none slower; one radiated overlap after (`80m-flutter-500` s1021), a count read short
(1 for 2) on a frame decoded alone in a transmission whose header was lost, while the three frames
before it had said "3 or more" — the engine takes the end from the first decoded count under 3
(`_slave_data`, `_master_data`) and ignores those bounds; none of 9 984 such counts wrong on the
harness, none of 1 238 on the model's flutter. A rule keeping the end no earlier than any decoded
"3 or more" bound is R2's, the author's call. To check counts on the harness, read each
receiver's own sidecar (a decoded header's count, the data frames' positions after it): the
stations' clocks differ, so matching against the sender's `sent` by `t_s` mismatches.

**The weekly gateway day and ADR-0098 (2026-11-02).** The Weekly run of 2026-11-01 failed twice in
29 rounds the same way: ND1J, the master of a session the round's outage killed, closed "no
response" and remembered it (ADR-0052); KE4QCM's next session with the same gateway drew a session
number with the same low seven bits (control frames carry seven, no callsign); ND1J answered
KE4QCM's first header with a DISC in the slot it granted the gateway, and KE4QCM closed. Only a
master sends headers, so a left session's header is answered with a DISC only by the station that
was its slave (`_left`/`left` carry it; model first, the port, `granted_vectors.json`'s
`left-header`). The engine's draws (session numbers, call jitter) are seeded from the callsign
(`seed_from_callsign`): a daemon restarted draws the same numbers in the same order. A CI artifact
too big to download (the weekly's is 2 GB of audio) is read member by member over HTTP range
requests: `zipfile` over a file object whose reads are `Range` requests on the artifact's
download URL.
**The nightly's other failures (2026-11-02, found and not fixed: the rate controller's).** Since
beta.125 the nightly fails on about half the nights, on two 500 Hz ITU NVIS scenarios at the edge
of their budgets: `80m-trimode-gateway-client-vanishes-500` (variant 0; its 1 000-byte send in a
400 s budget) and `80m-agc-carrier-outside-500` (variant 2, s2031, and once the base draw in CI's
quick set; its 1 000-byte message in 300 s). Local runs of one draw on each build (the time the
send or message took): the baseline's build `83eabd0` (10-21) 229–264 s and 232–245 s; `760c161`
(10-25, before ADR-0095) 166 s twice and 331 s, and 259–274 s; `d27e8bc` (ADR-0095, before C1 was the
default) 220 s, 310 s and one lost, 256–277 s; today's 296–367 s and 278 s every time. Each build
also puts a session on another course, so a few runs per build say where time went, not which
change cost it. Where it goes: the 10-21 build stayed on the floor's tone rungs; today's sends at
OFDM rungs the 7 ms echo kills (the advice at rung 5 from the first reading, C1's first choice or
its tries across the floor's edge), and each block cut there goes four failing copies, then in
OFDM pieces at rung 5 for four more rounds, before it reaches the floor (ADR-0085, ADR-0086). The
trend's `40m-rtty-contest-2300` file at 116–133 bit/s (baseline 165–392, flagged since 10-22) is
the advice sitting at rungs 4–5 at +8 to +13 dB readings under the RTTY QRM. All of it is the rate
controller and its stuck-frame targets, owed to the next review (ADR-0094 §5), not patched; the
budgets stay. `bench/baselines/scenarios.csv` stayed `83eabd0`'s until ADR-0099 was built:
refreshing it would have recorded these slowdowns as normal.
**The rate controller's second review started the same day** (the author's "start the rate
controller review"): `docs/research/rate-control-2/00-brief.md` (scope, what the first review left
and owed, the gates, four questions for the author); Gate 0's oracle on today's daemon runs first.
The author's answers (brief §6): field builds hold still for rate changes until the decision ADR
(fixes outside the controller may ship); the advice may go, with a protocol bump if needed; no
field sessions for now; and C2 (`OuterLoopController`, `olla`) and C1's `cautious_start` are
deleted (model, port, tests, their vector sessions; the port's penalty tables went with them) —
`delivery` and `c1` stay as comparison arms until this review's Gate 6.

**The second review's outcome: one rate controller, at the sender (ADR-0099, link protocol 12,
2026-11-04).** `docs/research/rate-control-2/03-candidates.md` (candidates D1–D3 and the climb,
criteria K1–K8, the author's decisions 1–14) and `04-results.md` (the oracle, the harness, the real-
modem bench). Each station's C1 chooses its own data's rung and nothing recommends one: `rate.py` /
`rate.rs` hold the tables and C1 as `RateController` (the old controller, `rate_review.py`/`.rs`,
`GrantConfig.controller`, the climb and the `family_refusal` switch are gone; D3 is always on). The
stuck frames' targets and the header kept on a try go by the station's own choice; a split goes
only below its choice when it last read an answer (`_answered_rung`), stuck pieces split again below
their rung, and the session's `_piece_bound` keeps every later split under it. The master sizes the
slave's slot in the family the slave states and **the header says which** — the prototype stated
the advice's rung there, the slave read five tone frames' room where the master granted five OFDM
frames, and the master's next header went 9 s into the slave's transmission (the review's only
radiated overlap). The control frame's five rung bits are `slot_floor` (header) and `missed` (frames
of the other's last transmission the receiver never detected, 7 = no count): `peer_missed`,
`stats.frames_missed`, the panel's *Rate control* tile (`metrics.missed_there`), the recording's
`rate` event `snr S missed M`. The review's vector sessions joined `granted_vectors.json` and C1's
traces `link_vectors.json`; the oracle workflow lost its `bench_link` input and gained
`controller_only`, and `candidate.yml` went. **What the review learned of the harness:** its steps are
taken by polling the air clock in wall time, so a call lands a few blocks apart from run to run
and one daemon on one draw delivered 34 or 48 bit/s; a ten-draw median regret moves by ten points
between runs (ROADMAP P9-18). Judge builds on the paired measure, and check a surprising difference
by running each build twice on the same draw. **The build's proof:** the nightly on `33c6dd0`, every
scenario × 3 draws, 183 of 183, no radiated overlap, nothing slower than `83eabd0`'s baseline and
seven scenarios faster; `bench/baselines/scenarios.csv` is those runs. The weekly's speed check
(`weekly.yml`: `speed`, `speed-report`; dispatched by hand it takes `draws`, `only` and `long`)
compares this build's own choice with the newest release's, ten draws paired by seed; a scenario
whose range goes over 1.10 is run again on fresh draws before anything is read into it.
On draws 0–9 and again 10–19 nothing is slower than beta.127 (`04-results.md` §5).
`80m-agc-carrier-outside-500` stays at its budget's edge (a 1 000-byte message in 300 s at 500 Hz on
ITU NVIS: 182–275 s in the nightly; CI's quick set failed it on one OS of three at `3b11d97` and at
`44e8dbb`, as on Windows at `b2e487c` under the old controller), so by the author's decision it
left CI's quick set (no `quick` tag): the nightly and the weekly speed check watch it, and the
budget stays.

**One place for each setting, and a quieter panel (2026-11-04, beta.128; the author: the
bandwidth, PTT and callsign had to be matched by hand between Aether and the host program).**
With Setup step 5's *Host programs* ticked, *Callsign* and *Bandwidth* show a greyed **Host**
(`applyHostOwned`, `.host-owned`, the `<id>-host` spans); with *Keying* **Host** the rules'
fields do. The values underneath are kept and saved. The station goes back to its own callsign
and bandwidth when a program leaves (`set_host`), the first transmission after a program attaches
is judged by the keyed-audio watch on its own (`KeyedAudio::judge_next_alone`), and a program's
`CWID ON` turns the identifier on for a non-US callsign (`HostFlags.cw_id`,
`HostPresence.cw_id`, `host_asks_identifier`; ADR-0075 §2.7 amended). The waterfall is
`Scope::Machine` (`panel.waterfall.*`: never in a profile, so a profile switch no longer reset
it), gain 3–90 dB, default 20, drawn from a per-bin average over a noise floor tracked in the
passband, with a gamma on the colour map. **The panel's rule now:** names, values and units on
screen; every explanation in a `title` (box titles carry the box's), no `details.help-pop`, no
explanatory sub-lines or notes. A new control follows it. **Fields fit what they hold**: a
short select is `.narrow` (its widest option, whatever the font: Windows' Segoe is wider than
Linux's), a text field is `calc(Nch + 20px)` for N monospaced characters (the 20 px are its
padding and border), and the long selects share the 34rem column. A one-line value (the log, a
path) ellipsises with the whole of it in its `title`. Every field and select is exactly a
button's height (`--control-h`), so a row of both lines up; buttons are one family (the light
key for a box's one action, the others filled, `.danger` the same key with its word in red). In
Setup every row's box starts in the field column — a value first, its unit (one width), then
any checkbox — and settings that belong together sit in a `.field-group` (the heading on a
hairline to the card's edge, the rows inset behind a left hairline, the inset taken out of the
label column). The channel chart's legend says RX/TX as the header's lamps do and names the
busy band's three kinds in their colours. **The dial follows the knob**: the radio's
dial is read in the background once a second whenever the station is idle (`read_radio`, not
only while recording), and a changed reading is a `dial` event the panel refreshes on.
Cards of readings (`.tiles`) are as tall as their lines, never stretched: the Status tab's
History card takes the spare height. Compact shows both of the History card's plots, short
and side by side (the ten-minute one is whichever Full shows, Speed or SNR), stacked under
470 px; a legend is laid out by `legendLayout` (a group — an item and the ones after it that
carry their own gap — wraps whole), every chart hands its legend to `chartFrame` so a second
row pushes the plot down, and a speed plot too short for its 1-2-5 labels marks decades only.
**The header's chips shorten, the windows keep their place (2026-11-14, the author's
screenshot of Aether in Compact over the RadioPost client, beside RadioPost Gateway):** a
chip's words are one `.chip-text` span (`chipText` in `app.js`) in a one-column grid
(`minmax(0, max-content)`), so the chip's least width is its padding and it ends in an
ellipsis; `.head-right` starts at `width: min-content` and grows (`flex: 1000 1 auto`, up to
`max-width: max-content`) before the well takes any room — a group that *shrank* alongside the
well, however much faster, took a fraction of a pixel from it and the state read "I…". In the
small views the chips start from nothing and grow (`flex: 1 1 0`), so the row breaks only when
they are at their least; the quiet Modem lamp hides there and under 960 px; the mark sits on
the first row. Compact and Mini each keep the size the operator gives them
(`aether.window.compact`/`.mini`; the panel's own fit, `fittedSize`, is not kept), and the shell
keeps the windows' place and maximized state (`tauri-plugin-window-state`, `POSITION |
MAXIMIZED`, the updates window left out); RadioPost's two shells keep size, place and maximized
the same way. Check a header change with a fresh page a width (a page resized in place measured
stale).

**The gateway sessions of 2026-11-06 (beta.136 → beta.137; ADR-0100, ADR-0101).** Two Winlink
sessions from the mobile (KK4ODA, Winlink Express 1.8.6.0, TS-480 keyed by RTS on a DigiRig's
COM9, which is also its CAT port) to the gateway (KK4ODA-1, RMS Trimode 1.4.4.2, FTDX10 on CAT,
40 m), both sides uploaded plus Trimode's main and VARA logs. The second came up on the air and
carried nothing: a call taken late in Trimode's listening window had `PENDING` said at once and
the `CONNECTED` held for a `LISTEN ON` that a Trimode holding its scan for a pending call never
sends (it logs its scan's requests "while … Pending=True" and sends neither). Now a `CONNECTED`
held behind a `PENDING` the program heard waits `PENDING_SETTLE` (1.5 s) at most (ADR-0100); the
harness's Trimode holds its scan on `PENDING` and a `PENDING` left 20 s is a fault. **Trimode
cycles `LISTEN` with its scanning off too** — on one channel, always. Both sessions ran at
500 Hz though both stations are set to 2300: each remembered the other as 500 Hz, and an answer,
which goes in the call's bandwidth, renewed it. An answer no longer teaches a bandwidth (ADR-0101);
a belief already held is corrected by one probe. Left open, the author's calls: a "moved for this
call" capability bit, and whether a host program's own `BW` should stop `move_for_call`. The first
session's slow ending is still Trimode not hanging up after `FQ` (`Starting the disconnect timer`
twice, no `DISCONNECT` sent; Winlink Express gives up after 30 s, ADR-0096 §4): owed a gateway
session with `[host] trace = true`, since Trimode's logs record neither `BUFFER` nor `PTT`. The
author then chose to let the host programs own the radio at both ends (`[ptt] kind = "host"`,
the rules check left to the operator): Trimode had tried COM6 and got *Access denied* while Aether
held it, and Winlink Express offers no FLRig, Hamlib or OmniRig. Trimode reports its channel to
the Winlink system from its own settings (3591.5 kHz) whatever the radio is on (7101 kHz then).
**ADR-0102 (the author's decisions, 2026-11-07):** a program's call goes in the bandwidth its `BW`
chose — the adapter sets the control API's `connect` `keep_bandwidth` once the program has said a
`BW` (`HostState.bandwidth_asked`), `Station::connect_keeping` then skips ADR-0035's move and logs
*calling X at 2300 Hz, as the host program asked, though it was last heard running 500 Hz* — and
ADR-0058's four-try fallback to 500 Hz now applies to program calls too (it had excluded
`host_hz`, so Winlink Express, which always says a `BW`, never fell back). The "moved for this
call" bit waits, by decision, until wrong memories show up again. **The undocked signal window
has a Busy lamp and Tune** (2026-11-07, the author's ask from the field): `#lamp-busy` follows
the `metrics` events as the panel's does, `#btn-tune` is the `tune` method (10 s, a second press
stops), a refusal shows on `#signal-said` for 8 s; the small views drop the mark and the live
dot and say *On top*, so their header is one row down to ~440 px on Linux, and their least
width is 500 (Windows' fonts are wider). Tested against a stand-in modem through Playwright's
`routeWebSocket` (a dry run's silent loopback never settles the busy detector, so it refuses a
tone). beta.138 was tagged on 2026-11-07 between the day's sessions: 13:53Z ran beta.137 (no
ADR-0102, so the mobile called at 500 Hz from memory), 15:01Z and 15:05Z ran beta.138 (the
program's call went at 2300 Hz).

**The sessions of 2026-11-07 (mobile ↔ gateway, 40 m, both sides with audio, `[host] trace` on;
beta.139 adds the panel's Light button and a maximized small view going to Full).** Read, not
yet acted on — the author's calls. (1) *The slow disconnect is Trimode's*: Trimode writes FQ
(3 bytes), the adapter says `BUFFER 0` once it is acknowledged, and Trimode sends no
`DISCONNECT`; Winlink Express hangs up 30 s after FQ ("Forced disconnect. B2 requested
disconnect with break"). Trimode logs *Starting Vara disconnect on confirmed sent* and
*Finished…* in the second it writes FQ, then *Starting the disconnect timer* (it waits for the
client). ADR-0096's guess — one `BUFFER` check when its RMS Relay link closes — is disproved:
at 13:54 `BUFFER 0` came 4 s before the Relay link closed and Trimode still did not hang up.
Untested reading: a check of the buffer at once after FQ, which the adapter's `BUFFER` (bytes
not yet acknowledged) cannot pass. The October bench (Trimode's logs of 2026-10-07) never tested
it: there the *client* sent `FQ` and hung up itself 2 s later — whoever sends `FQ` hangs up, and
Trimode sends it when the client has nothing to send (collecting mail). Trimode's fallback
*disconnect timer* is 6 min. The test owed: a client with an empty outbox and mail waiting,
strong and weak. *No PTT from Vara … hung* (Trimode's ABORT 10 s later) came on 2 of 7 connects
(bench 23:13, 2026-11-07 15:01), both when Trimode had seen the modem key earlier in the same
run, 24 and 13 min before; never on the first connect after it started the modem; the host
trace at a connect is the same in all. Guess, untested: it times the last finished transmission
and the adapter says `CONNECTED` before its acceptance keys — reproduce on the bench (connect,
wait 15 min, connect) before any change. In Winlink Express's log an indented line is one it sent, an
unindented one it received. Trimode's ABORT at 15:02:06 was its own *No PTT from Vara.
Connection appears to be hung* (logged 1 s after `CONNECTED`, though it had keyed), the only
one of the day, 30 s after the operator changed its channel to 7083.5 kHz over Google Remote
Desktop (`FA007082000` 15:01:23–15:04:24; the 15:01 calls were on 7082). Trimode re-sends the
FTDX10's whole setup (mode, filters, the USB sound card's `EX` routing, `FA`) at every
`LISTEN` cycle, ~13 times a minute, scanning off. (2) *The
unanswered probe*: heard at the gateway, refused because it landed in one of Trimode's
half-second `LISTEN OFF` gaps (every ~3.6 s, scanning off too); a call is retried into a
listening window, a probe goes once. (3) *KK4ODA-1's audio*: its FTDX10 USB codec lost 3.4 s of
capture in a five-minute 2300 Hz session (89 skips; ~50 ms per five minutes idle or at 500 Hz;
`machine_late_ms` 43 on 4 cores; the mobile, 22 cores, none), and its transmissions reached
the mobile with dropouts inside the long tone frames (timing slips of ~20 ms with a 5–10 ms
envelope notch, found by the best symbol timing along a 40 ms-symbol frame): the mobile never
decoded three acceptances (the call failed after Winlink Express's 4 tries, 76 s, before
ADR-0058's move could come) and the gateway's rung-5 data failed until re-encoded, 2.5 min to
the welcome; the mobile's frames reached the gateway clean. Google Remote Desktop, with audio,
was connected to the gateway throughout (the author); idle and at 500 Hz the losses were small,
so it is a suspect with the 2300 Hz load, not proven: the next session without it says. The
bandwidth redesign ("narrower of the two") waits for a clean 2300 Hz session. **Built the same
day (the author's go):** `BUFFER`, `metrics`/`status.queued_bytes`, the panel's Queued and the
close warning count the application's own bytes before compression, not yet acknowledged
(`PayloadMark` per flush, `Station::queued_bytes`, rounded up so 0 means all acknowledged; with
compression off the link's count as before) — it does not change *when* `BUFFER 0` comes, so it
is not the disconnect's fix; and an operator's probe unanswered goes once more before it is
reported (`PROBE_TRIES` 2, `ProbeTry`, `probe_outcome`/`advance_probe` in the daemon — the engine
and its vectors unchanged; `status.probe_try` `[n, of]`; the log says `<call>: no answer, probing
again (2/2)`; the panel *Probing KK4ODA-1… 1/2*, *2/2*, *no answer to 2 probes*). A Test's own
probe still goes once. Both readings were tested on the Trimode bench the same afternoon (next
paragraph).

**The Trimode bench of 2026-11-07 (beta.140; `C:\Dev\AetherBench\trimode\`).** Scratch Trimode
1.4.4.0 and Winlink Express 1.8.5.0 (`KK4ODA`, empty Outbox, so Trimode sends `FQ`) over two `[sim]`
daemons; times UTC. *After FQ*: at 15 dB Trimode wrote `FQ` at 17:54:53.93 and logged *Starting /
Finished Vara disconnect on confirmed sent* and *Starting the disconnect timer* in that second, before
the adapter's `BUFFER 3` for it; its Relay link closed 4 s later, `BUFFER 0` came 5.5 s after `FQ`
(with the client's acknowledgement), and Trimode sent no `DISCONNECT`; Winlink Express forced it 30 s
after it read `FQ`. At 0 dB the same, `BUFFER 0` 12.4 s after `FQ`. So Trimode decides as it writes
`FQ`, and a `BUFFER 0` later — before its Relay link closes (the field's 13:54) or after (both bench
runs) — changes nothing. Not reached on the bench: `FQ` confirmed within a second or two (both times
Trimode wrote it 1–225 ms after the slave's slot had keyed, so it went in the next transmission; −5 dB
was not run). *No PTT*: a connect 16 min after the gateway last keyed (its closing identifier, told to
Trimode as `PTT ON`/`PTT OFF`) drew *Vara connection is active, but no PTT is being done* and *No PTT
from Vara. Connection appears to be hung* in the second of `CONNECTED`, the text in the welcome to the
client; 10 s later Trimode restarted its "Vara" (the stub) and reattached — no `ABORT` this time — and
the gateway's session was left with no program (Winlink Express stalled after `FF`). The host trace at
a connect was the same in all three: the acceptance keys first, `CONNECTED` is said during it (the
scanning program's hold, ADR-0051), and that keying is never told as `PTT ON`/`PTT OFF` — the first
`PTT ON` the program hears is the next transmission. Only the time since the last PTT it was told of
differed: none since Trimode started its Vara 8 min before (A) or restarted it 1 min before (B, when the
daemons were restarted), 16 min (C). Open: whether Trimode skips the check in a run with no PTT yet or
measures from the Vara's start (then its limit is over 8 and at most 13 min, from the field). Bench
notes: the scratch Relay did not start Trimode this time (start `RMS Trimode\RMS Trimode.exe` by hand);
Trimode now launches `vara-stub\vara-stub.exe`, not `noop.exe`; Trimode's VARA log has no `BUFFER` or
`PTT` lines, so time them from the daemon's `aetherd.log` against the order of the untimed host trace
(`stderr.log`; test A's is `stderr-testA.log`, October's logs `*.before-20261107`).

**ADR-0103 (2026-11-07, after the bench; the author's go; host adapter only, no wire change).**
A called session whose `PENDING` the program heard now has its `CONNECTED` wait for the
acceptance's `PTT ON` (`acceptance_key` in `host/server.rs`): the program hears `PENDING`,
`PTT ON`, `CONNECTED`, `PTT OFF` — the order it already hears for its own calls — whether it keys
the radio or not, and an acceptance that never keys lets the `CONNECTED` go after
`ACCEPTANCE_KEY_WAIT` (4 s; 12 s since link protocol 13) with a warning. A call whose `PENDING` the program never heard
(`LISTEN` off) gets no `PTT` while it stays off, and once it listens hears `PENDING`, the
acceptance's keying told late, then `CONNECTED` (§5, 2026-11-08: the first build left that case
untold, and the harness's Trimode caught it on a Windows CI runner; `Acceptance` follows the call
whatever the program heard). The closing identifier of a call that came to nothing stays untold. The ADR-0051/0100 holds still apply on top (`held_for_listen` says `PENDING`
again). The log also says when a program opens or closes a data connection (`data port:
connection n …`, `DataEnd`), to see whether Trimode closes its data port after `FQ`. The harness's
host stand-ins fault a `CONNECTED` after a `PENDING` with no `PTT ON` between (a keying told
under a `PENDING` that `CANCELPENDING` withdrew counts for the call told again, §6); note that its
`PENDING_SETTLE` and the key wait are wall-clock while the harness runs 2–5× faster than the
air, so a held `CONNECTED` shows there 4–8 air-seconds after the `PENDING`. Owed: a gateway
session with `[host] trace = true`; the bench's test C passed (next paragraph).

**Test C on beta.141 (2026-11-07 evening, the Trimode bench; times UTC).** Both daemons beta.141,
the scratch Trimode started by hand (its Vara opened data connection 1 at 22:56:13), Winlink
Express `KK4ODA` with an empty Outbox, 15 dB. *Session 1*: call heard 22:58:47.785, the acceptance
keyed at .815, and the host trace read `PENDING`, `PTT ON`, `CONNECTED`, `PTT OFF` (released
22:58:53.606; no listening-window hold). Winlink Express's *radio-only message hub* confirm box,
left unanswered, held its first reply 3 min. Trimode wrote `FQ` at 23:02:03, the adapter had it at
.290 (150 ms after the slot keyed, so it went at 23:02:05.6–07.5); Winlink Express read it at
23:02:07 and forced the hang-up at 23:02:37; the gateway closed 23:02:45.2, and its closing
identifier ran 23:02:45.448–50.407 (`DISCONNECTED` is said on `identified`, a millisecond before
that `PTT OFF`). Nothing keyed at the gateway for 16 min 46 s. *Session 2*: call heard
23:19:36.341, acceptance keyed at .400, `CONNECTED` held at .369 (the end of a listening window)
and said at 37.896 (Trimode held its scan for the `PENDING`); the trace read `PENDING`, `PTT ON`,
`PENDING` (the hold's repeat), `CONNECTED`, `PTT OFF` (42.178). Trimode logged *Vara 2300 connect*
at 23:19:38 with no *no PTT is being done* and no *No PTT from Vara* (beta.140's test C drew both
in the same second), and the session ran to its end: `FQ` 23:20:32–33 (adapter .747, 123 ms
after the slot keyed), read 23:20:37, forced 23:21:07, closed 23:21:14.5, identifier to 19.745.
*Data port*: one connection from 22:56:13 to 23:22:13.869, when Trimode was closed by hand
(`data port: connection 1 closed by the program`); nothing after either `FQ`. So Trimode does not
close its data port to end a session: it keeps it for its whole run, and after `FQ` nothing from it
reaches the modem until the client's forced disconnect, 30 s later.

**The receive filter: reviewed, read, and removed (2026-11-08 … 11-18; ADR-0105, ADR-0132).**
The mobile's TS-480 had its IF SHIFT turned fully left on 2026-11-07, its 2300 Hz signal's top
600 Hz arrived 16–30 dB down, and the panel's estimate of the passband said nothing (its third
fault). The review (`docs/research/receive-filter/`, `00-brief.md` … `08-r5-results.md`) found why
a cut costs (the receivers took the band's noise as flat: fixed by ADR-0104, below), built a reading
from the band's noise (R3, ADR-0105, beta.145), and on 2026-11-17 that reading warned at both
stations on 7.101 MHz with both filters set right: other stations' signals look like a filter. Two
more readings (R4, R5) were judged against criteria fixed before the runs and missed; no reading
that tells a signal from the filter by time clears the station's first half minute on a busy band,
a signal on nearly all the time, or a 500 Hz signal over the 500 Hz channel. **The author's
decision (2026-11-18): remove it** — false warnings would be noise for every new operator, and no
other modem has one. The check is the waterfall: its red lines are the signal's edges, and noise
that fades out inside one is the filter cutting that edge (the manual's *The receive audio*).
Kept: clipping (`crate::clipping`, `metrics.clipping`, `#clip-banner`, the Receive level line);
the channel server's radio (`[stations.<who>.radio]` `rx_filter_hz`, `rx_floor_db`, `rx_gain_db`),
`tools/rxfilter_cost.py` (a Test per cut, paired draws), `tools/bench_cut.py` (each rung through a
cut, decoded by the model) and `tools/passband_witness.py` (the other station's frames as a witness
of the passband): they measure the receivers, not a warning. Gone: `crate::passband`,
`aetherd --passband-trace`, `metrics.rx_filter`, a recording's `passband` section, the Log's
`filter` line, `tools/rxfilter_corpus.py`, the harness's `filter_warnings` column; the review's
scripts run at `b31eb8d`, the last tree with them. A reading of the filter comes back only if it
is simple, robust and passes `05-busy-band.md` §7, Q1 included. In the uploads the mobile is
`KK4ODA` (sessions), `WD5EMA` (P2P) or `KK4ODA-2`; the home station is `KK4ODA-1`.

**ADR-0104, the receivers read the noise across the band (2026-11-08, the author's "do it first"; no
wire change, no configuration key).** Both receivers took the band's noise as flat. Now
`aether_model/phy/noise.py` / `aether-phy/src/noise.rs` `shaped_levels` takes one reading a pilot
carrier or a tone (nepers), smooths it ¼ ½ ¼ and pulls it toward one level by `1 − scatter /
var(level)`: flat where the readings differ by their own scatter, the filter's shape under a cut.
OFDM (`FrameReceiver.noise_shape`, on): each pilot's residual power over the data symbols, scatter
`2/n` (the time filter shares a third of the neighbours' noise), interpolated across the carriers
and scaled to mean 1; each data carrier's noise is `σ²_sym·shape/|h|²`. Tones (`tone.NOISE_SHAPE`,
on; the port has no switch), **at the sync numerology only** (the floor's kinds' data, every kind's
sync blocks): `tone_noise`/`sync_tone_noise`, each tone's median over its noise-only symbols, the
strongest judged against each tone's own noise, read twice, scatter `1/(n·ln²2)`, pulled toward
`noise_level`; **the frame's SNR stays on the one level** (read tone by tone, NVIS floor frames read
1–2 dB high and the rate controller tried rungs the echo kills: +5–6 % NVIS air on the harness with
the same decodes); the detector, contradictions and echo share keep it too. **A fast or four-tone
kind's data keeps one level**: read tone by tone, it lost on ITU NVIS (7 ms echo; tone4x100-51 81 →
74, -75 9 → 3 of 120), where a tone's own smeared, faded symbols count as its noise — found by the
harness (500 Hz NVIS sessions +5 %), not the bench, whose curves hold no NVIS path: **bench a
receiver change on NVIS too**. `tools/bench_cut.py --receiver noise_shape=false` /
`tone.NOISE_SHAPE=false` is the receiver before; `tools/bench_noise_shape.py --family ofdm|tone`
checks uncut paths (`bench/baselines/noise_shape_cuts.csv`, `noise_shape_paths.csv`): Saturday's cut
2300 Hz OFDM rungs 13/16 0 → 30 of 30, 19 0 → 25 (the fast tone rungs stay 6 and 0); 500 Hz 20 dB
cuts tone rungs 0–22 → 18–30; uncut OFDM 1 682 → 1 681 of 2 460 (smoothed without the pull 1 671:
rejected). The phy vectors carry OFDM and tone frames through a receive filter
(`OFDM_FILTERED_CASES`, `tone_filtered`); the tone receive vectors' stand-in noise (seven fixed
tones) reads a shape (soft bits moved, SNRs not). ADR-0043's interferer tests compare against a
receiver with the shape off too. Harness (paired by draw against the build before): every scenario ×
2, 122 → 121 passed, air ×1.003, Test rates ×1.000; the cut grid ×1.000, Saturday's 2300 Hz message
+7–16 % (the harness's Saturday keeps the mobile's 15 dB chain floor, which caps the gain); **500 Hz
NVIS about +5 % on the three edge-of-budget scenarios** (two passes of 18 draws for each half: OFDM
half +0.8 %, tone half +1.7 %, both +5 %, mostly `80m-agc-carrier-inside-500`): the receiver decodes
rung 5 a little more there and the rate controller tries it more — owed to the controller's review;
the author chose to ship both halves with it (2026-11-09). One harness build repeats only 2–3 of 18
runs to the second: judge a few-percent difference on two passes of each build, and split a change
to find its half.

**RadioPost, and one modem for both systems (2026-11-09).** RadioPost (`KK4ODA/RadioPost`)
reaches Aether through its modem interface (RPMI, its RP-4), which maps onto the control API. The
author asked whether to fork Aether for it. The answer: no fork. Aether stays one modem that doesn't
care which application runs on it, and RadioPost is another program beside the VARA port and the
KISS port, because a gateway operator moving from Winlink will run both on one radio.
**ADR-0106 (built the same day)** is what that needs. A program *claims* callsigns
(`station/claims.rs`; the control API's `claim`, starting with answering off). The first claim on
a callsign holds it, and a claim ends with its connection: `ControlHandle::open` gives each
WebSocket client and each host program a `Connection`, every request is stamped with it (never read
from the client), and dropping it sends the modem a `closed` command. A call is answered only while
its callsign's holder listens, and a session belongs to that holder: `owner` on state events and in
`status`, `may_act_on_session` for `send`/`disconnect`/`abort` (`not_owner`). A program calls only
as its own callsigns (`connect_for`, `claimed`). The host adapter's `MYCALL`/`LISTEN` are its
program's claim (`LISTEN` sent with `ControlHandle::tell`, not waited for: a thread blocked a slow
pass would hold back the `PTT ON` a host-keyed program keys on). While a host program is attached it speaks for the station: the station's own
callsigns it does not hold are not answered, as when `MYCALL` replaced them. `status.own_callsigns`
is what `callsigns.set` edits, and `callsigns` is the union. Debug mode uploads only the sessions
the host interface owns. A test modem in `host/server.rs` stamps `owner` on state events that do not
say it, so `"owner": null` is the panel's session. `two_daemons.rs`
`a_host_program_and_a_control_api_program_share_one_station` runs both kinds of program on one
daemon.

**The first RadioPost session on the air and ADR-0107 (2026-11-12).** KK4ODA (the mobile's
RadioPost client) called KK4ODA-1 (RadioPost Gateway, automatic control) at 2300 Hz on 7.101 MHz;
both sides uploaded. Neither station moved to 500 Hz (`moves 0`, sidecars 2300): what looked like
500 Hz were the gateway's answers, all tone-floor control frames (400 Hz wide), because the mobile
heard it at about −9 dB and the gateway had no data to send. The stall: two Setup saves restarted
the gateway's Aether at 23:14/23:15, RadioPost's Aether adapter kept RadioPost Gateway's connection
open with no Aether behind it, so the gateway never claimed again (`status.claims` `[]`), and Aether
answered the call to KK4ODA-1 — also its own Setup callsign — itself; the 338-byte opening crossed
in 300 s (rung 5 tone100-153 failed four rounds at −9 dB, then rung-2 pieces: the rate
controller's, a data point for its review) and reached nobody. The mobile's RadioPost client left
Aether at 00:55:54 with no disconnect or abort reaching it (why is not in Aether's files: the
author had no RadioPost log), and the session ran on owned by nobody until the author's Abort at
01:00:43. Fixed in RadioPost (RP-4 0.6.0 §2.1: an adapter that loses its modem closes the host's
connection, and the gateway's own retry claims again). **ADR-0107** (the author's answers):
under automatic control only a program answers calls — a call to a callsign no program holds is
not answered, a probe to it is (`answers_call_for` beside `answers_for`; `status.not_answering`;
the apps chip says *not answering <call>*) — and when the connection that owns a call or session
closes, a call stops and a session closes as `disconnect` does (`connection_closed`). The harness
runs no station under automatic control. In the uploads, RadioPost's client is `RadioPost client
0.1.0-beta.6` and its gateway `radiopost-gateway 0.1.0-beta.6` in the `claims:` lines. **The
next four sessions (01:20–02:00Z)**: three gateway sessions crossed both ways (500 Hz twice, then
2300 Hz at transmit level 0.1); the P2P call at 01:55 reached KK4ODA-1 with no program holding it
(RadioPost Gateway stopped at 01:52, no client listening) and Aether answered it itself under the
P2P profile's local control; and at 01:20 the mobile's RadioPost connection to Aether ended 35 s in
with nothing sent first, as at 00:55:54 — both a few seconds into one of the mobile's own 2300 Hz
transmissions at level 0.25, cause unknown. So a control connection's close now carries why it
ended (`Connection::ended_because`, `carry_websocket`: the client's close says nothing, a failed
read or write says how, the modem stopping says so), on the claim's *has gone* line or a `control:`
line of its own; RadioPost keeps `radiopost.log`/`gateway.log` and its Aether adapter says why its
WebSocket ended. The suspect, unproven: the short socket read timeouts on Windows (10 ms in
RadioPost's adapter, 50 ms here), which Microsoft documents can lose data. **Proven by the next
day's logs (the gateway's upload of 2026-11-12 23:55Z):** a read whose timeout runs out on Windows
can fail with `ERROR_IO_PENDING` — "Overlapped I/O operation is in progress. (os error 997)" — not as
a timeout. Aether's control server ended five connections on it (20:29 twice, 22:56, 23:06 and 23:53),
RadioPost Gateway's adapter four (14:00, 17:26, 17:30, 19:48), each costing the gateway its claim for
about 5 s; none fell in a session that day. Now no server here reads a socket with a timeout:
`crate::polled::PolledStream` reads it from a thread of its own with plain blocking reads and hands
the serving thread what came in, waiting at most the poll interval and then reporting `TimedOut`
(the kind every loop already waited on), writes straight to the socket, and shuts it down when
dropped. The control API's WebSocket (`READ_WAIT`, 50 ms), the host program's command and data
ports and the KISS port use it. **A connection ended from another thread goes through its
`Closer`** (`PolledStream::closer`): beta.154 shut a copy of the socket down instead, and on
Windows that does not end a blocking read waiting on another copy, so the host port's takeover
("the one attached would not let go") and the KISS port's `disconnect` never took — CI's Windows
runners caught both tests after the release. The closer marks the connection ended, which the next
read sees within its wait, and shuts the socket down for the other end; the accept loops build
the `PolledStream` and keep its closer. A reading thread can outlive its connection on Windows
until the other end closes; it holds a buffer and nothing else. rigctld and FLRig keep their request
timeouts (a timeout there drops the connection, never reads it again), as does the channel link's
120 s (any error ends it). RadioPost's adapter needs the same change in its own repository.

**Callsigns, made plain (2026-11-12, ADR-0108; the author: "whatever simplifies things the
most").** An audit found:
- two rules for one idea: a host program spoke for the station, a RadioPost claim did not;
- RadioPost's guides asking for the program's callsign to be typed into Aether too;
- `engine.my_call`, which keeps the last call's or probe's callsign, leaking into the header, the
  Beacon, KISS datagrams and files' names;
- ADR-0057's *Answer as it too* offered for a gone program's callsign.

The author's answers:
- **Any claim, on either port, speaks for the station.** `answers_for` checks for any claim, not
  only the host's: the station's own callsigns no program holds rest until the last claim ends.
- **Setup step 1's box reads *KK4ODA-1 · RadioPost Gateway*** while a control-API program holds
  callsigns (`applyCallsignOwner`, `programCallsigns`, live from `status.claims`; *Host* with Host
  programs ticked, as before; a placeholder callsign stays editable).
- **The box follows the claim**, not `LISTEN`.

The fixes that went with them:
- `status.callsign` is `Station::callsign_in_use` (the session's, else a program's, else the
  station's own).
- The Beacon, datagrams, a Test's recording name, an idle recording and the zips use
  `Station::station_callsign` (Setup's first, as Connect does).
- A call to a callsign a program held since start and nobody holds now is a mismatch, `what` =
  `program` (`gone_holder`, `note_program_gone`), naming the program, with no offer to answer it.
- The panel refreshes status on `claims` log lines.
- RadioPost's guides stopped asking for callsigns to be copied into Aether.

**The programs' logs in the shared zips (2026-11-12, the author's "can we include those files
automatically").** A control-API program offers its own log with `share.include {path, app?}`: an
absolute path to a `*.log` file, no `..` (`share::offerable`), remembered in `program-logs.json`
beside the configuration (`share::ProgramLogs`: eight, the newest offer first, forgotten 30 days
after the last offer) so that the zip made after the program has gone still carries it. Every zip
(`share.prepare`, debug mode) takes each log and its `<name>.old` sibling when written in the period,
under `programs/` (a second `radiopost.log` is `programs/2-radiopost.log`), leaves one over 8 MB out,
and says which in `README.txt` (`Gathered::programs_line`). RadioPost's Aether adapter offers the
client's `radiopost.log` and the gateway's `gateway.log`; RadioPost keeps correspondents' addresses
and subjects out of those files (the author's choice), so they follow the rule that a log never
holds what was said.

**`BUFFER` said again (2026-11-13, ADR-0109; the author's go, from RadioPost's Mercury adapter).**
Pat's VARA driver (Pat-Vara 1.2.0, `vara/conn.go`) waits on `BUFFER` lines alone while it waits for
room and for its last bytes to go, and gives up after a minute with none ("write: buffer timeout");
the VARA port said `BUFFER` only when the count changed, and the count stands still while a burst
waits for its acknowledgement, up to two minutes on the tone floor (ADR-0033). In the program's own
session a count above zero is now said again after 50 s unsaid (`BUFFER_REPEAT`, Mercury's figure;
`HostConfig::buffer_repeat`, which tests shorten). Mercury found it on the air (its issue 397).
The scenario harness's `host a pat` stand-in waits as Pat does, on the wall clock; `realtime = true`
holds a scenario's channel to the wall clock, since at several times real time no wall-clock
wait can run out. `80m-pat-fade-500` (a 40 s fade as Pat writes) passes, and fails without the
repeat. `max_speed = N` holds a scenario to N times real time: the six scenarios with a Trimode
stand-in run at 3, because the stand-in scans in air time and the host port's `LISTEN_ON_SETTLE`
(0.3 s) is wall-clock — at ten times real time a 3 s listening window was under 0.3 s, the held
call's `PENDING` never went, and `40m-trimode-gateway-2300` failed CI on whichever runner was
fast, whatever the commit (2026-11-21).

**Fuzzing (2026-11-13, the author's go).** `core/fuzz/` holds cargo-fuzz targets for the parsers
that take outside bytes: `air_frames` (every link decoder on one payload), `datagrams` (fragments
through `read_fragment` and the `Reassembler`), `inflate` (the `Decompressor`), `kiss` (the KISS
`Decoder`, `classify`, `guess_client`) and `vara_commands` (`HostState::command`). Its own workspace,
not a member of `core/`: libFuzzer needs nightly (`cargo +nightly fuzz run <target>`, its README), so
CI does not run it; what a fuzzer finds is fixed with a unit test in the crate it was found in.
`link_engine` runs two granted engines in a session over an air the input steers (frames lost,
altered, put on the air by anyone, time passing, aborts; each frame one the PHY could hand over)
and checks that while frames are only lost what each delivers is the start of what the other
sent; `phy_receive` damages a rendered control frame and data frame and feeds them to a
`StreamingReceiver` (slow: `-s none`, `-fork=N`), and checks that undamaged they come back whole
however the audio is cut (the receiver hands a frame over up to 0.2 s after its end, by the cut:
the signal ends 0.3 s after it). Each check was shown to fail on a planted fault (a missing block
skipped; a block's audio past 2,048 samples dropped). Writing `inflate` found that
the `Decompressor` had no bound on what it handed over: a stream may now grow to 100 times what came
off the air and 1 MiB more (`MAX_EXPANSION`, `GROWTH_SLACK`, ADR-0110), past which it is refused as
a malformed one is.

**RadioPost mail on a steady 80 m path (2026-11-12 14:08–14:29Z, read 11-13).** Four sessions
from the mobile (KK4ODA: RadioPost client, TS-480 at 65 W into a screwdriver, keyed by RTS) to the
gateway (KK4ODA-1: RadioPost Gateway, FTDX10 on CAT, 50 W, T2D) on 3.590 MHz, beta.150 at both
ends, both sides with audio. Session 1 failed in RadioPost (`ERROR unknown-post-office`); the
others delivered five messages, among them 22.5 kB at 500 Hz in 465 s and 22.6 kB at 2300 Hz in
183 s: on this path 2300 Hz was 2.5 times as fast. The gateway read the mobile at +4.3 to +5 dB, and
the mobile read the gateway about 5 dB higher. Timing was clean: no overlap, 0.556 s the least clear
air, answers 64–165 ms into their slots, loop latency 57 ms each way, every call accepted at its
first try (11–12 s on the floor), a single 28 ms capture skip in a session (the 11-07 losses at
2300 Hz did not recur), receive filter clear at both ends, no clipping. Found, each the author's
call: (1) **C1 holds the climb by a hair** (the rate controller rule applies: evidence for a
review, no patch). C1 replayed on the sessions' frames (`docs/research/rate-control-3/00-brief.md`)
repeats their choices, 21 of 21 transmissions at 2300 Hz and 50 of 54 at 500 Hz. At 2300 Hz the try
of rung 12 decoded 4 of 4 and lost its verdict by 1.2 % (136.5 against rung 11's 138.2 bytes a
second of exchange): the prior, worth two frames, still rated rung 12 at 0.77 though the family's
offset had moved 2.5 dB over the session's successes, and the try's own frames had aged by half. The
wait then doubled to twelve transmissions and the session ended first; rung 12 carries 12.7 % more.
At 500 Hz the try of rung 11 lost by 1.4 %, and from 117 s C1 rated rung 11 above rung 10 but could
not choose it, its frames under the prior's two and the doubled wait holding the next try until
194 s. Its prior on 500 Hz rung 12 (0.01–0.03) was right: 1 of 9 decoded. (2) **The
keyed-audio watch warned falsely at the mobile** ("may not be transmitting", 14:18:35). The
TS-480's receive audio while keyed drops 16–25 dB in 1–2.8 kHz but only 2–4 dB below 600 Hz, where
60/120/180/300 Hz hum from the interface stays. The watch's whole-band level put 11 of 62
transmissions inside its 6 dB margin; read over 1–2.5 kHz, none, with at least 12.6 dB to spare.
The FTDX10 drops about 60 dB either way. **Fixed (the author's go):** the watch measures in
`keyed_audio::BAND_HZ`, 1–2.5 kHz (a fourth-order Butterworth each side, its state run on from block
to block, `KeyedAudio::level_db`); the causal filter on the same recordings: 0 of 62 unchanged, the
least fall 11.9 dB, and the dead key of 2026-11-02 (KK4ODA keying RTS on the FTDX10's CAT port,
`20261102-203126_KK4ODA_KK2ODA`) reads +1.4 dB in the band as over the whole audio, so it is still
said. The log line says the levels are the band's. (3) The Windows 997 drops (above). Tool fixes the same
day: `rung_reading.py` reads protocol 12's control frames, `two_sides.py` judges an open window
by its length; `rung_reading.py` does not finish on a session over 256 data frames (the sequence
number wraps; a task of its own). The README's *On the air* section (2026-11-13) is these
sessions: `tools/air_figures.py` draws its three images from the gateway's two recordings
(`uv run --with matplotlib`). Drawing them showed broadband energy at 300–650 Hz in every one of
the mobile's transmissions, at 500 Hz 2–3 dB under the data's own density while the gateway's
AGC held the noise ~14 dB down. The mobile's recordings show none in the gateway's transmissions,
so it is in the mobile's transmit audio, not Aether's waveform. Cause not found (a live
microphone or the interface's audio would do it).

**The rate controller's third review: the 2300 Hz air guesses closer (2026-11-13, ADR-0111).** The
author asked whether C1's guess for an unmeasured rung (the AWGN curve 3 dB under the reading,
worth two frames) was too cautious. `docs/research/rate-control-3/`: Gate 0 (`tools/c1_replay.py`
replays C1 on a two-sided session; a reading calibration; the oracle on the strong paths) found
the prior 3 dB too cautious on clean paths and not cautious enough on fading ones, and the strong
2300 Hz paths 22–23 % under the best rung held throughout, mostly where C1 starts and how slowly
it climbs on a short transfer. Gate 3 on the oracle (ten draws of 26 scenarios, paired with today's
on the same draws): the try candidate (the prior stepping aside, no doubled wait after a clean
try, no aging during a try) fixed the 11-12 near miss but not the gap; a 1 dB margin closed the gap
but lost the 500 Hz NVIS gateway tests (the client kept going back to OFDM under a 7 ms echo),
with the family offset's gain doubled too. **Adopted:** 1 dB and a 1 dB family gain on the 2300 Hz
air only (`WIDE_PRIOR_MARGIN_DB`, `WIDE_FAMILY_GAIN_DB`, `GrantedEngine._air_guess`,
`RateController::for_air`, by the air the capability byte states), the 500 Hz air unchanged:
strong 2300 Hz paths +6.5 % from the best rung, equatorial flutter 211 → 522 bit/s, VARA QRM
719 → 928; three narrow misses accepted (20 m DX Moderate ~3 % slower, the link bench at 0 dB
fading ×1.06–1.07, one RTTY-contest draw that kept returning to a rung the RTTY killed). The
review's bench switches are deleted (`candidate.yml` lives at `1f847c0`); the oracle workflow
keeps `rungs_500`/`rungs_2300` (pin only the rungs near a path's edge) and gained the steady-mail
and start-pair scenarios. **Anything that builds a `GrantConfig` for a real air must state its
capability byte** (`bandwidth_capabilities(params)`): the default reads as 2300 Hz, and the link
bench and the replay tool had been running their 500 Hz stations as 2300 Hz ones. Learned: the
oracle's 500 Hz echo tests (AGC, Trimode) take another course between any two runs of one build
(wall-clock steps), so their flags on a build that does not act there are noise; and two
controllers' rungs per draw (`same data rungs`) tell a candidate's effect from the harness's.

**Aether FM started (2026-11-13; Phase 10, the author's eleven decisions).** The plan is
`docs/research/aether-fm/00-proposal.md` (the research, the alternatives, sections A–L and the
Decisions table), its numbers from a scratch model in `01-measurements.md` with the frozen
scripts in `scratch/` (estimates, not benchmarks: step 10.2 replaces them). Decided: this
repository and one application (an `aether-phy-fm` crate, one daemon per radio); HF's daemon
moves behind a `Phy` trait first, proven unchanged (step 10.1, ADR FM-2); SC-FDE with the NR
LDPC; granted slots and the rate controller carried over; the far station calibrates the level
(a ladder in the call and the acceptance, then a two-level probe on the data); the callsign in
the digital signal, no Morse; legacy packet (1200 AFSK, 9600 G3RUH, FX.25, IL2P, AX.25
connected mode) from the start, from public specifications only; VARA FM compared only against
its published figures; RadioPost through RPMI. Thirteen ADRs (FM-1…FM-13, numbered from
ADR-0112 as written) come before any FM code; the steps and gates are in `docs/ROADMAP.md`
Phase 10. RadioPost's side is merged there (RP-0 §9.4's modem names with `aether-fm`, RP-5
§4.4's FM channels, RP-7's VHF rows, design D39). Owed before the radio recordings (10.2b): a
dummy load and an attenuator.

**The PHY boundary (step 10.1, ADR-0113, 2026-11-13).** The station holds one `Box<dyn Air>`
(`core/aetherd/src/air/`): `info` (audio rate, bandwidth, the ordinary data frame, rungs),
`timing` (the engine's `PhyTiming`), `ladder`, `take_block`/`listen_next` (the air takes a captured
block and the station feeds the receiver its pieces in today's order: the muted part, the end of
the transmission, the rest), `render`, `sense`/`sense_mut` (`ChannelSense`: the busy detector on
HF), and HF's optional abilities (`moved_to` a bandwidth, `receive_offset_hz`). A frame reaches the
station as a `HeardFrame` (times on the station's clock, the air's own frame kept for
`FrameDecoder`) and an announcement as an `Arrival`. HF's air is `HfAir` (`air/hf.rs`, with
`phy_timing`); the panel's busy readings come through `Station::channel_sense`. The offline tools
(`--replay`, `--busy-trace`) and `capabilities` still use HF's parts. **A
refactor of the station is proven by `core/aetherd/examples/air_identity.rs`**: two real stations
through a seeded channel in ten sessions, every event, frame report, keying tag, delivery and
received byte and a hash of all audio printed; build it against a worktree of the commit before
(`CARGO_TARGET_DIR` of its own, the file copied in) and against the change, run both
(`AIR_IDENTITY_SAMPLES=960` for the daemon's block), and `cmp` the outputs. The replay tools never
run the station, so they cannot prove such a change.

**Aether FM's model, bench and ADRs (2026-11-14, the author asleep: "work alone").** FM-3 to
FM-13 are ADR-0115 to ADR-0125, all proposed, each with what it removes and its criteria set before
any run (FM-4's W1–W5 and the floor's 2 dB, FM-5's C1–C8 with C8 an ablation: a part that fails
nothing when taken out goes). The FM channel model is `model/aether_model/fm/`: `channel.py`,
`measure.py` (the one measure for recordings and the model) and `signals.py`. Its conventions are
ADR-0115 §2.2:
- 48 kHz real audio;
- CNR in a fixed 16 kHz whatever the IF;
- modulation in units of the rated deviation;
- every stage block-exact, positions taken from absolute sample counts (the clocks, the squelch's
  1 ms decisions, the RF offset), never accumulated per block;
- one `SeedSequence` spawned per random stage.

`tools/fm_bench.py` makes, plays (VOX, RTS or DTR), analyses and models a 117 s test sequence.
`docs/research/aether-fm/02-recording-plan.md` is step 10.2b's procedure, and
`bench/baselines/fm_model_uncalibrated.csv` the model before Gate 2. **Measure SNDR only after a
key-up has settled:** one Welch segment with no carrier among 140 caps a coherence estimate near
18 dB. Regulatory readings confirmed by the author (2026-11-14): ADR-0122 §4 and ADR-0123 §3. ADR-0122: an audio
modem through FM is F2D, authorized by §97.307(f)(8), not by Part 97's definition of data. ADR-0123:
an ASCII callsign inside the data emission as §97.119(b)(3)'s identification; on FM a Morse tone is
MCW, not CW. Gate 2 waits on a dummy load and an attenuator (risk R18).

**The harness's air clock (2026-11-15).** `channel.progress`, the clock `session_matrix.py` takes
every step by, moved once a second of air: the RMS Trimode stand-in's half second deaf lasted to
the next whole second (deaf 1 s in every 4, each window from a whole second), and every call into
an idle stand-in had its first try decoded inside one (13 of 18 calls on ten draws; the calling
bench saw 47 of 48). It moves every 0.1 s now (`PROGRESS_EVERY` in `channel_server.py`;
commands are still read once a second); the stand-in is deaf 0.5 s in every 3.5 and draws its
first dwell from the seed, so a call placed a fixed time into a script meets the scan at another
phase on each draw; a first call takes 12 s where it took 18–50, and `transfers` times are to the
tenth. Left for the calling bench: in the 2300 Hz gateway scenarios a call's next decoded try
comes 10.5 s after a lost one, three of the stand-in's cycles exactly, and is lost too (calls of
41 s); the real Trimode's cycle is about 3.6 s. `bench/baselines/scenarios.csv` is all 64
scenarios × 3 draws on this runner.

**The capped call (2026-11-16, ADR-0126, link protocol 13, beta.160; the author's call bench,
`docs/research/calling/`).** A call is `call_tries` tries (`[radio] call_tries`, 2 by default;
6, 8, 10 or 15 in Setup step 4; schema 14), each the connect request in the robust OFDM data
frame (C, answered in OFDM), tone-24 (S, answered on the floor) or both back to back (H, the OFDM
part stating one to follow; answered in OFDM only if that part was read 6 dB over the control
threshold), chosen by the SNR the station last read the one it calls (`Station::heard_lately`,
15 minutes → `GrantedEngine::connect_heard`): not heard H×N, heard strong C C C + S×(N−1), weak
S×N. No random wait between tries; before the last a silent 15 s pause plus a uniform part up to
that try's length, and the last try grants the top gap level (a slow station is reached). The
acceptance is `AcceptFrame`, an ANSWER control frame with session field 0, named by the whole
session number and the caller's code (CRC-32 of the packed callsign, low 7 bits), carrying the
called station's level, SNR, bandwidth, version, compression, turnaround and identifier. A
both-ways try heard again is accepted on the floor (the OFDM acceptance was lost: a VOX hold, an
echo). ADR-0058's move to 500 Hz needs more than four tries. Deleted: the alternating eight tries
and their random wait, `connect_retries`, the CONNECT_ACK data acceptance, ADR-0056's
`floor_answer_margin_db`, the `capped_call` switch. The harness A/B (§8, §9) is in
`02-capped-call.md` §6–§7; its accepted costs: an unheard 500 Hz station is not reached on two
tries, a lost OFDM acceptance costs the pause (first calls of 40–45 s on VOX/NVIS paths), a
hidden loser's tries and identifier fall on the winner's start, and the acceptance's OFDM reading
starts strong sessions at rung 19, which the daemon tests' loopback decodes only by combining
(those tests call `below_64qam`). The host adapter's `ACCEPTANCE_KEY_WAIT` is 12 s: a both-ways try
is taken at its OFDM part, 5.4 s before its tone part ends and the acceptance keys.

**The identifier in the data signal (2026-11-16, ADR-0127; schema 15, no wire change).**
`[radio] identify_by = "morse" | "data"` (live, in profiles; Setup step 4's *Identify by*, the
Morse speed shown only for Morse) says how a station identifies; `cw_id` and a US callsign still
say whether, and a host's `CWID ON` means "identify" by the station's choice. The data identifier
is an *identification frame*: a DISC with session field 0, six 7-bit ASCII characters
(`IdentFrame`, `identification_frames`, `ident_callsign` = `cwid::sent_as`; two frames back to
back for 7–12 characters), in the family of the station's last frame (`sent_floor`), in the
Morse identifier's place by every ADR-0075 rule (`SlotTransmit.ident_frames`,
`Action::Transmit::ident_frames`). The length declared is the floor's (3.5 s, two 6.5 s) whatever
the closing's family; a master that decodes its slave's last frame keys its own after it.
Receiving: the engine's `ident_heard` event, the daemon's `ident:identified <call>` log line, the
`ident` frame report and the heard list's `identified`. The gate judges the frames as data at the
dial and refuses one naming another callsign (`wrong_identifier`, code `identifier`). The harness
writes `identify_by` for a schema-15 daemon (`session_matrix.py --identify-by`) and
`identifier_faults` judges the frames as Morse. v0.2.0-beta.161 carries it (the shell's
`SCHEMA_HISTORY` line `("0.2.0-beta.161", 15)`).

**Scanning (2026-11-17, ADR-0129, accepted for building; the author asked how RadioPost Gateway
should scan as Trimode does).** The station steps the radio itself for the connection that asks
(`station/scan.rs`: `scan.start {dials}`, `scan.stop`, `status.scan`, the `scan` event), never a
program cycling `listen`. It does not move while a frame is announced and unreported, a contact is up,
something of the dial is queued, or the identifier is owed there (`dial_movable`, shared with
`tune_to`). A move restarts the receiver at once and after `move_deaf_s()` (a recording's `hop`
event, followed by `--replay`), so a call heard on one dial is never answered on the next; the
second start has the longest tone frame of silence behind it (`Air::listen_after_silence`, §12), so
a try begun on the new dial before the station got there is read from its later sync blocks, not
only noticed (`scratch/prefix.py`). **Since §11** (the author's design after S4 failed: a quiet dial is left after a short
listen): the dwell is `move_deaf_s()` + `NOTICE_LISTEN_S` (3.5 s) = 4 s, and a SplitMix64 draw up to
`DWELL_JITTER_S` (1 s) so a round never keeps in step with the caller's tries; an arrival or an undecoded
report at `NOTICE_CONFIDENCE` (1.1) or more is a try under way and starts a linger of the caller's
gap (`call_gaps().0` + `call_deferral_s()` + the move, 19.2 s; under 1.1 an announcement only holds);
`scan_s` = `must_last(n, dwell + jitter, linger)` = n × 5 + 2 × 19.2 rounded up; at most `MAX_SCAN_DIALS`
(4) dials. Measured in `docs/research/scanning/02-sense-and-stay.md` (`scratch/notice.py`: the
stream announces a try's middle or end sync block as an arrival; noise reached 1.07 in 20 min;
`scratch/sense_timing.py`). A dial reading taken before the one the station holds is not taken
(`radio_reads.rs`: one asked just before a move came back with the old dial). **A move the radio
does not answer keeps its dial** (§13, report 18 §3: the FTDX10 missed a read-back 5 ms after its
release and the scan ended for the day): `PttError::Refused` (the dial read back is another, an
Icom's NG, one of Hamlib's soft errors from rigctld, an FLRig fault) drops a dial at once; any
other error is a miss — the receiver starts again as after a move, the scan keeps its place a
dwell, the next dial reading says which dial the radio is on (neither is the knob), and the dial
goes after `UNANSWERED_TO_DROP` (3) misses in a row. The operator wins:
another connection's `frequency.set`, the knob, or the panel's Stop (a claim-less `scan.stop`, `why`
`operator`). `connect {call_s}` makes `tries_lasting` tries and answers `tries`. The first design's
timing model is `docs/research/scanning/00-timing.md`, its harness results (S4 failed: a scanning
gateway took 11 of 20 weak calls a fixed one took 19 of) `01-results.md`. **The harness has dials**: a daemon on a channel
server greets `AEC4` and gets `ChannelRig` (keys nothing, has a dial; message 8 both ways); the
server joins only stations on one dial, counts collisions per dial and judges S1 from the air
(`channel_server.dial_faults`, an invariant in `session_matrix.py`); scenario keys `[stations.x]
dial_hz`, steps `scan WHO D,D,…` (held over `tools/control_ws.py`'s WebSocket), `scan-stop`, `knob
WHO HZ`, `tune WHO HZ`, `record WHO`, `connect call_s=N|scan`. The S3/S4 grid is
`docs/research/scanning/scratch/make_grid.py` (calls at ten phases of the cycle) and
`grid_summary.py`. The harness passed the amended scan (`02-sense-and-stay.md` §5–§7; S4's
per-cell count of 8 of 10 is noisier than what it judges, so the pooled count over passes is the
verdict), and RadioPost's side is on its `main` (RP-4 and RP-5 1.1.0, its
`docs/design/03-scanning.md`, W50). Open for the author (ADR-0129 §12): a call that does not last
`scan_s` (the VARA port's hosts, the panel's Connect) reaches a scanning gateway 72/55/43 % of the
time at 2/3/4 dials; a linger covering a call's pause would raise that and lengthen `scan_s`.
**§14 (2026-11-21, for RadioPost's alerts to a scanning gateway's station):** a decoded datagram piece
starts a linger (it had ended one), and a datagram waiting to go out holds the dial for up to `cap_s`
from the move (`datagram_waiting`), so a broadcast's copies are heard whole and its answer goes where it
came from; `frequency.set` still takes a waiting datagram along.
**§15 (2026-11-21):** the `datagram` event carries `dial_hz` (where it was heard whole) and
`datagram.send` takes `dial_hz`: a scan that has the dial sends it there, going there next once its visit
is over (`scan_goes_elsewhere_for`, `datagram_dial_index`); otherwise it goes where the radio is.
**§17 (2026-11-21, the author's "scan stops when the monitor sleeps", which was the scan staying on a
busy 40 m; §16 is report 20's instrument):** what the scan hears and does not read (an announcement's hold, a notice's linger) keeps
it two lingers at most from the visit's first such frame (`Scan::guessed_from`, `unread_until`);
what it reads keeps `cap_s`. Other modes' traffic had renewed the linger to `cap_s` (205 s) a visit.
The harness's QRM kinds never cross the notice's confidence; two weak stations calling someone absent
do (`40m-scanning-gateway-unread-dial-2300`, the runner's `call WHO REMOTE` step).
**§18 (2026-12-05, RadioPost Gateway answering on Aether, Mercury and Data2G on one radio, the
other two keyed through the same rigctld):** the scan does not move the radio, nor go home after a
scan, while ADR-0141's reading says the radio transmits for another program, nor for
`KEYED_ELSEWHERE_HOLD_S` (10 s) after (`keyed_elsewhere_at`, a key more than `OWN_RELEASE_S` after
the station's own release); `scan.stop {"stay": true}` ends the owner's scan with the radio left
where it is (the gateway's stop when another modem's call is arriving).
**§19 (2026-12-06, KK4ODA-1's scan ended at 05:30 for the night: rigctld stopped answering, and
§13's three misses dropped 7.101 then 3.590 MHz):** the station keeps when the radio last answered
anything (`RadioReads::answered_at`: a move, a refusal, or a background question with a value);
two moves in a row unanswered with nothing answered between them are the radio answering nothing,
not a dial: every dial's count goes back to 0, the scan keeps its dials, asks for no move (one
would hold the run loop up to `TUNE_BOUND`), says it once, and goes on at the first answer
(`radio_back`, `end_silence`); no visit line for the wait; `status.scan.radio_silent_since_ms`,
`held` *the radio answers nothing (…)*, the panel's *radio not answering* in amber.
**§20 (2026-12-06, 147 of 147 moves through rigctld missed their `RPRT` within 500 ms while the radio
took every one):** rigctld's `F` waits `RIGCTLD_TUNE_WAIT` (1.5 s); its other commands keep 500 ms.

**VarAC's beacons work through Aether (2026-11-17; the organisers of VarAC Wednesday asked).**
No change to Aether. VarAC 15.0.18's *Send beacons* is `CQFRAME <call>-9 500` on the command
port, never the KISS port; its CQs are `CQFRAME <call>-<slot> 500`. Aether sends the beacon under
that name (ADR-0024) and the other VarAC lists a `-9` under BEACONS. Two beta.161 daemons over
`[sim]` carried it both ways (`host-interfaces.md` §7). VarAC holds its beacon, logging nothing,
while the modem has said `BUSY ON`, and for the five minutes it waits on its slot after *Call CQ*
(the button reads *BEACON PAUSED*). That is what 2026-10-08 saw. VarAC's own command log marks a
beacon's line `(Beacon)`. **Relay notifications pass (2026-11-18)**: a VMail parked at the relay
(*Parking* 1) is announced, when the relay's VarAC hears the addressee's beacon, by a 23-byte KISS
type-1 frame `<SMP>` to the addressee, 10 s after the beacon; the addressee's VarAC shows *VMail
relay notification* and lights RELAY, connects, and the relay hands the VMail over unasked. So it
needs *KISS programs* at both stations. VarAC 15.0.18 refuses a `VERSION` it can parse as under
4.8.8 (a stand-in saying `Aether HF 0.2.0` drew *Please update VARA*); the beta form fails to parse
and passes. A release without `-beta` says `-stable` after its number (the author's decision,
2026-11-25; `host::vara::reported_version`).
**The bench on a second
PC of the author's (user folder `C:\Users\User`)** is not the one above: `C:\Dev\AetherBench\` there
has `varac-a`/`varac-b` (VarAC's program files copied from `C:\VarAC`, never its INI or DB),
`aetherd-161\` (the release's Windows daemon zip), `varac-500-here\a|b\station.toml` (the
`[sim]` pair, host 8300/8310, KISS 8100/8101) and `stub-modem\vara_standin.py` (answers like
Aether's adapter, logs every byte, takes injected lines). Since 2026-11-21 that PC has a Rust
toolchain (cargo 1.100) that builds and tests the daemon; it had none before. Its `C:\VARA` is a real VARA install, so a scratch VarAC's INI is written **before its
first start**, with `VarahfLaunchOnModemConnect=OFF` and `VarahfMainPath` in a stub folder (VarAC
edits the `VARA.ini` beside that path). The INI also needs PSK Reporter upload and self-report
OFF, `CheckForUpdates=OFF` and CAT on a port that does not exist. The relay bench kept both
copies on 14.110 MHz (`LastFrequency`), off the calling frequency, where VarAC relays a VMail, with
`DisableCallingFrequencyQSYSelector=ON`. VarAC rewrites its INI with LF line ends.
`StartBeaconUponStartup=ON` fires a beacon with no click. Without computer use, a button is
clicked by posting `WM_LBUTTONDOWN`/`UP` to its window handle **while no other window covers it**
(WinForms counts a click only if the button is the topmost window at the click's point; move the
two copies apart with `SetWindowPos`, since raising one from a background process is refused).
The accessibility default action (`accDoDefaultAction`) runs Connect's and Ping's handlers, but
VarAC then sends nothing; it is fine for message boxes and the main window's other buttons. The
call box and the VMail's *To* box take typed characters only (posted `WM_CHAR`; a posted
`WM_KEYDOWN` doubles each one); text set through UI Automation shows but is not read. Subject
and message take UI Automation's `ValuePattern`. A VarAC form that opens takes the keyboard
focus from whatever the author is typing in, so read a field back before sending it. The
one-time beacon is a right click on the beacon button, which a posted `WM_RBUTTONDOWN`/`UP` does.

**VarAC in one step (2026-11-18, the author's design; no config key, no wire change).**
`core/aetherd/src/varac.rs` writes `VarAC_Aether.ini` in VarAC's folder: a copy of one of the
operator's profiles (`VarAC.ini` unless another is picked) with only `[VARAHF_CONFIG]`'s modem
keys set (`wanted`: the application's path, Aether's host and KISS ports, KISS on, no monitor
path, and `VarahfLaunchOnModemConnect=ON` at creation only), every other byte kept (`Ini` edits
bytes in place, LF or CRLF as found), the old file kept as `.bak` on an update. The Aether profile
*VarAC default* is the station's settings (or the profile's own, when it exists) with host and KISS
on and, when the VarAC profile's `RigPTTControlType` is anything but VOX/NONE, `ptt.kind = host`
with rules `none` (`aether_changes`). `varac.json` beside the configuration remembers the folder,
the dismissed offer (by key: `setup`, `update:<keys=values>`, `template:<n>`) and the profile's
`TEMPLATE` number: **raise `varac::TEMPLATE` when `aether_changes` changes**, and a station is
offered the update. Control API `varac.status`/`varac.setup {folder?, source?, load?}`/
`varac.dismiss` (`control/varac.rs`); the shell passes `AETHER_APP` (the daemon falls back to
`aether-hf.exe` beside itself). Panel: `#varac-banner` and Setup step 5's VarAC rows
(`loadVarac`, `renderVarac`). The author's decisions: names `VarAC_Aether.ini` and *VarAC default*,
the switch is offered, never made by itself, and nothing is read from VARA's own `VARA.ini`. Found
on the bench with a probe exe (`C:\Dev\AetherBench\vara-stub\probe\`, compiled with the .NET
Framework's `csc.exe`): VarAC 15.0.18 starts the modem with **no arguments** in VarAC's folder, not
elevated, and first writes `VARA.ini` beside the modem's path (`[Monitor] Monitor Mode=0`, `[Setup]
Enable KISS=1`, the two ports); the scratch VarAC hung on close whether or not the modem lived.
**The `VERSION` gate** (`C:\Dev\AetherBench\stub-modem\version_probe.ps1`): VarAC refuses `Aether HF
0.2.0`, `v0.2.0`, `0.2.0 (Aether)`, `1.0.0` and `0.2.0.1` (*Please update VARA … 4.8.8 or higher*)
and accepts `0.2.0-beta.161`, `0.2.0-stable`, `0.2.0+f1ee736` and a bare `Aether HF`: anything glued
to the number. A stable release answers `Aether HF 0.2.0-stable` (decided 2026-11-25).

**RadioPost mail on 40 m to the scanning gateway (2026-11-17, `docs/research/link-architecture/
18-radiopost-40m-beta162.md`).** Nine sessions at 2300 Hz from the mobile (station `KK4ODA-2`,
beta.161, RTS keying, calling as `WD5EMA` or `KK4ODA`) to `KK4ODA-1` (beta.162, RadioPost Gateway
scanning 7.101 and 3.590 MHz), both sides with audio. No overlaps (0.521 s the least clear air);
a 51.9 kB binary at about 920 bit/s at rungs 9–12. Found, each waiting on the author:
- **The gateway's replies are small blocks sent at 64-QAM.** C1's guess at the mobile's 15 dB
  reading put them at rungs 17–19, and 0 of 9 first copies decoded; each block took three copies.
  An OFDM frame is 1.054 s at any rung, so a slower rung would have cost nothing. This is a
  common-case loss in 7 of 7 sessions; the proposal is the most robust rung that carries a
  transmission in the same number of frames (the rate controller rule applies).
- **`move_scan` drops a dial for good on any error.** A read-back the FTDX10 did not answer, 5 ms
  after a release, ended the scan. A no-answer should keep the dial.
- **P2P to the gateway's callsign reaches RadioPost Gateway.** Its welcome carries no client's
  proof, so the calling client leaves.
- **The mobile's declared dial was 3.590 MHz while it ran on 7.101.**

`field_ingest.py` no longer works out a plain session's goodput: the sidecar's counters run for
the daemon's life. On this PC the upload read key is in the user environment; a session started
before it was set reads it with `[Environment]::GetEnvironmentVariable('AETHER_UPLOAD_READ_KEY',
'User')`.

**A short transmission goes at the most robust rung that carries it (2026-11-17, ADR-0130; the
author's decision on report 18 §4, the first change under *The rate controller waits for the
air*; no wire change).** RadioPost Gateway's replies (a block of a few dozen bytes) went at 64-QAM
where C1's guess from the mobile's 15 dB reading put them; no first copy decoded, and each block
took three, half of a short session. Every data frame of a family takes the same air, so a
transmission's new blocks now go at the most robust usable rung of the choice's family, no faster
than it, that cuts them into no more frames than the choice would (`GrantedEngine._carrying_rung` /
`carrying_rung`; `cut` and `block_size`, the cut's own rule, which the new-block loop now shares).
A try's frame keeps its rung and goes first; a try across the floor's edge and a pinned rung are
kept whole; never across a family's edge; first copies only (a block keeps its rung, so copies
combine). C1 learns at the rung frames went at (the block's `origin`), so the choice, never sent
at, keeps its guess: a short block no longer measures it, and when a short block opens a long
transfer on a path the guess overrates, the first full transmission pays a round where the short
block paid copies (ADR-0130 §5; the review's question, not this rule's). Link bench: the 217 points
with nothing eased identical, eased points ×0.978. Harness, 14 scenarios × 3 draws against
`87bc2e4`: 40 → 41 of 42 passed, no radiated overlap, air ×0.960, short-reply exchanges 5–23 %
shorter, bulk mail unchanged. Two tests moved to transfers that still exercise them (ADR-0128's
variant J, ADR-0073's header). `tools/c1_replay.py` counts a transmission under the choice in its
family apart (`below`). To find what part two harness builds on one draw, compare the sidecars'
`sent` data frames (mode, RV, seq) in order: the first difference says whether a rule acted or the
draw did.

**The MER tool and ADR-0131 (2026-11-17, issue #15; the author's "start on 1 and 2", then
"de-rotation only").** `tools/mer_reading.py` (`field` over recordings, `sim` over the model's
channel, `--receiver KEY=VALUE`) re-encodes each decoded OFDM frame and measures the data carriers'
error against what was sent: the pilot SNR, the textbook and |H|²-weighted MER, the same on a
channel re-estimated from the data (`da`), the decision-directed MER, and the error over the noise
the decoder was given (`model`). On ITU Poor at 24 dB the data lost 10–12 dB that the pilots did
not: linear interpolation across the channel's phase slope between pilots 160 Hz apart. ADR-0131
(accepted for building): `FrameReceiver.derotate` reads the slope carrier to carrier on the full
pilot symbols, takes it out before interpolating and puts it back, each pilot carrier kept exact
and the SNR reported from the plain interpolation, so the rate controller's SNR does not move;
`tools/bench_estimate.py` (`bench/baselines/channel_estimate.csv`): +44 % decodes on Poor at both
airs, +3–7 % on Moderate, no point anywhere more than a frame under. **Ported and on since
2026-11-25** (ADR-0131 §10: `FrameReceiver::derotate` in `rx.rs`, `OFDM_SLOPE_CASES` in the PHY
vectors; tests that want the receiver before name `derotate=False`; §11, the harness A/B: no
radiated overlap, air ×0.98 paired, Test file rates +4–7 %). Measured and not built: the estimate's error in the decoder's noise
(normalised min-sum ignores a near-uniform scale). The Wiener estimator stays (it wins on AWGN,
180/180 against 156, and 2 300 Hz NVIS). Also seen with the tool, not yet explained: on report
18's sessions the mobile's pilot SNR read 3–4 dB over what its data carriers met (not the
estimate, timing, the blanker or hum) — evidence for the rate review.

**RadioPost gateway and P2P on 40 m under QRM (2026-11-18, `docs/research/link-architecture/
19-radiopost-p2p-40m-beta164.md`).** Four sessions from the mobile (`KK4ODA-2`, RadioPost client
as `WD5EMA`, RTS keying) to the house (`KK4ODA-1` under automatic control: RadioPost Gateway holding
`KK4ODA-1` and scanning, the RadioPost client holding `KK4ODA` for P2P), 7.101 MHz at 2300 Hz,
beta.164 at both ends, both sides with audio (the mobile had no Internet; the author sent its files
by hand). A gateway exchange, an 8.4 kB P2P text, and an attachment with an ICS-213 completed; no
overlap (0.555 s), answers 68–121 ms into their slots. Session 4 spent 110 s getting a 336-byte
opening through a 6 dB fade under another station's 500 Hz-wide signal and completed: the headers
on the floor kept the link up at −6.7 to −9 dB, copies combined. Session 3's calls were heard
and answered by nothing: the house's client closed its Aether connection 88 ms after each session
ended. Found, each the author's call (§11):
- **The data identifier was refused after a program's session.** Its frames name the session's
  callsign (`id_call`, here `WD5EMA`), the program's claim ended with the session, and the gate's
  `foreign_identifier` counted only the station's own; in Morse the same race named the station's
  own callsign. The mobile never identified from 21:07 to 21:13. **Fixed the same day** (ADR-0075
  §7, ADR-0127 §11): `GrantedEngine::identifier_call` (model and port) names the owed identifier's
  callsign, the Morse paths render it, and the gate accepts it and `setup_call`.
- **A both-ways try's tone part read as "called again"**, raising the caller's learned gap 250 ms
  each time (75 → 575 ms for `WD5EMA`). **Fixed the same day** (ADR-0054 §5): an answer is watched
  from its keying (`LearnedGaps::aired`, `Station::answer_rendered`, `answer_in`), and a call or
  probe counts only when it began on the air after it.
- **The ordinary headers at the edge**: an acceptance stating −2 dB, 0.1 dB over −5.1 + 3, put the
  first two headers in the ordinary frame, and the QRM cost two silent slots, 28 s.
- **Blocks keep the rung they were cut at**: C1 chose rung 3 from the first silent slot, but the
  opening's 150-byte rung-5 blocks fit no slower tone rung whole and split only after four copies.
  Rung 5 under the partial-band QRM decoded 1 copy of 12 alone; the fast tone kinds read one noise
  level (ADR-0104).
- **The house's capture lost about 150 ms in session 4 in pieces under 10 ms** (recording 153 ms
  short of its wall-clock span, the loops' offset +182 ms), unreported.
- **Every scan move costs a ~400 ms pass** that the log called slow (`listen_after_silence`).
  **Counted apart the same day** (`take_receiver_restart`, `loop.scan_restarts`), not logged.
- **Debug mode lost the offline mobile's sessions.** An upload that never reached the script now
  counts no try, goes again every 10 minutes until it does (`Progress.unreached`,
  `DebugUploads::unreached`, `Http::reachable` before a zip is written), and the queue is kept in
  `debug-waiting.json` through a restart (ADR-0050 §6).
`rung_reading.replay_sender` now seeds a protocol 13 master from the SNR its acceptance states, in
the control families of that moment (`_acceptance`). `c1_replay.py` judges agreement on a
transmission's new blocks (`new_blocks_rung`) and counts copies alone apart (`copies_only`). With
both, the replay explains every new-block transmission. Run the reading tools with `python -I -X
utf8`: `-I` ignores `PYTHONIOENCODING`, and Windows' console code page cannot print their marks.

**RMS Packet on the bench (2026-11-19, packet-bench; `docs/research/aether-fm/03-rms-packet.md`,
`docs/user/rms-packet.md`).** A scratch RMS Packet 2.2.4.0 (`C:\Dev\AetherBench\packet-2026-11\`,
gateway `KK4ODA-10`, trimode-bench's radio-only Relay on 8772, an outbound firewall rule the author
added: it posts its channels to winlink.org on raw TCP 8775 at every start) reaches Aether two ways.
Its *Vara FM* door on the host port: Pat 1.0.0's VARA FM mode completed a B2F session with a 6 kB
attachment through it; RMS Packet says only `MYCALL` and `LISTEN ON`. Its *KISS ACKMODE* door: a
scripted AX.25 client reached its welcome and B2F prompt (212 s at rung 1 with T1 repeats, 43 s at
rung 12). Winlink Express 1.8.5.0's *Vara FM Winlink* passes; its *Packet Winlink* (KISS ACKMODE over
TCP) passes at rung 12 and fails at rung 1 (FRACK 2 s): each AX.25 frame is a datagram of its own
with its own wait for the channel, so answers queue behind a window and go out stale. With both
doors on one Aether, Winlink priority drops every frame of its KISS door (it never says `CHAT ON`). Fixed: a new `[kiss] rung` reopened the port and RMS Packet's KISS driver never
reconnects. On the air it would list as VARA FM, so it waits for Aether FM (ROADMAP P10-9…P10-12; an
AGW port is how real RMS Packet gateways run packet). `hostapps/packet.rs` reads its ini. **RMS
Packet rewrites its ini when it closes**: edit the scratch ini with it stopped. **A scratch Winlink
Express's first *Vara FM* session launches the real `C:\VARA FM\VaraFM.exe`** (its default path,
auto-launch on) and hangs on it: set the Vara FM TNC path to a stub before opening one.

**Three mail checks to the three-dial scan (2026-11-21, `docs/research/link-architecture/
20-radiopost-scan-80m-40m-beta168.md`).** The mobile (`KK4ODA-2`, RadioPost client as `WD5EMA`,
RTS keying, band changed by hand) to RadioPost Gateway at `KK4ODA-1`, scanning 7.101, 3.590 and
14.107 MHz; beta.168 at both ends; 80 m, 40 m, 80 m at 2300 Hz. Both sides of the first two with
audio; the mobile's side of the third was not uploaded. Clean: no overlap (0.564 s), answers
71–92 ms into their slots, every data frame decoded at its first copy, and report 19's identifier
and gap fixes held on the air. Found, each the author's call:
- **The scan lingers on a busy band.** Anything at confidence 1.1 that does not decode extends a
  linger, and the only cap is the longest call plus a dwell (`cap_s`, about 205 s). From 15:26 to
  15:56Z the house sat on 14.107 MHz eight times for 184–214 s. Since 13:46Z the next visit to
  3.590 MHz was more than the published 54 s away 8.9 % of the time. Session 1's call was found at
  its fourth and last try, after 37 s on 20 m. **The instrument, built the same day (the
  author's go; ADR-0129 §16, rule 13):** a visit kept more than `STAY_SAID_S` (1 s) past its
  dwell writes one `scan: stayed …` line when the scan leaves it — how long, whether it left at
  the cap, the frames noticed and not decoded (announced on the floor or ordinary, reported by
  rung or kind, their confidences, first and last), datagram pieces, probes, a contact, other
  holds (`Stay`, `say_stay`; `scan_arriving` takes the arrival's `floor`). How a linger ends was
  decided the same day (ADR-0129 §17): what the scan does not read keeps it two lingers at most.
- **The client called with the gateway's old 49 s and two channels** (RadioPost's).
- **Two waits in every exchange from the programs' timing.** The gateway's reply came 0.23–0.32 s
  after delivery, after the slave's answer was already decided (render-ahead), and cost an
  exchange (~2.2 s). A `disconnect` asked after the master's idle open window waits it out
  (5.6 s); RadioPost can ask it with its last `send`.
- **The Kenwood CAT attempt** (§7). The dial was set and read back through Kenwood CAT at
  38 400 Bd, and every Tune keyed with no error. Aether keyed with a plain `TX;`, the TS-480's
  microphone input. Fixed the same day (c1ac008e): `TX1;`, the data input.
Tools: `air_account.py` labels an open window the slave left empty a "forfeit";
`rung_reading.py --replay` refuses protocol 12 and later by design (use `c1_replay.py`). The only
`aetherd.exe` on this PC is beta.161 (`C:\Dev\AetherBench\aetherd-161\`), enough for
`floor_trace.py --daemon` while the busy detector is unchanged.

**A tick sets a Winlink program up (2026-11-22, ADR-0133 §8; the author found Import, the
preview and *Set it in* hard to follow).** Setup step 5's *Winlink programs* row box shows whether
the setup is set up for Aether (`hostapps.json`: `set_up`, and `written`, each setting Aether
wrote with its value before). A click opens the panel's first `<dialog>` (`#hostapps-dialog`):
what changes in the program, what the profile holds, amber only for what is left by hand, and
*Switch to it now* (ticked; it names the dial it declares). `hostapps.setup` writes the program
(with Aether keying its keying and, on a shared port, its radio control too: `Target::aether_keys`),
makes the profile and switches; `hostapps.restore` (untick) puts back only settings still as
Aether set them, once no other setup of the install is set up; `hostapps.copy` (*Make a copy
first*, Winlink Express only) copies the folder, mail included, off the loop to `<folder> Aether`
and the panel sets the copy up. `hostapps.import`/`point`, *Import*, *Set it in* and the preview
are gone. **The words are read from files** (2026-11-23): a Winlink Express 1.8.6.0 set to radio
*Manual* and PTT *External* by hand wrote `Model=Manual`, `PTT Port=EXTERNAL` and left its
`Control Port`, so that is what Aether writes; the first build's `None` values were guesses. A
Trimode 1.4.4 set to Manual by hand wrote `[Radio] Model=Manual`, `Control Port=None` and left
`Use CAT PTT=True` (which keys nothing with no radio; the reader now reads it so). Print only the
keys needed, never the whole file: it holds the operator's address, phone and encrypted password.
**One row per install** (ADR-0133 §9, the author's answer of 2026-11-23, after rows per callsign
read as duplicates): Winlink Express's reader gives one setup an install, named for the callsign
in use, the others in `callsigns`; the profile takes the install's name (`Install::name`:
*Winlink Express TS480* for `C:\RMS Express_TS480`, told apart by place or number when two would
match), since the author keeps a copy per radio, all as KK4ODA, which had all made one profile;
`Finder::record_of` reads an old per-callsign record as the install's.

**The portable's sessions of 2026-11-23 (TX-500 at 10 W into an EFHW near Ellijay → KK4ODA-1;
`KK4ODA-2` beta.171 as `WD5EMA`, the house beta.169; both sides uploaded, fetched through
temporary copies).** A gateway session and two 2300 Hz P2P sessions on 7.101 MHz connected; a
500 Hz P2P call there at 19:28Z went unanswered because RadioPost Gateway still scanned three dials
and a P2P call carried no `call_s` (RadioPost now gives a station call the `scan_s` of a listed
gateway under the same base callsign that scans the dial, `station_call_s`). The 2300 Hz call at
19:38:52Z on 7.082 was refused at the house ("runs 500 Hz"): the operator had loaded the profile
*P2P FTDx10 500Hz* (own bandwidth 500) and then ticked *Host programs*, which greys step 4's
bandwidth to **Host** and hides the 500 — RadioPost is no host program and cannot set the bandwidth
while it listens. The author's decisions (beta.173): step 4's **Bandwidth** always shows the number;
step 1's box is the **Aether callsign**, always shown, with *(for Aether standalone use)* after it
(and, while a program answers for the station, *in use now: …*; `wz-call-note`,
`applyCallsignOwner`); and what an operator reads calls host programs **External programs**, the
step 5 box saying *On (leave unchecked for RadioPost)* — the author kept taking RadioPost (an RPMI
*host*) for one. The panel, the daemon's bandwidth sentences, the manual (1.20.0), the user guides,
the README and two schematics say *external program*; the specs, ADRs and code keep *host*
(`[host]`, the host interface). The radio keying "well
after" the sessions was ADR-0055's setup identifier after each unanswered call (18:32:51, 19:29:20);
it had no log line of its own. Now `status.identifier.setup` (`as`, `in_s`, `after`, `waiting`)
says it is owed, the banner counts it down (*Identifying as WD5EMA in 25 s, after a call nobody
answered*; `noteSetupIdentifier`, `#session-banner-note`), and an `identifier` log line names it
when it goes (`note_setup_identified`); a setup's identifier no longer leaves a closing outcome for
the next session. 20 m to the house failed: the skip zone. **Built 2026-11-24 (the author's answers, asked one at a time with the day's evidence):**
`bandwidth.set` is held per connection and goes with it; `listening: true` is a listening
program's request, in force only under no other, the station moving once idle (ADR-0026 §4) —
RadioPost's adapter asks 2300 Hz while its host listens, so a listener answers both bandwidths;
the kin-callsign advice waits for the station called not to have been heard since (ADR-0057); a
500 Hz call's quick tries go only to a station stated at 500 Hz within 15 minutes (ADR-0126 §11,
`quick_tries_heard`). The 7 pm calls (Eastern) of 2026-11-23 on 40 m were heard by nothing at
home with every setting right: 40 m had closed for the 95 km path after dark (RadioPost now
predicts a P2P call's band). Not built: an unanswered 2300 Hz call retried at 500 Hz.

**Winlink Express P2P on the air (2026-11-24 18:42Z, `docs/research/link-architecture/
21-wle-p2p-40m-beta174.md`).** The first host-program session since the external programs build:
Winlink Express as `WD5EMA` at the portable (`KK4ODA-2`, TX-500, 10 W, linked EFHW) called Winlink
Express as `KK4ODA` at home (`KK4ODA-1`), 40 m at 500 Hz, beta.174 at both ends, each program
keying its own radio on `PTT ON`; both sides with audio. Today's earlier sessions (16:22–16:55Z)
were RadioPost's. The B2F handshake with no mail; first try, 10.9 s; every frame at its first copy;
no overlap (0.645 s), answers 121 ms into their slots. Found, each the author's call: Winlink
Express wrote `FQ` 0.26 s after delivery, 50 ms past the answer's latest decision (report 20 §4
again, so a program's reply time is not RadioPost's alone), and the master's DISC waited for a
header to acknowledge the slave's last bytes (`_can_leave`; a DISC carries acknowledgement fields,
zero and unread): 10 of the session's 38 s. The TX-500 returns its own signal to the sound card
while keyed, at the band's level in 1–2.5 kHz, so the keyed-audio watch said *may not be
transmitting* (outside the signal the audio fell 28–54 dB). The README's *Winlink Express peer to
peer* figure is `tools/air_p2p_figure.py` (`air-40m-p2p.png`, both recordings on one clock).
**Two more that afternoon (report 21 §8):** 18:48Z home sent a 2.2 kB message (rungs 11–12, fine;
the end lost three exchanges, ~15 s: the portable's `FF` missed its own next transmission by
0.22 s, so it happens at a master too). 18:55Z the portable sent a 50 kB incompressible file at
rung 9, ~224 bit/s (home read −2 to +9 dB; rung 10 measured worse); **Winlink Express sent
`DISCONNECT` exactly 300 s after writing the file** though `BUFFER`, `SN`, `BITRATE`, `PTT` and
`IAMALIVE` came throughout, and Aether's drain then sent on 70 s with 41 955 bytes left.
**The author's decisions (§9), none built yet:** (1) the author checks Winlink Express's log text
and settings for the timer first — if it is an ini setting, the program finder raises it; (2) a
drain that cannot finish within the minute at the session's rate drops the queue and closes at
once (a queue that fits, `FQ`, still goes); (3) both stations wait up to ~0.35 s for their
program's reply at a hand-over (the master before proceeding; the caller opens the called
station's slot later through its header's level), expected without a protocol change, judged
on the harness's Winlink-shaped scenarios — settles report 20's change 4; (4) the DISC carries
the acknowledgement of the slave's last data, no protocol bump; (5) the keyed-audio watch counts
a transmission on the air when the keyed audio is the station's own signal coming back.
**Built the same evening (beta.175; Winlink Express's log: *P2P session inactivity timeout*, 300 s
after *Sending*, no setting for it).** ADR-0134 (host adapter): a `DISCONNECT` from a program that
has written and been handed nothing for `PROGRAM_IDLE` (240 s) while its own data is going
(`BUFFER` > 0) is answered `OK` and not acted on; a second within `SECOND_DISCONNECT` (60 s), or
`ABORT`, ends the session. ADR-0135 (model first, no protocol bump; `test_handover.py`, the vectors'
`hand-overs` session): `GrantConfig.reply_wait_s` (0.35 s) — the master holds its next
transmission for its program's reply after the slave's last data (`_wait_for_reply`; `send` ends
the wait), and the transmission carrying the master's last data keeps its header and grants the
answer a frame of room at the level covering the wait, which the slave decides at the last moment;
the master grants the slave's `n` less what of it decoded (`_want_decoded`); the DISC carries the
acknowledgement, said by its `flag` (a DISC without it carries zeros and is not read); a disconnect
whose queue could not go within the drain at the session's rate, once data has been acknowledged
30 s (`RATE_KNOWN_AFTER_S`), leaves it at once (`_give_up_if_hopeless`, `queue_given_up`). Tests
that watch the end of a transfer for header elision run with `reply_wait_s = 0`. ADR-0136
(`keyed_audio.rs`): a transmission the level calls unchanged is checked against what it played
(`monitored`: FFT cross-correlation in the band, delays up to 0.8 s, |r| ≥ 0.5) and counts as on
the air when it matches. The harness's programs answer each line `think_s` air-seconds late
(`[script]`), and `40m-wle-p2p-500` is session 2. Harness A/B against `f47f221` (eight
Winlink-shaped scenarios × 3 draws): 24/24 both, no radiated overlap, air ×0.913 paired; the one
draw slower on reruns (`40m-winlink-exchange-2300` s1031) lost the reply's first block, now sent
alone in the answer's room, to a fade, and the rate controller stepped down (its review's).

**Winlink Express P2P on 80 m, with a long file (2026-11-24 22:46–23:48Z, `docs/research/
link-architecture/22-wle-p2p-80m-beta175.md`; built 2026-11-25, the author's answers to its §9).**
Seven sessions, portable to home, beta.175 at both ends, both sides with audio; the last carried
6.4 kB of a 161.6 kB file at 2300 Hz in 13 minutes before the operator aborted. Found and built (no
wire change): Winlink Express's timer `DISCONNECT` is held only while what is queued could go
within 15 minutes at the session's rate (ADR-0134 §6: the engine's `session_rate` and
`queue_finish_s`, model first, in the granted vectors' digests; `status.session_rate_bps` and
`queue_finish_s`; the adapter's `HOLD_FINISH_S`, 900 s), past that it is acted on and the drain
gives up; a held one is `status.host.disconnect_held_ms` and the panel's `#held-banner` with
**Disconnect** and **Abort**. The *KK4ODA-1* at the start was home's Winlink Express not attached:
a call to another SSID, or to a station its external program keys, while no program is attached is
now a mismatch `program` naming the host port (`note_no_program`, `StationConfig.external_port`).
The panel greys what an external program sets instead of hiding it (the author's refinement): step
1's callsign and step 4's bandwidth keep Aether's values, greyed and dashed, the note beside each
*In use: KK4ODA · Winlink Express* / *In use: 2300 Hz · external program* (`applyCallsignOwner`,
`applyBandwidthInUse`, `.in-use-elsewhere`); the chip *2300 Hz · external*. `receiving_rung` follows
every data frame the engine files, decoded or not (`Station::data_heard` from `last_data()`), and
the Mode tile is two rows, *Sending* and *Receiving* (idle, Sending says *next: N*). The harness has
a Winlink Express stand-in (`host a wle`: `DISCONNECT` 300 s after it last wrote or was handed
anything; `host-write`, `host-closed`; `[expect] wle_timer`, `wle_held`, `wle_closes`) and two
real-time scenarios, `80m-wle-long-message-500` and `80m-wle-hopeless-file-500`. The author confirmed the
timeout message was in Winlink Express's window (question 7). Open: the rest of report 22 §7's
tests. The throughput on that
path (≈ 67 bit/s of the file at 2300 Hz, a −1 dB median with dips to −12; no decline over the
session) is the rate review's evidence, not a patch.

**Banners in the small views, and one dismiss (2026-11-25, the author: a held DISCONNECT went
unseen in Compact, and wanted an X).** No rule hid `#held-banner` in Compact. In a window sized
before the banners came, the body's column shrank the header and the banners slid up over the
display well. Now the header and banners never shrink there (`flex: none`), a banner's sentence is
two lines at most with the whole of it in its tooltip, and `overflow-anchor: none` keeps a new
banner from opening above a scrolled page. Every banner shows in Compact and Mini except the VarAC
offer (`#varac-banner`, which waits for Full). Every banner that can be put away ends in one
`button.banner-x` (×, `aria-label="Dismiss"`, the tooltip says until when): mismatch, clipping,
the VarAC offer (was *Not now*) and the held DISCONNECT, which is dismissed for that
`disconnect_held_ms` only (`aether.heldDismissed`). `panel_check.mjs` has `compact-held` (a
200 px window) and `mini-held`, with scenes of their own (`define`, `squeeze`), and the stand-in
takes `window.__screens.held`.

**The first stable release, and twelve questions settled (2026-11-25, the author's answers, asked
one at a time).** The first stable is `v0.2.0` (ROADMAP P5-7 has the checklist): cut once the air
protocol has not changed for four weeks (protocol 13 since 2026-11-16) and two to three weeks of
ordinary on-air use found nothing needing a code change (rate-review speed findings excepted); the
strangers' install test is not a condition. A stable build's `VERSION` says `-stable` after its
number (`host::vara::reported_version`), since VarAC refuses a plain one. Windows: the author
applies to SignPath Foundation's free OSS signing, and the release does not wait for it. macOS
ships, marked unsigned and untried with a radio. After it, an air-protocol change ships to stable
and beta together, never to betas alone. Engineering: ADR-0131's de-rotation is ported now;
ADR-0095's count-bound rule is left (one overlap in ~10 000 counts); ADR-0129 §12's linger stays
as it is; report 19's capture skips under 10 ms are counted (a measurement, no handling change);
its fast-tone bench under partial-band QRM is left for more on-air evidence; report 22 §7's
fast-clock scenarios and the panel tests are built, its further real-time scenarios not.
`tools/manual/panel_check.mjs` is the panel's test: it imports `screens.mjs` (which now exports its
scenes and `openScene`, and runs only when run itself) and asserts on the manual's scenes in
headless Chrome; CI's app job runs it on Linux. A new panel behaviour worth holding gets a check
there; plant a fault to see it fail.

**The idle Mode tile (2026-11-25, after beta.177):** *next: 0* after a session read as a warning; the rung cell now holds only a number or a dash, *next* goes in the name cell (`next · QPSK ½`), and outside a session Sending is a dash — the engine resets its rate controller at a session's end, so `metrics.mode` idle is only `initial_mode` (0), and a session's first rung comes from the call's reading. The header's well hides its rung outside a session too (the author's answer). `panel_check.mjs` feeds metrics through `__screens.metrics(patch)`.

**Control frames on the Receiving row (2026-11-25, the author: a dash while the other station
only answered read as "nothing received").** `metrics.receiving_control` (`"floor"`, `"ordinary"`,
null; `Station::control_heard`, set from decoded control frames of the session's peer in the 30 s
window) makes the Mode tile's Receiving row say **Control** and the family (*tone floor*/*OFDM*)
when no data arrives; a dash now means nothing heard. No rate is shown and the speed chart draws
no *receiving at* line for it: control frames carry no data. `panel_check.mjs`'s `answering` scene,
manual figure 22.

**The sound card comes back (2026-11-25, ADR-0137; the author's DigiRig in another USB-C port).**
Before: a card missing at start ran the station on `Silence` until a restart; a card unplugged
mid-run was only an `eprintln!` (the panel froze, `audio_fault` stayed null); nothing refused a
transmission with no card; Windows' renamed endpoint (`Speakers (2- USB Audio CODEC)`) was just
*missing*. Now `card.rs`: `resolve` takes a configured name that is absent as the one device whose
name differs only by Windows' `N- ` instance prefix (`instance_of`, inside the last parentheses or
at the start) — exactly one, the same model, a codec's two sides at one instance (`device_part`),
never the default — used for the run, not written (the panel's `#audio-moved-banner` with **Keep**
saves it; the profile's `missing_hardware` suggests it); `ResilientCard` wraps the `SoundCard`, is
`Silence` while there is none, fails on `DeviceNotAvailable` (`SoundCard::failure`) or `STALL` (3 s
without audio), and reopens every 1 s, 10 s after a minute (`retry_interval`), the clock and the loss
counters carried across. While down `Station::set_audio_down` lets go of the key at once and keys
nothing, the control API refuses what transmits (`NO_SOUND_CARD`, `methods::transmits` shared with
the host-keyed refusal), `status.audio_card` and the `audio` event say it, and a host program hears
`MISSING SOUNDCARD` mid-run. No config key. `panel_check.mjs` checks may define their own scene
(`define`), with no screenshot, and `screens.mjs` reads `scene.audioCard`/`audioFault`. Owed: the
author's Windows check with a DigiRig (unplug, replug, another port, 44.1 kHz). The author's answers
(ADR-0137 §6): **Keep** stays an offer; a session is left to its link timeout; Windows' format only
advised; no resampling; no hardware-ID matching (a DigiRig's codec has no USB serial); no Windows
device notification — it needs `unsafe` COM and **the workspace forbids `unsafe`**, so the retry
polls every second instead.

**A scanning Trimode holds for a call arriving (2026-11-25, ADR-0138; KK4ODA-1's sessions with
the mobile that evening, both sides with Trimode's logs; no wire change, no config key).** KK4ODA-1's
RMS Trimode keys its own radio and scanned two channels, moving the FTDX10 between 3590.0 and
7101.0 kHz dial every 4.4 s in its half-second deaf step; a 5.4 s tone try decoded from the 2.6 s
heard on 80 m was answered on 40 m after the move, and Trimode held 120 s on 40 m connected to
nobody. Now: a claim keeps `listening_since` and its listening windows (`ScanBeat`, the first,
partial, one skipped; one more makes a beat); a call or probe whose frame began before its
holder's last `LISTEN ON` is not answered (`listened_throughout`, 0.25 s slack); a frame announced
while idle at `NOTICE_CONFIDENCE` (1.1, before the acquisition gate), as long as a DATA frame, begun
while the host program listened, is told to a scanning program once it has listened 0.3 s and is
not in the last quarter of its window or the 0.25 s before it (`note_call_arriving`,
`advance_call_arriving`, the unlogged `arriving` event; the VARA adapter says `PENDING` on it and
`CANCELPENDING` when nothing came of it or the program's `LISTEN OFF` crosses it); the station then
counts the program as holding (`held_since`); a call to a scanning program not holding, decoded
late in its window or between the end of a hold and its next `LISTEN ON`, is not answered
(`answered_before_its_step`, `hold_ended`). Harness: the channel server's `move WHO HZ` (a radio
moved by another program; the daemon is not told) and commands read every 0.1 s of air; the
Trimode stand-in's `dials=`/`dwell=`, and its PTT check allows a host-keyed station's PTT ON just
before the `PENDING`; a scenario station's `ptt = "host"`; scenarios `80m-trimode-scans-two-bands-2300`,
`-500`, `-busy-2300`, `80m-trimode-scans-three-bands-2300`, `-four-bands-2300`,
`80m-trimode-scans-four-channels-one-twice-2300` and `80m-trimode-one-band-host-keyed-2300`, each
with the field's second call (OFDM tries). Four builds went through the harness before this one
held: an early PENDING alone (a weak OFDM try under 1.3 was never announced), then the late-window
refusal (a partial first window made the beat 0.8 s), then the skipped first window (two windows
needed: the call came in the third), then the beat after a hold (Trimode restarts its scan at
`CANCELPENDING`). Measured, 64 draws an arm against beta.178 (ADR-0138 §4): acceptances on a dial
with no call 30 before, 0 after; two channels 2/12 then 10/12 passed, three 0/8 then 8/8, four
0/8 then 3/8 (the rest calls unheard: with **Call tries** 15 at the caller, 8/8), four with 80 m
listed twice 0/8 then 8/8, one channel 12/12 then 11/11 (one draw lost to a port collision at
start). The cost on one channel: a try read late in a window or across a step is refused, so
some calls take one more try (2 of 8 first calls 44 s, not 11, with two tries; one regression
draw of `40m-gateway-busy-when-called-2300` failed where beta.178 passes). **Scans channels**
(2026-11-26, ADR-0138 §6, the author's go; beta.180): `[host] scans` (off by default, live, in
profiles; schema 16, `scanning_program`; Setup step 5 under External programs, greyed while it is
off) is the station's `program_scans`, and only with it on does `note_call_arriving` tell anything
or `heard_on_its_channel` ask §2.1 and §2.3; off, a program cycling `LISTEN` is treated as before
ADR-0138. The harness writes it from a scenario station's `host_scans` (schema 16 and up); the six
multi-channel Trimode scenarios set it. Measured: on, those six 24/24 with no wrong-dial answer;
off, two channels 0/4 (answered on 40 m), one channel with two tries 8/8 at 8–11 s, the
gateway-busy draw passes. **A scanning VarAC** (§7, harness only): VarAC 15.0.18's Frequency
Scanner moves the radio over its own CAT, and its notes say neither what it tells the modem nor what
holds it; the VarAC stand-in takes `dials=`, `dwell=`, `moves=silent|listen`, `holds=none|pending|busy`,
and `host-calls N` makes N calls at drawn gaps. Two stations at 500 Hz, 30 s a frequency, 30 calls a
case: the box off answered 29–30 of 30 when VarAC holds for `PENDING` or `BUSY ON`, and 22–24 with 3
wrong-band answers when it holds only for a session (a both-ways try is taken at its OFDM part and
its acceptance keys 5.4 s later); the box on answered 14 of 30 (the beat taken as unknown after a
`PENDING` that came to nothing, until a `LISTEN ON` a 30 s scanner sends only at its next step). The
bench is `docs/research/varac-scanner/00-bench.md` (seven runs on the second PC: the stay, `BUSY
ON`, `PENDING`, a `PENDING` left open, a session, the modem keying, beacons) with
`tools/varac_scan_bench.py`: a stand-in modem on 8300/8301 that answers as the adapter does an idle
program (`IAMALIVE` every 10 s, left out of the log), and a pass-through on 4532 to `rigctld -m 1`
on 4533 that marks each frequency change a `move`, one `timeline.log`, plans of `moveN +S LINE`,
`inject.txt`, and `report` (the stay, VarAC's lines within 3 s of a change, the changes inside each
hold). **What it found** (`01-results.md`, 2026-11-26): VarAC moves silently, a `PENDING` holds it as
long as it stands, a `BUSY ON` adds one Busy hold time (10 s) to a stay, it retunes while keyed
outside a `PENDING` or a session, and stays 6.1/11.2 s at its 5/10 s settings: the stand-in's
`moves=silent holds=pending busy_hold=10`. **§8 (the author's go):** with the box on, a program that
has listened without a break since its first `LISTEN ON` (`host_listens_steadily`) is told `PENDING`
at once when a frame that may be a call arrives. With the stand-in's `after_hold=1.2` (VarAC moves
1.2 s after a hold ends), on a quiet band box clear answered 79 of 90 calls with 1 on the wrong band,
box on 84 of 90 with none; with another Aether pair busy on one of its frequencies, 17 of 30 against
11 of 30 (171 holds in three draws), the cost the author accepted; Trimode's scenarios 14/14. Not
built: no early `PENDING` for a few seconds after another session's frame decodes. The scenarios are
in `docs/research/varac-scanner/harness/`. The panel says *On (RMS Trimode with more than one
channel, or VarAC's scanner)*; `40m-varac-scanner-500` is the tree scenario; the runner's
`send c N` queues at any station. `dial_faults` had taken a try keyed 20 ms after the caller's
identifier to end with it (two false faults; it now takes the latest-starting span).
Owed: the real Trimode told `PENDING` for frames that are not calls, many times an evening, and
scanning channels on the air. Open: a gateway accepting a fourth 2300 Hz try after the caller has
moved its next to 500 Hz (ADR-0058) sits in an empty session until its link timeout.

**Beacons for RadioPost's P2P list (2026-11-28, ADR-0139…0142; RadioPost's design
`docs/design/07-p2p-stations.md`, the author's 22 decisions; no wire change by the author's
reading, no config key).** *A program's beacon* (ADR-0139): `beacon` takes `ref`, `within_s`
(1–600: a clear channel whatever `wait_for_clear` says, then dropped), `dial_hz` (the radio's
within 50 Hz or a scan's, which the scan goes to next and holds: `beacon_dial_index`,
`beacon_waiting_here`) and `position`; a claimed connection beacons as its first callsign or a
named one it holds (or with one as its base, VarAC's `-9`), `claimed` / `bad_params` otherwise
(`beacon_callsign`); the queued beacon is `Beacons.queued` (`QueuedBeacon`, fed by `feed_beacon`
before datagrams in `start_pending`; one with no window goes on the queue at once, as the panel's
always did), and every beacon ends in one `beacon-sent` event (`take_beacon_reports`,
`publish_beacons` in `main.rs`: `ref`, `callsign`, `sent`, `dial_hz`, `reason`); `status.beacon.queued`;
`capabilities.beacon` `{program, answers, position}`. *Answering* (ADR-0140): the beacon's
capability byte bit 6 says it says, bit 5 is the answer (`answers_call_for` as the frame is
rendered: `beacon_now` rebuilds it in `render_next`). *Position* (ADR-0142): after the
capability byte a precision byte (1 grid4, 2 grid6, 3 exact 24+24 bits) and 2, 4 or 6 bytes;
`aether_link::BeaconBody`/`BeaconPosition` encode and decode the body; a beacon given none
carries `[operator] grid`; `position: null` carries none; heard as `HeardPosition` (a square's
centre by `grid::square_centre` in 24ths and 48ths, RadioPost's rpmi::position to the bit;
`grid::square_of`). `frame`, `heard.json`, `heard.list` and `heard` carry `answering` and
`position`. *The radio's own transmitting* (ADR-0141): `Ptt::radio_transmitting` (Yaesu `TX;`
TX0/TX1/TX2, Kenwood `IF;` P7 ten characters before the end, Icom `1C 00`, rigctld `t`, FLRig
`rig.get_ptt`), read in the background twice a second while not transmitting and no session is up
(`Asked.transmit`, `Readings.transmitting`, `radio_reads::TRANSMIT_EVERY_S`); a beacon, a call or a
probe waits in `held_for_busy` while a fresh answer (2 s, 0.5 s past the station's own release)
says the radio transmits; a keying that cannot ask says so once. Owed: the FTDX10 and the TS-480
by hand, the operator on the microphone as a beacon falls due. **What went** (beta.184): `beacon-sent` carries `rung`, `kind` and `width_hz` (`BeaconForm`, `Station::beacon_form`: rung 0, tone-24, 400 Hz on both airs), `status.beacon.form` says it beforehand, `capabilities.modes[].width_hz` is each rung's (`Rung::span_hz`, `ToneKind::span_hz`), and the panel shows *Beacon sent · rung 0 · 400 Hz* beside the Beacon button for 15 s (`#beacon-sent`, a `panel_check.mjs` check): an operator read the listening station's 2300 Hz as the beacon's width.

**The manual and the licences inside every build (2026-11-28, the author: "the manual should be
searchable … so the user would have access offline").** The release's `docs` job runs
`tools/stage_docs.py`, which writes `app/ui/docs/` (git-ignored): `manual.pdf`, `LICENSE-MIT.txt`,
`LICENSE-APACHE.txt` and `THIRD-PARTY-LICENSES.txt` (`tools/third_party_licenses.py`: every crate
the daemon and the shell are built from, normal and build dependencies on every platform, its own
licence files verbatim; a crate with none takes a same-repository, same-licence sibling's, else
the text of a licence it offers from `LICENSE-APACHE`, `tools/licences/MPL-2.0.txt` or
`LICENSE-MIT` with its authors; CI's `app` job on Linux fails when a crate has no text). The daemon
and desktop jobs download that artifact into `app/ui/docs`, so the installers (Tauri's `../ui/`
resource) and the gateway tarballs carry it, and `publish` renames the same PDF to
`Aether-Manual-<v>.pdf`. The panel links `docs/…` plainly (About's **Manual** and **License**,
*Where to read more*); the daemon serves `.pdf`/`.txt` with their types, and when a checkout has
no `docs/` sends the manual and the two licences to their copies on GitHub (`DOCS_ONLINE`, a 302).
A first build probed with `HEAD` from the panel, and `panel_check.mjs` failed on the 404s a
checkout logs. The shell's Help menu has *Operator's manual* (`installed_manual`, the online
Markdown when there is none). No "I agree"
page in the installers, by the author's choice: MIT and Apache ask nothing of a user; what they
ask of a distributor is the texts, which this ships.

**A release is checked; the power setting read (2026-11-29, ADR-0143; the author's go after the
mobile's sessions of 2026-11-28).** KK4ODA-2's TS-480HX on Kenwood CAT (`TX1;`/`RX;`, COM9,
38 400 Bd), its first full sessions keyed that way, at 200 W into a mobile antenna with 65 W in
Setup: 8 of 51 releases left the radio in transmit (the receive audio 21–53 dB down after them,
until a later key and release or a restart, whose port opening sends `RX;`), while CAT answered
every read. A Kenwood or a Yaesu answers nothing to its release, and the log's *ptt: released*
is the station's state (`main.rs`, `station.transmitting()`), not the radio's. Then ADR-0141's
hold kept a call's tries waiting, silent, 57 s and 36 s: the "lock-up". Now the keying thread
(`ThreadedPtt`, its loop in `Keyer`) checks every release that went out on a backend that
`reads_transmit` (`ReleaseCheck`, sans clock): asked `RELEASE_SETTLE` (50 ms) after, sent again
while the radio says it transmits or gives no answer, `RELEASE_TRIES` (3) in all; past those a
radio that said it transmits is stuck, released every `RELEASE_AGAIN` (2 s) until it receives
and read for nothing else; a radio that has not yet answered the question gets one question a
release; a release that could not be sent (the port) is tried every 2 s too (`owed`). The run
loop never waits for it. Notes (`Ptt::take_notes`) go to the log under `release` (warn);
`status.radio_stuck` (`Ptt::stuck_transmitting`) is said first in the panel's Fault banner, with
no ×. The power: `Ptt::power_w` (Kenwood and Yaesu `PC;`, exactly three digits, anything else
no reading; not Icom, not rigctld), asked in the background every 5 s while idle
(`Asked.power`, `Readings.power_w`, `radio_reads::POWER_EVERY_S`), compared with `[operator]
power_w` (Setup step 1's **Power**, the author's choice over a limit of its own; `power_over`,
half a watt of slack), said under `power` once per pair and when it comes back, `status.power`
(`radio_w`, `setup_w`, `over`) and the panel's `#power-banner` (× until either changes,
`aether.powerDismissed`). The status literal in `control/methods.rs` is at `json!`'s recursion
limit: a new field goes after it. Tests: `ptt::release_tests` (the keying thread against a stand-in
that ignores releases, about 2.3 s), `a_power_setting_above_setups_is_said_once_and_shown`,
`panel_check.mjs`'s *power above Setup's* and *radio stuck in transmit*. Owed on the air: the
TS-480HX and the FTDX10.

**Presets for a new profile (2026-11-29, the author: ship the profiles on this computer as
built-in presets).** A shipped profile cannot be a `.aetherprofile`: loading one resets every
portable setting it does not name to its default, so it would carry the author's callsign,
codec, COM port and levels or blank the operator's. `core/aetherd/data/presets.json` (compiled
in, `crate::presets`) holds seven presets made from the author's eight profiles in
`%APPDATA%\aether-hf\profiles` (*Default* left out: it is the defaults), each a few dotted
`changes` as `config.merge` takes them: Winlink Express P2P 2300 and 500 Hz, RMS Trimode gateway
(`host.scans` on), *VarAC default* (`varac::AETHER_PROFILE`, so `varac.setup` keeps it up to
date), RadioPost P2P 500 Hz, RadioPost gateway 2300 Hz, RadioPost gateway sharing the radio
through rigctld. Left out of every preset, as the operator's: callsign, `operator.*`, `audio.*`,
the keying port, `regulatory.*` but `control` (so VarAC's preset keeps the rules on, where
`varac::aether_changes` turns them off), memories, `radio.compress` (the author's profiles had it
on; the default is off for a documented reason), `busy_threshold_db`, `host.trace`, and the
author's port 8700 (presets use 8300). A preset with `aether_keys` names no keying; one that
names a kind names its fields. `profile.presets` lists them; `profile.create {name, preset}`
makes the running station with the preset merged over it (`Preset::over`, captured with the
station's dials and device hints) and answers `preset.note` when Aether should key but the
station keys nothing or by an external program (`keying_note`). Panel: More's **New from a
preset…** and **New profile…**'s *Start from* row (`profile-preset-row`, `fillProfilePresets`,
`pickProfilePreset`; the description is the list's tooltip); `panel_check.mjs`'s first check,
the stand-in reading the same JSON. Tests in `presets.rs` hold each key to the registry
(portable, typed, in bounds) and each preset to merging into a station and loading back as it.

**The Trimode check-in of 2026-12-01 (report 23, ADR-0135 §6, ADR-0144; beta.187).** The mobile
(`WD5EMA` in Winlink Express) through the scanning Trimode gateway on 80 m at 2300 Hz, both sides
with audio and two phone videos of the mobile's screen (Dropbox links; `ffmpeg` is in the
container). Clean slots; the end ran as ADR-0075 has it; Trimode again did not hang up after its
`FQ` for 30 s (as on 2026-11-07). Two rules of the master changed, no wire change, so only the
calling station needs the build. **A reply in pieces goes whole:** Winlink Express wrote its
reply 66 ms apart in two writes and the first ended the master's hold; each write now moves the
hold to `reply_quiet_s` (0.1 s) after it, never past `reply_wait_s`. **The first grant fits the
slave's family:** before the slave has answered, its room is counted in the family its rate
controller will choose from the reading the header reports (`_slave_sized_floor` /
`slave_sized_floor`, `first_grant_predicted`), kept until an answer with no data states it — the
master learns the slave's family only from such answers. The harness: `host-send N split=K gap=S
think=S` (wall-clock waits: `realtime = true`), `host b trimode greet=N` and `host-greeting`, and
`80m-trimode-weak-welcome-2300`. On 13 scenarios × 3 draws against beta.186 the welcome came a
median 7.2 s sooner; the reply went whole in every draw but crossed no sooner (a frame of it lost
to the fade in two draws), so K3 missed and the author kept the rule. A model test that steps a
simulator must step its own clock: `sim.run(until=sim.t + dt)` never advances an idle
`TwoStationSim`, and pytest-timeout ends it at 300 s.

**linbpq (2026-12-02, KG9NI's request; `docs/research/linbpq/00-plan.md`).** KG9NI runs a linbpq
BBS whose modems share one SignaLink (VOX-keyed) on VARA-type ports, interlocked and scanning
through flrig. linbpq's VARA driver (`VARA.c`, GPL: read for its interface, never copied) works
with the host port on the bench: `MYCALL` with the node's and application callsigns, calls in
and out (`ATTACH 2`, `C <call>` at the node), and its interlock (`LISTEN OFF` to every other port
of an `INTERLOCK` group while one has a session) keeps calls and probes unanswered. Found: the
setup identifier (ADR-0055 §4) keys 30 s after a probe answer whatever `LISTEN` says, over the
other modem's session; a call out goes as the claim's callsign, not the user's that `CONNECT`
names; and the sound card is shared only if every modem opens one layer (PipeWire/Pulse, or
`default:CARD=CODEC`, plug over dmix/dsnoop), never `hw:`/`plughw:`. **Built the same day (the
author's choice):** the setup identifier waits while the program holding its callsign turned
answering off *after* the setup transmission, nine minutes at most from the contact's first
(ADR-0055 §5: `Claim.deaf_since`, `stood_aside_since`, `SETUP_ID_HOLD_MAX_S`,
`status.identifier.setup.held_by`/`latest_in_s`, the banner, a `panel_check.mjs` check); a call
out stays under the node's callsign (calling as the user's would change VarAC's SSID-less
`CONNECT` and put a guest's callsign on the owner's transmitter); the Linux missing-device error
says a held device is not listed either. The scan bench (`tools/linbpq_bench.py flrig`,
`bench/bpq32-scan*.cfg`) found linbpq steps the radio with `LISTEN OFF`/set/`LISTEN ON` in one
millisecond and holds for `PENDING`, but its VARA driver never holds for a modem's `PTT ON`: the
dial moved inside 5 of 6 of Aether's transmissions until `ADDR … PTT FLRIG` (0 of 6).
`docs/user/linbpq.md` is the guide; PulseAudio sharing through an `~/.asoundrc` `pcm.signalink`
was tried in the container. `tools/linbpq_bench.py` (`station`, `node`, `othermodem`, `flrig`) and
`docs/research/linbpq/bench/` are the bench; linbpq builds with `make nomqtt` and gcc's
libbacktrace (the plan's last section).
**KG9NI's node on the air (2026-12-03, issue #20; beta.190):** his linbpq runs Aether beside five
other modems on one SignaLink through PipeWire. The host interface takes `RETRIES <n>` (ADR-0126
§12): linbpq sends every port line it does not know to the modem, and the program's calls make `n`
tries, over 15 taken as 15; `connect` takes `tries` (1–15), the engine's `connect`/`connect_lasting`
and `tries_lasting` a call's own count (model first, the granted vectors' `call-tries-asked`). The
guide has his PipeWire recipe (`type pipewire`, `playback_node`/`capture_node`, which set
`target.object`; checked against PipeWire 1.6.2's `pcm_pipewire.c`) and qpwgraph's activated
patchbay, which removed every connection it did not list. Not tried here with PipeWire.
**The early PENDING near linbpq's step (2026-12-04, `00-plan.md`):** real linbpq scanning two
channels, 60 calls an arm, ADR-0138's last-quarter withhold on and off: 44 and 46 connected, no
wrong-dial answer either way, so the rule stays. What costs linbpq calls is the beat taken as
unknown after a session: linbpq waits 15 s after one before stepping again, and a call decoded
then is refused "has just restarted its scan" (16 of 60 calls on the bench, which calls soon
after each session). Not changed: the rule is Trimode's.
**A second program beside linbpq (2026-12-04, KG9NI had to stop linbpq to use RadioPost;
`00-plan.md`, `bench/share_run.py`):** linbpq's scan stops only for its own calls and sessions and
does not read `BUSY`, so with it scanning a RadioPost stand-in on the node's Aether connected 0 of
6 calls (linbpq moved the radio 4–101 ms after each of 36 key releases); with the sysop's `RADIO
<port> SCANSTOP`, the radio set at flrig and `SCANSTART` after, 6 of 6. The author chose to document
it (`docs/user/linbpq.md`, *Another program beside linbpq*), Aether unchanged; the other program
needs a callsign linbpq's `MYCALL` does not claim.

**The radio's mode (2026-12-02, the author: the home station sat in LSB after a phone contact and
a session from the mobile failed with nothing to say why; schema 17, `rig_mode`, no wire change).**
Where the keying interface can ask (CAT, rigctld, FLRig), `station/radio_mode.rs` reads the radio's
mode every 5 s while idle, in the background with the dial (`Asked.mode`/`set_mode`,
`Readings.mode`/`mode_set`; `Ptt::rig_mode`, `reads_mode`, `set_rig_mode`, `RigMode`, `ModeWant`):
Yaesu `MD0;` (C DATA-U, 2 USB, 1 LSB, 8 DATA-L), Kenwood `MD;` and on the TS-890S/990S `OM0;`
(USB-D/LSB-D; Kenwood is set to USB, since DATA SEND picks the data input), Icom CI-V `04`/`06` and
`1A 06` (data mode; NG = none), rigctld `m`/`M PKTUSB 0` (falls back to USB), FLRig
`rig.get_mode`/`rig.get_modes`/`rig.set_mode` by the radio's own names (`mode_from_name`). While
the radio reads a mode that does not send the audio on `[regulatory] sideband` (LSB, CW, AM, FM,
RTTY), the gate refuses every transmission (`Policy::radio_mode`, code `radio_mode`, rules or
none). `[radio] rig_mode` (live, in profiles, Setup step 2's **Radio mode**, shown only for those
three kinds): `data` (default) sets the sideband's data mode, `plain` USB, `check` nothing; a radio
already on the sideband, data or plain, is never changed. A refused change is asked again after
30 s. Log lines say each state once; `status.radio_mode`; the panel's `#mode-banner` on every tab
(no ×: nothing transmits until it clears); recordings carry `mode` settings. The author's answers:
always set it back (an operator who works phone on the same radio picks Check only), the target a
Setup choice, Aether only (RadioPost unchanged). The author's FTDX10 on beta.189 (2026-12-02): it
works. Not tried on a radio: the mobile's TS-480 (Kenwood `MD;`), an Icom's `06` without a filter
byte, the TS-890S/990S `OM`, Elecraft; a station keyed by RTS or VOX cannot be read.

**KG9NI's RadioPost calls of 2026-12-05 (report 24, `24-radiopost-kg9ni-beta190.md`; the author's
"go ahead with 1, 2, 3 and 4").** Four fixes. *The DISC's acknowledgement* (ADR-0135 §7): the engine
keeps what was undelivered when a session ended (`ended_undelivered`, model first, the granted
vectors' digests), and the daemon resolves the waiting sends against it before `session_ended`
(a reply the master's DISC acknowledged had been reported lost). *The moved radio*
(`station/dial_watch.rs`): a dial reading that changes during a call, probe or session is said
once a contact (`dial` log line, `status.dial_moved`, the panel's **Radio moved** banner); the
rules check reads the dial before each key whose reading is over 2 s old, so the move is seen
before the next. *The setup identifier's dial* (ADR-0055 §6, `station/identifier_dial.rs`): each
setup transmission's dial is kept (four at most); the identifier goes once on each, the station
tuning there as it starts (`identifier_to_its_dial`, from `start_pending`: queued transmissions
also start from the playback path, between passes) and back after the last; a `frequency.set` to
its dial is not refused for it (`dial_movable_to`). *The empty session* (ADR-0146, model first):
a called station that has decoded nothing of its caller but the call leaves one exchange after
the last try it heard (`unheard_caller_exchanges`, `unheard_caller_s` 45 at least), not four; 45 s
alone cut live weak floor sessions (the caller's second transmission comes 40.3 s after the
acceptance). Harness: `until WHO STATE S` (time in `transfers`; a step's entry there seeds later
messages' bytes, so older steps add none), scenario `80m-caller-stops-during-acceptance-2300`
(idle 66 s, was 264 s). **`TwoStationSim.run` stops at its last event**: step a model test with a
clock of its own (`_step_until` in `test_granted.py`), and tick an engine idle since long before
(`a.tick(sim.t)`) before it calls, or its call is stamped in the past. The harness runs under
`uv run` (the channel server needs scipy).

**Commands for the author run in Windows PowerShell 5.1**, which refuses `&&` and `||`: give
one command per block (or join them with `;` only where a failure need not stop the next), and
tag a release by its commit hash when master has moved past it.

**Never run an installer or the packaged app from a Claude session on the author's
machine.** The session's view of `AppData` and `HKCU` is the desktop app's virtualised
one — `%LOCALAPPDATA%` written from a session physically lands in
`AppData\Local\Packages\Claude_pzs8sxrjxfjjc\LocalCache\Local\`, invisible to the author in
Explorer, and files there can be stale copies — so **bench material the author must open
goes under `C:\Dev\AetherBench\`** (the VarAC scratch copies are there); the Desktop and
Start-menu folders are real:
a silent NSIS install rewrote the author's shortcuts to a scratch directory once. Inspect
an installer by extracting it, not by running it; the real install is
`C:\Users\Facundo\AppData\Local\Aether HF\`, updated in place by the updater.

Every ported layer has a `tests/model_vectors.rs` fed by a `tools/make_*_vectors.py`
generator, and CI regenerates them and fails on drift (`tools/check_vectors.py`; protocol 8's
engine has its own, `granted_vectors.rs`, replayed input by input). **A vector mismatch means the core is
wrong** — regenerate only for a deliberate model change. Integer quantities are compared for
equality; floating-point ones to a tolerance carried in the vector file.

`docs/spec/air-interface.md` is public and its numeric tables are generated —
run `python tools/make_spec.py` after any waveform, mode or constant change, or
`model/tests/test_spec.py` fails.

`GrantedEngine.on_preamble` is told of a frame announced before it is decoded
(`PhyTiming.preamble_detect_s`); inside a session it changes nothing (ADR-0069 §2.5), and a caller
or a prober waits past the frame, which may be the answer.

Link layer (`aether_model/link/`): `frames.py` (DATA/CONTROL/connect formats, callsign
packing), `granted.py` (`GrantedEngine`, granted slots, event-driven:
`connect/send/disconnect/tick/on_frame` → `Action`s, and the types it hands its driver),
`rate.py` (rate recommendation), `sim.py` (`TwoStationSim` discrete-event driver), `harness.py`
(real-PHY bridge, `phy_timing`), `fading.py` (the link bench's fading pipe), `datagram.py`. The
DATA header is static across a frame's retransmissions so the receiver can soft-combine
identical codewords; the RV and the count of frames to follow ride outside the codeword (the
chips, or a tone frame's middle sync block), not in the header.
Benchmarks: `tools/bench_phy.py` (≈ 40 min full grid) and `tools/bench_ldpc.py`; golden
vectors: `tools/make_vectors.py` (regenerate only with an ADR).
