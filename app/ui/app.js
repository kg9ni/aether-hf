// Aether HF station panel.
//
// Talks to `aetherd` over the control API in `docs/spec/control-api.md`: a WebSocket at
// /v1 carrying requests correlated by id, and unsolicited events. Plain ES modules with no
// build step — see ADR-0005 — so the daemon can serve this directory as it stands and a
// gateway needs no Node toolchain to build.

import { createScopes, mountSignalBody, surface, tokens } from "./scopes.js";
import { sizeOnScreen } from "./placement.js";

const endpoint = () => {
  // Served by the daemon: talk to wherever we were loaded from. Opened as a file (the Tauri
  // shell, or a browser pointed at the checkout): fall back to the default loopback port.
  if (location.protocol === "http:" || location.protocol === "https:") {
    const scheme = location.protocol === "https:" ? "wss:" : "ws:";
    return `${scheme}//${location.host}/v1`;
  }
  return "ws://127.0.0.1:8515/v1";
};

const $ = (id) => document.getElementById(id);

// ── connection ──────────────────────────────────────────────────────

const pending = new Map();
let socket = null;
let nextId = 1;
let reconnectDelay = 500;

function call(method, params = {}) {
  return new Promise((resolve, reject) => {
    if (!socket || socket.readyState !== WebSocket.OPEN) {
      reject(new Error("not connected to the modem"));
      return;
    }
    const id = String(nextId++);
    pending.set(id, { resolve, reject });
    socket.send(JSON.stringify({ id, method, params }));
    // A modem that never answers must not leave a button disabled for ever.
    setTimeout(() => {
      if (pending.delete(id)) reject(new Error(`${method} timed out`));
    }, 10000);
  });
}

function connect() {
  const url = endpoint();
  $("footer-endpoint").textContent = url;
  socket = new WebSocket(url);

  socket.addEventListener("open", async () => {
    reconnectDelay = 500;
    setLink(true);
    scopesWanted();
    log("connected to the modem");
    refreshStatus();
    loadCapabilities();
    loadHeard();
    loadSessions();
    loadMemories();
    // devices first: the configuration selects among them, and a profile's guess must not
    // overwrite what the file says
    await loadDevices();
    await loadConfig();
    loadProfiles();
    loadVarac();
    findHostapps();
  });

  socket.addEventListener("message", (message) => {
    let frame;
    try {
      frame = JSON.parse(message.data);
    } catch {
      return;
    }
    if (frame.event !== undefined) {
      onEvent(frame);
      return;
    }
    const waiting = pending.get(frame.id);
    if (!waiting) return;
    pending.delete(frame.id);
    if (frame.ok) waiting.resolve(frame.result ?? {});
    else {
      // the refusal's code travels with it: a transmission the rules refused is logged as
      // the rules' ("regulatory"), with the decision the modem attached
      const error = new Error(frame.error?.message ?? "the modem refused");
      error.code = frame.error?.code ?? null;
      error.decision = frame.result?.decision ?? null;
      waiting.reject(error);
    }
  });

  socket.addEventListener("close", () => {
    setLink(false);
    scopes.stop();
    showSignalLive();
    for (const [id, waiting] of pending) {
      waiting.reject(new Error("the connection closed"));
      pending.delete(id);
    }
    // Back off, but keep trying: a gateway's daemon restarting is a normal event and the
    // panel should come back on its own rather than needing a reload.
    setTimeout(connect, reconnectDelay);
    reconnectDelay = Math.min(reconnectDelay * 2, 10000);
  });

  socket.addEventListener("error", () => socket.close());
}

function setLink(up) {
  setLamp("lamp-link", up, up ? "Connected to the modem" : "Not connected to the modem");
  if (!up) {
    setState("offline", "Not connected", `No modem at ${endpoint()}. Retrying.`);
    $("footer-version").textContent = "not connected";
    setLamp("lamp-ptt", false, "Transmitter off");
    setLamp("lamp-rx", false, "Nothing arriving");
    setLamp("lamp-busy", false, "Channel clear");
    // Debug mode's question is answered to the modem: left open over a panel that lost it,
    // it held every tab with no way past it (a first start on a Mac, 2026-12-07). It asks
    // again with the first status once the modem is back.
    const debugDialog = $("debug-dialog");
    if (debugDialog.open) debugDialog.close();
  }
  for (const id of [
    "btn-connect",
    "btn-disconnect",
    "btn-abort",
    "btn-beacon",
    "btn-probe",
    "btn-send",
    "btn-record",
    "memory",
    "btn-memory-add",
    "btn-memory-remove",
    "btn-scan-stop",
  ]) {
    $(id).disabled = !up;
  }
  renderProfiles();
}

// ── events ──────────────────────────────────────────────────────────

function onEvent(frame) {
  const data = frame.data ?? {};
  switch (frame.event) {
    case "metrics":
      applyMetrics(data);
      break;
    case "ptt":
      setLamp("lamp-ptt", data.on === true, data.on === true ? "Transmitter keyed" : "Transmitter off");
      break;
    case "state":
      log(`${data.name}: ${data.detail}`, false, "state");
      if (data.name === "connected") {
        resetReceived();
        markSession(data.remote || data.detail);
        // a program's session says whose it is (ADR-0106); its claim is in the last status
        showBanner(
          "connected",
          `Connected to ${data.remote || data.detail}${ownerSuffix({ owner: data.owner, claims: lastStatus?.claims })}`,
        );
        chime("up");
        focusComposer();
      } else if (data.name === "disconnected") {
        const left = leftBehind ? `. ${leftBehindText(leftBehind)}` : "";
        leftBehind = "";
        showBanner("ended", `Session ended: ${data.detail}${left}`, 15000);
        chime("down");
      }
      refreshStatus();
      break;
    case "frame":
      onFrame(data);
      break;
    case "heard":
      noteHeard(data);
      break;
    case "sent":
      onSent(data);
      break;
    case "session":
      noteSession(data);
      break;
    case "profile":
      // the settings, the dials or the profiles changed: the star by the name follows, and
      // so does whether VarAC default is the one in use
      applyProfiles(data);
      if (varac) loadVarac();
      break;
    case "data":
      onReceivedData(data.data ?? "");
      break;
    case "log":
      log(data.detail ?? "", data.name === "error" ? "error" : data.level === "warn" ? "warn" : "info", data.name ?? "modem");
      // the host adapter's warnings — a CQ the station refused, which the program heard only as
      // WRONG — are also said in the programs chip's tooltip, where the operator looks first
      if (data.name === "host" && data.level === "warn") {
        hostWarning = { at: Date.now(), text: data.detail ?? "" };
        refreshStatus();
      }
      // the probe's answer, or its absence, where the button is
      if (data.name === "probe") noteProbe(data.detail ?? "");
      if (data.name === "test") noteTest(data.detail ?? "");
      // a sender that left without what the path would not carry says how much (ADR-0039)
      if (data.name === "disconnect") leftBehind = data.detail ?? "";
      // what the banner shows moves with these at once, not at the next poll — and the header
      // and Setup's callsign box with a program arriving or leaving (ADR-0108)
      if (["probe", "test", "beacon", "disconnect", "closing", "claims", "identifier"].includes(data.name)) refreshStatus();
      break;
    case "regulatory":
      onRegulatory(data);
      break;
    case "dial":
      // the radio's dial moved: the readout, the list and the rules' verdict follow now
      refreshStatus();
      break;
    case "scan":
      // a program's scan started, changed or ended (ADR-0129)
      refreshStatus();
      break;
    case "bandwidth":
      // the station moved to its other bandwidth, or back (ADR-0026): another ladder of modes
      renderBandwidth(data);
      loadCapabilities();
      break;
    case "mismatch":
      // a call or probe to this station in a bandwidth whose calls it does not answer
      // (ADR-0035): said where the operator looks, not only in the log
      renderMismatch(data);
      break;
    case "audio":
      // the sound card went or came back, or was found under another name (ADR-0137)
      refreshStatus();
      break;
    case "devices":
      // the daemon listed the devices again, off its loop, and found one plugged in or taken
      // away: the lists follow, keeping what is chosen
      fillDevices(data);
      break;
    case "hostapps":
      // a look for Winlink's programs, made off the modem's loop, finished (ADR-0133)
      renderHostapps(data);
      break;
    default:
      log(JSON.stringify(data), false, frame.event);
  }
}

// The probe's report is the modem's own sentence — "KK4XYZ hears us at 12 dB, heard at
// 14.0 dB" or "KK4XYZ: no answer" — shown as it is, beside the button that asked.
function noteTest(detail) {
  const line = $("test-result");
  line.textContent = `Test session: ${detail}`;
  line.dataset.state = detail.startsWith("aborted") || detail.startsWith("stopped") ? "warn" : "ok";
}

// ── the test session's progress ─────────────────────────────────────
// What the operator needs while a test runs: the step, out of the six; for a transfer, the
// bytes acknowledged of the total; on the ladder, the rung under test out of all of them,
// the fastest that has passed and the failures in a row that end it; the rung the link is
// using and how the other station hears this one; and the time — elapsed, and the most
// the budget leaves. No countdown: how long a step takes is the path's to say. The old
// line said "0 rungs" through three whole tests with ND1J that never reached the ladder,
// which read as a ladder that would not climb.

// the transfers first, measured as the link runs, then the ladder (ADR-0074)
const TEST_STEPS = ["probe", "connect", "message", "file", "ladder", "disconnect"];
const TEST_STEP_NAMES = {
  probe: "probing",
  connect: "calling",
  message: "sending the message",
  file: "sending the file",
  ladder: "climbing the mode ladder",
  disconnect: "disconnecting",
};

function rungLabel(mode, name) {
  return name ? `rung ${mode} (${name})` : `rung ${mode}`;
}

function renderTestProgress(t) {
  const box = $("test-progress");
  if (!t) {
    box.hidden = true;
    return;
  }
  box.hidden = false;
  const index = TEST_STEPS.indexOf(t.step);
  const where = index >= 0 ? `step ${index + 1} of ${TEST_STEPS.length}` : t.step;
  const left = t.remaining_s != null ? ` · at most ${formatDuration(t.remaining_s)} left in the budget` : "";
  $("test-step").textContent =
    `Test with ${t.remote}: ${TEST_STEP_NAMES[t.step] ?? t.step} (${where}) · ${formatDuration(t.elapsed_s)} elapsed${left}`;

  const bar = $("test-bar");
  const label = $("test-bar-label");
  const ladder = t.ladder ?? null;
  if (t.transfer && t.transfer.bytes > 0) {
    bar.max = t.transfer.bytes;
    bar.value = t.transfer.acked;
    label.textContent = `${t.transfer.acked} of ${t.transfer.bytes} bytes acknowledged`;
  } else if (t.step === "ladder" && ladder && ladder.total > 0) {
    bar.max = ladder.total;
    bar.value = ladder.done;
    label.textContent = `${ladder.done} of ${ladder.total} rungs tried`;
  } else {
    bar.max = 1;
    bar.value = 0;
    label.textContent = "";
  }

  const rungs = $("test-ladder");
  if (ladder && (t.step === "ladder" || ladder.done > 0)) {
    const parts = [];
    if (ladder.testing != null) {
      parts.push(
        `Testing ${rungLabel(ladder.testing, ladder.testing_name)}, rung ${ladder.done + 1} of ${ladder.total}, ${ladder.frames} frame${ladder.frames === 1 ? "" : "s"}`,
      );
    }
    parts.push(
      ladder.highest_passed != null
        ? `highest passed: ${rungLabel(ladder.highest_passed, ladder.highest_passed_name)}`
        : "no rung passed yet",
    );
    parts.push(`failures in a row: ${ladder.failures_in_row} of ${ladder.failures_allowed}`);
    if (ladder.last) {
      const snr = ladder.last.snr_db != null ? ` at ${Math.round(ladder.last.snr_db)} dB` : "";
      const verdict = ladder.last.decoded * 2 >= ladder.last.frames ? "passed" : "failed";
      parts.push(
        `last: rung ${ladder.last.mode} ${verdict}, ${ladder.last.decoded}/${ladder.last.frames}${snr}`,
      );
    }
    rungs.textContent = parts.join(" · ");
    rungs.hidden = false;
  } else {
    rungs.hidden = true;
  }

  const link = t.link ?? null;
  if (link) {
    const heard =
      link.heard_there_db != null ? ` · ${t.remote} hears us at ${Math.round(link.heard_there_db)} dB` : "";
    $("test-link").textContent = `In use: ${rungLabel(link.rung, link.rung_name)}${heard}`;
  } else {
    $("test-link").textContent = "";
  }
}

// How many probes the modem sends before it says a probe went unanswered (the daemon's
// PROBE_TRIES): the first is "1/2" from the moment the button is pressed.
const PROBE_TRIES = 2;

function noteProbe(detail) {
  const line = $("probe-result");
  // "KK4XYZ: no answer, probing again (2/2)": the first went unanswered and a second is out
  const again = /^(.*): no answer, probing again \((\d+)\/(\d+)\)$/.exec(detail);
  if (again) {
    line.textContent = `Probing ${again[1]}… ${again[2]}/${again[3]}`;
    delete line.dataset.state;
    return;
  }
  // "KK4XYZ: no answer to 2 probes", said as the modem says it
  const unanswered = detail.includes("no answer");
  line.textContent = unanswered ? `${detail}.` : detail;
  line.dataset.state = unanswered ? "warn" : "ok";
}

// ── the session banner and chime ────────────────────────────────────
// A session coming up or ending is the one thing at the radio that must not be missed,
// and the state strip is small and on one tab: a banner across every tab says it in large
// type, and a chime says it out loud. A browser plays sound only once the page has been
// touched, so the first click or key unlocks it; until then the banner does the telling.

let chimeContext = null;
function unlockChime() {
  if (chimeContext) return;
  try {
    chimeContext = new (window.AudioContext || window.webkitAudioContext)();
  } catch {
    chimeContext = null;
  }
}
document.addEventListener("pointerdown", unlockChime, { once: true });
document.addEventListener("keydown", unlockChime, { once: true });

function chimeEnabled() {
  try {
    return localStorage.getItem("aether.chime") !== "off";
  } catch {
    return true;
  }
}

// two rising notes for a session up, two falling for one ended
function chime(kind) {
  if (!chimeEnabled()) return;
  playNotes(kind === "up" ? [[660, 0], [880, 0.16]] : [[660, 0], [440, 0.16]], 0.3, 0.24);
}

// `notes` are [hertz, start in seconds]; each rises to `peak` and dies away over `length`
function playNotes(notes, peak, length) {
  if (!chimeContext) return;
  if (chimeContext.state === "suspended") chimeContext.resume();
  const t0 = chimeContext.currentTime + 0.02;
  for (const [hz, at] of notes) {
    const osc = chimeContext.createOscillator();
    const gain = chimeContext.createGain();
    osc.type = "sine";
    osc.frequency.value = hz;
    gain.gain.setValueAtTime(0.0001, t0 + at);
    gain.gain.exponentialRampToValueAtTime(peak, t0 + at + 0.02);
    gain.gain.exponentialRampToValueAtTime(0.0001, t0 + at + length);
    osc.connect(gain).connect(chimeContext.destination);
    osc.start(t0 + at);
    osc.stop(t0 + at + length + 0.02);
  }
}

let bannerTimer = null;
// Show the banner in a state, pulsing once so the change is seen; `hideAfterMs` takes it
// down again — an ended session need not stay on the screen for ever.
function showBanner(state, text, hideAfterMs = 0) {
  const banner = $("session-banner");
  clearTimeout(bannerTimer);
  banner.dataset.state = state;
  $("session-banner-text").textContent = text;
  $("session-banner-note").textContent = "";
  banner.hidden = false;
  banner.classList.remove("pulse");
  requestAnimationFrame(() => requestAnimationFrame(() => banner.classList.add("pulse")));
  if (hideAfterMs > 0) {
    bannerTimer = setTimeout(() => {
      banner.hidden = true;
    }, hideAfterMs);
  }
}

// What a sender that left without the rest of its queue said it left (ADR-0039, ADR-0072),
// for the banner that says the session ended.
let leftBehind = "";

// The modem's sentence ("10228 bytes not delivered; closing 61 s after the disconnect was
// asked") as the ended banner says it: what was left, then why, in brackets.
function leftBehindText(said) {
  const text = said.replace(/; closing (.*)$/, " ($1)");
  return text.charAt(0).toUpperCase() + text.slice(1);
}

// What a disconnect still waits for and for how long at most (ADR-0072): on a slow path a
// queue took minutes, and the operator took Disconnect for broken. One short sentence for the
// banner and the line under the buttons: "sending the last 1.2 kB (45 s at most). Abort closes
// now." A slave's limit is a floor — the master counts from when it reads the request — so it
// says "about"; a slave with nothing queued is only waiting for the caller to close. `them`
// is the other station as the sentence names it: "it" after the banner's callsign.
function drainText(status, them = "it") {
  const bytes = status.queued_bytes ?? 0;
  const master = status.role === "master";
  const left = status.leave_in_s;
  if (left != null && left < 1) return "closing now.";
  let what;
  if (bytes > 0) what = `sending the last ${formatBytes(bytes)}`;
  else if (master) what = "finishing the transfer";
  else return `asking ${them} to close. Abort closes now.`;
  if (left != null) what += master ? ` (${Math.ceil(left)} s at most)` : ` (about ${Math.ceil(left)} s)`;
  return `${what}. Abort closes now.`;
}

// The station probed last from this panel, for the banner: the status says a probe is out,
// not to whom.
let probeTarget = "";

// What the banner says the station is doing, from the status just read: the session first,
// then anything else under way that somebody is waiting on. ND1J pressed Disconnect, saw
// nothing change while his station finished what it had queued, and took the button for
// broken (2026-10-05); every action that takes a while now says so until it is done.
function bannerFor(status) {
  const who = status.remote || "";
  const test = status.test;
  // a program's call or session, said with the program's name (ADR-0106)
  const forProgram = ownerSuffix(status);
  if (status.state === "connecting") {
    return ["calling", test ? `Test session: calling ${who}…` : `Calling ${who}…${forProgram}`];
  }
  if (status.state === "disconnecting") {
    return ["closing", `Disconnecting from ${who}: waiting for the answer…`];
  }
  if (status.state === "connected" && status.closing) {
    return ["closing", `Disconnecting from ${who}: ${drainText(status)}`];
  }
  if (status.state === "connected") {
    if (test) return ["connected", `Test session with ${who}: ${TEST_STEP_NAMES[test.step] ?? test.step}`];
    return ["connected", `Connected to ${who || "?"}${forProgram}`];
  }
  if (test) return ["working", `Test session with ${test.remote}: ${TEST_STEP_NAMES[test.step] ?? test.step}…`];
  if (status.probing) {
    // which of the modem's probes is out: "1/2", then "2/2" when the first went unanswered
    const tries = Array.isArray(status.probe_try) ? ` ${status.probe_try[0]}/${status.probe_try[1]}` : "";
    return ["working", `${probeTarget ? `Probing ${probeTarget}…` : "Probing…"}${tries}`];
  }
  if (status.beacon?.waiting) {
    return ["working", status.beacon.waiting_for_clear ? "Beacon waiting: the channel is busy" : "Sending a beacon…"];
  }
  if (setupIdentifier && !status.transmitting) return ["working", setupIdentifierText()];
  if (status.transmitting) return ["working", "Transmitting…"];
  return null;
}

// Change an element's words only when they differ: a live region speaks on every change.
function setText(element, text) {
  if (element.textContent !== text) element.textContent = text;
}

// The identifier a call or probe that led to no session still owes (ADR-0055): the radio keys
// for it about half a minute later, with nothing else under way, and an operator watching a
// TX-500 took that for a fault (2026-11-23). `dueMs` is when it is due on this clock, so the
// banner counts down between the status reads.
let setupIdentifier = null;

const SETUP_AFTER = {
  call: "a call nobody answered",
  probe: "a probe with no call after it",
  "probe answer": "answering a probe that no call followed",
  acceptance: "an answered call that became no session",
};

function noteSetupIdentifier(status) {
  const setup = status.identifier?.setup;
  if (!setup) {
    setupIdentifier = null;
    return;
  }
  const dueMs = Date.now() + (setup.in_s ?? 0) * 1000;
  // the same identifier read again keeps its count: a status read late would make it jump
  const same = setupIdentifier && setupIdentifier.as === setup.as && Math.abs(setupIdentifier.dueMs - dueMs) < 1500;
  // a program that stood the station aside holds it (ADR-0055 §5): named as the panel names it
  const holder = setup.held_by == null ? null : (status.claims ?? []).find((c) => c.id === setup.held_by);
  const heldBy =
    setup.held_by == null ? null : !holder ? "a program" : holder.kind === "host" ? "the external program" : programName(holder);
  // where the radio is, so the banner names the identifier's dial when it is another (ADR-0055 §6)
  setupIdentifier = { ...setup, heldBy, radioHz: status.frequency_hz ?? null, dueMs: same ? setupIdentifier.dueMs : dueMs };
}

function setupIdentifierText() {
  const id = setupIdentifier;
  const why = SETUP_AFTER[id.after] ?? SETUP_AFTER.call;
  // the dial it goes on, said when the radio is elsewhere: the station tunes it there first
  const elsewhere = id.dial_hz && id.radioHz && Math.abs(id.dial_hz - id.radioHz) > 50;
  const as = elsewhere ? `${id.as} on ${(id.dial_hz / 1e6).toFixed(4)} MHz` : id.as;
  if (id.waiting) return `Identifying as ${as} once the channel is clear, after ${why}.`;
  if (id.heldBy) {
    const minutes = Math.max(1, Math.ceil((id.latest_in_s ?? 0) / 60));
    return `Identifying as ${as} once ${id.heldBy} answers calls again (${minutes} min at most), after ${why}.`;
  }
  // in steps of five, as the other countdowns move with the status reads: the banner is read
  // aloud by a screen reader each time it changes
  const left = Math.ceil((id.dueMs - Date.now()) / 1000);
  const seconds = left > 5 ? Math.ceil(left / 5) * 5 : left;
  return seconds > 0
    ? `Identifying as ${as} in ${seconds} s, after ${why}.`
    : `Identifying as ${as} now, after ${why}.`;
}

// " for RadioPost gateway": the program whose call or session is under way, from its claim
// (ADR-0106); nothing for the station's own.
function ownerSuffix(status) {
  if (status.owner == null) return "";
  const claim = (status.claims ?? []).find((c) => c.id === status.owner);
  return claim ? ` for ${programName(claim)}` : " for a program";
}

// A program's name as the panel says it: the host interface's is "external program".
function programName(claim) {
  return claim.kind === "host" ? "external program" : claim.app || "a program";
}

// Keep the banner true to the status the panel just read: a reload lands on a session
// already up, a call placed by an external program shows as calling, and an idle modem with
// nothing under way takes a stale banner down. A session's end stays up its while: the
// identifier that follows it is no news.
function syncBanner(status) {
  const banner = $("session-banner");
  const showing = banner.hidden ? "" : banner.dataset.state;
  noteSetupIdentifier(status);
  // the ended session stays up its while; an identifier still owed is said after it, and no
  // longer once it has gone
  if (showing === "ended") setText($("session-banner-note"), setupIdentifier ? `. ${setupIdentifierText()}` : "");
  const next = bannerFor(status);
  if (next) {
    const [state, text] = next;
    if (showing === "ended" && state === "working") return;
    if (showing === state) setText($("session-banner-text"), text);
    else showBanner(state, text);
  } else if (showing && showing !== "ended") {
    banner.hidden = true;
  }
}

// ── status ──────────────────────────────────────────────────────────

const STATE_TEXT = {
  idle: ["Idle", "Listening. No session."],
  connecting: ["Calling", "Waiting for the other station to answer."],
  connected: ["Connected", "Session up."],
  disconnecting: ["Closing", "Finishing what is queued, then closing."],
};

function setState(key, name, detail, remote = "") {
  const named = remote ? `${name} with ${remote}` : name;
  $("state-strip").dataset.state = key;
  $("state-name").textContent = named;
  $("state-detail").textContent = detail;
  // the header's display well carries the same state on every tab, the other station first in
  // a span of its own: the state's words give way in a narrow window, the callsign never does
  // ("Connected with …" at 994 px, report 13 §13.3)
  const who = $("strip-who");
  who.dataset.state = key;
  who.textContent = remote;
  who.hidden = !remote;
  who.title = remote ? `The other station: ${named}` : "The other station in the call or session";
  const strip = $("strip-state");
  strip.dataset.state = key;
  strip.textContent = name;
  strip.title = detail ? `${named}. ${detail}` : named;
}

// The status the panel last saw: whether a restart is something it can do for the operator.
let lastStatus = null;

async function refreshStatus() {
  let status;
  try {
    status = await call("status");
  } catch {
    return;
  }
  lastStatus = status;
  const [name, detail] = STATE_TEXT[status.state] ?? ["Unknown", ""];
  // the engine keeps the last session's callsign after it ends: name it only while there is a
  // call or a session to name
  const who = status.remote && status.state !== "idle" ? status.remote : "";
  setState(status.state, name, detail, who);
  syncBanner(status);

  // the callsign in use: the session's, a program's while one speaks for the station, or the
  // station's own (ADR-0108)
  $("callsign").textContent = status.callsign || "—";
  applyCallsignOwner();
  renderBandwidth(status.bandwidth);
  renderHeld(status);
  renderDebug(status.debug);
  // a first run: the configuration still has the placeholder callsign, so the wizard is
  // where this panel should open — once, and only until Setup is saved
  const ownCallsign = (status.own_callsigns ?? [])[0] ?? status.callsign;
  if (!firstRunShown && ownCallsign === "N0CALL") {
    firstRunShown = true;
    selectTab($("tab-setup"));
  }
  $("footer-version").textContent = `aetherd ${status.version} · ptt: ${status.ptt}`;
  $("help-daemon").textContent = `aetherd ${status.version}`;
  $("help-callsign").textContent = status.callsign || "—";
  $("help-ptt").textContent = status.ptt;
  setLamp("lamp-ptt", status.transmitting === true, status.transmitting ? "Transmitter keyed" : "Transmitter off");
  setLamp("lamp-busy", status.channel_busy === true, status.channel_busy ? "Channel busy" : "Channel clear");

  $("v-queued").textContent = String(status.queued_bytes ?? 0);
  const saving = status.compression_saving ?? 0;
  $("v-compress-sub").textContent = status.compressing
    ? `bytes to send · compressed ${Math.round(saving * 100)}%`
    : "bytes still to send";

  const dial = $("dial");
  if (status.frequency_hz) {
    dial.textContent = formatHz(status.frequency_hz);
    dial.hidden = false;
  } else {
    dial.hidden = true;
  }
  const host = status.host ?? { enabled: false, connected: false };
  $("d-host").textContent = host.enabled ? (host.connected ? "connected" : "listening") : "off";
  $("d-host-sub").textContent = host.enabled
    ? `${host.command_address ?? ""} · data ${host.data_address ?? ""}`
    : "turn on External programs in Setup";
  applyKiss(status.kiss ?? null, host, status.datagrams ?? null);

  applyMetrics(status.metrics ?? {});
  renderCounters(status.counters ?? {});

  applyDial(status);
  applyRegulatory(status.regulatory ?? null);
  applyDeclaredDial(status);
  keyingSummary();
  applyAboutFromStatus(status);
  applyBeacon(status.beacon ?? null);
  identifierMax = status.identifier?.max_wpm ?? null;
  showCwidCap();
  $("btn-connect").disabled = status.state !== "idle";
  $("btn-beacon").disabled = status.state !== "idle";
  $("btn-probe").disabled = status.state !== "idle";
  // one button: it starts a test session when the station is idle, and stops the one
  // that is running
  $("btn-test").textContent = status.test ? "Stop test" : "Test session";
  $("btn-test").disabled = !status.test && status.state !== "idle";
  testRunning = Boolean(status.test);
  renderTestProgress(status.test ?? null);
  if (status.remote) lastRemote = status.remote;
  reconcileSent(status);
  applyRecording(status.recording ?? null);
  applyFaults(status);
  applyRecordingsDir(status.recordings_dir ?? null);
  // a fresh call must not leave the last probe's or test's outcome on the panel: a
  // stale "no answer" sitting through a session that then succeeds is exactly the
  // confusion reported after the first radio-to-radio test
  if (status.state !== "idle") {
    clearNote("probe-result");
    if (!testRunning) clearNote("test-result");
  }
  $("btn-disconnect").disabled = status.state === "idle";
  $("btn-abort").disabled = status.state === "idle";
  applyClosing(status);
  $("btn-send").disabled = status.state !== "connected";
  $("send-note").textContent =
    status.state === "connected" ? "" : "Not connected";
}

let modeTable = [];
// The fastest mode the configuration holds, kept until the mode list it is chosen from has
// arrived: the configuration and the capabilities come back in either order, and a list
// filled after the configuration showed its first entry — rung 0 — which the next Save
// wrote. KO4WX ran a whole evening at 22 bit/s on a path carrying rungs 3–5 (2026-10-10).
let configuredMaxMode = null;

// The Disconnect button says what it will do now, and the line under it what a close waits
// for: in five sessions with KE4QCM (2026-09-25) Disconnect seemed to do nothing, and each
// ended with Abort.
function applyClosing(status) {
  const calling = status.state === "connecting";
  const button = $("btn-disconnect");
  button.textContent = calling ? "Stop calling" : "Disconnect";
  button.title = calling
    ? "Stop calling: no session has come up, so there is nothing to close"
    : "Close the session: what is queued is sent first, for a minute at most, then the session closes and says what was left. The called station asks the caller to close in its next answer. Abort closes at once";
  let note = "";
  if (status.closing) {
    const said = drainText(status, "the other station");
    note = said === "closing now." ? "Closing now." : `Closing: ${said}`;
  } else if (status.state === "disconnecting") {
    note = "Closing: waiting for the other station's answer.";
  }
  $("closing-note").textContent = note;
}

// A beacon just sent, said beside the Beacon button for a few seconds: its rung and the width it
// took. The bandwidth the header shows is the station's, which the beacon states; an operator
// took it for the beacon's own and looked for a way to change it (2026-11-28).
const BEACON_SENT_SHOWN_MS = 15000;
let beaconSentSeen = null;
let beaconSentTimer = null;

function beaconFormWords(form) {
  return form ? `rung ${form.rung} · ${Math.round(form.width_hz)} Hz` : "";
}

function showBeaconSent(beacon) {
  const flash = $("beacon-sent");
  const sent = beacon?.last_sent_ms ?? null;
  // the first status after loading says what went before: not news
  const fresh = beaconSentSeen !== null && sent !== null && sent !== beaconSentSeen;
  if (beaconSentSeen === null || sent !== beaconSentSeen) beaconSentSeen = sent ?? 0;
  if (!fresh) return;
  flash.textContent = beacon.form
    ? `Beacon sent · ${beaconFormWords(beacon.form)}`
    : "Beacon sent";
  flash.title = beacon.form
    ? `The beacon went on the tone floor's rung ${beacon.form.rung} (${beacon.form.kind}), `
      + `${Math.round(beacon.form.width_hz)} Hz wide, at either bandwidth. The bandwidth it `
      + "states is the one the station runs"
    : "The beacon went on the air";
  flash.hidden = false;
  clearTimeout(beaconSentTimer);
  beaconSentTimer = setTimeout(() => { flash.hidden = true; }, BEACON_SENT_SHOWN_MS);
}

// The beacon's line under the call buttons: the repeat and when the next is due, and when the
// last one went — ND1J asked where a beacon sent could be seen.
function applyBeacon(beacon) {
  showBeaconSent(beacon);
  const select = $("beacon-every");
  const every = beacon?.every_s ? Math.round(beacon.every_s / 60) : 0;
  if (document.activeElement !== select) {
    if (![...select.options].some((o) => Number(o.value) === every)) {
      const option = document.createElement("option");
      option.value = String(every);
      option.textContent = `every ${every} min`;
      select.append(option);
    }
    select.value = String(every);
  }
  const parts = [];
  // a beacon pressed for and not gone yet: ND1J pressed twice on a busy channel and saw
  // nothing either time (2026-09-29)
  if (beacon?.waiting) {
    parts.push(
      beacon.waiting_for_clear
        ? "Beacon waiting: the channel is busy — it goes when the signal stops, or on another dial if you pick one"
        : "Beacon waiting to go out",
    );
  }
  if (every) {
    const next = beacon.next_in_s ?? 0;
    parts.push(
      next < 5
        ? `Beaconing every ${every} min: the next as soon as the channel is clear`
        : `Beaconing every ${every} min: the next in ${formatDuration(next)}`,
    );
  }
  if (beacon?.last_sent_ms) {
    const form = beacon.form ? `, ${beaconFormWords(beacon.form)}` : "";
    parts.push(`last beacon sent ${clock(beacon.last_sent_ms)} (${relative(beacon.last_sent_ms)})${form}`);
  }
  if (beacon?.skipped) parts.push(`${beacon.skipped} skipped for a busy channel or station`);
  $("beacon-note").textContent = parts.join(" · ");
}

// The Morse identifier's speed, against what the rules allow an automatically keyed one:
// ND1J set a faster speed and heard 20 wpm whatever he set, and nothing said why.
let identifierMax = null;

// The operator's own Morse ID setting (`radio.cw_id`), and why the callsign in Setup requires
// the identifier whatever it says — the daemon's one rule, asked by `identifier.check`
// (ADR-0075). A US callsign shows the box ticked and greyed out; the setting is kept as it was
// and saved as it was, for any other callsign.
let cwidSetting = false;
let cwidRequired = null;
let cwidChecked = null;

function showCwid() {
  const box = $("radio-cwid");
  const forced = cwidRequired !== null;
  box.disabled = forced;
  box.checked = forced || cwidSetting;
  const why = forced
    ? `${cwidRequired}: this callsign identifies at the end of every session, whatever the box says`
    : "Send this station's callsign at the end of each session: the last thing it sends for the session";
  box.title = why;
  $("radio-cwid-box").title = why;
  showCwidCap();
}

// Ask the daemon whether the callsign in Setup requires the identifier, once the typing stops.
let cwidTimer = null;
function checkCwidRequired() {
  clearTimeout(cwidTimer);
  cwidTimer = setTimeout(async () => {
    const callsign = $("wz-call").value.trim().toUpperCase() || liveConfig.callsign || "";
    if (callsign === cwidChecked) return;
    try {
      const verdict = await call("identifier.check", { callsign });
      cwidChecked = callsign;
      cwidRequired = verdict.forced ? (verdict.reason ?? "Required for US callsigns (§97.119)") : null;
    } catch {
      cwidRequired = null; // a daemon from before ADR-0075: the setting alone decides
    }
    showCwid();
  }, 300);
}

// How the station identifies (ADR-0127): the Morse speed is shown only for Morse.
function showIdentifyBy() {
  $("radio-cwid-speed-row").hidden = $("radio-identify-by").value !== "morse";
}

function showCwidCap() {
  const field = $("radio-cwid-wpm");
  const wpm = Number(field.value);
  const capped = $("radio-cwid").checked && identifierMax !== null && Number.isFinite(wpm) && wpm > identifierMax;
  field.dataset.capped = String(capped);
  field.title = capped
    ? `Sent at ${identifierMax} wpm: the rules' limit on an automatic identifier (§97.119(b)(1))`
    : "Morse speed in words per minute; under the US rules an automatically keyed identifier goes no faster than 20 wpm (§97.119(b)(1)), whatever is set here";
}

// The rung the SNR chart draws the threshold of: the one the data is moving at when data moves
// (the receiving rung first: the chart's readings are of the frames heard here), else the rung
// this station would send at.
let currentMode = null;

function rungName(rung) {
  const entry = modeTable[rung];
  return entry ? `${entry.name}${entry.floor ? " (floor)" : ""}` : `rung ${rung}`;
}

function rungRate(rung) {
  const entry = modeTable[rung];
  return entry ? `${Math.round(entry.net_bit_rate)} bit/s` : "";
}

// The Mode tile and the well's rung. The tile has a row each way (the author's choice of
// 2026-11-25, report 22 §6): Sending, this station's data rung, and Receiving, the other
// station's, over the last 30 s. With nothing moving, Sending shows the rung this station's own
// rate controller would send at next (`metrics.mode`). While the other station only answers —
// headers and acknowledgements, no data — Receiving says *Control* and the frames' family
// (`metrics.receiving_control`, 0.2.0-beta.178): a dash there read as "nothing heard" (the
// author, 2026-11-25). Control frames carry no data, so no rate is shown for them. A dash is
// left only for nothing heard from the other station in 30 s. The well keeps its one line: the
// rung the data moves at, both when both. A daemon before 0.2.0-beta.109 says neither
// direction: its rung shows as the next.
function applyRung(metrics) {
  const mode = metrics.mode;
  const told = metrics.sending_rung !== undefined;
  const sending = told ? metrics.sending_rung : null;
  const receiving = told ? metrics.receiving_rung : null;
  const control = receiving == null ? (metrics.receiving_control ?? null) : null;
  if (sending == null && receiving == null && mode === undefined) return;
  currentMode = receiving ?? sending ?? mode;
  // the rung cell holds a number, a dash or Receiving's *Control*, nothing else, so it reads in
  // the tile's numerals whatever the state; "next" is a quiet word in the name cell (beta.177 drew "next: 0" in
  // the display face and it read as a warning). Outside a session there is no next: the
  // engine starts its controller afresh, and the next session's first rung comes from what
  // the call and its acceptance read, so the configured initial rung (0) is not shown
  const row = (rungId, nameId, rung, next) => {
    const rungCell = $(rungId);
    const nameCell = $(nameId);
    if (rung == null) {
      rungCell.textContent = "—";
      nameCell.textContent = "";
      return rungId === "v-mode-recv" ? "nothing heard in the last 30 s" : "none in the last 30 s";
    }
    rungCell.textContent = String(rung);
    nameCell.textContent = next ? `next · ${rungName(rung)}` : rungName(rung);
    return `rung ${rung}, ${rungName(rung)}, ${rungRate(rung)} on the air${next ? ", the next this station would send at" : ""}`;
  };
  const idle = sending == null && receiving == null;
  // a daemon that does not say (no `link` in its metrics) is taken as in a session, as before
  const inSession = metrics.link !== null;
  let sent = row("v-mode-send", "v-mode-send-name", idle ? (inSession ? mode : null) : sending, idle);
  if (idle && !inSession) {
    sent = "no session; the first rung of the next one is chosen from what the call reads";
  }
  let heard;
  if (control) {
    const family = control === "floor" ? "tone floor" : "OFDM";
    $("v-mode-recv").textContent = "Control";
    $("v-mode-recv-name").textContent = family;
    heard =
      `control frames only, on the ${family}: the other station is answering (headers and ` +
      "acknowledgements), and has sent no data in the last 30 s. Control frames carry no data, so they have no rate";
  } else {
    heard = row("v-mode-recv", "v-mode-recv-name", receiving, false);
  }
  $("mode-tile").title = `Sending: ${sent}. Receiving: ${heard}`;
  const strip = $("strip-rung");
  const answering = control ? "; the other station answers with control frames" : "";
  if (sending != null && receiving != null) {
    strip.textContent = `Rung ${sending} ↑  ${receiving} ↓`;
    strip.title = `Sending at rung ${sending}, receiving at rung ${receiving}`;
  } else if (receiving != null) {
    strip.textContent = `Rung ${receiving} ↓  ${rungRate(receiving)}`;
    strip.title = `Receiving at rung ${receiving}, ${rungRate(receiving)} on the air`;
  } else if (sending != null) {
    strip.textContent = `Rung ${sending} ↑  ${rungRate(sending)}`;
    strip.title = `Sending at rung ${sending}, ${rungRate(sending)} on the air${answering}`;
  } else if (inSession) {
    strip.textContent = modeTable[mode] ? `Rung ${mode}  ${rungRate(mode)}` : `Rung ${mode}`;
    strip.title = `No data moving: rung ${mode} is the rung this station would send at next${answering}`;
  } else {
    // outside a session there is no rung to show (the Mode tile's dash): the reading leaves
    // the well, and its hairline with it
    strip.textContent = "";
    strip.hidden = true;
    return;
  }
  strip.hidden = false;
}

function applyMetrics(metrics) {
  const mode = metrics.mode;
  applyRung(metrics);
  if (metrics.queued_bytes !== undefined) {
    $("v-queued").textContent = String(metrics.queued_bytes);
  }
  applyTxPeak(metrics.tx_peak_dbfs);
  keyingSummary();
  if (metrics.clipping !== undefined) applyClipping(metrics.clipping);
  // the link: the receiver's last frame, what the other end reports, the account
  if (metrics.snr_db !== undefined) {
    const snr = metrics.snr_db;
    const peer = metrics.peer_snr_db;
    $("v-snr").textContent = snr === null ? "—" : `${snr.toFixed(1)} dB`;
    $("strip-snr").textContent = snr === null ? "" : `SNR ${snr >= 0 ? "+" : ""}${snr.toFixed(1)} dB`;
    $("strip-snr").hidden = snr === null;
    $("v-snr-sub").textContent =
      peer !== null && peer !== undefined
        ? `they hear you at ${peer.toFixed(1)} dB`
        : snr === null
          ? "no frame heard yet"
          : "on the last frame heard";
    $("d-peer").textContent = peer === null || peer === undefined ? "—" : `${peer.toFixed(1)} dB`;
    if (peer !== null && peer !== undefined) notePeer(peer);
  }
  // a null offset is a noise trigger the modem would not vouch for: hold the last real
  // reading rather than blank it
  if (typeof metrics.cfo_hz === "number") applyOffset(metrics.cfo_hz);
  if (metrics.throughput_bps !== undefined) {
    $("v-throughput").textContent = metrics.link ? formatRate(metrics.throughput_bps) : "—";
    const at = Date.now();
    // speed is zero with no session; a rung's on-air rate is drawn only where data moved at
    // it, each way: the rung this station would send at moves nothing while it only answers
    // (KK4ODA-1's chart showed tone-36 under data arriving at tone4x100-75, report 12 §16).
    // A daemon that does not say (before 0.2.0-beta.109) is drawn as before, its own rung.
    // Control frames alone draw no *receiving at* line: they carry no data, and a rate there
    // would read as data arriving; the tile's Receiving row says *Control* instead
    const rateOf = (rung) => (rung == null ? null : (modeTable[rung]?.net_bit_rate ?? null));
    const told = metrics.sending_rung !== undefined;
    const sending = metrics.link ? rateOf(told ? metrics.sending_rung : mode) : null;
    const receiving = metrics.link && told ? rateOf(metrics.receiving_rung) : null;
    // no session is a gap in the curve, not a line on the chart's 10 bit/s floor
    throughputHistory.push({
      at,
      bps: metrics.link ? metrics.throughput_bps : null,
      sending,
      receiving,
    });
    while (throughputHistory.length && throughputHistory[0].at < at - SNR_SPAN_MS) throughputHistory.shift();
    if (throughputHistory.length > 1400) throughputHistory.shift();
  }
  if (metrics.link !== undefined) applyLink(metrics.link);
  if (metrics.rate_snr_db !== undefined) {
    const smoothed = metrics.rate_snr_db;
    $("d-rate").textContent = smoothed === null ? "—" : `${smoothed.toFixed(1)} dB`;
    const missed = metrics.missed_there;
    $("d-rate-sub").textContent =
      smoothed === null
        ? "nothing measured this session"
        : missed === null || missed === undefined
          ? "smoothed"
          : `smoothed · ${missed} ${missed === 1 ? "frame" : "frames"} not heard there`;
  }
  if (metrics.receiving !== undefined) {
    setLamp("lamp-rx", metrics.receiving === true, metrics.receiving ? "A burst is arriving" : "Nothing arriving");
  }
  if (metrics.transmitting !== undefined && metrics.receiving !== undefined) {
  }
  const level = metrics.level_db;
  const floor = metrics.noise_floor_db;
  if (level === null || level === undefined || floor === null || floor === undefined) {
    // Null is "not measured yet", not "quiet": the detector needs several seconds of audio
    // before its floor means anything, and drawing a zero would be a lie.
    $("v-excess").textContent = "—";
    $("v-floor").textContent = "still listening";
  } else {
    $("v-excess").textContent = `${(level - floor).toFixed(1)} dB`;
    $("v-floor").textContent = `floor ${floor.toFixed(1)} dBFS`;
    // while this station transmits the receiver is muted and the detector holds its
    // last reading, which is not the channel: the sample says so instead of carrying it
    const at = Date.now();
    history.push({
      at,
      level: metrics.transmitting === true ? null : level,
      // the largest level-over-floor the detector tested since the last sample: the decision
      // is made forty times a second, and `level` is one instant of it in twenty — the bar is
      // drawn to the louder of the two
      peak:
        metrics.transmitting === true || typeof metrics.excess_peak_db !== "number"
          ? null
          : floor + metrics.excess_peak_db,
      floor,
      tx: metrics.transmitting === true,
      rx: metrics.receiving === true,
      busy: metrics.channel_busy === true,
      // which path last lit the lamp — level, shape or frame — so the chart can say so
      // where the bars alone would contradict it
      why: typeof metrics.busy_reason === "string" ? metrics.busy_reason : null,
    });
    // as many as the longest span the operator can choose shows
    while (history.length && history[0].at < at - CHANNEL_KEEP_MS) history.shift();
    drawChart();
    // the SNR chart's window slides with the clock even when no frame arrives
    drawStatusChart();
  }
  if (level !== null && level !== undefined && floor !== null && floor !== undefined) {
    $("d-busy").textContent = metrics.channel_busy ? "busy" : "clear";
    const delta = level - floor;
    const signed = (v) => `${v >= 0 ? "+" : ""}${v.toFixed(1)}`;
    $("d-busy-sub").textContent = `level ${level.toFixed(1)} · floor ${floor.toFixed(1)} dBFS · delta ${signed(delta)} of ${busyThresholdDb} dB`;
    // the peak the detector tested since the last reading, and which path last lit it —
    // the two things the reading itself cannot show
    const peak = typeof metrics.excess_peak_db === "number" ? `peak ${signed(metrics.excess_peak_db)} dB` : "";
    // the passband's shape: flat noise reads about 6 dB, a narrowband signal 15 and up,
    // and it is the one reading the receiver's AGC cannot compress
    const shape = typeof metrics.shape_db === "number" ? `shape ${metrics.shape_db.toFixed(1)} dB` : "";
    // the radio's AGC holding its gain down: the floor follows it (ADR-0078), and this says why
    // the noise dropped
    const gain = typeof metrics.radio_gain_db === "number" ? `radio gain ${metrics.radio_gain_db.toFixed(0)} dB` : "";
    const why =
      metrics.busy_reason === "frame"
        ? "last lit by a decoded frame"
        : metrics.busy_reason === "shape"
          ? "last lit by the passband's shape"
          : metrics.busy_reason === "level"
            ? "last lit by the level"
            : "";
    $("d-busy-why").textContent = [peak, shape, gain, why].filter(Boolean).join(" · ");
  }
  // the lamp says which path lit it: the level threshold, or a frame acquired
  const why =
    metrics.busy_reason === "frame"
      ? "Channel busy: a frame decoded"
      : metrics.busy_reason === "shape"
        ? "Channel busy: a narrowband signal is in the passband"
        : metrics.busy_reason === "level"
          ? `Channel busy: the level crossed the threshold (${busyThresholdDb} dB over the floor)`
          : "Channel busy";
  setLamp("lamp-busy", metrics.channel_busy === true, metrics.channel_busy ? why : "Channel clear");
  if (metrics.transmitting !== undefined) {
    setLamp("lamp-ptt", metrics.transmitting === true, metrics.transmitting ? "Transmitter keyed" : "Transmitter off");
  }
  if (metrics.audio !== undefined) {
    updateMeter(metrics.audio);
    applyRxLevel(metrics.audio);
  }
}

function applyOffset(cfo) {
  if (cfo === null || cfo === undefined) {
    $("v-cfo").textContent = "—";
    $("v-cfo-sub").textContent = "offset of the last frame";
    return;
  }
  const rounded = Math.round(cfo);
  const sign = rounded > 0 ? "+" : rounded < 0 ? "−" : "";
  $("v-cfo").textContent = `${sign}${Math.abs(rounded)} Hz`;
  $("v-cfo-sub").textContent =
    Math.abs(cfo) < 3
      ? "on frequency"
      : cfo > 0
        ? "the other station is high"
        : "the other station is low";
}

function applyRxLevel(audio) {
  if (!audio.settled) {
    $("v-rx-level").textContent = "—";
    $("v-rx-level-sub").textContent = "still listening";
    $("d-audio").textContent = "—";
    return;
  }
  $("v-rx-level").textContent = `${audio.rms_dbfs.toFixed(0)} dBFS`;
  // clipping over the last ten seconds of the audio the station listened to (ADR-0105 §2.2)
  $("v-rx-level-sub").textContent = lastClipping?.clips
    ? `clipping ${(lastClipping.share * 100).toFixed(1)}%: turn it down`
    : `peak ${audio.peak_dbfs.toFixed(0)} dBFS`;
  $("d-audio").textContent = `${audio.rms_dbfs.toFixed(1)} dBFS`;
  $("d-audio-sub").textContent =
    `peak ${audio.peak_dbfs.toFixed(1)} dBFS · clipping ${(audio.clipping * 100).toFixed(2)}%`;
}

function applyLink(link) {
  if (!link) {
    $("v-session").textContent = "—";
    $("v-session-sub").textContent = "no session";
    $("v-bytes").textContent = "no session";
    $("v-throughput").textContent = "—";
    return;
  }
  $("v-session").textContent = formatDuration(link.seconds ?? 0);
  $("v-session-sub").textContent = `with ${link.remote ?? "—"}`;
  $("v-bytes").textContent =
    `↑ ${formatBytes(link.bytes_sent ?? 0)} · ↓ ${formatBytes(link.bytes_received ?? 0)}`;
}

// ── formatting ──────────────────────────────────────────────────────

const pad2 = (n) => String(n).padStart(2, "0");

function formatDuration(seconds) {
  const s = Math.max(0, Math.floor(seconds));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const r = s % 60;
  return h ? `${h}:${pad2(m)}:${pad2(r)}` : `${m}:${pad2(r)}`;
}

function formatBytes(n) {
  if (n < 1000) return `${n} B`;
  if (n < 1e6) return `${(n / 1000).toFixed(1)} kB`;
  return `${(n / 1e6).toFixed(2)} MB`;
}

function formatRate(bps) {
  return bps >= 1000 ? `${(bps / 1000).toFixed(2)} kbit/s` : `${Math.round(bps)} bit/s`;
}

/// 14107000 → "14.107.000", the way a rig's display groups it.
function formatHz(hz) {
  return String(Math.round(hz)).replace(/\B(?=(\d{3})+(?!\d))/g, ".");
}

function relative(ms, now = Date.now()) {
  const d = Math.max(0, now - ms) / 1000;
  if (d < 45) return "just now";
  if (d < 3600) return `${Math.max(1, Math.floor(d / 60))} min ago`;
  if (d < 86400) return `${Math.floor(d / 3600)} h ago`;
  return `${Math.floor(d / 86400)} d ago`;
}

function clock(ms) {
  const d = new Date(ms);
  return `${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}`;
}

function stamp(ms) {
  const d = new Date(ms);
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${clock(ms)}`;
}

// A stamp short enough for a table column: the time for today, the date otherwise — the
// whole stamp goes in the cell's tooltip. The stations list's full "first heard" stamps were
// what pushed it past the window's width.
function shortStamp(ms, now = Date.now()) {
  const d = new Date(ms);
  const today = new Date(now);
  if (d.toDateString() === today.toDateString()) return clock(ms).slice(0, 5);
  const options = { month: "short", day: "numeric" };
  if (d.getFullYear() !== today.getFullYear()) options.year = "numeric";
  return d.toLocaleDateString(undefined, options);
}

// ── frames: the receiver's own readings, one per frame ──────────────

const SNR_SPAN_MS = 10 * 60 * 1000;
const snrHistory = [];
// connection speed over the same ten-minute window: {at, bps goodput, rate mode on-air}
const throughputHistory = [];
const peerHistory = [];
const framesSeen = [];
let lastPeer = null;

// The readings survive a reload of the page: the chart's ten minutes of SNR, what the
// other station reported, and the last frames — kept per browser, and dropped once
// they are older than the chart shows.
let testRunning = false;
let firstRunShown = false;
const HISTORY_KEY = "aether.history";
let historySaveTimer = null;

function loadHistory() {
  try {
    const kept = JSON.parse(localStorage.getItem(HISTORY_KEY) ?? "null");
    if (!kept) return;
    const oldest = Date.now() - SNR_SPAN_MS;
    for (const point of kept.snr ?? []) if (point.at >= oldest) snrHistory.push(point);
    for (const point of kept.peer ?? []) if (point.at >= oldest) peerHistory.push(point);
    for (const frame of kept.frames ?? []) if (frame.at >= oldest) framesSeen.push(frame);
    lastPeer = peerHistory.at(-1)?.snr ?? null;
  } catch {
    // nothing kept, or nothing readable: the chart starts empty, as it always did
  }
}

function saveHistory() {
  if (historySaveTimer) return;
  historySaveTimer = setTimeout(() => {
    historySaveTimer = null;
    try {
      localStorage.setItem(
        HISTORY_KEY,
        JSON.stringify({ snr: snrHistory, peer: peerHistory, frames: framesSeen }),
      );
    } catch {
      // a browser that keeps nothing keeps nothing
    }
  }, 2000);
}

function onFrame(frame) {
  const at = Date.now();
  snrHistory.push({ at, snr: frame.snr_db, decoded: frame.decoded === true, kind: frame.kind });
  while (snrHistory.length && snrHistory[0].at < at - SNR_SPAN_MS) snrHistory.shift();
  if (snrHistory.length > 1200) snrHistory.shift();
  framesSeen.unshift({ at, ...frame });
  if (framesSeen.length > 60) framesSeen.pop();
  $("d-confidence").textContent =
    frame.confidence === undefined ? "—" : Number(frame.confidence).toFixed(2);
  if (typeof frame.cfo_hz === "number") applyOffset(frame.cfo_hz);
  if (frame.snr_db !== undefined) $("v-snr").textContent = `${Number(frame.snr_db).toFixed(1)} dB`;
  saveHistory();
  if (panelShown("status")) drawStatusChart();
  if (panelShown("diagnostics")) {
    renderFrames();
    if (signalDocked) scopes.frame();
  }
}

function notePeer(snr) {
  if (snr === lastPeer) return;
  lastPeer = snr;
  const at = Date.now();
  peerHistory.push({ at, snr });
  while (peerHistory.length && peerHistory[0].at < at - SNR_SPAN_MS) peerHistory.shift();
  saveHistory();
}

function panelShown(name) {
  return !$(`panel-${name}`).hidden && document.visibilityState === "visible";
}

// ── the Status tab's two charts share one frame ─────────────────────
//
// The same margins, type, grid and legend line, so the two read as parts of one
// dashboard: the y axis is labelled in its unit at the head of the legend, the grid is
// faint, and the time axis carries three labels, not a ruler.

const CHART_LEFT = 40;
const CHART_RIGHT = 8;
const CHART_TOP = 20;
const CHART_BOTTOM = 20;

/// A colour token with an alpha, for the quieter marks.
function withAlpha(colour, alpha) {
  const m = /^#([0-9a-f]{6})$/i.exec(colour.trim());
  if (!m) return colour;
  const v = parseInt(m[1], 16);
  return `rgba(${(v >> 16) & 255}, ${(v >> 8) & 255}, ${v & 255}, ${alpha})`;
}

/// A chart's height: what its box gives it — on the Status tab the charts take the room the
/// window has to spare — and never less than a chart can be read at.
// The least a Compact plot is drawn at: its two plots share what the window leaves, and under
// this the page scrolls instead (style.css, the Compact rules). The full view's are 120 at least.
const COMPACT_PLOT_MIN = 60;

function chartHeight(id) {
  const least = document.body.classList.contains("compact") ? COMPACT_PLOT_MIN : 120;
  return Math.max(least, Math.round($(id).clientHeight || 180));
}

// A plot is drawn again whenever its box changes size, not only when the window does: in Compact
// a banner coming up or a chip wrapping the header shortens the plots with the window as it was.
// Drawing changes only the canvas's own pixels, never its box, so this cannot feed itself.
let plotsResized = null;

function watchPlotSizes() {
  if (typeof ResizeObserver !== "function") return;
  const redraw = new ResizeObserver(() => {
    cancelAnimationFrame(plotsResized);
    plotsResized = requestAnimationFrame(() => {
      drawChart();
      drawStatusChart();
    });
  });
  for (const id of ["chart", "chart-speed", "chart-snr"]) {
    if ($(id)) redraw.observe($(id));
  }
}

/// The frame both charts draw in: the surface, the tokens, and the y scale. `right` is the
/// margin the plot leaves on its right: the channel chart's holds its scale sliders.
function chartFrame(id, fallbackWidth, height, low, high, legend = null, right = CHART_RIGHT) {
  const s = surface(id, fallbackWidth, height);
  const c = tokens();
  s.ctx.clearRect(0, 0, s.width, s.height);
  s.ctx.font = `10.5px ${c.numerals}`;
  s.ctx.textBaseline = "middle";
  const plotWidth = s.width - CHART_LEFT - right;
  // the legend runs over the right margin too: what stands there starts under it
  const legendWidth = s.width - CHART_LEFT - CHART_RIGHT;
  // a legend wider than the chart wraps, and the plot starts under its last row rather
  // than behind it — the rows are counted here so the y scale knows where it may begin
  const rows = legend ? legendLayout(s.ctx, legendWidth, legend).rows : 1;
  const top = CHART_TOP + (rows - 1) * LEGEND_ROW;
  const bottom = height - CHART_BOTTOM;
  const y = (value) => top + (1 - (value - low) / (high - low)) * (bottom - top);
  return { ...s, c, plotWidth, legendWidth, bottom, top, y, legend };
}

/// Where each legend item goes at this plot width, and how many rows they take. A legend
/// wider than the chart wraps; an item and the ones after it that carry a gap of their own
/// (the busy band's kinds after "busy") are a group, and a group wraps whole when it fits a
/// row of its own, so no kind is left on a row without its name.
function legendLayout(ctx, plotWidth, items) {
  const right = CHART_LEFT + plotWidth;
  const widths = items.map(([, text]) => ctx.measureText(text).width);
  const groupWidth = (start) => {
    let width = widths[start];
    for (let i = start + 1; i < items.length && items[i][2] !== undefined; i++) {
      width += items[i][2] + widths[i];
    }
    return width;
  };
  const places = [];
  let at = CHART_LEFT;
  let row = 0;
  items.forEach(([, , gap], index) => {
    if (index > 0) at += gap ?? LEGEND_GAP;
    const grouped = gap !== undefined;
    const needed = grouped ? widths[index] : groupWidth(index);
    const fitsAlone = needed <= right - CHART_LEFT;
    if (at > CHART_LEFT && at + (fitsAlone ? needed : widths[index]) > right) {
      at = CHART_LEFT;
      row += 1;
    }
    places.push({ x: at, row });
    at += widths[index];
  });
  return { places, rows: row + 1 };
}

/// Horizontal grid lines every `step`, labelled at the left.
function drawValueAxis(f, low, high, step) {
  const { ctx, c } = f;
  // a short plot (Compact's activity chart) keeps its labels 18 px apart at least
  while (step > 0 && Math.abs(f.y(low) - f.y(low + step)) < 18) step *= 2;
  ctx.lineWidth = 1;
  ctx.textAlign = "right";
  for (let value = Math.ceil(low / step) * step; value <= high; value += step) {
    const at = f.y(value);
    ctx.strokeStyle = c.grid;
    ctx.beginPath();
    ctx.moveTo(CHART_LEFT, at);
    ctx.lineTo(CHART_LEFT + f.plotWidth, at);
    ctx.stroke();
    ctx.fillStyle = c.ink;
    ctx.fillText(String(value), CHART_LEFT - 6, at);
  }
}

/// A faint rule every `gridMs`, and a label at every `labelMs`: "−N s", "−N min" and "now".
function drawTimeAxis(f, now, spanMs, gridMs, labelMs) {
  const { ctx, c, height } = f;
  const x = (at) => CHART_LEFT + ((at - (now - spanMs)) / spanMs) * f.plotWidth;
  ctx.lineWidth = 1;
  ctx.strokeStyle = c.grid;
  for (let back = gridMs; back < spanMs; back += gridMs) {
    ctx.beginPath();
    ctx.moveTo(x(now - back), f.top ?? CHART_TOP);
    ctx.lineTo(x(now - back), f.bottom);
    ctx.stroke();
  }
  ctx.fillStyle = c.ink;
  for (let back = 0; back <= spanMs; back += labelMs) {
    ctx.textAlign = back === 0 ? "right" : back === spanMs ? "left" : "center";
    ctx.fillText(agoLabel(back), x(now - back), height - 8);
  }
  return x;
}

/// The legend line along the top: the unit first, then each series in its colour. An item's
/// third element is the gap before it, when it belongs with the one before (the busy band's
/// kinds after "busy").
function drawLegend(f, items) {
  const { ctx } = f;
  ctx.textAlign = "left";
  // the frame was told the items, so the plot already starts below the legend's last row
  const { places } = legendLayout(ctx, f.legendWidth, items);
  items.forEach(([colour, text], index) => {
    ctx.fillStyle = colour;
    ctx.fillText(text, places[index].x, 8 + places[index].row * LEGEND_ROW);
  });
}

/// The space between a legend's items, in canvas pixels.
const LEGEND_GAP = 14;

/// Height of one legend row, in canvas pixels.
const LEGEND_ROW = 11;

// ── the Status chart area: SNR by frame, or connection speed ────────
//
// One frame holds two views the operator switches between. Only the visible canvas is
// drawn — a hidden one has no width to size against — so every redraw goes through
// drawStatusChart.

let statusChart = "speed";

// Speed is the view the Status tab opens on. A choice is remembered only when the operator
// makes one: the key before beta.60 (`aether.statuschart`) was written on every load, so its
// "snr" said what the default had been rather than what anybody chose — it is dropped, not
// carried over, and the new key is written only by a click.
const STATUS_CHART_KEY = "aether.chart";

function storedStatusChart() {
  try {
    localStorage.removeItem("aether.statuschart");
    return localStorage.getItem(STATUS_CHART_KEY) === "snr" ? "snr" : "speed";
  } catch {
    return "speed";
  }
}

function drawStatusChart() {
  if (statusChart === "speed") drawSpeedChart();
  else drawSnrChart();
}

function selectStatusChart(which, chosen = false) {
  statusChart = which === "snr" ? "snr" : "speed";
  const speed = statusChart === "speed";
  $("chart-snr").hidden = speed;
  $("chart-speed").hidden = !speed;
  $("chart-tab-snr").setAttribute("aria-selected", String(!speed));
  $("chart-tab-speed").setAttribute("aria-selected", String(speed));
  if (chosen) {
    try {
      localStorage.setItem(STATUS_CHART_KEY, statusChart);
    } catch {
      // a browser that keeps nothing keeps nothing
    }
  }
  drawStatusChart();
}

// ── connection speed, last ten minutes ──────────────────────────────
//
// The goodput the session is moving, both ways, against the on-air rate of the rung the data
// went at, a line for each way it went — so a curve well under the line means the link is the
// limit, not the modem, and a curve near it means the rung is working as fast as it can. With
// data going both ways the goodput, a sum, can stand over either line.

// The scale is logarithmic: a session runs from the tone floor's 22 bit/s to OFDM's
// thousands, and on a linear scale everything under a few hundred was a line on the floor
// (the author, 2026-10-10). Nothing is drawn under SPEED_FLOOR_BPS.
const SPEED_FLOOR_BPS = 10;
const SPEED_TICKS = [10, 20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000];

function drawSpeedChart() {
  const now = Date.now();
  let high = 1000;
  for (const point of throughputHistory) {
    high = Math.max(high, point.bps, point.sending ?? 0, point.receiving ?? 0);
  }
  high = SPEED_TICKS.find((tick) => tick >= high) ?? high;
  const legendColours = tokens();
  const legend = [
    [legendColours.ink, "bit/s"],
    [legendColours.tx, "sending at"],
    [legendColours.rx, "receiving at"],
    [legendColours.accent, "goodput"],
  ];
  const f = chartFrame(
    "chart-speed",
    450,
    chartHeight("chart-speed"),
    Math.log10(SPEED_FLOOR_BPS),
    Math.log10(high),
    legend,
  );
  const { ctx, c } = f;
  const y = (bps) => f.y(Math.log10(Math.max(SPEED_FLOOR_BPS, bps)));
  // a short plot (Compact's) has its 1-2-5 ticks closer than a label is tall: it marks the
  // decades only
  const decade = y(SPEED_FLOOR_BPS) - y(SPEED_FLOOR_BPS * 10);
  const decades = SPEED_TICKS.filter((tick) => /^10+$/.test(String(tick)));
  const ticks = decade * Math.log10(2) >= 14 ? SPEED_TICKS : decades;
  ctx.lineWidth = 1;
  ctx.textAlign = "right";
  for (const tick of ticks) {
    if (tick > high) break;
    ctx.strokeStyle = c.grid;
    ctx.beginPath();
    ctx.moveTo(CHART_LEFT, y(tick));
    ctx.lineTo(CHART_LEFT + f.plotWidth, y(tick));
    ctx.stroke();
    ctx.fillStyle = c.ink;
    ctx.fillText(tick >= 1000 ? `${tick / 1000}k` : String(tick), CHART_LEFT - 6, y(tick));
  }
  const x = drawTimeAxis(f, now, SNR_SPAN_MS, 2 * 60_000, 5 * 60_000);
  drawLegend(f, legend);

  // the on-air rate of the rung the data went at, each way: a dashed step in the transmit and
  // receive colours, drawn only while data moved that way — the ceiling each direction works
  // under
  const rateLine = (key, colour) => {
    ctx.strokeStyle = withAlpha(colour, 0.85);
    ctx.lineWidth = 1;
    ctx.setLineDash([2, 3]);
    ctx.beginPath();
    let started = false;
    for (const point of throughputHistory) {
      if (point[key] == null) {
        started = false;
        continue;
      }
      if (started) ctx.lineTo(x(point.at), y(point[key]));
      else ctx.moveTo(x(point.at), y(point[key]));
      started = true;
    }
    ctx.stroke();
    ctx.setLineDash([]);
  };
  rateLine("sending", c.tx);
  rateLine("receiving", c.rx);

  // the goodput itself, the reading that matters: a filled area under a thick accent line, one
  // piece for each stretch of session — outside one there is nothing to measure, and a line on
  // the floor read as 10 bit/s
  const runs = [];
  let run = [];
  for (const point of throughputHistory) {
    if (point.bps == null) {
      if (run.length) runs.push(run);
      run = [];
    } else {
      run.push(point);
    }
  }
  if (run.length) runs.push(run);
  for (const points of runs) {
    const first = points[0];
    const last = points[points.length - 1];
    ctx.beginPath();
    ctx.moveTo(x(first.at), f.bottom);
    for (const point of points) ctx.lineTo(x(point.at), y(point.bps));
    ctx.lineTo(x(last.at), f.bottom);
    ctx.closePath();
    ctx.fillStyle = withAlpha(c.accent, 0.18);
    ctx.fill();
    ctx.strokeStyle = c.accent;
    ctx.lineWidth = 2.5;
    ctx.lineJoin = "round";
    ctx.beginPath();
    points.forEach((point, index) => {
      if (index === 0) ctx.moveTo(x(point.at), y(point.bps));
      else ctx.lineTo(x(point.at), y(point.bps));
    });
    ctx.stroke();
  }
}

// ── SNR by frame, last ten minutes ──────────────────────────────────

function drawSnrChart() {
  const now = Date.now();
  const threshold = modeTable[currentMode]?.threshold_db;
  let low = -2;
  let high = 20;
  for (const point of [...snrHistory, ...peerHistory]) {
    low = Math.min(low, point.snr - 2);
    high = Math.max(high, point.snr + 2);
  }
  if (threshold !== undefined) {
    low = Math.min(low, threshold - 2);
    high = Math.max(high, threshold + 2);
  }
  low = Math.floor(low / 5) * 5;
  high = Math.ceil(high / 5) * 5;
  const legendColours = tokens();
  const legend = [
    [legendColours.ink2, "SNR, dB"],
    [legendColours.accent, "● heard here"],
    [legendColours.error, "○ not decoded"],
    [legendColours.tx, "■ they hear you"],
  ];
  const f = chartFrame("chart-snr", 450, chartHeight("chart-snr"), low, high, legend);
  const { ctx, c } = f;
  drawValueAxis(f, low, high, high - low > 40 ? 10 : 5);
  const x = drawTimeAxis(f, now, SNR_SPAN_MS, 2 * 60_000, 5 * 60_000);

  if (threshold !== undefined) {
    ctx.strokeStyle = withAlpha(c.ink, 0.7);
    ctx.setLineDash([3, 4]);
    ctx.beginPath();
    ctx.moveTo(CHART_LEFT, f.y(threshold));
    ctx.lineTo(CHART_LEFT + f.plotWidth, f.y(threshold));
    ctx.stroke();
    ctx.setLineDash([]);
    // The label goes where the readings are not. A session that sits right at its mode's
    // threshold — which is what a rate controller aims for — puts every point on this
    // line, so a fixed spot beside it is a collision. Four places are tried, either end
    // of the line, above and below, and the one with the fewest points under it wins;
    // a background keeps the words legible even when nowhere is empty.
    const text = `mode ${currentMode} needs ${threshold.toFixed(1)} dB`;
    const width = ctx.measureText(text).width;
    const yLine = f.y(threshold);
    const points = [...snrHistory, ...peerHistory].map((point) => [x(point.at), f.y(point.snr)]);
    const candidates = [
      { left: CHART_LEFT + 4, y: yLine - 7 },
      { left: CHART_LEFT + 4, y: yLine + 8 },
      { left: CHART_LEFT + f.plotWidth - 4 - width, y: yLine - 7 },
      { left: CHART_LEFT + f.plotWidth - 4 - width, y: yLine + 8 },
    ];
    const conflicts = ({ left, y }) =>
      points.filter(([px, py]) => px >= left - 3 && px <= left + width + 3 && Math.abs(py - y) <= 7).length;
    const spot = candidates.reduce((best, next) => (conflicts(next) < conflicts(best) ? next : best));
    ctx.fillStyle = withAlpha(c.plot, 0.85);
    ctx.fillRect(spot.left - 3, spot.y - 6, width + 6, 12);
    ctx.textAlign = "left";
    ctx.fillStyle = c.ink2;
    ctx.fillText(text, spot.left, spot.y);
  }

  // what the other station reports hearing us at: a thin dashed line with small squares,
  // quieter than the receiver's own readings so the two are told apart at a glance
  ctx.strokeStyle = withAlpha(c.tx, 0.8);
  ctx.lineWidth = 1;
  ctx.setLineDash([2, 3]);
  ctx.beginPath();
  peerHistory.forEach((point, index) => {
    if (index === 0) ctx.moveTo(x(point.at), f.y(point.snr));
    else ctx.lineTo(x(point.at), f.y(point.snr));
  });
  ctx.stroke();
  ctx.setLineDash([]);
  ctx.fillStyle = c.tx;
  for (const point of peerHistory) {
    ctx.fillRect(x(point.at) - 1.5, f.y(point.snr) - 1.5, 3, 3);
  }

  // the receiver's own: a line through the decoded frames with a small dot each, and a
  // hollow mark for a frame that did not decode — the reading that matters most
  ctx.strokeStyle = c.accent;
  ctx.lineWidth = 1.25;
  ctx.lineJoin = "round";
  ctx.beginPath();
  let started = false;
  for (const point of snrHistory) {
    if (!point.decoded) continue;
    if (started) ctx.lineTo(x(point.at), f.y(point.snr));
    else ctx.moveTo(x(point.at), f.y(point.snr));
    started = true;
  }
  ctx.stroke();
  for (const point of snrHistory) {
    ctx.beginPath();
    if (point.decoded) {
      ctx.arc(x(point.at), f.y(point.snr), 1.75, 0, Math.PI * 2);
      ctx.fillStyle = c.accent;
      ctx.fill();
    } else {
      ctx.arc(x(point.at), f.y(point.snr), 3, 0, Math.PI * 2);
      ctx.strokeStyle = c.error;
      ctx.lineWidth = 1.5;
      ctx.stroke();
    }
  }
  drawLegend(f, legend);
}

// ── the stations heard ──────────────────────────────────────────────

let heardList = [];
let heardSort = { key: "last_heard_ms", direction: -1 };
// The bandwidth the station runs now, for the stations list's Bandwidth column (ADR-0035).
let stationBandwidthHz = null;
// which stations the list shows: all, those whose beacons were heard, those worked
let heardFilter = "all";
const HEARD_EMPTY = {
  all: "Nobody yet.",
  beacons: "No beacon heard yet.",
  sessions: "No session yet with a station on this list.",
};
const ACTIVITY_TEXT = {
  beacon: "beacon",
  calling: "calling",
  probing: "probing",
  answering: "answering",
  connected: "session",
  datagram: "KISS frame",
  identified: "identified",
};

async function loadHeard() {
  try {
    const result = await call("heard.list");
    heardList = result.stations ?? [];
  } catch {
    return;
  }
  renderHeard();
}

// ── the dial memories ───────────────────────────────────────────────
//
// The modem keeps the list (`frequencies.list`/`frequencies.set`), so it is the same from
// every panel and survives a reinstall; the panel only edits it whole. The select follows
// the radio's own dial when the dial changes and matches an entry, and otherwise keeps the
// operator's choice, so a pick made before Tune is not undone by the next status tick.

let memories = [];
let memoriesLoaded = false;
let lastDialHz = null;
let canTune = false;
let lastState = null;

function memoryLabel(entry) {
  const mhz = (entry.hz / 1e6).toFixed(entry.hz % 1000 === 0 ? 3 : 4);
  return entry.name ? `${mhz} MHz — ${entry.name}` : `${mhz} MHz`;
}

// The remembered dial the radio is on, if it is on one.
function memoryAtRadio() {
  return lastDialHz ? memories.find((m) => Math.abs(m.hz - lastDialHz) <= 10) ?? null : null;
}

// Rebuild the list. `followRadio` selects where the radio is — its entry, or, when it is on
// none, a first line that says so: the list showed its first entry while the radio sat
// elsewhere, and picking that entry changed nothing, so the dial only moved when the pick
// was a change (the author, 2026-10-10). The radio is not retuned to match at start.
function renderMemories(selectHz = null, followRadio = false) {
  const select = $("memory");
  const chosen = followRadio ? null : selectHz ?? (Number(select.value) || null);
  select.replaceChildren();
  const atRadio = memoryAtRadio();
  if (lastDialHz && !atRadio) {
    const option = document.createElement("option");
    option.value = "";
    option.textContent = `Radio at ${(lastDialHz / 1e6).toFixed(lastDialHz % 1000 === 0 ? 3 : 4)} MHz — not in the list`;
    option.title = "The radio's dial is on none of the remembered frequencies: pick one to tune there, or Add this one";
    select.append(option);
  } else if (memories.length === 0) {
    const option = document.createElement("option");
    option.value = "";
    option.textContent = "no dial remembered yet — Add one";
    select.append(option);
  }
  for (const entry of memories) {
    const option = document.createElement("option");
    option.value = String(entry.hz);
    option.textContent = memoryLabel(entry);
    select.append(option);
  }
  if (chosen && memories.some((m) => m.hz === chosen)) select.value = String(chosen);
  else if (atRadio) select.value = String(atRadio.hz);
  else select.value = "";
  $("btn-memory-remove").disabled = memories.length === 0;
  updateDialList();
}

// Whether something under way expects the dial where it is — a session, a call, a probe, a
// Test, a transmission — so a pick from the list would be refused (the daemon says so too).
let dialHeld = false;
// A pick waiting to be tuned (see pickDial), and how long it waits.
const DIAL_PICK_DELAY_MS = 500;
let dialPickTimer = null;

// The list tunes the radio on a pick when the radio can be tuned from here; held still while
// something expects the dial where it is. A radio that cannot be tuned keeps a plain list.
function updateDialList() {
  const idle = lastState === null || lastState === "idle";
  const select = $("memory");
  select.disabled = memories.length === 0 || (canTune && (!idle || dialHeld));
  select.title = !canTune
    ? "Remembered dial frequencies. Tuning the radio from here needs radio control by CAT, rigctld or FLRig (Setup step 2); until then the list is a list"
    : select.disabled && memories.length > 0
      ? "Remembered dial frequencies: the radio is not retuned while a session, a call, a probe, a Test or a transmission is under way"
      : "Remembered dial frequencies: picking one tunes the radio there (CAT, rigctld or FLRig); Add your own";
}

async function loadMemories() {
  try {
    const result = await call("frequencies.list");
    memories = result.memories ?? [];
    memoriesLoaded = true;
  } catch {
    return;
  }
  renderMemories();
}

async function saveMemories(next, description) {
  try {
    const result = await call("frequencies.set", { memories: next });
    memories = result.memories ?? next;
    $("memory-note").textContent = description;
    delete $("memory-note").dataset.state;
    log(description);
    return true;
  } catch (error) {
    $("memory-note").textContent = error.message;
    $("memory-note").dataset.state = "error";
    log(error.message, true);
    return false;
  }
}

function applyDial(status) {
  canTune = status.can_tune === true;
  lastState = status.state ?? null;
  // a first request lost to a slow start is asked again with the next status
  if (!memoriesLoaded) loadMemories();
  const reading = $("dial-reading");
  const hero = $("dial-hero");
  const heroSub = $("dial-hero-sub");
  const source = (text, why) => {
    heroSub.textContent = text;
    heroSub.title = why;
    hero.title = why;
  };
  if (status.frequency_hz) {
    reading.textContent = `radio: ${formatHz(status.frequency_hz)} Hz`;
    hero.textContent = `${formatHz(status.frequency_hz)} Hz`;
    source("", "The radio's dial, as it reports it");
    if (status.frequency_hz !== lastDialHz) {
      lastDialHz = status.frequency_hz;
      // not over a pick waiting to be tuned: the pick is what the operator wants next
      if (dialPickTimer === null) renderMemories(null, true);
    }
  } else if (hostOwnsTheDial(status)) {
    reading.textContent = "";
    hero.textContent = "—";
    source("External program", "The external program tunes the radio: choose the frequency there");
  } else if (!canTune && liveConfig?.regulatory?.dial_hz) {
    const hz = liveConfig.regulatory.dial_hz;
    reading.textContent = `declared: ${formatHz(hz)} Hz`;
    hero.textContent = `${formatHz(hz)} Hz`;
    source("declared", "The dial you declared: this radio cannot report its own");
  } else if (canTune) {
    reading.textContent = "radio: no reading yet";
    hero.textContent = "—";
    source("no reading", "No reading from the radio yet");
  } else {
    reading.textContent = "tuning needs radio control by CAT, rigctld or FLRig (Setup step 2)";
    hero.textContent = "—";
    source("", "Reading the dial needs radio control by CAT, rigctld or FLRig (Setup step 2)");
  }
  applyScan(status.scan ?? null);
  dialHeld =
    status.probing === true ||
    (status.test !== null && status.test !== undefined) ||
    status.transmitting === true ||
    (status.scan !== null && status.scan !== undefined);
  updateDialList();
}

// A program's scan of the station's dials (ADR-0129): the dial it is on, its place in the
// list and the program; what holds it there, or that it lingers for a caller's next try.
function applyScan(scan) {
  const row = $("scan-row");
  row.hidden = scan === null;
  if (scan === null) return;
  const index = scan.dials.indexOf(scan.at_hz);
  const at = scan.at_hz ? `${(scan.at_hz / 1e6).toFixed(4)} MHz` : "—";
  $("scan-at").textContent = `${at} · ${index + 1} of ${scan.dials.length} · ${scan.app}`;
  const held = $("scan-held");
  delete held.dataset.state;
  if (scan.radio_silent_since_ms) {
    // the radio answers nothing: rigctld closed, the radio off (ADR-0129 §19)
    const since = new Date(scan.radio_silent_since_ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
    held.textContent = "radio not answering";
    held.dataset.state = "warn";
    held.title = `Since ${since} ${scan.held}. The scan keeps its dials and goes on by itself when the radio answers again. Check that rigctld or FLRig is running, that the radio is on, and its CAT cable`;
  } else if (scan.held) {
    held.textContent = "held";
    held.title = `Held on this dial: ${scan.held}`;
  } else if (scan.lingering_until_ms) {
    held.textContent = "lingering";
    held.title = "Staying on this dial after a frame it could not read, or a contact, for the caller's next try";
  } else {
    held.textContent = "";
    held.title = "";
  }
}

async function stopScan() {
  try {
    await call("scan.stop");
  } catch (error) {
    log(error.message, true);
  }
  refreshStatus();
}

function parseMhz(text) {
  const value = Number(String(text).trim().replace(",", "."));
  if (!Number.isFinite(value) || value <= 0) return null;
  // a dial typed in kHz is still a dial: 14107 is 14.107
  const hz = value >= 1000 ? value * 1e3 : value * 1e6;
  return Math.round(hz);
}

function openMemoryForm() {
  const form = $("memory-form");
  form.hidden = false;
  $("memory-mhz").value = lastDialHz ? (lastDialHz / 1e6).toFixed(lastDialHz % 1000 === 0 ? 3 : 4) : "";
  $("memory-name").value = "";
  $("memory-note").textContent = "";
  delete $("memory-note").dataset.state;
  $("memory-mhz").focus();
}

function closeMemoryForm() {
  $("memory-form").hidden = true;
}

async function saveMemoryForm() {
  const hz = parseMhz($("memory-mhz").value);
  if (!hz) {
    $("memory-note").textContent = "a frequency in MHz is needed, such as 14.107";
    $("memory-note").dataset.state = "error";
    $("memory-mhz").focus();
    return;
  }
  const name = $("memory-name").value.trim();
  const next = memories.filter((m) => m.hz !== hz).concat([{ hz, name }]);
  const renamed = memories.some((m) => m.hz === hz);
  const ok = await saveMemories(next, `${renamed ? "renamed" : "remembered"} ${formatHz(hz)} Hz${name ? ` — ${name}` : ""}`);
  if (!ok) return;
  closeMemoryForm();
  renderMemories(hz);
}

async function removeMemory() {
  const hz = Number($("memory").value);
  const entry = memories.find((m) => m.hz === hz);
  if (!entry) return;
  const next = memories.filter((m) => m.hz !== hz);
  const ok = await saveMemories(next, `forgot ${memoryLabel(entry)}`);
  if (!ok) return;
  renderMemories();
}

// A pick from the dial list tunes the radio, as every other digital program's band list does
// (ND1J, 2026-09-27: "you have to click TUNE to change freqs, which no other digital software
// requires" — and a second button called Tune, the antenna tuner's tone, made it worse). Half
// a second after the last change, so arrowing through the closed list — which is a change at
// every step on Windows — tunes once, where it stops.
function pickDial() {
  clearTimeout(dialPickTimer);
  if (!canTune) {
    dialPickTimer = null;
    return;
  }
  dialPickTimer = setTimeout(() => {
    dialPickTimer = null;
    tuneToMemory();
  }, DIAL_PICK_DELAY_MS);
}

async function tuneToMemory() {
  const hz = Number($("memory").value);
  if (!hz) return;
  const entry = memories.find((m) => m.hz === hz);
  const ok = await act(() => call("frequency.set", { hz }), `tuned to ${entry ? memoryLabel(entry) : `${formatHz(hz)} Hz`}`);
  if (ok) {
    $("dial-reading").textContent = `radio: ${formatHz(hz)} Hz`;
    $("dial-hero").textContent = `${formatHz(hz)} Hz`;
    lastDialHz = hz;
    renderMemories(hz);
    return;
  }
  // refused or failed: the list goes back to where the radio is, so it never shows a dial the
  // radio is not on (the reason is in the log and the note)
  renderMemories(null, true);
}

function noteHeard(entry) {
  if (!entry || !entry.callsign) return;
  const index = heardList.findIndex((s) => s.callsign === entry.callsign);
  if (index >= 0) heardList[index] = entry;
  else heardList.push(entry);
  renderHeard();
}

function heardShown(station) {
  if (heardFilter === "beacons") return (station.beacons ?? 0) > 0;
  if (heardFilter === "sessions") return station.connected === true;
  return true;
}

function setHeardFilter(filter) {
  heardFilter = filter;
  for (const chip of document.querySelectorAll("#heard-filters .chip")) {
    chip.setAttribute("aria-pressed", String(chip.dataset.filter === filter));
  }
  // the beacons, the latest first: what "who has been beaconing" asks
  if (filter === "beacons" && heardSort.key !== "last_beacon_ms") sortHeard("last_beacon_ms");
  else renderHeard();
}

function renderHeard() {
  const count = $("heard-count");
  count.textContent = String(heardList.length);
  count.hidden = heardList.length === 0;
  const shown = heardList.filter(heardShown);
  $("heard-empty").textContent = HEARD_EMPTY[heardFilter] ?? HEARD_EMPTY.all;
  $("heard-empty").hidden = shown.length > 0;
  $("heard-table").parentElement.hidden = shown.length === 0;
  $("btn-heard-clear").disabled = heardList.length === 0;
  const { key, direction } = heardSort;
  const rows = shown.sort((a, b) => {
    const p = a[key] ?? (typeof b[key] === "number" ? -Infinity : "");
    const q = b[key] ?? (typeof a[key] === "number" ? -Infinity : "");
    if (p === q) return b.last_heard_ms - a.last_heard_ms;
    return (p < q ? -1 : 1) * direction;
  });
  const now = Date.now();
  const body = $("heard");
  body.replaceChildren();
  for (const station of rows) {
    const row = document.createElement("tr");
    const cell = (text, className, title) => {
      const td = document.createElement("td");
      if (className) td.className = className;
      if (title) td.title = title;
      if (text instanceof Node) td.append(text);
      else td.textContent = text;
      row.append(td);
      return td;
    };
    cell(station.callsign, "call");
    cell(relative(station.last_heard_ms, now), "", stamp(station.last_heard_ms));
    cell(shortStamp(station.first_heard_ms, now), "numerals", stamp(station.first_heard_ms));
    cell(`${station.snr_db.toFixed(1)} dB`, "num");
    cell(`${station.best_snr_db.toFixed(1)} dB`, "num");
    cell(station.frequency_hz ? formatHz(station.frequency_hz) : "—", "num");
    const bw = station.bandwidth_hz;
    const other = bw && stationBandwidthHz && bw !== stationBandwidthHz;
    cell(
      bw ? String(bw) : "—",
      bw ? (other ? "num bw-other" : "num") : "num muted",
      !bw
        ? "No frame from this station has said its bandwidth yet: a beacon, a call or a probe does"
        : other
          ? stationBandwidthHz === 2300 && bw === 500
            ? `Runs ${bw} Hz, this station ${stationBandwidthHz} Hz: a call to it goes out at ${bw} Hz, and its calls are answered`
            : `Runs ${bw} Hz, this station ${stationBandwidthHz} Hz: its calls are not answered here until this station runs ${bw} Hz (Setup step 4); a call from here goes out at ${stationBandwidthHz} Hz, which a ${bw} Hz station of this version answers and an earlier one does not`
          : `Runs ${bw} Hz, as this station does`,
    );
    const mode = modeTable[station.mode];
    // the rung of the last frame heard and the width it took: a beacon's is the tone floor's
    // 400 Hz whatever the station runs
    cell(
      String(station.mode),
      "num",
      mode ? `${mode.name}${mode.width_hz ? `, ${Math.round(mode.width_hz)} Hz wide on the air` : ""}` : "",
    );
    const act = document.createElement("span");
    act.className = "act";
    act.dataset.activity = station.activity;
    act.textContent = ACTIVITY_TEXT[station.activity] ?? station.activity;
    const activityCell = cell(act);
    if (station.detail) {
      activityCell.append(document.createTextNode(` → ${station.detail}`));
    }
    if (station.connected && station.activity !== "connected") {
      activityCell.title = "a session with this station has been up from here";
    }
    const beacons = station.beacons ?? 0;
    cell(
      beacons > 0 ? `${beacons} · ${relative(station.last_beacon_ms, now)}` : "—",
      beacons > 0 ? "num beacons" : "num muted",
      beacons > 0
        ? `${beacons} beacon${beacons === 1 ? "" : "s"} heard; the last at ${stamp(station.last_beacon_ms)}`
        : "No beacon heard from this station",
    );
    cell(String(station.count), "num");
    const button = document.createElement("button");
    button.className = "small";
    button.textContent = "Call";
    button.title = `Put ${station.callsign} in the Call box on the Session tab`;
    button.addEventListener("click", () => {
      $("remote").value = station.callsign;
      selectTab($("tab-session"));
      $("remote").focus();
    });
    const actions = cell(button);
    if (station.connected || sessionList.some((s) => s.remote === station.callsign)) {
      const history = document.createElement("button");
      history.className = "small ghost";
      history.textContent = "Sessions";
      history.title = `Show only the sessions with ${station.callsign}, below`;
      history.addEventListener("click", () => showSessionsWith(station.callsign));
      actions.append(" ", history);
    }
    body.append(row);
  }
}

function sortHeard(key) {
  if (heardSort.key === key) heardSort.direction = -heardSort.direction;
  else heardSort = { key, direction: key.endsWith("_ms") || key.endsWith("_db") || key === "count" ? -1 : 1 };
  for (const button of document.querySelectorAll("#heard-table button.sort")) {
    if (button.dataset.sort === key) {
      button.setAttribute("aria-sort", heardSort.direction < 0 ? "descending" : "ascending");
    } else {
      button.removeAttribute("aria-sort");
    }
  }
  renderHeard();
}

// ── the sessions ────────────────────────────────────────────────────
// One line per session (`sessions.list`), newest first, beside the stations heard, which
// keep one line per callsign — the modem's history, so it is the same from every panel. A
// `session` event brings the one that just ended.

let sessionList = [];
let sessionsFilter = null;

async function loadSessions() {
  try {
    const result = await call("sessions.list");
    sessionList = result.sessions ?? [];
  } catch {
    return;
  }
  renderSessions();
  renderHeard();
}

function noteSession(entry) {
  if (!entry || !entry.remote) return;
  sessionList.unshift(entry);
  renderSessions();
  renderHeard();
}

function showSessionsWith(callsign) {
  sessionsFilter = callsign;
  renderSessions();
  $("sessions-head").scrollIntoView({ behavior: "smooth", block: "start" });
}

function renderSessions() {
  const rows = sessionsFilter ? sessionList.filter((s) => s.remote === sessionsFilter) : sessionList;
  const note = $("sessions-note");
  if (sessionsFilter) {
    note.textContent = `with ${sessionsFilter}: ${rows.length} session${rows.length === 1 ? "" : "s"}`;
  } else {
    note.textContent = sessionList.length ? `${sessionList.length} in all` : "";
  }
  $("btn-sessions-all").hidden = !sessionsFilter;
  $("btn-sessions-clear").disabled = sessionList.length === 0;
  $("sessions-empty").hidden = rows.length > 0;
  $("sessions-empty").textContent = sessionsFilter
    ? `No session with ${sessionsFilter} in the history.`
    : "No session yet.";
  $("sessions-table").parentElement.hidden = rows.length === 0;
  const body = $("sessions");
  body.replaceChildren();
  const db = (value) => (value == null ? "—" : `${value.toFixed(1)}`);
  for (const s of rows) {
    const row = document.createElement("tr");
    const cell = (text, className, title) => {
      const td = document.createElement("td");
      if (className) td.className = className;
      if (title) td.title = title;
      if (text instanceof Node) td.append(text);
      else td.textContent = text;
      row.append(td);
      return td;
    };
    cell(stamp(s.started_ms), "numerals", relative(s.started_ms));
    cell(s.remote, "call", `The other station: ${s.remote}`);
    cell(formatDuration(s.duration_s), "num", `${Math.round(s.duration_s)} s`);
    cell(
      s.role === "caller" ? "out" : "in",
      "",
      s.role === "caller" ? `This station called ${s.remote}` : `${s.remote} called this station`,
    );
    cell(
      `${s.frequency_hz ? formatHz(s.frequency_hz) : "—"} · ${s.bandwidth_hz} Hz`,
      "num",
      s.frequency_hz ? `Dial ${formatHz(s.frequency_hz)} Hz, ${s.bandwidth_hz} Hz wide` : `The radio gave no dial; ${s.bandwidth_hz} Hz wide`,
    );
    cell(
      `${formatBytes(s.bytes_acked)} / ${formatBytes(s.bytes_received)}`,
      "num",
      `Handed to the link: ${s.bytes_sent} bytes; acknowledged by ${s.remote}: ${s.bytes_acked} bytes (after compression); received: ${s.bytes_received} bytes`,
    );
    const rung = (value) => (value == null ? "—" : String(value));
    const named = (value) => {
      if (value == null) return "none";
      const mode = modeTable[value];
      return mode && mode.name ? `rung ${value} (${mode.name} on the ${s.bandwidth_hz} Hz air)` : `rung ${value}`;
    };
    // A direction with no traffic has nothing to show, and says so: in a session the other
    // station called and sent, this one only acknowledged — no rung out — and before beta.64
    // a station said how it heard the other only when it acknowledged what that one sent
    // (ADR-0021: now its disconnect says it too).
    const pair = (out, back) => {
      const span = document.createDocumentFragment();
      const first = document.createElement("span");
      first.textContent = out.text;
      if (out.muted) first.className = "muted";
      span.append(first, ` / ${back}`);
      return span;
    };
    const sentNothing = !s.bytes_sent;
    cell(
      pair(
        s.top_rung_sent == null ? { text: sentNothing ? "none sent" : "—", muted: true } : { text: rung(s.top_rung_sent) },
        rung(s.top_rung_heard),
      ),
      "num",
      s.top_rung_sent == null && sentNothing
        ? `This station sent no data in this session — it only acknowledged what ${s.remote} sent — so there is no rung out; fastest decoded from ${s.remote}: ${named(s.top_rung_heard)}`
        : `Fastest rung sent: ${named(s.top_rung_sent)}; fastest decoded from ${s.remote}: ${named(s.top_rung_heard)}`,
    );
    cell(
      pair(
        s.heard_there_db == null ? { text: "not said", muted: true } : { text: db(s.heard_there_db) },
        `${db(s.snr_db)} dB`,
      ),
      "num",
      s.heard_there_db == null
        ? `${s.remote} did not say how it heard this station: a station says so when it acknowledges what the other sent${sentNothing ? " — this station sent nothing" : ""} — and, from beta.64, in its other control frames, its disconnect included; this session had none (a version before that, or a session that ended without one). Its last frame here was ${db(s.snr_db)} dB, the best ${db(s.best_snr_db)} dB`
        : `${s.remote} last said it heard this station at ${db(s.heard_there_db)} dB; its last frame here was ${db(s.snr_db)} dB, the best ${db(s.best_snr_db)} dB`,
    );
    const ended = cell(s.end, "", s.recording ? `Recorded as ${s.recording}` : "Not recorded");
    if (s.test) {
      const pill = document.createElement("span");
      pill.className = "act";
      pill.dataset.activity = "test";
      pill.textContent = "test";
      pill.title = "A Test session: its report is in the recording's sidecar";
      ended.append(" ", pill);
    }
    // a session that did not go well: the other side's files say why
    const ask = document.createElement("button");
    ask.className = "small ghost";
    ask.textContent = "Ask for files";
    ask.title = `Write to ${s.remote} asking for their logs and session files, to see their side of this contact`;
    ask.addEventListener("click", () => {
      selectTab($("tab-log"));
      const hours = Math.min(168, Math.max(1, Math.ceil((Date.now() - s.started_ms) / 3_600_000) + 1));
      openShareForm("ask", { station: s.remote, hours });
    });
    ended.append(" ", ask);
    body.append(row);
  }
}

async function clearSessions() {
  if (!window.confirm("Forget every session in the history? The recordings and the stations heard are not touched.")) return;
  try {
    const result = await call("sessions.clear");
    sessionList = [];
    sessionsFilter = null;
    renderSessions();
    renderHeard();
    $("sessions-note").textContent = `Forgot ${result.cleared ?? 0}.`;
  } catch (error) {
    $("sessions-note").textContent = error.message;
  }
}

async function clearHeard() {
  if (!window.confirm("Forget every station heard? The modem's list is cleared too.")) return;
  try {
    const result = await call("heard.clear");
    heardList = [];
    renderHeard();
    $("heard-note").textContent = `Forgot ${result.cleared ?? 0}.`;
  } catch (error) {
    $("heard-note").textContent = error.message;
  }
}

// ── diagnostics: signal analysis, docked or in its own window ───────
//
// The constellation, spectrum and waterfall are one card (scopes.js), drawn here on the
// Diagnostics tab or, undocked, in a window of their own (signal.html) that stays in view
// whatever tab this panel shows. Only one of the two draws at a time. Under the desktop shell
// the shell owns that window: it opens it, brings it forward rather than opening a second,
// closes it when asked and says when it has gone. In a browser it is a named pop-up — a
// second Undock finds the same window — and the page in it says on a BroadcastChannel that
// it is there, so a panel reloaded meanwhile still knows the card is out.

const scopes = createScopes({
  call,
  connected: () => socket !== null && socket.readyState === WebSocket.OPEN,
  modeName: (index) => modeTable[index]?.name ?? null,
  canPersist: () => Boolean(liveConfig?.panel),
  onActivity: () => showSignalLive(),
});

let signalDocked = true;
let signalPopup = null;
let signalPoll = null;
let signalSeenAt = 0;
let signalAnswerTimer = null;
let signalChannel = null;

const shellEvents = () => window.__TAURI__?.event ?? null;

function scopesWanted() {
  const up = socket !== null && socket.readyState === WebSocket.OPEN;
  if (up && signalDocked && panelShown("diagnostics")) scopes.start();
  else scopes.stop();
}

function showSignalLive() {
  const mark = $("signal-live");
  const live = scopes.running();
  mark.dataset.live = String(live || !signalDocked);
  mark.textContent = !signalDocked ? "in its own window" : live ? "live" : "paused";
}

// Why the card could not be undocked: under the card on the Diagnostics tab, and in the display
// well for a few seconds when the small views' button asked, since that tab is not shown there.
function signalNote(text) {
  $("signal-note").textContent = text;
  $("signal-note").hidden = !text;
  if (text && currentView !== "full") sayInWell(text);
}

// The small views' button opens the window, or brings it forward once it is open.
function showSignalButton() {
  const label = signalDocked ? "Open the signal window" : "Bring the signal window forward";
  $("btn-compact-undock").setAttribute("aria-label", label);
  $("btn-compact-undock").title = signalDocked
    ? "Open the waterfall, spectrum and constellation in a window of their own, to keep beside this one: the Diagnostics tab's Undock"
    : "The waterfall, spectrum and constellation are in a window of their own: bring it to the front";
}

function setSignalDocked(docked) {
  signalDocked = docked;
  $("signal-body").hidden = !docked;
  $("signal-away").hidden = docked;
  $("btn-undock").hidden = !docked;
  showSignalButton();
  signalNote("");
  // the window may have changed the waterfall's settings while it had the card
  if (docked) scopes.reload();
  scopesWanted();
  showSignalLive();
}

async function undockSignal() {
  signalNote("");
  // a window this page opened is brought forward, not loaded again
  if (signalPopup && !signalPopup.closed) {
    signalPopup.focus();
    return;
  }
  const events = shellEvents();
  if (events?.emit) {
    try {
      await events.emit("panel-signal", { action: "undock" });
      // the shell answers with `signal-window`; a shell older than the panel says nothing
      clearTimeout(signalAnswerTimer);
      signalAnswerTimer = setTimeout(() => {
        if (signalDocked) {
          signalNote("This version of the desktop application cannot undock the card: update it, or open the panel in a browser.");
        }
      }, 2500);
      return;
    } catch {
      // not allowed here: a browser window will do
    }
  }
  const popup = window.open("signal.html", "aether-signal", "popup,width=860,height=640");
  if (!popup) {
    signalNote("The browser blocked the window: allow pop-ups for this page, then undock again.");
    return;
  }
  signalPopup = popup;
  signalSeenAt = Date.now();
  setSignalDocked(false);
  watchSignalWindow();
}

// A browser says nothing when a window closes: look twice a second — at the window itself
// when this page opened it, at its announcements when an earlier page did.
function watchSignalWindow() {
  clearInterval(signalPoll);
  signalPoll = setInterval(() => {
    const gone = signalPopup ? signalPopup.closed : Date.now() - signalSeenAt > 5000;
    if (!gone) return;
    clearInterval(signalPoll);
    signalPoll = null;
    signalPopup = null;
    setSignalDocked(true);
  }, 500);
}

async function dockSignal() {
  const events = shellEvents();
  if (events?.emit && signalPopup === null) {
    try {
      await events.emit("panel-signal", { action: "dock" });
      return; // the shell closes the window and says so
    } catch {
      // fall through: close it from here
    }
  }
  if (signalPopup && !signalPopup.closed) signalPopup.close();
  else signalChannel?.postMessage({ dock: true });
  signalPopup = null;
  clearInterval(signalPoll);
  signalPoll = null;
  setSignalDocked(true);
}

function wireSignalCard() {
  mountSignalBody($("signal-body"));
  scopes.wire();
  $("btn-undock").addEventListener("click", undockSignal);
  $("btn-compact-undock").addEventListener("click", undockSignal);
  $("btn-signal-back").addEventListener("click", dockSignal);
  // the undocked window changed the waterfall: follow it
  window.addEventListener("storage", (event) => {
    if (event.key === "aether.waterfall") scopes.reload();
  });
  const events = shellEvents();
  if (events?.listen) {
    events
      .listen("signal-window", (event) => {
        clearTimeout(signalAnswerTimer);
        setSignalDocked(event.payload?.open !== true);
      })
      .then(() => events.emit("panel-signal", { action: "state" }))
      .catch(() => {});
    return;
  }
  try {
    signalChannel = new BroadcastChannel("aether-signal");
  } catch {
    return;
  }
  signalChannel.addEventListener("message", (event) => {
    if (event.data?.alive === true) {
      signalSeenAt = Date.now();
      if (signalDocked) {
        setSignalDocked(false);
        watchSignalWindow();
      }
    } else if (event.data?.alive === false && signalPopup === null) {
      clearInterval(signalPoll);
      signalPoll = null;
      setSignalDocked(true);
    }
  });
}

function renderFrames() {
  $("frames-empty").hidden = framesSeen.length > 0;
  $("frames").parentElement.parentElement.hidden = framesSeen.length === 0;
  const body = $("frames");
  body.replaceChildren();
  for (const frame of framesSeen) {
    const row = document.createElement("tr");
    row.dataset.decoded = String(frame.decoded === true);
    const cell = (text, className) => {
      const td = document.createElement("td");
      if (className) td.className = className;
      td.textContent = text;
      row.append(td);
      return td;
    };
    cell(clock(frame.at), "numerals");
    cell(frame.kind);
    cell(frame.from || frame.to ? `${frame.from ?? "?"} → ${frame.to ?? (frame.from ? "me" : "?")}` : "—");
    cell(String(frame.mode), "num");
    cell(String(frame.rv), "num");
    cell(`${Number(frame.snr_db).toFixed(1)}`, "num");
    cell(typeof frame.cfo_hz === "number" ? `${frame.cfo_hz.toFixed(0)} Hz` : "—", "num");
    cell(Number(frame.confidence).toFixed(2), "num");
    cell(frame.decoded ? "yes" : "no", frame.decoded ? "" : "bad");
    cell(String(frame.bytes), "num");
    cell(frame.control ?? "");
    body.append(row);
  }
}

// ── views: full, compact, mini ──────────────────────────────────────

// The header's switch: every tab; the readings with the channel's activity, the live trace of
// what the radio hears; the readings alone. Compact and Mini share `body.compact`, and Mini
// adds `mini`.
const VIEWS = ["full", "compact", "mini"];
// how wide each small view's window is at most, in logical pixels, until the operator sizes it
const VIEW_WIDTH = { compact: 640, mini: 520 };
// the least each view's window may be made, in logical pixels
const FULL_LEAST = { width: 420, height: 300 };
const SMALL_LEAST = { width: 360, height: 120 };
// Full's size before the operator has kept one: the window the shell opens (tauri.conf.json)
const FULL_FIRST = { width: 1000, height: 700 };
let currentView = "full";
let sizeBeforeCompact = null;
// The size the panel last gave a small view's window itself, in logical pixels: a window still
// at that size has not been sized by the operator, and is not kept (`rememberWindowSize`).
let fittedSize = null;
// The full view's size, owed to a window that went to Full while maximized: on Windows any
// size the panel sets (the least size too) restores a maximized window, so it is set when the
// operator restores the window instead.
let sizeOnRestore = null;

// In the desktop shell the window follows the view: a small view takes the size the operator
// last gave it, or else fits the state strip, the four readings and, in Compact, the two plots;
// coming back restores what the operator had. Whatever the size, the window stays on its screen
// (`sizeOnScreen`): a small view parked by the screen's right edge grows into Full leftwards.
// `from` is the view before, null when the panel opens in this one (a launch, or a reload after
// the daemon restarted). In a browser tab there is no window to size; the layout still compacts.
async function fitShellWindow(view, from) {
  const tauri = window.__TAURI__;
  const getWindow = tauri?.window?.getCurrentWindow;
  const LogicalSize = tauri?.dpi?.LogicalSize ?? tauri?.window?.LogicalSize;
  if (!getWindow || !LogicalSize) return;
  try {
    const win = getWindow();
    if (view !== "full") {
      // from one small view to the other, the full view's size is the one kept; a maximized
      // window's is the screen, so the size kept for Full is the one to come back to; and a
      // panel that opens in a small view finds its window at the shell's first size, or at the
      // small view's after a reload, neither of them Full's
      if (!sizeBeforeCompact) {
        if (await win.isMaximized()) {
          sizeBeforeCompact = sizeOnRestore ?? savedWindowSize();
        } else if (from !== "full") {
          sizeBeforeCompact = savedWindowSize() ?? FULL_FIRST;
        }
        if (!sizeBeforeCompact) {
          const scale = await win.scaleFactor();
          const size = await win.innerSize();
          sizeBeforeCompact = { width: size.width / scale, height: size.height / scale };
        }
      }
      sizeOnRestore = null;
      await win.setMinSize(new LogicalSize(SMALL_LEAST.width, SMALL_LEAST.height));
      // the size the operator gave this view, kept from one launch to the next; otherwise the
      // fit to the page
      const kept = savedViewSize(view);
      if (kept) {
        await sizeOnScreen(win, kept, SMALL_LEAST);
        fittedSize = null;
        return;
      }
      // let the small layout settle before measuring what it needs: in Compact the page is the
      // window's height and its plots take what is left, so it is measured with the plots at
      // their usual height (`fitting`), not at whatever the window happens to be now
      document.body.classList.add("fitting");
      let height;
      try {
        await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
        height = Math.ceil(document.body.getBoundingClientRect().height) + 4;
      } finally {
        document.body.classList.remove("fitting");
      }
      const width = Math.min(sizeBeforeCompact.width, VIEW_WIDTH[view]);
      // known before the window changes, and then as made: smaller on a screen too small for
      // the fit, and the panel's own size still
      fittedSize = { width, height };
      fittedSize = await sizeOnScreen(win, fittedSize, SMALL_LEAST);
    } else if (from && from !== "full") {
      const back = sizeBeforeCompact ?? savedWindowSize() ?? FULL_FIRST;
      if (await win.isMaximized()) {
        // the window stays as the operator made it; Full's size waits for its restore
        sizeOnRestore = back;
      } else {
        await win.setMinSize(new LogicalSize(FULL_LEAST.width, FULL_LEAST.height));
        await sizeOnScreen(win, back, FULL_LEAST);
      }
      sizeBeforeCompact = null;
    }
  } catch {
    // the shell refused (an older shell without the panel's capability) or a browser
  }
}

// A small view whose window is maximized goes to Full: a window made to fill the screen is
// one the operator wants the whole panel in (KK4ODA, 2026-11-07). Restored after that, the
// window gets Full's size back.
let maximizeCheck = null;

function followMaximize() {
  const getWindow = window.__TAURI__?.window?.getCurrentWindow;
  const LogicalSize = window.__TAURI__?.dpi?.LogicalSize ?? window.__TAURI__?.window?.LogicalSize;
  if (!getWindow || !LogicalSize) return;
  clearTimeout(maximizeCheck);
  maximizeCheck = setTimeout(async () => {
    try {
      const win = getWindow();
      if (await win.isMaximized()) {
        if (currentView !== "full") setView("full");
      } else if (sizeOnRestore && currentView === "full") {
        const size = sizeOnRestore;
        sizeOnRestore = null;
        await win.setMinSize(new LogicalSize(FULL_LEAST.width, FULL_LEAST.height));
        await sizeOnScreen(win, size, FULL_LEAST);
      }
    } catch {
      // an older shell without the panel's window capability: the view stays as chosen
    }
  }, 150);
}

// The full view's window, kept between launches: sized once, it opens that way again. Without
// it the window opened at its first size and grew to fit the Status tab's plots at every start,
// which on a laptop's screen was most of the screen (KK4ODA, 2026-10-25).
const WINDOW_KEY = "aether.window";
// The small views' windows too, each its own, once the operator has sized one: Compact
// stretched to the width of RadioPost's window under it stays that wide (KK4ODA, 2026-11-14).
// Until then a small view fits the page each time it opens. Where the window is on the screen
// is the shell's to keep.
const VIEW_WINDOW_KEY = { compact: "aether.window.compact", mini: "aether.window.mini" };
let windowSaveTimer = null;

function rememberWindowSize() {
  if (!window.__TAURI__) return;
  clearTimeout(windowSaveTimer);
  windowSaveTimer = setTimeout(async () => {
    try {
      const win = window.__TAURI__.window.getCurrentWindow();
      if (await win.isMaximized()) return;
      if (currentView === "full") {
        localStorage.setItem(
          WINDOW_KEY,
          JSON.stringify({ width: window.innerWidth, height: window.innerHeight }),
        );
        return;
      }
      // a small view: kept only once the operator has sized it, not at the panel's own fit
      const scale = await win.scaleFactor();
      const inner = await win.innerSize();
      const size = { width: Math.round(inner.width / scale), height: Math.round(inner.height / scale) };
      if (
        fittedSize &&
        Math.abs(size.width - fittedSize.width) <= 2 &&
        Math.abs(size.height - fittedSize.height) <= 2
      ) {
        return;
      }
      localStorage.setItem(VIEW_WINDOW_KEY[currentView], JSON.stringify(size));
      fittedSize = null;
    } catch {
      // nothing kept: the next start fits the window as the first did
    }
  }, 600);
}

function savedWindowSize() {
  try {
    const saved = JSON.parse(localStorage.getItem(WINDOW_KEY) || "null");
    if (saved && saved.width >= 420 && saved.height >= 300) return saved;
  } catch {
    // nothing kept, or something unreadable
  }
  return null;
}

// The size the operator gave a small view, never larger than the screen; null when none was
// kept.
function savedViewSize(view) {
  try {
    const saved = JSON.parse(localStorage.getItem(VIEW_WINDOW_KEY[view]) || "null");
    if (!saved || !(saved.width >= 360) || !(saved.height >= 120)) return null;
    const chrome = Math.max(0, window.outerHeight - window.innerHeight);
    return {
      width: Math.min(saved.width, window.screen?.availWidth || saved.width),
      height: Math.min(saved.height, (window.screen?.availHeight || 10000) - chrome),
    };
  } catch {
    // nothing kept, or something unreadable
  }
  return null;
}

// At the first open of a launch: the size the operator left the full view at, never larger
// than the screen; when nothing was kept, the fit to the plots below.
async function openWindow() {
  const tauri = window.__TAURI__;
  const getWindow = tauri?.window?.getCurrentWindow;
  const LogicalSize = tauri?.dpi?.LogicalSize ?? tauri?.window?.LogicalSize;
  const saved = savedWindowSize();
  if (!getWindow || !LogicalSize || !saved) {
    await fitWindowToCharts();
    return;
  }
  try {
    if (sessionStorage.getItem("aether-fitted") === "1") return;
    sessionStorage.setItem("aether-fitted", "1");
  } catch {
    // storage may be unavailable: size it anyway, at worst on a reload too
  }
  const chrome = Math.max(0, window.outerHeight - window.innerHeight);
  const size = {
    width: Math.min(saved.width, window.screen?.availWidth || saved.width),
    height: Math.min(saved.height, (window.screen?.availHeight || 10000) - chrome),
  };
  // a small view open already: this is the size to come back to
  if (currentView !== "full") {
    sizeBeforeCompact = size;
    return;
  }
  try {
    const win = getWindow();
    if (await win.isMaximized()) return;
    await sizeOnScreen(win, size, FULL_LEAST);
  } catch {
    // an older shell without the panel's window capability, or a refusal: keep its size
  }
}

// The window the shell opens is a fixed size, and the Status tab's height depends on the fonts,
// the scaling and the banners showing, so at the first open the panel sizes the window's height
// itself: the History card's two plots end where the window does, and the counters are a scroll
// below. Once per launch (a restart's reload keeps the operator's size), never in Compact or
// maximised, and never taller than the screen; a window the shell put back where a screen no
// longer reaches is brought onto the one it is nearest first.
async function fitWindowToCharts() {
  const tauri = window.__TAURI__;
  const getWindow = tauri?.window?.getCurrentWindow;
  const LogicalSize = tauri?.dpi?.LogicalSize ?? tauri?.window?.LogicalSize;
  if (!getWindow || !LogicalSize) return;
  try {
    if (sessionStorage.getItem("aether-fitted") === "1") return;
    sessionStorage.setItem("aether-fitted", "1");
  } catch {
    // storage may be unavailable: fit anyway, at worst on a reload too
  }
  try {
    const win = getWindow();
    if (await win.isMaximized()) return;
    await sizeOnScreen(win, null, FULL_LEAST);
    const scale = await win.scaleFactor();
    // two passes: the History card stretches with the window, so the first resize can leave
    // it a little long or short of where it settles
    for (let pass = 0; pass < 2; pass++) {
      if (document.body.classList.contains("compact") || !panelShown("status")) return;
      await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const plots = document.querySelector(".history-card")?.getBoundingClientRect();
      const footer = document.querySelector("footer.bar")?.getBoundingClientRect();
      if (!plots || !footer) return;
      const gap = parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--s3")) || 12;
      const diff = Math.round(plots.bottom + gap - footer.top);
      if (Math.abs(diff) < 4) return;
      const size = await win.innerSize();
      const chrome = Math.max(0, window.outerHeight - window.innerHeight);
      const room = (window.screen?.availHeight || 10000) - chrome;
      const height = Math.max(300, Math.min(room, size.height / scale + diff));
      await sizeOnScreen(win, { width: size.width / scale, height }, FULL_LEAST);
    }
  } catch {
    // an older shell without the panel's window capability, or a refusal: keep its size
  }
}

/// The header's Light button: the panel's colours for a screen in daylight or sunlight.
/// `theme.js` applies and keeps the choice, and the undocked window follows it; the charts
/// read their colours when they draw, so they are drawn again.
function wireTheme() {
  const button = $("btn-theme");
  const show = () =>
    button.setAttribute("aria-pressed", String(window.aetherTheme?.get() === "light"));
  button.addEventListener("click", () => {
    window.aetherTheme?.set(window.aetherTheme.get() === "light" ? "dark" : "light");
  });
  window.addEventListener("aether-theme", () => {
    show();
    drawChart();
    drawStatusChart();
  });
  show();
}

// `opening`: the panel opens in this view, so there is no view before it
function setView(view, opening = false) {
  if (!VIEWS.includes(view)) view = "full";
  const from = opening ? null : currentView;
  currentView = view;
  document.body.classList.toggle("compact", view !== "full");
  document.body.classList.toggle("mini", view === "mini");
  for (const button of document.querySelectorAll("#view-switch [data-view]")) {
    button.setAttribute("aria-pressed", String(button.dataset.view === view));
  }
  if (view !== "full") selectTab($("tab-status"));
  // Compact has no captions, so nothing to hold the axes' panel open over
  closeAxes();
  fitShellWindow(view, from);
  try {
    localStorage.setItem("aether.view", view);
    localStorage.removeItem("aether.compact");
  } catch {
    // a browser that keeps nothing keeps nothing
  }
  drawChart();
  drawStatusChart();
}


// Short enough for a pill; the long form is the pill's tooltip.
const COUNTER_LABELS = {
  frames_sent: ["Frames sent", "Data frames put on the air"],
  frames_resent: ["Retransmitted", "Of the frames sent, how many were retransmissions"],
  frames_received: ["Frames received", "Frames decoded from the other station"],
  frames_failed: ["Failed to decode", "Frames detected that did not decode"],
  harq_rescues: ["HARQ rescues", "Frames recovered by combining retransmissions"],
  bytes_delivered: ["Bytes delivered", "Payload bytes handed to the application"],
  silent_slots: ["Slots unheard", "Slots this station granted the other in which it read nothing"],
  forfeits: ["Slots missed", "Slots granted to this station that it read too late to use"],
  dropped_late: ["Answers dropped", "Answers not sent because they would have started past their slot"],
  transmissions: ["Transmissions", "Times the radio was keyed"],
  deferred_for_busy: ["Held for busy", "Transmissions held back for a busy channel"],
  watchdog_trips: ["Watchdog trips", "Times the key-time watchdog released the key"],
  probes_sent: ["Probes sent", "Probes this station sent"],
  probe_replies: ["Probes answered", "Of the probes sent, how many drew an answer"],
  probes_answered: ["Probes taken", "Probes from other stations this one answered"],
  beacons_sent: ["Beacons sent", "Beacons this station put on the air"],
  beacons_heard: ["Beacons heard", "Beacons heard from other stations"],
};

function renderCounters(counters) {
  const box = $("counters");
  box.replaceChildren();
  for (const [key, [label, long]] of Object.entries(COUNTER_LABELS)) {
    const value = counters[key];
    if (value === undefined) continue;
    const pill = document.createElement("div");
    pill.className = "pill";
    pill.title = long;
    const name = document.createElement("span");
    name.className = "k";
    name.textContent = label;
    const number = document.createElement("span");
    number.className = "v";
    number.textContent = String(value);
    if (key === "watchdog_trips" && value > 0) pill.dataset.state = "error";
    pill.append(name, number);
    box.append(pill);
  }
}

// ── the channel, over the span the operator chooses ─────────────────
//
// One reading every half second from the busy detector, drawn as a bar: its height is the
// loudest level the detector measured in that half second, dim while only noise is arriving
// and bright while a burst is being received, and a short tick at the baseline where this
// station was transmitting and its receiver was muted. A faint dashed rule marks every change between the two, so the
// rhythm of a session — burst, acknowledgement, burst — is read off the top of the chart.
//
// The busy lamp has three paths and the level is only one of them: behind a receiver's
// AGC a narrowband signal sits within a decibel or two of the floor and is caught by the
// passband's shape, and a decoded frame marks the channel on its own. The bars and the
// threshold line show the level path alone — a bar that reaches the line marked the channel
// busy by its level — so a band along the top of the plot says when the lamp was lit and in
// which path's colour, or the chart shows bars under the line with the lamp on and looks
// wrong when it is right.
//
// The bar used to be the level at one instant of its half second with the loudest instant
// drawn as a cap above it, red where that crossed the line. Red on a bar already over the
// line said nothing, and the cap read as a transmission (the author, 2026-11-06): one bar,
// to the loudest, says it all.
//
// The time span and the level scale are the operator's (the caption's Axes): two minutes and
// a scale fitted to the floor and the signals in view unless they choose otherwise, kept in
// the browser like the History card's Speed/SNR choice. They are the screen's, not the
// station's, so they go in no profile. Compact draws with them and shows no controls: they
// are set in Full, where the caption is.

const history = [];
const BUSY_BAND = 4;

/// How often the daemon sends a reading, and so how wide a bar is in time.
const SAMPLE_MS = 500;

/// The spans offered: a name for the button, the caption's words, the time axis's rules, and
/// its label steps, the first used that leaves the labels room at the plot's width.
const CHANNEL_SPANS = {
  30: { caption: "last 30 seconds", grid: 5_000, labels: [10_000, 30_000] },
  60: { caption: "last minute", grid: 10_000, labels: [30_000, 60_000] },
  120: { caption: "last two minutes", grid: 30_000, labels: [60_000, 120_000] },
  300: { caption: "last five minutes", grid: 60_000, labels: [60_000, 300_000] },
  600: { caption: "last ten minutes", grid: 120_000, labels: [300_000, 600_000] },
};

/// The readings kept: as many as the longest span shows.
const CHANNEL_KEEP_MS = Math.max(...Object.keys(CHANNEL_SPANS).map(Number)) * 1000;

/// The level scale a hand may set, in dBFS, and the least range it may span.
const SCALE_LOWEST = -140;
const SCALE_HIGHEST = 0;
const SCALE_LEAST_RANGE = 10;

/// Labels this far apart at least, in canvas pixels: "−10 min" is about 40.
const TIME_LABEL_GAP_PX = 56;

/// A bar this wide at least, in canvas pixels: narrower, and the half seconds are drawn a
/// column at a time, each the loudest of those it covers — one bar to a pixel or less blends
/// dim noise and bright bursts into a colour neither is.
const MIN_BAR_PX = 1.5;

const CHANNEL_VIEW_KEY = "aether.channelChart";
const CHANNEL_VIEW_DEFAULT = { span: 120, auto: true, low: -90, high: -30 };
let channelView = { ...CHANNEL_VIEW_DEFAULT };
/// The range the automatic scale chose at the last drawing: what the fields show while Auto
/// is ticked, and where a hand starts from when it is cleared.
let channelAutoRange = { low: CHANNEL_VIEW_DEFAULT.low, high: CHANNEL_VIEW_DEFAULT.high };

/// A kept view, checked: a value it does not know is the default's, and a fixed scale that
/// does not fit the bounds is no scale at all.
function readChannelView(text) {
  const view = { ...CHANNEL_VIEW_DEFAULT };
  let kept = null;
  try {
    kept = JSON.parse(text ?? "null");
  } catch {
    kept = null;
  }
  if (!kept || typeof kept !== "object") return view;
  if (Object.hasOwn(CHANNEL_SPANS, String(kept.span))) view.span = Number(kept.span);
  const low = Number(kept.low);
  const high = Number(kept.high);
  const fits =
    Number.isInteger(low) &&
    Number.isInteger(high) &&
    low >= SCALE_LOWEST &&
    high <= SCALE_HIGHEST &&
    high - low >= SCALE_LEAST_RANGE;
  if (fits) {
    view.low = low;
    view.high = high;
  }
  view.auto = kept.auto === false && fits ? false : true;
  return view;
}

function loadChannelView() {
  try {
    channelView = readChannelView(localStorage.getItem(CHANNEL_VIEW_KEY));
  } catch {
    channelView = { ...CHANNEL_VIEW_DEFAULT };
  }
}

function saveChannelView() {
  try {
    localStorage.setItem(CHANNEL_VIEW_KEY, JSON.stringify(channelView));
  } catch {
    // a browser that keeps nothing keeps nothing
  }
}

/// "−30 s", "−2 min", "now": how long ago a point on the time axis is.
function agoLabel(backMs) {
  if (backMs === 0) return "now";
  return backMs % 60_000 === 0 ? `−${backMs / 60_000} min` : `−${backMs / 1000} s`;
}

/// The loudest a reading measured: the busy detector's peak since the last reading, or the
/// level at the reading's instant when that is louder; null while this station transmitted.
function loudest(point) {
  const values = [point.level, point.peak].filter((v) => typeof v === "number");
  return values.length ? Math.max(...values) : null;
}

/// The readings in a column of `barMs` ending at `end`, made one: the loudest of them,
/// whether this station transmitted or a burst arrived in any of them, and the busy band in
/// the colour that says the most (the level crossing the line, then the shape, then a frame).
function columnOf(samples, end) {
  const column = { at: end, level: null, tx: false, rx: false, busy: false, why: null };
  const rank = { level: 3, shape: 2, frame: 1 };
  for (const point of samples) {
    column.tx ||= point.tx;
    column.rx ||= point.rx;
    const level = loudest(point);
    if (level !== null) column.level = column.level === null ? level : Math.max(column.level, level);
    if (point.busy) {
      column.busy = true;
      if ((rank[point.why] ?? 0) >= (rank[column.why] ?? 0)) column.why = point.why ?? column.why;
    }
  }
  return column;
}

/// The bars to draw: a reading each while a bar is wide enough to see, and otherwise the
/// readings gathered into columns on the clock's own grid, so a bar does not shimmer as the
/// window slides.
function channelColumns(shown, spanMs, plotWidth) {
  const slotPx = (SAMPLE_MS / spanMs) * plotWidth;
  const per = Math.max(1, Math.ceil(MIN_BAR_PX / slotPx));
  if (per === 1) {
    return {
      barMs: SAMPLE_MS,
      columns: shown.map((point) => ({ ...point, level: loudest(point) })),
    };
  }
  const barMs = per * SAMPLE_MS;
  const columns = [];
  let bucket = [];
  let end = null;
  for (const point of shown) {
    const at = Math.ceil(point.at / barMs) * barMs;
    if (end !== null && at !== end) {
      columns.push(columnOf(bucket, end));
      bucket = [];
    }
    end = at;
    bucket.push(point);
  }
  if (bucket.length) columns.push(columnOf(bucket, end));
  return { barMs, columns };
}

/// The level scale for these readings: the operator's when Auto is cleared, otherwise the
/// floor and the signals in view with a few decibels to spare, on 5 dB steps.
function channelRange(shown) {
  let low = Infinity;
  let high = -Infinity;
  for (const point of shown) {
    low = Math.min(low, point.floor);
    high = Math.max(high, point.floor + busyThresholdDb + 6, point.level ?? point.floor, point.peak ?? point.floor);
  }
  if (Number.isFinite(low) && Number.isFinite(high)) {
    channelAutoRange = { low: Math.floor((low - 3) / 5) * 5, high: Math.ceil((high + 3) / 5) * 5 };
  }
  return channelView.auto ? channelAutoRange : { low: channelView.low, high: channelView.high };
}

function drawChart() {
  const now = Date.now();
  const spanMs = channelView.span * 1000;
  const span = CHANNEL_SPANS[channelView.span];
  const shown = history.filter((point) => point.at > now - spanMs - SAMPLE_MS);
  // the time axis's labels: the first step in the span's list that leaves them room
  const steps = (plotWidth) => ({
    grid: span.grid,
    label: span.labels.find((step) => (step / spanMs) * plotWidth >= TIME_LABEL_GAP_PX) ?? spanMs,
  });
  if (shown.length < 2) {
    // nothing measured yet: the scale and the time axis still, and a word for why it is empty
    const { low, high } = channelView.auto ? { low: -90, high: -30 } : channelView;
    const f = chartFrame("chart", 450, chartHeight("chart"), low, high, null, SCALE_RAIL_WIDTH);
    drawValueAxis(f, low, high, valueStep(high - low));
    const { grid, label } = steps(f.plotWidth);
    drawTimeAxis(f, now, spanMs, grid, label);
    f.ctx.fillStyle = f.c.ink;
    f.ctx.textAlign = "center";
    f.ctx.fillText("no audio measured yet", CHART_LEFT + f.plotWidth / 2, (f.top + f.bottom) / 2);
    showChannelAuto();
    showScaleRail(f, low, high);
    return;
  }
  const { low, high } = channelRange(shown);
  // names only, RX and TX as the header's lamps say them, each glyph where its mark sits (a
  // bar, a tick along the bottom); the busy band's three kinds after "busy", each in its
  // colour, close together
  const legend = [
    [null, "dBFS"],
    [null, "▍ RX"],
    [null, "▂ TX"],
    [null, "- - floor"],
    [null, "· · threshold"],
    [null, "busy:"],
    [null, "▬ level", 6],
    [null, "▬ shape", 6],
    [null, "▬ frame", 6],
  ];
  const f = chartFrame("chart", 450, chartHeight("chart"), low, high, legend, SCALE_RAIL_WIDTH);
  const { ctx, c } = f;
  drawValueAxis(f, low, high, valueStep(high - low));
  const { grid, label } = steps(f.plotWidth);
  const x = drawTimeAxis(f, now, spanMs, grid, label);
  const { barMs, columns } = channelColumns(shown, spanMs, f.plotWidth);
  const slot = (barMs / spanMs) * f.plotWidth;
  const bar = Math.max(1, slot - 0.6);
  const base = f.bottom;

  // everything the readings draw stays inside the plot: a fixed scale can be narrower than
  // what arrives, and a bar past the top is cut at the top, not drawn into the legend
  ctx.save();
  ctx.beginPath();
  ctx.rect(CHART_LEFT, f.top, f.plotWidth, base - f.top);
  ctx.clip();

  for (const column of columns) {
    const x0 = x(column.at) - slot;
    if (column.level !== null && column.level !== undefined) {
      ctx.fillStyle = column.rx ? c.rx : withAlpha(c.rx, 0.45);
      const top = Math.min(f.y(column.level), base - 1);
      ctx.fillRect(x0, top, bar, base - top);
    }
    // the transmitter's tick, over the bar of a column that also heard the channel
    if (column.tx) {
      ctx.fillStyle = c.tx;
      ctx.fillRect(x0, base - 5, bar, 5);
    }
  }

  // a rule at every change between receiving and transmitting, while they stand apart: at
  // the long spans a session's turns would otherwise be a fence
  ctx.strokeStyle = withAlpha(c.ink, 0.3);
  ctx.lineWidth = 1;
  ctx.setLineDash([2, 3]);
  let lastRule = -Infinity;
  for (let i = 1; i < shown.length; i++) {
    if (shown[i].tx === shown[i - 1].tx) continue;
    const at = x(shown[i].at) - (SAMPLE_MS / spanMs) * f.plotWidth;
    if (at - lastRule < 4) continue;
    lastRule = at;
    ctx.beginPath();
    ctx.moveTo(at, f.top);
    ctx.lineTo(at, base);
    ctx.stroke();
  }
  ctx.setLineDash([]);

  // the noise floor the busy detector keeps, which the bars are read against
  ctx.strokeStyle = c.ink2;
  ctx.lineWidth = 1.25;
  ctx.setLineDash([4, 4]);
  ctx.beginPath();
  shown.forEach((point, index) => {
    if (index === 0) ctx.moveTo(x(point.at), f.y(point.floor));
    else ctx.lineTo(x(point.at), f.y(point.floor));
  });
  ctx.stroke();
  ctx.setLineDash([]);

  // the busy threshold: the floor plus the configured margin, the line the lamp answers to
  ctx.strokeStyle = withAlpha(c.error, 0.8);
  ctx.lineWidth = 1;
  ctx.setLineDash([2, 3]);
  ctx.beginPath();
  shown.forEach((point, index) => {
    const y = f.y(point.floor + busyThresholdDb);
    if (index === 0) ctx.moveTo(x(point.at), y);
    else ctx.lineTo(x(point.at), y);
  });
  ctx.stroke();
  ctx.setLineDash([]);

  // the band along the top while the channel was busy, in the colour of the path that
  // marked it: red for the level (the line crossed), the lamp's own amber for the
  // passband's shape, and the light neutral for a decoded frame. Slot-wide, so
  // consecutive columns join into one span
  const reasonColour = { level: c.error, shape: c.busy, frame: c.accent };
  for (const column of columns) {
    if (!column.busy) continue;
    ctx.fillStyle = reasonColour[column.why] ?? c.busy;
    ctx.fillRect(x(column.at) - slot, f.top, slot, BUSY_BAND);
  }
  ctx.restore();

  const colours = [c.ink2, c.rx, c.tx, c.ink2, c.error, c.ink2, c.error, c.busy, c.accent];
  drawLegend(f, legend.map(([, text, gap], i) => [colours[i], text, gap]));
  showChannelAuto();
  showScaleRail(f, low, high);
}

/// The value axis's step for a range: a label every 5 dB on a close scale, fewer on a wide one.
function valueStep(range) {
  return range > 80 ? 20 : range > 40 ? 10 : 5;
}

// ── the channel chart's axes: the caption's button and what it opens ─

function axesOpen() {
  return !$("chart-axes").hidden;
}

/// What the caption, the button's panel and its fields say, from the view.
function showChannelView() {
  const span = CHANNEL_SPANS[channelView.span];
  $("chart-caption").textContent = `Channel and activity, ${span.caption}`;
  const scale = $("chart-scale");
  scale.hidden = channelView.auto;
  scale.textContent = channelView.auto ? "" : `${dbfs(channelView.low)} to ${dbfs(channelView.high)} dBFS`;
  for (const chip of document.querySelectorAll("#axes-span [data-span]")) {
    chip.setAttribute("aria-pressed", String(Number(chip.dataset.span) === channelView.span));
  }
  $("axes-auto").checked = channelView.auto;
  for (const id of ["axes-high", "axes-low"]) {
    $(id).disabled = channelView.auto;
    $(id).removeAttribute("aria-invalid");
  }
  if (channelView.auto) {
    showChannelAuto();
  } else {
    $("axes-high").value = String(channelView.high);
    $("axes-low").value = String(channelView.low);
  }
}

/// While Auto is ticked the fields show the range it chose, as it moves.
function showChannelAuto() {
  if (!channelView.auto || !axesOpen()) return;
  $("axes-high").value = String(channelAutoRange.high);
  $("axes-low").value = String(channelAutoRange.low);
}

/// A level with a real minus, as the axes write it.
function dbfs(value) {
  return value < 0 ? `−${Math.abs(value)}` : String(value);
}

function channelViewChanged() {
  saveChannelView();
  showChannelView();
  drawChart();
}

function setChannelSpan(seconds) {
  if (!Object.hasOwn(CHANNEL_SPANS, String(seconds))) return;
  channelView.span = Number(seconds);
  channelViewChanged();
}

/// Auto cleared: a hand starts from what the automatic scale shows, so nothing jumps.
function fixScale() {
  channelView.low = Math.min(
    SCALE_HIGHEST - SCALE_LEAST_RANGE,
    Math.max(SCALE_LOWEST, channelAutoRange.low),
  );
  const least = channelView.low + SCALE_LEAST_RANGE;
  channelView.high = Math.min(SCALE_HIGHEST, Math.max(channelAutoRange.high, least));
  channelView.auto = false;
}

function setChannelAuto(auto) {
  if (auto) channelView.auto = true;
  else fixScale();
  channelViewChanged();
}

/// The levels a bound may take: Top at least the least range above the lowest level, Bottom as
/// far under the highest.
function boundLimits(which) {
  return which === "high"
    ? [SCALE_LOWEST + SCALE_LEAST_RANGE, SCALE_HIGHEST]
    : [SCALE_LOWEST, SCALE_HIGHEST - SCALE_LEAST_RANGE];
}

/// A field's text as a level: a whole number of dBFS, a hyphen or a real minus before it.
function parseLevel(text) {
  const cleaned = String(text).trim().replace(/^[−–]/, "-").replace(/\s*dbfs$/i, "");
  if (!/^[-+]?\d{1,3}$/.test(cleaned)) return null;
  return Number(cleaned);
}

/// One bound typed or stepped. `settle` is the field being left (or Enter): an impossible value
/// goes back to the last good one, and a bound that leaves less than the least range moves the
/// other along. While typing, a value is drawn only when it already fits, so a half-typed "-2"
/// on the way to "-25" moves nothing.
function takeLevel(which, settle) {
  const field = which === "high" ? $("axes-high") : $("axes-low");
  const value = parseLevel(field.value);
  const [least, most] = boundLimits(which);
  const inBounds = value !== null && value >= least && value <= most;
  if (!settle) {
    const fits =
      inBounds &&
      (which === "high" ? value - channelView.low : channelView.high - value) >= SCALE_LEAST_RANGE;
    // an empty field or a lone minus is a value on its way, not a wrong one
    const started = !["", "-", "−"].includes(field.value.trim());
    field.setAttribute("aria-invalid", String(!inBounds && started));
    if (!fits || value === channelView[which]) return;
    channelView[which] = value;
    saveChannelView();
    $("chart-scale").textContent = `${dbfs(channelView.low)} to ${dbfs(channelView.high)} dBFS`;
    drawChart();
    return;
  }
  if (inBounds) {
    channelView[which] = value;
    if (which === "high") channelView.low = Math.min(channelView.low, value - SCALE_LEAST_RANGE);
    else channelView.high = Math.max(channelView.high, value + SCALE_LEAST_RANGE);
  }
  channelViewChanged();
}

/// The arrow keys step a bound 1 dB, 10 with Shift, as a rig's knob does.
function stepLevel(which, event) {
  const delta = (event.key === "ArrowUp" ? 1 : -1) * (event.shiftKey ? 10 : 1);
  const field = which === "high" ? $("axes-high") : $("axes-low");
  const from = parseLevel(field.value) ?? channelView[which];
  const [least, most] = boundLimits(which);
  field.value = String(Math.min(most, Math.max(least, from + delta)));
  takeLevel(which, true);
  field.select();
}

function openAxes() {
  const panel = $("chart-axes");
  panel.hidden = false;
  panel.classList.remove("up");
  $("btn-chart-axes").setAttribute("aria-expanded", "true");
  showChannelView();
  // it drops over the chart, and opens upward when the window has no room below it
  const box = panel.getBoundingClientRect();
  const above = panel.parentElement.getBoundingClientRect().top;
  if (box.bottom > window.innerHeight - 8 && box.height + 40 < above) {
    panel.classList.add("up");
  }
  (document.querySelector('#axes-span [aria-pressed="true"]') ?? $("axes-auto")).focus();
}

function closeAxes(returnFocus = false) {
  if (!axesOpen()) return;
  $("chart-axes").hidden = true;
  $("btn-chart-axes").setAttribute("aria-expanded", "false");
  if (returnFocus) $("btn-chart-axes").focus();
}

// ── the channel chart's scale sliders: Top and Bottom, beside the plot ─
//
// Two faders in the plot's right margin, one for each end of the level scale, on one scale
// from 0 dBFS at the top to −140 at the bottom, so Top's cap always stands above Bottom's.
// Dragging one fixes the scale and redraws the chart as it moves; **Auto**, under them, hands
// the scale back to the readings. They set what Axes sets and are kept the same way
// (`aether.channelChart`), and Compact keeps them: its plot has no caption to hang Axes from.

/// The width the sliders take from the plot's right, in CSS pixels.
const SCALE_RAIL_WIDTH = 34;

/// The scale the chart was last drawn at, which the sliders and their readout show.
let railScale = { low: CHANNEL_VIEW_DEFAULT.low, high: CHANNEL_VIEW_DEFAULT.high };

/// A slider held by the pointer: which, and how far from its cap's centre it was taken.
let scaleDrag = null;

/// The slider under the pointer, whose value the readout shows.
let scaleHover = null;

/// How far down the sliders a level sits: 0 at the highest level, 1 at the lowest.
function railFraction(value) {
  const fraction = (SCALE_HIGHEST - value) / (SCALE_HIGHEST - SCALE_LOWEST);
  return Math.min(1, Math.max(0, fraction));
}

/// The level at a height on a slider, to the decibel.
function railLevelAt(slider, clientY) {
  const box = slider.getBoundingClientRect();
  const fraction = box.height > 0 ? (clientY - box.top) / box.height : 0;
  const clamped = Math.min(1, Math.max(0, fraction));
  return Math.round(SCALE_HIGHEST - clamped * (SCALE_HIGHEST - SCALE_LOWEST));
}

/// The sliders stand in the plot's right margin, as tall as the plot — the legend runs over
/// the margin above them — and their caps sit at the levels the chart was drawn at.
function showScaleRail(f, low, high) {
  railScale = { low, high };
  const rail = $("scale-rail");
  const canvas = $("chart");
  const shown = canvas.clientHeight;
  // hidden (Mini, another tab): nothing to line up with until it is drawn again
  if (shown > 0) {
    const scale = shown / f.height;
    rail.style.top = `${canvas.offsetTop + canvas.clientTop}px`;
    rail.style.height = `${shown}px`;
    rail.style.setProperty("--rail-top", `${f.top * scale}px`);
    rail.style.setProperty("--rail-bottom", `${(f.height - f.bottom) * scale}px`);
  }
  const auto = channelView.auto;
  rail.classList.toggle("auto", auto);
  for (const which of ["high", "low"]) {
    const slider = $(`scale-${which}`);
    const [least, most] = boundLimits(which);
    const value = Math.round(railScale[which]);
    slider.style.setProperty("--at", railFraction(value).toFixed(4));
    slider.setAttribute("aria-valuenow", String(Math.min(most, Math.max(least, value))));
    slider.setAttribute("aria-valuetext", `${dbfs(value)} dBFS${auto ? ", automatic" : ""}`);
  }
  $("scale-auto").setAttribute("aria-pressed", String(auto));
  showScaleReadout();
}

/// The readout beside a slider: its name and level, while it is held, under the pointer or
/// reached with the keyboard.
function showScaleReadout() {
  const readout = $("scale-readout");
  const focused = ["high", "low"].find((which) => $(`scale-${which}`).matches(":focus-visible"));
  const which = scaleDrag?.which ?? scaleHover ?? focused ?? null;
  if (!which) {
    readout.hidden = true;
    return;
  }
  const value = Math.round(railScale[which]);
  readout.textContent = `${which === "high" ? "Top" : "Bottom"} ${dbfs(value)} dBFS`;
  readout.style.setProperty("--at", railFraction(value).toFixed(4));
  readout.hidden = false;
}

/// A slider moved to a level: the scale is the hand's from here, starting where Auto had it, and
/// a bound that would leave less than the least range takes the other along.
function setScaleBound(which, value) {
  if (channelView.auto) fixScale();
  const [least, most] = boundLimits(which);
  const bound = Math.min(most, Math.max(least, value));
  channelView[which] = bound;
  if (which === "high") channelView.low = Math.min(channelView.low, bound - SCALE_LEAST_RANGE);
  else channelView.high = Math.max(channelView.high, bound + SCALE_LEAST_RANGE);
}

/// The chart redrawn for a slider's move, once a frame however fast the pointer goes.
let scaleFrame = 0;

function redrawForScale() {
  if (scaleFrame) return;
  scaleFrame = requestAnimationFrame(() => {
    scaleFrame = 0;
    showChannelView();
    drawChart();
  });
}

function wireScaleRail() {
  for (const which of ["high", "low"]) {
    const slider = $(`scale-${which}`);
    slider.addEventListener("pointerdown", (event) => {
      if (event.button !== 0) return;
      // the press focuses it as a click would, with no keyboard ring
      slider.setPointerCapture(event.pointerId);
      // taken by its cap, the slider moves with the pointer from there; anywhere else on
      // its track, the cap comes to the pointer
      const cap = slider.querySelector(".vslider-cap").getBoundingClientRect();
      const onCap = event.clientY >= cap.top - 3 && event.clientY <= cap.bottom + 3;
      const offset = onCap ? event.clientY - (cap.top + cap.bottom) / 2 : 0;
      scaleDrag = { which, pointer: event.pointerId, offset };
      slider.classList.add("held");
      setScaleBound(which, railLevelAt(slider, event.clientY - scaleDrag.offset));
      redrawForScale();
    });
    slider.addEventListener("pointermove", (event) => {
      if (scaleDrag?.pointer !== event.pointerId) return;
      setScaleBound(which, railLevelAt(slider, event.clientY - scaleDrag.offset));
      redrawForScale();
    });
    const release = (event) => {
      if (scaleDrag?.pointer !== event.pointerId) return;
      scaleDrag = null;
      slider.classList.remove("held");
      saveChannelView();
      showScaleReadout();
    };
    slider.addEventListener("pointerup", release);
    slider.addEventListener("pointercancel", release);
    slider.addEventListener("lostpointercapture", release);
    slider.addEventListener("pointerenter", () => {
      scaleHover = which;
      showScaleReadout();
    });
    slider.addEventListener("pointerleave", () => {
      scaleHover = null;
      showScaleReadout();
    });
    slider.addEventListener("focus", showScaleReadout);
    slider.addEventListener("blur", showScaleReadout);
    // as a slider does: the arrows 1 dB (10 with Shift), Page Up and Down 10, Home the least
    // and End the most
    slider.addEventListener("keydown", (event) => {
      const [least, most] = boundLimits(which);
      const now = Math.round(railScale[which]);
      const ten = event.shiftKey ? 10 : 1;
      const to = {
        ArrowUp: now + ten,
        ArrowRight: now + ten,
        ArrowDown: now - ten,
        ArrowLeft: now - ten,
        PageUp: now + 10,
        PageDown: now - 10,
        Home: least,
        End: most,
      }[event.key];
      if (to === undefined) return;
      event.preventDefault();
      setScaleBound(which, to);
      saveChannelView();
      showChannelView();
      drawChart();
    });
  }
  $("scale-auto").addEventListener("click", () => setChannelAuto(!channelView.auto));
}

function wireChannelAxes() {
  loadChannelView();
  showChannelView();
  wireScaleRail();
  $("btn-chart-axes").addEventListener("click", () => (axesOpen() ? closeAxes() : openAxes()));
  for (const chip of document.querySelectorAll("#axes-span [data-span]")) {
    chip.addEventListener("click", () => setChannelSpan(Number(chip.dataset.span)));
  }
  $("axes-auto").addEventListener("change", () => setChannelAuto($("axes-auto").checked));
  for (const which of ["high", "low"]) {
    const field = $(`axes-${which}`);
    field.addEventListener("input", () => takeLevel(which, false));
    field.addEventListener("change", () => takeLevel(which, true));
    field.addEventListener("keydown", (event) => {
      if (event.key === "ArrowUp" || event.key === "ArrowDown") {
        event.preventDefault();
        stepLevel(which, event);
      }
    });
    field.addEventListener("focus", () => field.select());
  }
  $("btn-axes-reset").addEventListener("click", () => {
    channelView = { ...CHANNEL_VIEW_DEFAULT };
    channelViewChanged();
  });
  // it closes as a menu does: Escape (on the button too), or the pointer going elsewhere
  $("btn-chart-axes").parentElement.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || !axesOpen()) return;
    event.stopPropagation();
    closeAxes(true);
  });
  document.addEventListener("click", (event) => {
    if (axesOpen() && !event.target.closest?.(".axes-pop")) closeAxes();
  });
  // another window of the panel changed them
  window.addEventListener("storage", (event) => {
    if (event.key !== CHANNEL_VIEW_KEY) return;
    loadChannelView();
    showChannelView();
    drawChart();
  });
}

window.addEventListener("resize", () => {
  drawChart();
  drawStatusChart();
});
document.addEventListener("visibilitychange", scopesWanted);

// ── capabilities and devices ────────────────────────────────────────

/// What a configured `max_mode` of 19 is: the wide ladder's top, which the modem holds to the
/// top of whichever ladder it runs (`RadioSection::fastest_mode`) — so "the fastest" at either
/// bandwidth.
const FASTEST_MODE = 19;

/// The fastest-mode list's entries the chosen bandwidth has: the bandwidth handler hides the
/// rest.
function maxModeOptions() {
  return [...$("radio-max-mode").options].filter((option) => !option.hidden);
}

/// Whether the fastest-mode list shows its last entry: "the fastest this bandwidth has".
function maxModeAtTop() {
  const options = maxModeOptions();
  return options.length > 0 && $("radio-max-mode").value === options[options.length - 1].value;
}

/// Show a configured `max_mode`: that rung, or the list's last entry when the mode is past
/// this ladder (19 while the modem runs 500 Hz).
function selectMaxMode(value) {
  const options = maxModeOptions();
  if (options.length === 0) return;
  $("radio-max-mode").value = options.some((o) => o.value === value)
    ? value
    : options[options.length - 1].value;
}

/// What the fastest-mode list says to save: the rung chosen, or 19 for its last entry, which
/// then stays the fastest when the bandwidth changes. Saving the rung itself wrote 14 into every
/// file saved while the station ran 500 Hz — the list holds the running ladder only — and
/// KQ4SAX, WC4Y and KK4ODA-1 ran 2300 Hz five rungs under their top (report 17 §3).
function maxModeToSave() {
  if ($("radio-max-mode").value === "") return null;
  return maxModeAtTop() ? FASTEST_MODE : Number($("radio-max-mode").value);
}

/// The fastest-mode list, from the mode table the modem reports. The table is the running
/// waveform's ladder: fifteen rungs at 500 Hz, twenty at 2300. Picking the other bandwidth in
/// Setup hides the rungs a narrower ladder lacks and cannot add the ones a wider ladder has, so
/// the list's last entry stands for the fastest (`maxModeToSave`); the modem reports the real
/// names once it runs the bandwidth.
function fillModes() {
  const select = $("radio-max-mode");
  if (select.options.length === modeTable.length && modeTable.length > 0) return;
  // the fastest stays the fastest as the list changes ladder: a profile switch or a move to
  // another bandwidth refills it, and the old list's top is not the new one's
  const wasTop = maxModeAtTop();
  const before = wasTop
    ? ""
    : select.value || (configuredMaxMode == null ? "" : String(configuredMaxMode));
  select.replaceChildren();
  for (const mode of modeTable) {
    const option = document.createElement("option");
    option.value = String(mode.index);
    option.textContent = `${mode.index} — ${mode.name}`;
    select.append(option);
  }
  // the one the configuration holds, or the ladder's top when it is past this ladder — never
  // whatever the browser shows first
  selectMaxMode(before || String(FASTEST_MODE));
}

async function loadCapabilities() {
  let caps;
  try {
    caps = await call("capabilities");
  } catch {
    return;
  }
  modeTable = caps.modes ?? [];
  fillModes();
  fillKissRungs();
  settleSetup();
  const usable = new Set(caps.usable_modes ?? []);
  const body = $("modes");
  body.replaceChildren();
  for (const mode of modeTable) {
    const row = document.createElement("tr");
    row.dataset.usable = String(usable.has(mode.index));
    for (const [text, numeric] of [
      [String(mode.index), true],
      // a floor rung is the tone floor's (ADR-0013): its bytes are per 5.4 s frame
      [mode.floor ? `${mode.name} · floor` : mode.name, false],
      [String(mode.payload_bytes), true],
      [`${Math.round(mode.net_bit_rate)} bit/s`, true],
      [`${mode.threshold_db.toFixed(1)} dB`, true],
    ]) {
      const cell = document.createElement("td");
      if (numeric) cell.className = "num";
      cell.textContent = text;
      row.append(cell);
    }
    body.append(row);
  }
}

async function loadDevices() {
  let devices;
  try {
    devices = await call("devices.list");
  } catch {
    return;
  }
  fillDevices(devices);
}

/// The device lists, filled from a listing: the answer to `devices.list`, or a `devices` event
/// when the daemon's own listing — made off its loop, so a profile switch no longer waits for
/// it — finds a device plugged in or taken away. What is chosen stays chosen.
function fillDevices(devices) {
  const chosen = ["dev-in", "dev-out", "dev-ptt"].map((id) => [id, $(id).value]);
  const fill = (select, entries, placeholder) => {
    select.replaceChildren();
    const none = document.createElement("option");
    none.value = "";
    none.textContent = placeholder;
    select.append(none);
    for (const entry of entries) {
      const option = document.createElement("option");
      option.value = entry.name;
      option.textContent = entry.label ?? entry.name;
      select.append(option);
    }
  };
  devicesSeen = {
    devices: devices.devices ?? [],
    serial_ports: devices.serial_ports ?? [],
    gpio_interfaces: devices.gpio_interfaces ?? [],
  };
  const all = devicesSeen.devices;
  fill($("dev-in"), all.filter((d) => d.input), "system default");
  fill($("dev-out"), all.filter((d) => d.output), "system default");
  // a radio's USB port is often two serial ports and only one of them keys; the driver's
  // description is how an operator tells them apart, so it goes next to the name
  fill(
    $("dev-ptt"),
    [
      // VARA's way with VarAC and Winlink Express: the external program owns the radio and keys
      // it on PTT ON (ADR-0025)
      { name: "host", label: "External program" },
      ...devicesSeen.serial_ports.map((p) => ({
        name: p.name,
        label: p.description ? `${p.name} — ${p.description}` : p.name,
      })),
      // a CM108-class interface keys through its own codec: no serial port at all
      ...devicesSeen.gpio_interfaces.map((i) => ({
        name: `gpio:${i.path}`,
        label: `${i.name} (GPIO)`,
      })),
      { name: "rigctld", label: "rigctld" },
      // FLRig holds the CAT port and serves several programs: an external program can tune through
      // it while Aether keys and reads the dial there, so the rules check keeps working
      { name: "flrig", label: "FLRig" },
    ],
    "None",
  );
  for (const [id, value] of chosen) if (value) select($(id), value);
  showKeyingFields();
  fillProfiles();
  checkRates();
  writeConfig();
  settleSetup();
}

/// The device lists' own handlers, once: the lists are filled again whenever a new listing
/// arrives, and a handler added at each fill would run once per fill.
function wireDevices() {
  for (const id of ["dev-in", "dev-out", "dev-ptt"]) $(id).addEventListener("change", writeConfig);
  $("dev-ptt").addEventListener("change", showKeyingFields);
  $("dev-ptt").addEventListener("change", () => {
    if ($("dev-ptt").value !== "host") return;
    select($("reg-profile"), "none");
    $("reg-profile").dispatchEvent(new Event("change", { bubbles: true }));
    applyHostOwned();
  });
  $("ptt-lead").addEventListener("input", writeConfig);
  $("ptt-line").addEventListener("change", showKeyingFields);
  $("ptt-gpio").addEventListener("change", writeConfig);
  $("ptt-protocol").addEventListener("change", showKeyingFields);
  $("reg-sideband").addEventListener("change", labelRadioMode);
  $("btn-mode-setup").addEventListener("click", () => {
    selectTab($("tab-setup"));
    document.querySelector('.step[data-step="2"]')?.scrollIntoView({ behavior: "smooth", block: "start" });
    $("radio-mode").focus({ preventScroll: true });
  });
  $("dev-in").addEventListener("change", checkRates);
  $("dev-out").addEventListener("change", checkRates);
}

// What the daemon is actually running, as `config.get` reported it.
let liveConfig = null;
// The setup section's own words, to put back once a failed load has been followed by a
// good one — the panel reconnects after a restart, and "the connection closed" would
// otherwise stay on screen with nothing closed.
let setupNoteAtRest = null;
let liveKeys = [];
let configPath = "";

async function loadConfig() {
  let answer;
  try {
    answer = await call("config.get");
  } catch (error) {
    // A daemon started without a configuration file says so rather than pretending; the
    // panel then shows what it would write instead of what it would change.
    $("setup-note").textContent = error.message;
    $("wz-save").disabled = true;
    writeConfig();
    return;
  }
  liveConfig = answer.config ?? {};
  liveKeys = answer.live_keys ?? [];
  configPath = answer.path ?? "";
  $("help-config").textContent = configPath || "—";
  $("help-dir").textContent = configPath
    ? configPath.replace(/[\\/][^\\/]*$/, "")
    : "—";
  $("wz-save").disabled = false;
  setupNoteAtRest ??= $("setup-note").textContent;
  $("setup-note").textContent = setupNoteAtRest;
  showTxLevel(liveConfig.audio?.tx_level ?? 0.25);

  // show the operator what is there now, so the form is not a blank slate over live settings
  if (!$("wz-call").value && liveConfig.callsign && liveConfig.callsign !== "N0CALL") {
    $("wz-call").value = liveConfig.callsign;
  }
  const operator = liveConfig.operator ?? {};
  $("op-grid").value = operator.grid ?? "";
  $("op-rig").value = operator.rig ?? "";
  $("op-power").value = operator.power_w == null ? "" : String(operator.power_w);
  $("op-antenna").value = operator.antenna ?? "";
  select($("dev-in"), liveConfig.audio?.input ?? "");
  select($("dev-out"), liveConfig.audio?.output ?? "");
  const ptt = liveConfig.ptt ?? {};
  if (ptt.kind === "cm108") {
    // the file may name the interface or leave it to the first one found
    const listed = [...$("dev-ptt").options].map((o) => o.value).filter((v) => v.startsWith("gpio:"));
    const wanted = `gpio:${ptt.device ?? ""}`;
    select($("dev-ptt"), listed.includes(wanted) ? wanted : (listed[0] ?? ""));
    select($("ptt-gpio"), String(ptt.gpio ?? 3));
  } else if (ptt.kind === "host") {
    select($("dev-ptt"), "host");
    $("ptt-lead").value = String(ptt.lead_ms ?? 150);
  } else {
    select($("dev-ptt"), ptt.kind === "rigctld" || ptt.kind === "flrig" ? ptt.kind : (ptt.port ?? ""));
  }
  select($("ptt-line"), ptt.kind === "cat" ? "cat" : (ptt.line ?? "rts"));
  if (ptt.address) $("ptt-address").value = ptt.address;
  if (ptt.kind === "cat") {
    select($("ptt-protocol"), ptt.protocol ?? "yaesu");
    $("ptt-baud").value = String(ptt.baud ?? 38400);
    if (ptt.civ_address != null) $("ptt-civ").value = ptt.civ_address.toString(16).toUpperCase();
  }
  showKeyingFields();
  const radio = liveConfig.radio ?? {};
  fillModes();
  select($("radio-bandwidth"), String(radio.bandwidth ?? 2300));
  $("radio-answer-only").checked = radio.answer_only === true;
  configuredMaxMode = radio.max_mode ?? null;
  selectMaxMode(String(radio.max_mode ?? FASTEST_MODE));
  $("radio-compress").checked = radio.compress === true;
  select($("radio-call-tries"), String(radio.call_tries ?? 2));
  $("radio-wait").checked = radio.wait_for_clear !== false;
  $("radio-busy-db").value = String(radio.busy_threshold_db ?? 6);
  busyThresholdDb = Number(radio.busy_threshold_db ?? 6);
  $("radio-max-key").value = String(radio.max_key_s ?? 30);
  $("radio-answer-gap").value = String(radio.answer_gap_ms ?? 0);
  $("radio-turnaround").value = String(radio.turnaround_ms ?? 0);
  cwidSetting = radio.cw_id === true;
  $("radio-cwid-wpm").value = String(radio.cw_id_wpm ?? 20);
  select($("radio-identify-by"), radio.identify_by ?? "morse");
  showIdentifyBy();
  cwidChecked = null;
  showCwid();
  checkCwidRequired();
  // the rules this station operates under (ADR-0018): nothing is assumed, and a field the
  // file leaves empty stays on "choose…"
  const rules = liveConfig.regulatory ?? {};
  select($("reg-profile"), rules.profile ?? "");
  select($("reg-control"), rules.control ?? "");
  select($("reg-license"), rules.license_class ?? "");
  select($("reg-sideband"), rules.sideband ?? "usb");
  select($("radio-mode"), liveConfig.radio?.rig_mode ?? "data");
  labelRadioMode();
  $("reg-margin").value = String(rules.edge_margin_hz ?? 50);
  $("reg-band-plan").checked = rules.band_plan !== false;
  $("reg-log-permitted").checked = rules.log_permitted === true;
  // the operator's saved Interface choice wins over a guess; without one, the file's
  // capture device says which interface this station is, better than whatever else is
  // plugged in. Either way a choice already made by hand this session is left alone.
  const savedProfile = liveConfig.panel?.interface;
  const savedIndex = savedProfile
    ? PROFILES.findIndex((p) => p.id === savedProfile)
    : -1;
  if ($("wz-profile").options.length > 0) showInterface(savedIndex);
  select($("update-channel"), liveConfig.update?.channel ?? "stable");
  $("update-check").checked = liveConfig.update?.check !== false;
  $("record-auto").checked = liveConfig.record?.auto === true;
  $("record-send").checked = liveConfig.record?.send_to_project !== false;
  $("record-standing").value = liveConfig.record?.notes ?? "";
  $("host-enabled").checked = liveConfig.host?.enabled === true;
  $("host-scans").checked = liveConfig.host?.scans === true;
  applyHostOwned();
  $("host-port").value = String(portOf(liveConfig.host?.bind) ?? 8300);
  const kiss = liveConfig.kiss ?? {};
  $("kiss-enabled").checked = kiss.enabled === true;
  $("kiss-host").value = hostOf(kiss.bind) || "127.0.0.1";
  $("kiss-port").value = String(portOf(kiss.bind) ?? 8100);
  kissRungWanted = String(kiss.rung ?? 1);
  select($("kiss-rung"), kissRungWanted);
  $("kiss-wait").checked = kiss.wait_for_clear !== false;
  scopes.take(liveConfig.panel?.waterfall);
  noteMissingDevices();
  // the file's devices, not the profile's guess, are what the warning should be about
  checkRates();
  checkRulesStep();
  checkModemSettings();
  checkAppSettings();
  writeConfig();
  rebaselineSetup();
}

// ── unsaved Setup changes ───────────────────────────────────────────
//
// Setup's fields are a form: a change there is nothing to the modem until Save, and an
// operator who changed a field, went to another tab and found the station unchanged had no
// way to know why (2026-09-25). The form's settings are taken as a baseline when it has been
// filled from what the modem runs, and every edit is compared with it: the tab carries a dot,
// the step its mark, the save bar the names, and every other tab a banner, until Save — or
// Discard, which fills the form again from the modem.

let setupBaseline = null;
// the operator has changed a field since the baseline: lists that fill in late (devices,
// modes, KISS rungs) settle the baseline only until then
let setupTouched = false;

const SETUP_STEP_OF = [
  [/^(callsign$|operator\.|regulatory\.(profile|control|license_class|sideband)$)/, 1],
  [/^(audio\.(input|output)$|ptt\.|panel\.interface$|radio\.rig_mode$)/, 2],
  [/^(radio\.|regulatory\.(edge_margin_hz|band_plan|log_permitted)$)/, 4],
  [/^(update\.|record\.|host\.|kiss\.)/, 5],
];

const SETTING_NAMES = {
  callsign: "callsign",
  "operator.power_w": "power",
  "regulatory.profile": "rules",
  "regulatory.license_class": "license class",
  "audio.input": "capture device",
  "audio.output": "playback device",
  "panel.interface": "preset",
  "radio.max_mode": "fastest mode",
  "radio.compress": "compression",
  "radio.call_tries": "call tries",
  "radio.wait_for_clear": "busy channel",
  "radio.busy_threshold_db": "busy threshold",
  "radio.max_key_s": "longest key",
  "radio.answer_gap_ms": "answer gap",
  "radio.turnaround_ms": "turnaround",
  "radio.cw_id": "identifier",
  "radio.cw_id_wpm": "Morse speed",
  "radio.identify_by": "identify by",
  "radio.rig_mode": "radio mode",
  "regulatory.edge_margin_hz": "band edges",
  "regulatory.band_plan": "band-plan guidance",
  "regulatory.log_permitted": "automatic log",
  "record.auto": "recording",
  "record.notes": "recording notes",
  "record.send_to_project": "debug mode",
  "host.enabled": "External programs",
  "host.bind": "external programs port",
  "host.scans": "scans channels",
  "kiss.enabled": "KISS programs",
  "kiss.bind": "KISS address",
  "kiss.rung": "KISS rung",
  "kiss.wait_for_clear": "KISS clear channel",
  "update.channel": "update channel",
  "update.check": "update check",
};

function settingName(key) {
  if (key.startsWith("ptt.")) return "radio control";
  return SETTING_NAMES[key] ?? key.replace(/^.*\./, "").replaceAll("_", " ");
}

/// The form's settings, as compared: the transmit level is saved as the slider is released,
/// not by Save, and is left out.
function setupSnapshot() {
  const settings = formChanges();
  delete settings["audio.tx_level"];
  return settings;
}

function unsavedSettings() {
  if (!setupBaseline) return [];
  const now = setupSnapshot();
  const keys = new Set([...Object.keys(now), ...Object.keys(setupBaseline)]);
  return [...keys].filter(
    (key) => JSON.stringify(now[key] ?? null) !== JSON.stringify(setupBaseline[key] ?? null),
  );
}

function rebaselineSetup() {
  setupBaseline = setupSnapshot();
  setupTouched = false;
  showUnsaved();
}

function settleSetup() {
  if (setupBaseline && !setupTouched) setupBaseline = setupSnapshot();
  showUnsaved();
}

function showUnsaved() {
  const keys = unsavedSettings();
  const any = keys.length > 0;
  const tab = $("tab-setup");
  tab.dataset.unsaved = String(any);
  tab.title = any
    ? "Setup has changes that are not saved: the modem is not using them"
    : "Callsign and rules, radio interface, receive level, modem and application settings";
  const steps = new Set(
    keys.map((key) => SETUP_STEP_OF.find(([pattern]) => pattern.test(key))?.[1]).filter(Boolean),
  );
  for (const el of document.querySelectorAll(".step[data-step], .step-link[data-step]")) {
    el.dataset.unsaved = String(steps.has(Number(el.dataset.step)));
  }
  const names = [...new Set(keys.map(settingName))];
  const listed = `${names.slice(0, 6).join(", ")}${names.length > 6 ? ` and ${names.length - 6} more` : ""}`;
  const note = $("setup-unsaved");
  note.hidden = !any;
  note.textContent = any
    ? `Not saved: ${listed}. The modem is not using ${keys.length === 1 ? "this change" : "these changes"} until you save.`
    : "";
  $("btn-setup-discard").hidden = !any;
  $("unsaved-banner").hidden = !any || !$("panel-setup").hidden;
  $("unsaved-banner-text").textContent = any
    ? `Setup has changes that are not saved — ${listed} — so the modem is not using them.`
    : "";
  // the small views cut a banner's sentence at two lines: its tooltip has the whole of it
  $("unsaved-banner-text").title = $("unsaved-banner-text").textContent || "What was changed and not saved";
}

/// Put the form back to what the modem runs: nothing is written.
async function discardSetup() {
  $("wz-call").value = "";
  await loadConfig();
  const interfaceIndex = PROFILES.findIndex((p) => p.id === liveConfig?.panel?.interface);
  if ($("wz-profile").options.length > 0) showInterface(interfaceIndex);
  rebaselineSetup();
  log("setup changes discarded");
}

function wireUnsaved() {
  const setup = $("panel-setup");
  const edited = (event) => {
    // the profile bar's controls are not settings; everything else on the tab is
    if (event.target instanceof Element && event.target.closest("#profile-bar")) return;
    if (event.isTrusted) setupTouched = true;
    showUnsaved();
  };
  setup.addEventListener("input", edited);
  setup.addEventListener("change", edited);
  $("btn-setup-discard").addEventListener("click", discardSetup);
  $("btn-unsaved-discard").addEventListener("click", discardSetup);
  $("btn-unsaved-review").addEventListener("click", () => selectTab($("tab-setup")));
}

function select(element, value) {
  if ([...element.options].some((option) => option.value === value)) element.value = value;
}

// The modem runs at 48 kHz and does not resample. On Windows a USB radio codec runs at
// whatever Sound settings say, and 44.1 kHz is a common factory setting — so say so here,
// where it can be fixed, rather than let the daemon refuse to start later.
function rateProblem(name, direction) {
  if (!name) return "";
  // Windows lists a USB codec twice under one name, once as a capture endpoint and once
  // as playback, so the entry that matters is the one facing the right way
  const capture = direction === "capture";
  const device = devicesSeen.devices.find(
    (d) => d.name === name && (capture ? d.input : d.output),
  );
  const rates = device?.[capture ? "input_rates" : "output_rates"] ?? [];
  if (rates.length === 0 || rates.includes(48000)) return "";
  return `${name} ${direction === "capture" ? "captures" : "plays"} at ${rates.join(" or ")} Hz, and the modem needs 48000 Hz. On Windows: Settings > System > Sound > the device > Advanced, set the format to 48000 Hz, then reload this page.`;
}

function checkRates() {
  const problems = [
    rateProblem($("dev-in").value, "capture"),
    rateProblem($("dev-out").value, "playback"),
  ].filter(Boolean);
  $("rate-note").textContent = problems.join(" ");
  $("rate-note").hidden = problems.length === 0;
  markStep(2, problems.length === 0 && Boolean($("wz-profile").value));
  return problems.length === 0;
}

function writeConfig() {
  $("config-out").textContent = liveConfig
    ? JSON.stringify(liveConfig, null, 2)
    : "The daemon has no configuration file to change.";
  $("footer-config").textContent = configPath;
  applyHostOwnsRadio();
}

/// Whether the dial is the external program's alone: it keys the radio (ADR-0025) and no rules
/// here need to know where the dial is. With rules chosen anyway, the dial is declared as for
/// any radio that cannot report it.
function hostOwnsTheDial(status) {
  return liveConfig?.ptt?.kind === "host" && status.regulatory?.policy !== "rules";
}

/// The settings an external program owns, greyed to "External program" in their places: with External programs on,
/// the program's MYCALL is the callsign while it is attached; with the radio keyed by the VARA
/// program and the rules None, the rules' fields are unused (a profile made from a program's
/// setup keeps the rules on, at a declared dial, and shows them). The fields keep their values
/// underneath, saved as they were, for when the program is not there. The bandwidth is always
/// shown: greyed, it hid the station's own while no program was connected, and the station ran
/// it all the same — RadioPost, which is not an external program, cannot change it while it listens, and
/// a 2300 Hz call was refused at a station showing nothing but "Host" (2026-11-23). A VARA
/// program's BW is said by the header's bandwidth chip.
function applyHostOwned() {
  const keyed = $("dev-ptt").value === "host";
  const own = (id, owned) => {
    $(id).hidden = owned;
    $(`${id}-host`).hidden = !owned;
  };
  applyCallsignOwner();
  // only an external program scans channels: greyed while the interface is off
  $("host-scans").disabled = !$("host-enabled").checked;
  // a profile made from a program's setup keeps the rules with the program keying, at its
  // declared dial (ADR-0133 §7): the fields are shown whenever the rules are on
  const rulesOff = $("reg-profile").value === "none";
  for (const id of ["reg-profile", "reg-control", "reg-license", "reg-sideband"]) own(id, keyed && rulesOff);
  checkRulesStep();
}

/// The programs on the control API that hold callsigns, as Setup's callsign note says them:
/// "KK4ODA-1 · RadioPost Gateway". Such a program speaks for the station while it runs, as an
/// external program does (ADR-0108). Null when there is none.
function programCallsigns(status) {
  const claims = (status?.claims ?? []).filter((c) => c.kind !== "host" && (c.callsigns ?? []).length > 0);
  if (claims.length === 0) return null;
  const names = claims.map(programName).join(" and ");
  const calls = claims.flatMap((c) => c.callsigns).join(", ");
  const own = liveConfig?.callsign ?? "this station's own";
  return {
    text: claims.map((c) => `${c.callsigns.join(", ")} · ${programName(c)}`).join("; "),
    title:
      `${names} answers for this station as ${calls} while it runs, and calls to ${own} are ` +
      `not answered meanwhile. ${own} comes back when it stops`,
  };
}

/// Setup's callsign box is always the station's own, the callsign Aether uses on its own. While a
/// program's callsigns are in use — an external program's MYCALL, a RadioPost program's claim
/// (ADR-0108) — the box is greyed, still editable, and the note says which callsign is in use and
/// whose (the author's choice of 2026-11-25, report 22 §3). Hidden behind "Host", the box had
/// hidden the callsign the station used whenever no program was there (2026-11-23).
function applyCallsignOwner() {
  const note = $("wz-call-note");
  note.dataset.ownTitle ??= note.title;
  const claims = (lastStatus?.claims ?? []).filter((c) => (c.callsigns ?? []).length > 0);
  const inUse = claims.map((c) => `${c.callsigns.join(", ")} · ${programName(c)}`).join("; ");
  $("wz-call").classList.toggle("in-use-elsewhere", inUse !== "");
  note.classList.toggle("in-use", inUse !== "");
  note.textContent = inUse ? `In use: ${inUse}` : "(for Aether standalone use)";
  const program = programCallsigns(lastStatus);
  note.title = inUse
    ? `${note.dataset.ownTitle}. In use now: ${inUse}${program ? `. ${program.title}` : ""}`
    : note.dataset.ownTitle;
}

/// Setup's bandwidth while the station runs another for now — an external program's BW, a
/// listening program, or a call in the other bandwidth: greyed, still editable, and the note says
/// what is in use and why, as the header's chip does (report 22 §3).
function applyBandwidthInUse(bandwidth) {
  const note = $("radio-bandwidth-note");
  const why = bandwidth?.why;
  const moved = bandwidth != null && why != null && why !== "configured";
  $("radio-bandwidth").classList.toggle("in-use-elsewhere", moved);
  note.hidden = !moved;
  if (!moved) return;
  const hz = bandwidth.bandwidth_hz;
  const source =
    why === "call"
      ? `answering ${bandwidth.caller ?? "a call"}`
      : why === "calling"
        ? `calling ${bandwidth.callee ?? "a station"}`
        : why === "listening"
          ? `${bandwidth.by ? chipName(bandwidth.by) : "a program"} listening`
          : movedBy(bandwidth);
  note.textContent = `In use: ${hz} Hz · ${source}`;
  note.classList.add("in-use");
  note.title = `${$("bw-chip").title || `The station runs ${hz} Hz for now`}. This setting, ${bandwidth.home_hz} Hz, comes back then`;
}

/// An external program's DISCONNECT held for its inactivity timer while its transfer goes on
/// (ADR-0134 §6): a banner on every tab, with Disconnect and Abort, so both programs agree on
/// what is happening — Winlink Express says "Disconnecting" in its own window.
// The held DISCONNECT the operator dismissed, by the time the adapter held it: the next one
// (another session's, or the same program's again) has another time and shows. The session's
// own state stays on the session banner.
const HELD_DISMISSED_KEY = "aether.heldDismissed";
let heldShown = null;
// when storage is refused (a private window), dismissed for the page's life
let heldDismissedHere = null;

function renderHeld(status) {
  // the adapter clears it when the program's session ends or the program goes
  heldShown = status.host?.disconnect_held_ms ?? null;
  const dismissed = heldDismissedHere ?? readStored(HELD_DISMISSED_KEY);
  $("held-banner").hidden = heldShown == null || String(heldShown) === dismissed;
}

function dismissHeld() {
  if (heldShown != null) {
    heldDismissedHere = String(heldShown);
    writeStored(HELD_DISMISSED_KEY, heldDismissedHere);
  }
  $("held-banner").hidden = true;
}

/// When the external program owns the radio (ADR-0025) it tunes it too: the dial list's Tune has
/// nothing to drive, and the card says where the frequency is chosen.
function applyHostOwnsRadio() {
  const hostKeyed = liveConfig?.ptt?.kind === "host";
  $("host-owns-radio").hidden = !hostKeyed;
  $("memory-row").hidden = hostKeyed;
}

/// The line, address and CAT fields belong to one keying method each; show what applies.
function showKeyingFields() {
  const chosen = $("dev-ptt").value;
  const gpio = chosen.startsWith("gpio:");
  const host = chosen === "host";
  const network = chosen === "rigctld" || chosen === "flrig";
  const onPort = chosen !== "" && !network && !host && !gpio;
  $("ptt-line").hidden = !onPort;
  $("ptt-gpio").hidden = !gpio;
  const address = $("ptt-address");
  address.hidden = !network;
  if (network) {
    // one field for both: the other's conventional address becomes this one's
    const [mine, theirs] =
      chosen === "flrig" ? ["127.0.0.1:12345", "127.0.0.1:4532"] : ["127.0.0.1:4532", "127.0.0.1:12345"];
    if (address.value.trim() === "" || address.value.trim() === theirs) address.value = mine;
    address.title =
      chosen === "flrig" ? "Where FLRig's XML-RPC server listens, as host:port" : "Where rigctld listens, as host:port";
    address.setAttribute("aria-label", chosen === "flrig" ? "FLRig address" : "rigctld address");
  }
  $("host-lead-fields").hidden = !host;
  applyHostOwned();
  const cat = onPort && $("ptt-line").value === "cat";
  $("cat-row").hidden = !cat;
  $("civ-fields").hidden = !cat || $("ptt-protocol").value !== "icom";
  // only CAT, rigctld and FLRig can ask the radio its mode
  $("radio-mode-row").hidden = !(cat || network);
  showDialSource(chosen, cat);
}

/// Radio mode's plain choice is the declared sideband's own name: USB, or LSB for a station
/// that declares LSB.
function labelRadioMode() {
  const lower = $("reg-sideband").value === "lsb";
  $("radio-mode").querySelector('option[value="plain"]').textContent = lower ? "LSB" : "USB";
}

/// Setup step 2's Dial line: what reads the radio's dial and tunes it with the radio control
/// chosen. Keying by the external program hands the dial to the program as well, which the word
/// "keying" never said (the author, 2026-11-18, setting VarAC up to tune the radio).
function showDialSource(chosen, cat) {
  const [text, title] =
    chosen === "host"
      ? [
          "External program",
          "The external program tunes the radio and Aether cannot read its dial: choose the frequency in the program, and check every transmission yourself",
        ]
      : cat
        ? ["Aether, over CAT", "Aether reads the dial over CAT, and tunes the radio from the Session tab's dial list"]
        : chosen === "rigctld" || chosen === "flrig"
          ? [
              `Aether, through ${chosen === "flrig" ? "FLRig" : "rigctld"}`,
              `Aether reads the dial through ${chosen === "flrig" ? "FLRig" : "rigctld"} and tunes the radio from the Session tab's dial list; another program can tune it there too`,
            ]
          : [
              "Typed by hand",
              "Aether cannot read this radio's dial: say where it is with Dial is at on the Session tab before transmitting, and again after every change of frequency",
            ];
  const reading = $("setup-dial");
  reading.textContent = text;
  reading.title = title;
}

/// The keying settings as the file takes them: one kind, and only that kind's fields.
function keyingChanges() {
  const chosen = $("dev-ptt").value;
  if (chosen === "") return { "ptt.kind": "none" };
  if (chosen === "host") {
    return { "ptt.kind": "host", "ptt.lead_ms": Math.round(numberIn("ptt-lead") ?? 150) };
  }
  if (chosen === "rigctld") {
    return {
      "ptt.kind": "rigctld",
      "ptt.address": $("ptt-address").value.trim() || "127.0.0.1:4532",
    };
  }
  if (chosen === "flrig") {
    return {
      "ptt.kind": "flrig",
      "ptt.address": $("ptt-address").value.trim() || "127.0.0.1:12345",
    };
  }
  if (chosen.startsWith("gpio:")) {
    return {
      "ptt.kind": "cm108",
      "ptt.device": chosen.slice(5),
      "ptt.gpio": Number($("ptt-gpio").value) || 3,
    };
  }
  if ($("ptt-line").value === "cat") {
    const protocol = $("ptt-protocol").value;
    const changes = {
      "ptt.kind": "cat",
      "ptt.port": chosen,
      "ptt.protocol": protocol,
      "ptt.baud": numberIn("ptt-baud") ?? 38400,
    };
    if (protocol === "icom") {
      const address = parseInt($("ptt-civ").value.trim().replace(/^0x/i, ""), 16);
      if (Number.isInteger(address)) changes["ptt.civ_address"] = address;
    }
    return changes;
  }
  return { "ptt.kind": "serial", "ptt.port": chosen, "ptt.line": $("ptt-line").value };
}

/// A number typed into a field, or nothing when it is not one.
function numberIn(id) {
  // an empty field is no number: Number("") is 0, and an empty Power box was saved as 0 W,
  // which the modem refuses — Setup could not be saved at all with it left empty
  const text = $(id).value.trim();
  if (text === "") return null;
  const value = Number(text);
  return Number.isFinite(value) ? value : null;
}

/// The port of a `host:port` address, or nothing.
function portOf(address) {
  const port = Number(String(address ?? "").split(":").pop());
  return Number.isInteger(port) && port > 0 ? port : null;
}

/// Everything the form would change, as the dotted keys `config.set` takes.
function formChanges() {
  const changes = {
    "audio.input": $("dev-in").value || null,
    "audio.output": $("dev-out").value || null,
    ...keyingChanges(),
  };
  const callsign = $("wz-call").value.trim().toUpperCase();
  if (callsign) changes.callsign = callsign;
  // who and where, for the field log: optional, an empty field is "not said"
  changes["operator.grid"] = $("op-grid").value.trim().toUpperCase();
  changes["operator.rig"] = $("op-rig").value.trim();
  changes["operator.power_w"] = numberIn("op-power");
  changes["operator.antenna"] = $("op-antenna").value.trim();
  changes["radio.bandwidth"] = Number($("radio-bandwidth").value);
  changes["radio.answer_only"] = $("radio-answer-only").checked;
  // an empty list says nothing about the fastest mode: Number("") is 0, rung 0, and saving it
  // held a station at the bottom of the ladder for good
  const fastest = maxModeToSave();
  if (fastest != null) changes["radio.max_mode"] = fastest;
  changes["radio.compress"] = $("radio-compress").checked;
  changes["radio.call_tries"] = Number($("radio-call-tries").value);
  changes["radio.wait_for_clear"] = $("radio-wait").checked;
  for (const [id, key] of [
    ["radio-busy-db", "radio.busy_threshold_db"],
    ["radio-max-key", "radio.max_key_s"],
    ["radio-cwid-wpm", "radio.cw_id_wpm"],
  ]) {
    const value = numberIn(id);
    if (value !== null) changes[key] = value;
  }
  // whole milliseconds: the file keeps an integer
  const gap = numberIn("radio-answer-gap");
  if (gap !== null) changes["radio.answer_gap_ms"] = Math.round(gap);
  const turnaround = numberIn("radio-turnaround");
  if (turnaround !== null) changes["radio.turnaround_ms"] = Math.round(turnaround);
  // the operator's own setting, never the box a US callsign ticks (ADR-0075)
  changes["radio.cw_id"] = cwidSetting;
  changes["radio.identify_by"] = $("radio-identify-by").value;
  changes["radio.rig_mode"] = $("radio-mode").value;
  changes["update.channel"] = $("update-channel").value;
  changes["update.check"] = $("update-check").checked;
  changes["record.auto"] = $("record-auto").checked;
  changes["record.send_to_project"] = $("record-send").checked;
  changes["record.notes"] = $("record-standing").value.trim();
  changes["audio.tx_level"] = txLevel();
  changes["host.enabled"] = $("host-enabled").checked;
  changes["host.scans"] = $("host-scans").checked;
  // the Interface is a panel choice, not a modem setting; it is kept so the dropdown
  // comes back to what the operator picked instead of being re-guessed from the devices
  const chosen = PROFILES[Number($("wz-profile").value)];
  changes["panel.interface"] = chosen?.id ?? null;
  const hostPort = Number($("host-port").value);
  if (Number.isInteger(hostPort) && hostPort > 0 && hostPort < 65535) {
    changes["host.bind"] = `127.0.0.1:${hostPort}`;
  }
  // the KISS port (live keys: it opens, moves or closes when saved)
  changes["kiss.enabled"] = $("kiss-enabled").checked;
  const kissPort = Number($("kiss-port").value);
  if (Number.isInteger(kissPort) && kissPort > 0 && kissPort <= 65535) {
    changes["kiss.bind"] = joinAddress($("kiss-host").value.trim() || "127.0.0.1", kissPort);
  }
  changes["kiss.rung"] = Number($("kiss-rung").value);
  changes["kiss.wait_for_clear"] = $("kiss-wait").checked;
  // the rules (live keys): an empty choice is sent as empty, and blocks transmitting
  changes["regulatory.profile"] = $("reg-profile").value;
  changes["regulatory.control"] = $("reg-control").value;
  changes["regulatory.license_class"] = $("reg-license").value;
  changes["regulatory.sideband"] = $("reg-sideband").value;
  const margin = numberIn("reg-margin");
  if (margin !== null && $("reg-margin").value.trim() !== "") changes["regulatory.edge_margin_hz"] = margin;
  changes["regulatory.band_plan"] = $("reg-band-plan").checked;
  changes["regulatory.log_permitted"] = $("reg-log-permitted").checked;
  return changes;
}

/// What a save's answer means for the operator, having done the restart when there is one
/// to do and somebody to do it.
///
/// A sound card, a serial port and the callsign are taken on when the modem starts, so a
/// change to one is on the file and not in the modem until it starts again. Under the
/// desktop shell (or systemd) the daemon can ask to be started again and it happens in a
/// few seconds, with the panel reconnecting by itself; from a terminal there is nobody to
/// do it, and the note says so instead of pretending.
async function applied(answer) {
  const restart = answer.restart_required ?? [];
  if (restart.length === 0) return "In effect now.";
  if (lastStatus?.supervised !== true) {
    return `Restart the daemon for: ${restart.join(", ")}.`;
  }
  try {
    await call("shutdown", { restart: true });
  } catch (error) {
    return `Restart the daemon for: ${restart.join(", ")} (it would not restart itself: ${error.message}).`;
  }
  log(`the modem is restarting to apply ${restart.join(", ")}`);
  return `The modem is restarting to apply: ${restart.join(", ")}.`;
}

// ── profiles ────────────────────────────────────────────────────────
//
// A profile is every portable setting under a name, kept by the daemon beside its
// configuration (`profile.*` in docs/spec/control-api.md). The panel is a client of
// those methods and nothing more: it never reads or writes a profile file itself, so
// what a profile holds is decided in one place. The `PROFILES` further down are the
// radio-interface presets of Setup step 2, an older use of the word.

let profiles = { active: null, name: null, dirty: null, list: [], dir: "" };
// what the name form is for once OK is pressed: "save-as", "new", "rename" or "duplicate"
let profilePurpose = null;
// the presets a new profile can start from (`profile.presets`): the daemon's, read once a
// connection; an older daemon has none, and the form offers the defaults alone
let profilePresets = [];
// the name the form filled in from a preset, so one the operator typed is never replaced
let profilePresetName = "";
// the profile whose × was pressed, while the confirmation asks
let profileToDelete = null;
// what to do once the unsaved-changes question is answered
let profileAfterPrompt = null;
// the devices the last profile load could not find, with the daemon's suggestions
let profileMissing = [];

function noteProfile(text, state) {
  const note = $("profile-note");
  note.textContent = text;
  if (state) note.dataset.state = state;
  else delete note.dataset.state;
}

async function loadProfiles() {
  try {
    profilePresets = (await call("profile.presets")).presets ?? [];
  } catch {
    profilePresets = [];
  }
  try {
    applyProfiles(await call("profile.list"));
  } catch (error) {
    // a daemon without a configuration file keeps no profiles; the bar says so and
    // offers nothing
    profiles = { active: null, name: null, dirty: null, list: [], dir: "" };
    renderProfiles();
    noteProfile(error.message, "warn");
  }
}

function applyProfiles(status) {
  profiles = {
    active: status.active ?? null,
    name: status.name ?? null,
    dirty: status.dirty ?? null,
    list: status.profiles ?? [],
    dir: status.dir ?? "",
  };
  renderProfiles();
}

function renderProfiles() {
  const connected = socket && socket.readyState === WebSocket.OPEN;
  const activeName = profiles.name ?? profiles.active;
  $("profile-current-name").textContent = profiles.active
    ? `${activeName}${profiles.dirty ? " *" : ""}`
    : profiles.list.length ? "— pick a profile —" : "— no profile saved yet —";
  const current = $("profile-current");
  current.dataset.dirty = String(profiles.dirty === true);
  $("profile-label").dataset.dirty = String(profiles.dirty === true);
  current.title = profiles.dirty
    ? `${activeName}: changed since it was saved — Save writes the changes to it; open the list to switch to another or delete one`
    : "The saved profile these settings come from; open the list to switch to another or delete one";
  // a row keeps the keyboard's place when the list is drawn again under it — a profile
  // event from another panel while this one's list is open
  const focused = document.activeElement?.closest?.("#profile-list .picker-row") ? document.activeElement : null;
  const keep = focused && { id: focused.dataset.id, x: focused.classList.contains("picker-x") };
  const list = $("profile-list");
  list.replaceChildren(...profiles.list.map((entry) => profileRow(entry, connected)));
  if (profiles.list.length === 0) {
    const none = document.createElement("p");
    none.className = "sub picker-none";
    none.textContent = "No profile saved yet";
    none.title = "Save as… keeps the running settings as a profile";
    list.append(none);
  }
  if (keep) {
    const again = list.querySelector(`.picker-row[data-id="${CSS.escape(keep.id)}"] ${keep.x ? ".picker-x" : ".picker-name"}`);
    if (again && !again.disabled) again.focus();
    else firstProfileButton()?.focus();
  }
  const hasActive = Boolean(profiles.active);
  $("profile-save").disabled = !connected || !hasActive;
  $("profile-save").title = hasActive
    ? profiles.dirty
      ? `Write the changes to ${profiles.name}; Setup's changes not yet saved go to the modem first`
      : `${profiles.name} holds the running settings; Setup's changes not yet saved go to the modem and to ${profiles.name}`
    : "No profile is active: use Save as…";
  $("profile-rename").disabled = !hasActive;
  $("profile-duplicate").disabled = !hasActive;
  $("profile-export").disabled = !connected;
  for (const id of ["profile-save-as", "profile-import", "profile-new"]) $(id).disabled = !connected;
  $("profile-from-preset").disabled = !connected || profilePresets.length === 0;
}

/// One row of the profile list: the name, which switches the station to it, and an × that
/// deletes it once the operator confirms. A native select cannot hold a button per option, so
/// the list is the panel's own: a disclosure of plain buttons, which a screen reader reads as
/// "Truck, button" and "Delete Truck, button", moved through with Tab or the arrow keys.
function profileRow(entry, connected) {
  const row = document.createElement("div");
  row.className = "picker-row";
  row.dataset.id = entry.id;
  const active = entry.id === profiles.active;
  const saved = entry.modified ? `saved ${entry.modified}` : "";
  const name = document.createElement("button");
  name.type = "button";
  name.className = "picker-name";
  name.dataset.id = entry.id;
  const mark = document.createElement("span");
  mark.className = "picker-mark";
  mark.setAttribute("aria-hidden", "true");
  mark.textContent = "✓";
  const text = document.createElement("span");
  text.className = "picker-text";
  text.textContent = `${entry.name}${active && profiles.dirty ? " *" : ""}${entry.error ? " — cannot be read" : ""}`;
  name.append(mark, text);
  if (active) name.setAttribute("aria-current", "true");
  name.disabled = Boolean(entry.error);
  name.title = entry.error
    ? `${entry.path}: ${entry.error}`
    : active
      ? `${entry.name}: the profile the station runs on${saved ? `, ${saved}` : ""} — ${entry.path}`
      : `Switch the station to ${entry.name}${saved ? ` (${saved})` : ""} — ${entry.path}`;
  name.addEventListener("click", () => pickProfile(entry.id));
  const x = document.createElement("button");
  x.type = "button";
  x.className = "picker-x";
  x.dataset.id = entry.id;
  x.textContent = "×";
  x.setAttribute("aria-label", `Delete ${entry.name}`);
  const last = profiles.list.length <= 1;
  x.disabled = !connected || active || last;
  x.title = active
    ? `${entry.name} is the profile the station runs on: switch to another one to delete it`
    : last
      ? "The last profile cannot be deleted"
      : !connected
        ? "The modem is not connected"
        : `Delete ${entry.name}: its file is removed once you confirm`;
  x.addEventListener("click", () => askDeleteProfile(entry.id));
  row.append(name, x);
  return row;
}

/// The first button of the list the keyboard can stand on: the active profile's name, else
/// the first that can be pressed.
function firstProfileButton() {
  const list = $("profile-list");
  return list.querySelector('.picker-name[aria-current="true"]:not(:disabled)')
    ?? list.querySelector("button:not(:disabled)");
}

function closeProfilePicker(focusField) {
  $("profile-picker").open = false;
  if (focusField) $("profile-current").focus();
}

function pickProfile(id) {
  closeProfilePicker(true);
  if (!id || id === profiles.active) return;
  withProfileSaved("switching", () => loadProfile(id));
}

/// The list's keys: up and down move between rows, left and right between a name and its ×,
/// Home and End to the ends, Escape closes. Tab moves through the buttons as anywhere else.
function moveInProfileList(event) {
  const here = event.target.closest?.(".picker-row");
  if (!here) return;
  const rows = [...$("profile-list").querySelectorAll(".picker-row")];
  const index = rows.indexOf(here);
  const column = event.target.classList.contains("picker-x") ? ".picker-x" : ".picker-name";
  const other = column === ".picker-x" ? ".picker-name" : ".picker-x";
  const usable = (row, which) => {
    const button = row.querySelector(which);
    return button && !button.disabled ? button : null;
  };
  const inRow = (row) => usable(row, column) ?? usable(row, other);
  const scan = (from, step) => {
    for (let i = from; i >= 0 && i < rows.length; i += step) {
      const found = inRow(rows[i]);
      if (found) return found;
    }
    return null;
  };
  const target = {
    ArrowDown: () => scan(index + 1, 1),
    ArrowUp: () => scan(index - 1, -1),
    Home: () => scan(0, 1),
    End: () => scan(rows.length - 1, -1),
    ArrowRight: () => usable(here, ".picker-x"),
    ArrowLeft: () => usable(here, ".picker-name"),
  }[event.key];
  if (!target) return;
  event.preventDefault();
  target()?.focus();
}

/// The × asks first, in the bar itself: the profile's name, and that it cannot be undone.
function askDeleteProfile(id) {
  const entry = profiles.list.find((p) => p.id === id);
  const name = entry?.name ?? id;
  closeProfilePicker(false);
  closeProfileForm();
  profileToDelete = id;
  $("profile-confirm-text").textContent =
    `Delete the profile ${name}? This cannot be undone: its file is removed. The running settings stay as they are.`;
  $("profile-confirm-delete").title = `Delete ${name}; this cannot be undone`;
  $("profile-confirm").hidden = false;
  $("profile-confirm-cancel").focus();
}

function closeProfileConfirm() {
  $("profile-confirm").hidden = true;
  profileToDelete = null;
}

async function answerProfileConfirm(go) {
  const id = profileToDelete;
  const name = profiles.list.find((p) => p.id === id)?.name ?? id;
  closeProfileConfirm();
  $("profile-current").focus();
  if (!go || !id) return;
  try {
    applyProfiles(await call("profile.delete", { id }));
    noteProfile(`Deleted ${name}.`);
    log(`profile ${name} deleted`);
  } catch (error) {
    noteProfile(error.message, "error");
    log(error.message, true);
  }
}

/// The form for a name, with what OK will do; a new profile's also says what it starts
/// from, the preset `presetId` names or the defaults.
function openProfileForm(purpose, presetId) {
  profilePurpose = purpose;
  $("profile-more").open = false;
  closeProfileConfirm();
  const form = $("profile-name-form");
  const name = $("profile-name");
  const labels = {
    "save-as": ["Save as", "A name for the new profile", "OK"],
    new: ["New profile", "A name for the new profile", "Create"],
    rename: ["Rename to", "The profile's new name", "Rename"],
    duplicate: ["Copy as", "A name for the copy", "Copy"],
  };
  const [label, hint, ok] = labels[purpose];
  $("profile-name-label").textContent = label;
  $("profile-name-ok").textContent = ok;
  name.title = hint;
  name.value = purpose === "rename" ? (profiles.name ?? "") : "";
  if (purpose === "duplicate" && profiles.name) name.value = `${profiles.name} copy`;
  profilePresetName = "";
  const starts = purpose === "new" && profilePresets.length > 0;
  $("profile-preset-row").hidden = !starts;
  if (starts) fillProfilePresets(presetId);
  pickProfilePreset();
  form.hidden = false;
  name.focus();
  name.select();
}

/// The new profile's *Start from* list: the defaults, then the daemon's presets.
function fillProfilePresets(selected) {
  const select = $("profile-preset");
  select.replaceChildren();
  const plain = document.createElement("option");
  plain.value = "";
  plain.textContent = "The defaults";
  plain.title = "The defaults, keeping only your callsign and operator details";
  select.append(plain);
  for (const preset of profilePresets) {
    const option = document.createElement("option");
    option.value = preset.id;
    option.textContent = preset.name;
    option.title = preset.description;
    select.append(option);
  }
  select.value = profilePresets.some((p) => p.id === selected) ? selected : "";
}

/// The preset the new-profile form starts from, when it is open on one.
function chosenProfilePreset() {
  if (profilePurpose !== "new" || $("profile-preset-row").hidden) return null;
  return profilePresets.find((p) => p.id === $("profile-preset").value) ?? null;
}

/// Say what the chosen start is, in the list's tooltip, and name the profile after a preset
/// until a name is typed.
function pickProfilePreset() {
  const preset = chosenProfilePreset();
  $("profile-preset").title = preset
    ? `${preset.description} Your callsign, devices, levels, rules and dials stay as they are.`
    : "The defaults keep only your callsign and operator details; a preset keeps your whole station (devices, levels, rules, dials) and sets what its program needs";
  const name = $("profile-name");
  if (profilePurpose === "new") {
    name.title = preset
      ? `A name for the new profile: your station with the ${preset.name} preset's settings`
      : "A name for the new profile: it starts from the defaults";
    if (name.value.trim() === "" || name.value === profilePresetName) {
      name.value = preset ? preset.name : "";
      profilePresetName = name.value;
    }
  }
}

function closeProfileForm() {
  $("profile-name-form").hidden = true;
  $("profile-preset-row").hidden = true;
  profilePurpose = null;
}

async function profileFormOk() {
  const purpose = profilePurpose;
  const preset = chosenProfilePreset();
  const name = $("profile-name").value.trim();
  if (!name) {
    $("profile-name").focus();
    return;
  }
  closeProfileForm();
  // Save as… keeps what the modem runs, as Save does: Setup's changes not yet saved go first
  let setupAnswer = null;
  if (purpose === "save-as" && unsavedSettings().length > 0) {
    setupAnswer = await saveSetupChanges();
    if (!setupAnswer) {
      noteProfile("Setup's changes could not be saved, so no profile was made: see the note by Save.", "error");
      return;
    }
  }
  try {
    if (purpose === "save-as") {
      applyProfiles(await call("profile.save", { name }));
      noteProfile(
        setupAnswer
          ? `Setup's changes saved, and the settings saved as ${name}, now the active profile.`
          : `Saved as ${name}, now the active profile.`,
      );
      log(`profile saved as ${name}`);
      if (setupAnswer) await finishSetupSave(setupAnswer);
    } else if (purpose === "new" && preset) {
      // the station as it stood, to say what the preset changed
      const before = liveConfig ? structuredClone(liveConfig) : null;
      const answer = await call("profile.create", { name, preset: preset.id });
      await afterProfileLoad(
        answer,
        `New profile ${name}: your station with the ${preset.name} preset's settings, for ${preset.program}.`,
        before,
      );
      log(`profile ${name} made from the ${preset.id} preset`);
    } else if (purpose === "new") {
      const answer = await call("profile.create", { name });
      await afterProfileLoad(answer, `New profile ${name}: the defaults, with your callsign and operator details.`);
    } else if (purpose === "rename") {
      applyProfiles(await call("profile.rename", { id: profiles.active, name }));
      noteProfile(`Renamed to ${name}.`);
    } else if (purpose === "duplicate") {
      applyProfiles(await call("profile.duplicate", { id: profiles.active, name }));
      noteProfile(`Copied to ${name}. The station stays on ${profiles.name}; pick ${name} to switch.`);
    }
  } catch (error) {
    noteProfile(error.message, "error");
    log(error.message, true);
  }
}

/// Everything a load reported, in the operator's terms: what was left out, what could
/// not be found, what needs a restart — and the restart itself, when there is somebody
/// to do it.
async function afterProfileLoad(answer, lead, before) {
  applyProfiles(answer);
  const report = answer.report ?? {};
  profileMissing = report.missing_hardware ?? [];
  const parts = [lead];
  // what the switch changed that the operator would want to know at once, before and after:
  // the transmit level went 16 dB down between two profiles without anyone noticing
  // (ND1J, 2026-09-26)
  // the configuration as the profile left it, read before any restart it needs
  await loadConfig();
  const changes = profileChanges(before, liveConfig, report.changed ?? []);
  if (changes) parts.push(changes);
  if ((report.unknown ?? []).length) {
    parts.push(
      `Left out — this version has no setting called ${report.unknown.join(", ")}${answer.aether_version ? ` (the profile was written by Aether HF ${answer.aether_version})` : ""}.`,
    );
  }
  if ((report.invalid ?? []).length) {
    parts.push(`Kept at the default: ${report.invalid.map((r) => r.reason).join("; ")}.`);
  }
  if (profileMissing.length) {
    parts.push(`Not on this computer: ${describeMissing(profileMissing)}. Choose a device under Modem devices and save.`);
  }
  // what a preset could not set for the operator: the keying, when Aether keys
  const presetNote = answer.preset?.note ?? "";
  if (presetNote) parts.push(presetNote);
  parts.push(await applied(report));
  noteProfile(
    parts.join(" "),
    profileMissing.length || (report.invalid ?? []).length || presetNote ? "warn" : undefined,
  );
  log(`profile ${answer.loaded?.name ?? profiles.name ?? ""} loaded (${(report.changed ?? []).length} settings changed)${changes ? `: ${changes}` : ""}`);
  loadMemories();
  refreshStatus();
}

const MISSING_WORDS = {
  "audio.input": "capture device",
  "audio.output": "playback device",
  "ptt.port": "radio control port",
  "ptt.device": "CM108 interface",
};

function describeMissing(missing) {
  return missing
    .map((m) => {
      const what = `${MISSING_WORDS[m.key] ?? m.key} ${m.name}`;
      return m.suggestion ? `${what} (${m.suggestion} has the same interface behind it)` : what;
    })
    .join(", ");
}

/// The changes a profile load made that matter on the air, said with their values: the
/// transmit level (in dB), the radio control, the bandwidth, the devices, the callsign and the rules.
function profileChanges(before, after, changed) {
  if (!before || !after) return "";
  const get = (config, key) => key.split(".").reduce((node, part) => node?.[part], config);
  const db = (level) => {
    if (typeof level !== "number" || level <= 0) return "—";
    const value = Math.round(20 * Math.log10(level));
    return `${value < 0 ? "−" : ""}${Math.abs(value)} dB`;
  };
  const keying = (config) => {
    const ptt = config.ptt ?? {};
    if (ptt.kind === "host") return "the external program";
    if (ptt.kind === "cat") return `CAT on ${ptt.port ?? "?"}`;
    if (ptt.kind === "serial") return `${ptt.line ?? "rts"} on ${ptt.port ?? "?"}`;
    if (ptt.kind === "rigctld" || ptt.kind === "flrig") return `${ptt.kind} at ${ptt.address ?? "?"}`;
    if (ptt.kind === "cm108") return "a CM108 pin";
    return "none";
  };
  const said = [];
  const level = [get(before, "audio.tx_level"), get(after, "audio.tx_level")];
  if (level[0] !== level[1]) said.push(`transmit level ${db(level[0])} → ${db(level[1])}`);
  if (changed.some((key) => key.startsWith("ptt."))) said.push(`radio control ${keying(before)} → ${keying(after)}`);
  for (const [key, name] of [
    ["radio.bandwidth", "bandwidth"],
    ["audio.input", "capture"],
    ["audio.output", "playback"],
    ["callsign", "callsign"],
    ["regulatory.profile", "rules"],
  ]) {
    const [was, now] = [get(before, key), get(after, key)];
    if (was !== now) said.push(`${name} ${was || "none"} → ${now || "none"}`);
  }
  return said.length ? `Changed: ${said.join("; ")}.` : "";
}

async function loadProfile(id) {
  const entry = profiles.list.find((p) => p.id === id);
  // the configuration as it stood, to say what the switch changed
  const before = liveConfig ? structuredClone(liveConfig) : null;
  try {
    const answer = await call("profile.load", { id });
    await afterProfileLoad(answer, `Switched to ${entry?.name ?? id}.`, before);
  } catch (error) {
    noteProfile(`${entry?.name ?? id} was not loaded: ${error.message} Nothing was changed.`, "error");
    log(error.message, true);
    renderProfiles();
  }
}

/// A switch, a new profile or an import with unsaved changes on the current one asks
/// first: the changes are in the modem and would stay there, but the profile they
/// belong to would not have them.
function withProfileSaved(what, go) {
  $("profile-more").open = false;
  if (profiles.dirty !== true || !profiles.active) {
    go();
    return;
  }
  profileAfterPrompt = go;
  $("profile-prompt-text").textContent = `${profiles.name} has changes that are not saved to it. Save them before ${what}?`;
  $("profile-prompt").hidden = false;
  $("profile-prompt-save").focus();
}

async function answerProfilePrompt(choice) {
  $("profile-prompt").hidden = true;
  const go = profileAfterPrompt;
  profileAfterPrompt = null;
  if (choice === "cancel" || !go) {
    renderProfiles();
    return;
  }
  if (choice === "save") {
    try {
      applyProfiles(await call("profile.save", {}));
    } catch (error) {
      noteProfile(error.message, "error");
      renderProfiles();
      return;
    }
  }
  go();
}

/// The profile bar's Save. A profile holds what the modem runs, so Setup's changes not yet
/// saved go to the modem first: pressed with two of them pending, this Save used to write the
/// running settings to the profile and leave both changes where they were — "Saved to
/// Default", and the save bar still saying they were not (KK4ODA's laptop, 2026-10-25).
async function saveProfile() {
  let setupAnswer = null;
  if (unsavedSettings().length > 0) {
    setupAnswer = await saveSetupChanges();
    if (!setupAnswer) {
      noteProfile("Setup's changes could not be saved, so the profile was not: see the note by Save.", "error");
      return;
    }
  }
  try {
    const answer = await call("profile.save", {});
    applyProfiles(answer);
    const name = answer.saved?.name ?? profiles.name;
    noteProfile(
      setupAnswer
        ? `Setup's changes saved, and the settings saved to ${name} at ${new Date().toLocaleTimeString()}.`
        : `Saved to ${name} at ${new Date().toLocaleTimeString()}.`,
    );
    log(`profile ${answer.saved?.name ?? ""} saved`);
  } catch (error) {
    noteProfile(error.message, "error");
    log(error.message, true);
  }
  // a change the modem takes on only when it starts again restarts it once the profile has it
  if (setupAnswer) await finishSetupSave(setupAnswer);
}

async function exportProfile() {
  $("profile-more").open = false;
  try {
    const answer = await call("profile.export", profiles.active ? { id: profiles.active } : {});
    const blob = new Blob([answer.text], { type: "application/json" });
    const url = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = url;
    link.download = answer.filename;
    document.body.append(link);
    link.click();
    link.remove();
    setTimeout(() => URL.revokeObjectURL(url), 10000);
    noteProfile(
      `${answer.filename} is being saved by the browser${answer.path ? `; the modem's own copy is ${answer.path}` : ""}.`,
    );
  } catch (error) {
    noteProfile(error.message, "error");
    log(error.message, true);
  }
}

async function importProfileFile(file) {
  let text;
  try {
    text = await file.text();
  } catch (error) {
    noteProfile(`${file.name} could not be read: ${error.message}`, "error");
    return;
  }
  let answer;
  try {
    answer = await call("profile.import", { text });
  } catch (error) {
    if (!/already exists/.test(error.message)) {
      noteProfile(`${file.name}: ${error.message}`, "error");
      log(error.message, true);
      return;
    }
    if (!window.confirm(`${error.message} Replace it with the file's?`)) return;
    try {
      answer = await call("profile.import", { text, replace: true });
    } catch (again) {
      noteProfile(`${file.name}: ${again.message}`, "error");
      return;
    }
  }
  applyProfiles(answer);
  const name = answer.imported?.name ?? file.name;
  const report = answer.report ?? {};
  const remarks = [];
  if ((report.unknown ?? []).length) remarks.push(`settings this version does not have: ${report.unknown.join(", ")}`);
  if ((report.invalid ?? []).length) remarks.push(`values that will be kept at the default: ${report.invalid.map((r) => r.key).join(", ")}`);
  if ((report.missing_hardware ?? []).length) remarks.push(`devices not on this computer: ${describeMissing(report.missing_hardware)}`);
  const written = answer.aether_version ? ` (written by Aether HF ${answer.aether_version})` : "";
  noteProfile(`Imported ${name}${written}.${remarks.length ? ` ${remarks.join("; ")}.` : ""}`, remarks.length ? "warn" : undefined);
  log(`profile ${name} imported`);
  if (window.confirm(`Load ${name} now?${remarks.length ? `\n\n${remarks.join(".\n")}.` : ""}`)) {
    withProfileSaved("switching", () => loadProfile(answer.imported.id));
  }
}

/// The devices the configuration names that this machine does not list: shown in the
/// device lists as what they are, and said under them, so a profile from another
/// computer — or a radio that is unplugged — is never mistaken for "system default".
function noteMissingDevices() {
  const missing = [];
  const check = (select, name, key, word) => {
    if (!name) return;
    if ([...select.options].some((o) => o.value === name)) return;
    const option = document.createElement("option");
    option.value = name;
    option.textContent = `${name} — not on this computer`;
    option.dataset.missing = "true";
    select.append(option);
    select.value = name;
    const hint = profileMissing.find((m) => m.key === key);
    missing.push({ key, name, suggestion: hint?.suggestion, word });
  };
  const ptt = liveConfig?.ptt ?? {};
  check($("dev-in"), liveConfig?.audio?.input, "audio.input");
  check($("dev-out"), liveConfig?.audio?.output, "audio.output");
  if (ptt.kind === "serial" || ptt.kind === "cat") check($("dev-ptt"), ptt.port, "ptt.port");
  if (ptt.kind === "cm108" && ptt.device) {
    const listed = [...$("dev-ptt").options].some((o) => o.value === `gpio:${ptt.device}`);
    if (!listed) missing.push({ key: "ptt.device", name: ptt.device });
  }
  const note = $("hardware-note");
  note.hidden = missing.length === 0;
  note.textContent = missing.length
    ? `Not on this computer: ${describeMissing(missing)}. The modem cannot use it; choose a device that is here and save.`
    : "";
}

// ── the setup wizard ────────────────────────────────────────────────

// Known radio interfaces, by the device names they present. A profile only pre-fills the
// form; nothing here is authoritative, and every entry can be changed afterwards.
const PROFILES = [
  {
    id: "digirig",
    name: "Digirig",
    match: /USB PnP Sound Device|Digirig/i,
    ptt: "serial",
    line: "rts",
    note: "Digirig keys on RTS of its own serial port.",
  },
  {
    id: "icom-usb",
    name: "Icom with USB audio (IC-7300, IC-7610, IC-9700, IC-705)",
    match: /USB Audio CODEC/i,
    ptt: "serial",
    // CAT rather than RTS: the one USB serial port carries CI-V, so keying by command costs
    // nothing and reads the dial, which the rules need — RTS keying left an IC-7300 keying
    // well with no dial at all (ND1J, 2026-09-25)
    line: "cat",
    // 19200, CI-V's own rate: what Icom operators already use, and what the REMOTE jack runs at
    cat: { protocol: "icom", baud: 19200, civ: "94" },
    note: "Icom's USB port carries audio and CI-V: Aether keys by CAT command and reads the dial. In the rig's menu (MENU › SET › Connectors › CI-V) set CI-V USB Port to Unlink from [REMOTE] and CI-V USB Baud Rate to the rate here, 19200 — or put the rig's own rate here, such as 38400. The address is the rig's: IC-7300 94, IC-7610 98, IC-9700 A2, IC-705 A4.",
  },
  {
    id: "yaesu-usb",
    name: "Yaesu with USB audio (FT-991A, FTDX10, FT-710)",
    match: /USB AUDIO\s+CODEC/i,
    ptt: "serial",
    line: "rts",
    // the CP2105 bridge's two ports: the Enhanced one is CAT, the Standard one keys
    port: /Standard COM Port/i,
    note: "Yaesu's USB port is two serial ports: the Standard one keys on RTS (chosen here when it can be told apart; the rig's PTT select for the mode must be RTS), or pick the Enhanced one with 'CAT command' to key over CAT and record the frequency.",
  },
  {
    id: "cm108",
    name: "DRA, URI, RA-40 or another CM108",
    match: /C-Media|USB PnP Sound Device|USB Audio Device/i,
    ptt: "gpio",
    line: "rts",
    note: "The interface's codec carries the audio and keys the radio through its GPIO pin (3 on the DRA and URI boards), so there is no serial port to choose.",
  },
  {
    id: "signalink",
    name: "SignaLink USB",
    match: /USB Audio Device|SignaLink/i,
    ptt: "none",
    line: "rts",
    note: "SignaLink keys itself from the audio (VOX), so no keying line is needed.",
  },
  {
    id: "manual",
    name: "Manual",
    match: null,
    ptt: null,
    line: null,
    note: "The fields below are what the modem uses. Pick a preset above to have them filled in for a known interface — you can change any of them afterwards.",
  },
];

/// The Manual entry: shown whenever the fields below are not exactly what a known interface
/// would fill in.
const MANUAL = PROFILES.findIndex((p) => p.id === "manual");

let devicesSeen = { devices: [], serial_ports: [], gpio_interfaces: [] };

function fillProfiles() {
  const select = $("wz-profile");
  const before = select.value;
  select.replaceChildren();
  for (const [index, profile] of PROFILES.entries()) {
    const option = document.createElement("option");
    option.value = String(index);
    option.textContent = profile.name;
    select.append(option);
  }
  // A rebuild shows what was shown; it never fills anything in. It used to guess an
  // interface from the devices and apply it, which rewrote the keying under the operator:
  // an Icom's and a Yaesu's codecs are both "USB Audio CODEC", and a Yaesu keyed by CAT was
  // shown — and, on the next Save, set — as an Icom.
  showInterface(before === "" ? -1 : Number(before));
}

/// Whether the fields below are exactly what an interface would fill in: its devices, its
/// keying port's kind and line, and its CAT settings. Anything else is the operator's own
/// setup, which the list shows as Manual rather than as an interface it no longer is.
function interfaceMatches(profile) {
  if (!profile || profile.id === "manual") return false;
  const input = $("dev-in").value;
  if (profile.match && !(input && profile.match.test(input))) return false;
  const keying = $("dev-ptt").value;
  if (profile.ptt === "none") return keying === "";
  if (profile.ptt === "gpio") return keying.startsWith("gpio:");
  if (keying === "" || keying === "rigctld" || keying === "flrig" || keying.startsWith("gpio:")) return false;
  if (profile.line && $("ptt-line").value !== profile.line) return false;
  if (profile.cat) {
    if ($("ptt-protocol").value !== profile.cat.protocol) return false;
    if (Number($("ptt-baud").value) !== profile.cat.baud) return false;
    if (profile.cat.civ && $("ptt-civ").value.trim().toUpperCase() !== profile.cat.civ) return false;
  }
  return true;
}

/// What picking an interface fills in, or what this machine seems to have: the list's tooltip.
function interfaceNote(note) {
  const base =
    "Fill in the devices and radio control below for a known interface: picking one fills them in once, and you can change any of them afterwards";
  $("wz-profile").title = note ? `${note}. ${base}` : base;
}

/// Show `index` when the fields are still what it fills in, and Manual otherwise.
function showInterface(index) {
  const shown = index >= 0 && interfaceMatches(PROFILES[index]) ? index : MANUAL;
  $("wz-profile").value = String(shown);
  interfaceNote(PROFILES[shown]?.note ?? "");
  if (shown === MANUAL) noteDetectedInterface();
}

/// On Manual with no capture device chosen yet, say which known interfaces this machine
/// seems to have — a hint, never a choice made for the operator.
function noteDetectedInterface() {
  if ($("dev-in").value) return;
  const seen = PROFILES.filter(
    (p) => p.match && devicesSeen.devices.some((d) => p.match.test(d.name)),
  ).map((p) => p.name);
  if (seen.length === 0) return;
  interfaceNote(`This machine has a device that looks like ${seen.join(" or ")}: pick yours to fill the fields below in for it`);
}

/// A field below changed by hand: the list says Manual unless it is still what the chosen
/// interface fills in.
function interfaceEdited() {
  const index = Number($("wz-profile").value);
  if (!interfaceMatches(PROFILES[index])) showInterface(MANUAL);
}

function applyProfile() {
  const profile = PROFILES[Number($("wz-profile").value)] ?? PROFILES[MANUAL];
  interfaceNote(profile.note);
  if (!profile.match) return;
  const matching = devicesSeen.devices.filter((d) => profile.match.test(d.name));
  const input = matching.find((d) => d.input)?.name;
  const output = matching.find((d) => d.output)?.name;
  if (input) select($("dev-in"), input);
  if (output) select($("dev-out"), output);
  checkRates();
  if (profile.ptt === "none") {
    $("dev-ptt").value = "";
  } else if (profile.ptt === "gpio") {
    const first = devicesSeen.gpio_interfaces[0];
    if (first) $("dev-ptt").value = `gpio:${first.path}`;
  } else if (profile.port && $("dev-ptt").value === "") {
    // the profile knows which of the interface's ports keys, by what the driver calls it
    const keying = devicesSeen.serial_ports.find((p) => profile.port.test(p.description));
    if (keying) $("dev-ptt").value = keying.name;
  } else if ($("dev-ptt").value === "" && devicesSeen.serial_ports.length === 1) {
    // one serial port on the machine: almost certainly the interface's
    $("dev-ptt").value = devicesSeen.serial_ports[0].name;
  }
  // how the port keys, as the interface is known to key: the operator picked this profile
  if (profile.ptt === "serial" && profile.line) select($("ptt-line"), profile.line);
  if (profile.cat) {
    select($("ptt-protocol"), profile.cat.protocol);
    $("ptt-baud").value = String(profile.cat.baud);
    if (profile.cat.civ) $("ptt-civ").value = profile.cat.civ;
  }
  showKeyingFields();
  writeConfig();
}

function updateMeter(reading) {
  const meter = $("wz-meter");
  const fill = $("wz-meter-fill");
  const peak = $("wz-meter-peak");
  const percent = (db) => Math.max(0, Math.min(100, ((db + 60) / 60) * 100));
  if (!reading || reading.settled !== true) {
    fill.style.width = "0%";
    peak.style.left = "0%";
    meter.dataset.state = "quiet";
    meter.setAttribute("aria-valuenow", "-60");
    $("wz-level-reading").textContent = "Still listening.";
    return;
  }
  fill.style.width = `${percent(reading.rms_dbfs)}%`;
  peak.style.left = `${percent(reading.peak_dbfs)}%`;
  meter.setAttribute("aria-valuenow", reading.rms_dbfs.toFixed(0));
  const advice = reading.advice ?? "";
  meter.dataset.state = advice.startsWith("Clipping")
    ? "hot"
    : advice.startsWith("Almost")
      ? "warm"
      : advice.startsWith("Very quiet")
        ? "quiet"
        : "good";
  $("wz-level-reading").textContent =
    `${reading.rms_dbfs.toFixed(0)} dBFS RMS, peak ${reading.peak_dbfs.toFixed(0)} — ${advice}`;
  markStep(3, advice === "Good.");
}

function markStep(number, done) {
  const step = document.querySelector(`.step[data-step="${number}"]`);
  if (step) step.dataset.done = String(done);
  const link = document.querySelector(`.step-link[data-step="${number}"]`);
  if (link) link.dataset.done = String(done);
}

function wireStepper() {
  for (const link of document.querySelectorAll(".step-link")) {
    link.addEventListener("click", () => {
      const step = document.querySelector(`.step[data-step="${link.dataset.step}"]`);
      step?.scrollIntoView({ behavior: "smooth", block: "start" });
    });
  }
}

function numberWithin(id, low, high) {
  const value = numberIn(id);
  return $(id).value.trim() !== "" && value !== null && value >= low && value <= high;
}

// Steps 4 and 5 hold defaults that are already in order, so their marks say "nothing
// here is wrong" rather than "you did this": a busy threshold, a key limit and a Morse
// schedule that parse, a host port a program can reach.
function checkModemSettings() {
  const morse = !$("radio-cwid").checked || $("radio-identify-by").value !== "morse"
    || numberWithin("radio-cwid-wpm", 5, 40);
  const ok = numberWithin("radio-busy-db", 0, 60) && numberWithin("radio-max-key", 1, 600)
    && numberWithin("radio-answer-gap", 0, 2000) && numberWithin("radio-turnaround", 0, 1500)
    && morse;
  markStep(4, ok);
  return ok;
}

/// The external programs port and its data port (the next number up) keep off the control port,
/// which this panel and RadioPost use: on its number the modem would not start. The modem
/// refuses such a save too; this marks the step before it is tried.
function hostPortClear() {
  if (!$("host-enabled").checked) return true;
  const control = portOf(liveConfig?.control?.bind) ?? 8515;
  const host = Number($("host-port").value);
  return host !== control && host + 1 !== control;
}

function checkAppSettings() {
  const ok = numberWithin("host-port", 1024, 65535) && hostPortClear()
    && Boolean($("update-channel").value) && kissFormOk();
  showKissExposed();
  markStep(5, ok);
  return ok;
}

// ── the KISS port (ADR-0019) ────────────────────────────────────────
//
// APRS and packet programs connect to it as they would to VARA HF's; what it says here is
// the daemon's `status.kiss` (listening, the programs connected, their frames) and the form
// that sets `[kiss]`. A port that anyone on the network could reach is said out loud: it
// makes the station transmit and asks no password.

let kissExposedRunning = false;
let kissClientsShown = "";
// the configured rung, held until the mode table arrives with the option for it
let kissRungWanted = "1";

/// The host part of `host:port`, an IPv6 host's brackets taken off.
function hostOf(address) {
  const text = String(address ?? "");
  const cut = text.lastIndexOf(":");
  const host = cut >= 0 ? text.slice(0, cut) : text;
  return host.startsWith("[") && host.endsWith("]") ? host.slice(1, -1) : host;
}

/// `host:port` as the daemon parses it: an IPv6 host goes in brackets.
function joinAddress(host, port) {
  return host.includes(":") ? `[${host}]:${port}` : `${host}:${port}`;
}

/// Whether an address lets only this computer in.
function loopbackHost(host) {
  const h = String(host ?? "").trim().toLowerCase();
  return h === "localhost" || h === "::1" || h.startsWith("127.");
}

/// The KISS rung list: the running ladder, with the two rungs every station hears marked.
function fillKissRungs() {
  const choice = $("kiss-rung");
  if (choice.options.length === modeTable.length && modeTable.length > 0) return;
  const before = choice.options.length > 1 ? choice.value : kissRungWanted;
  choice.replaceChildren();
  for (const mode of modeTable) {
    const option = document.createElement("option");
    option.value = String(mode.index);
    // the tone floor's first two rungs are the same frames in both bandwidths (ADR-0013)
    option.textContent = `${mode.index} — ${mode.name}`;
    option.title = mode.index < 2 ? "Heard by stations at 500 and 2300 Hz" : "Heard only by stations of this bandwidth";
    choice.append(option);
  }
  select(choice, before);
}

function kissFormOk() {
  if (!$("kiss-enabled").checked) return true;
  if ($("kiss-host").value.trim() === "" || !numberWithin("kiss-port", 1024, 65535)) return false;
  // the external programs' interface holds its port and the next one up
  const port = Number($("kiss-port").value);
  const host = Number($("host-port").value);
  return !($("host-enabled").checked && (port === host || port === host + 1));
}

function showKissExposed() {
  const typed = $("kiss-enabled").checked && !loopbackHost($("kiss-host").value);
  $("kiss-exposed").hidden = !(typed || kissExposedRunning);
}

// When each program last listened for calls, by its connection: the chip holds "listening"
// this long after LISTEN goes off, so a scanning program's gaps do not make it blink.
const listenedAt = new Map();
const LISTEN_HOLD_MS = 10_000;

// The host adapter's last warning, from the `log` event named `host`: said in the programs
// chip's tooltip for `HOST_WARNING_MS`. A program's CQ the station refused reaches the program
// only as WRONG, and VarAC's operator had seen nothing of why (KK4ODA-1, 2026-11-19).
let hostWarning = null;
const HOST_WARNING_MS = 10 * 60_000;

function applyKiss(kiss, host, datagrams) {
  const k = kiss ?? { enabled: false, listening: false, clients: [] };
  const clients = k.clients ?? [];
  const count = clients.length;
  const programs = `${count} program${count === 1 ? "" : "s"}`;
  let state;
  if (!k.enabled) state = "off";
  else if (!k.listening) state = `not listening: ${k.error ?? "starting"}`;
  else state = count === 0 ? `listening on ${k.address}` : `${programs} connected on ${k.address}`;
  if (k.listening && k.paused) state += ` · holding frames: ${k.paused}`;
  const line = $("kiss-state");
  line.textContent = state;
  line.dataset.state = k.enabled && !k.listening ? "error" : k.listening && k.paused ? "warn" : "ok";
  $("btn-kiss-disconnect").disabled = count === 0;
  renderKissClients(clients);
  kissExposedRunning = k.listening === true && k.exposed === true;
  showKissExposed();

  $("d-kiss").textContent = !k.enabled
    ? "off"
    : !k.listening
      ? "not listening"
      : count > 0
        ? `${programs}`
        : "listening";
  const waiting = datagrams?.queued ?? 0;
  $("d-kiss-sub").textContent = k.enabled
    ? `${k.frames_in ?? 0} in · ${k.frames_out ?? 0} out · ${waiting} waiting`
    : "turn on KISS programs in Setup";

  // the header: which programs are using this station now (ADR-0106), each a green check and
  // its name, and which of them listen for calls. A program that only calls out (the RadioPost
  // client) is named alone: a mark of what it is not doing read as a fault. A program that
  // scans (RMS Trimode turns LISTEN off for half a second every few seconds) stays "listening"
  // through its gaps. A program that said who it is and holds no callsign (ADR-0114: the
  // RadioPost app between calls) is named too; one that does both is named once.
  const claims = lastStatus?.claims ?? [];
  const named = lastStatus?.programs ?? [];
  const using = new Map();
  const said = [];
  const now = Date.now();
  for (const claim of claims) {
    if (claim.listening) listenedAt.set(claim.id, now);
    const listening = now - (listenedAt.get(claim.id) ?? -Infinity) < LISTEN_HOLD_MS;
    const name = programName(claim);
    const shown = chipName(name);
    using.set(shown, (using.get(shown) ?? false) || listening);
    const calls = (claim.callsigns ?? []).join(", ") || "no callsign";
    said.push(listening
      ? `${name} answers calls to ${calls}`
      : `${name} uses ${calls} and is not listening for calls: it can call out, and calls to ${calls} are not answered until it listens`);
  }
  for (const id of listenedAt.keys()) {
    if (!claims.some((c) => c.id === id)) listenedAt.delete(id);
  }
  for (const program of named) {
    if (claims.some((c) => c.id === program.id)) continue;
    const shown = chipName(program.app);
    if (!using.has(shown)) using.set(shown, false);
    said.push(`${program.app} is using the station and answers for no callsign of its own now`);
  }
  // an external program from before its claim reaches the status
  if (host?.connected && !claims.some((c) => c.kind === "host")) using.set("external program", false);
  if (count > 0) using.set(`${count} KISS`, false);
  // the station's own callsign unanswered with no program holding a callsign: under automatic
  // control only a program answers calls (ADR-0107). A program that holds one speaks for the
  // station (ADR-0108): its own callsigns resting then is no news, and Setup shows whose they
  // are. With a program there that holds none, it is said in the tooltip only: the program is
  // what the operator is looking for
  const first = (lastStatus?.own_callsigns ?? [])[0];
  const unanswered = first && lastStatus?.answering === false && lastStatus?.not_answering
    && claims.length === 0 && !host?.connected;
  if (unanswered) said.push(`Calls to ${first} are not answered: ${lastStatus.not_answering}`);
  if (hostWarning && now - hostWarning.at < HOST_WARNING_MS) {
    said.push(`Host port, ${clock(hostWarning.at)}: ${hostWarning.text.replace(/\.$/, "")}`);
  }

  const chip = $("apps-chip");
  const parts = [...using].map(([name, listening]) => {
    const part = document.createElement("span");
    part.className = "app-on";
    part.textContent = `✓ ${listening ? `${name} · listening` : name}`;
    return part;
  });
  if (unanswered && parts.length === 0) {
    const part = document.createElement("span");
    part.textContent = `calls to ${first} not answered`;
    parts.push(part);
  }
  chip.hidden = parts.length === 0;
  const separator = () => Object.assign(document.createElement("span"), { textContent: " · " });
  chip.replaceChildren(chipText(...parts.flatMap((part, i) => (i ? [separator(), part] : [part]))));
  const who = clients.map((c) => `${c.app} (${c.peer})`);
  chip.title = [
    ...counted(said),
    who.length ? `KISS: ${who.join(", ")}` : "",
  ].filter(Boolean).join(". ") || "Programs using this station now";
}

// The same sentence once, with how many connections said it: a program can hold more than one
// connection (the RadioPost client open twice), and its sentence repeated read as a fault.
function counted(sentences) {
  const times = new Map();
  for (const s of sentences) times.set(s, (times.get(s) ?? 0) + 1);
  return [...times].map(([s, n]) => (n > 1 ? `${s} (${n} connections)` : s));
}

// A header chip's words, in the one span that shortens with an ellipsis when the header is
// short of room: the chip's tooltip says the whole of it.
function chipText(...parts) {
  const text = document.createElement("span");
  text.className = "chip-text";
  text.append(...parts);
  return text;
}

// A program's name for the header chip: the name it gave, without the version at its end
// ("RadioPost client 0.2.1" → "RadioPost client"); the tooltip keeps the whole of it.
function chipName(name) {
  return name.replace(/\s+v?\d+(?:\.\d+)+(?:[-+][0-9A-Za-z.-]+)?$/, "") || name;
}

/// Who moved the bandwidth, as the header and Setup say it: an external program is "external
/// program" (the daemon names it "the host program"), anything else its name without a version.
function movedBy(bandwidth) {
  const by = bandwidth?.by;
  return !by || by === "the host program" ? "external program" : chipName(by);
}

// The bandwidth the station runs, in the header, when it is not its own (ADR-0026): a program
// asked for it (an external program's BW command, RadioPost listening or calling), or a call in
// the narrower one moved it.
function renderBandwidth(bandwidth) {
  const chip = $("bw-chip");
  if (bandwidth && bandwidth.bandwidth_hz !== stationBandwidthHz) {
    stationBandwidthHz = bandwidth.bandwidth_hz;
    renderHeard();
  }
  renderMismatch(bandwidth?.mismatch);
  if (!bandwidth || bandwidth.why === "configured" || bandwidth.bandwidth_hz === bandwidth.home_hz) {
    chip.hidden = true;
    applyBandwidthInUse(bandwidth);
    return;
  }
  chip.hidden = false;
  const hz = bandwidth.bandwidth_hz;
  if (bandwidth.why === "call") {
    chip.replaceChildren(chipText(`${hz} Hz · ${bandwidth.caller ?? "a call"}`));
    chip.title = `${bandwidth.caller ?? "A station"} called in ${hz} Hz, and the station answered in it; it goes back to its own ${bandwidth.home_hz} Hz after the session`;
  } else if (bandwidth.why === "calling") {
    chip.replaceChildren(chipText(`${hz} Hz · calling ${bandwidth.callee ?? "a station"}`));
    chip.title = `${bandwidth.callee ?? "The station called"} was last heard running ${hz} Hz, so the call went out in it; the station goes back to its own ${bandwidth.home_hz} Hz after the session`;
  } else if (bandwidth.why === "listening") {
    const by = bandwidth.by ? chipName(bandwidth.by) : "A program";
    chip.replaceChildren(chipText(`${hz} Hz · listening`));
    chip.title = `${by} listens in ${hz} Hz, which answers calls in 500 and 2300 Hz alike; the station goes back to its own ${bandwidth.home_hz} Hz when it stops listening`;
  } else {
    // short enough to fit the header beside the apps chip, which says "external program"
    const by = movedBy(bandwidth);
    chip.replaceChildren(chipText(`${hz} Hz · ${by === "external program" ? "external" : by}`));
    chip.title = `${by[0].toUpperCase()}${by.slice(1)} asked for ${hz} Hz; the station goes back to its own ${bandwidth.home_hz} Hz when the program goes`;
  }
  applyBandwidthInUse(bandwidth);
}

// A call or probe to this station in a bandwidth whose calls it does not answer (ADR-0035):
// KK4ODA-1 at 500 Hz and WC4Y at 2300 Hz ignored each other for five hours with only a log
// line to say why. The daemon's sentence names the station, both bandwidths and the fix; a
// dismissed warning stays hidden until a newer one.
const MISMATCH_DISMISSED_KEY = "aether.mismatchDismissed";

function mismatchDismissedAt() {
  try {
    return Number(localStorage.getItem(MISMATCH_DISMISSED_KEY)) || 0;
  } catch {
    return 0;
  }
}

function renderMismatch(mismatch) {
  const banner = $("mismatch-banner");
  if (!mismatch || !mismatch.sentence || mismatch.at_ms <= mismatchDismissedAt()) {
    banner.hidden = true;
    return;
  }
  $("mismatch-banner-text").textContent = mismatch.sentence;
  $("mismatch-banner-text").title = mismatch.sentence;
  banner.dataset.at = String(mismatch.at_ms);
  // a station on another link protocol (ADR-0041): the fix is an update, not the bandwidth
  const version = mismatch.what === "version";
  // a call to another SSID of this station's in its own bandwidth, or a suggestion after an
  // unanswered call (ADR-0057): the fix is a callsign, not the bandwidth
  const callsign = mismatch.what === "callsign";
  const suggest = mismatch.what === "suggest";
  // a call to a callsign a program answered for and no longer does (ADR-0108): the fix is the
  // program, never answering as its callsign from here
  const program = mismatch.what === "program";
  $("btn-mismatch-setup").hidden = version || callsign || suggest || program;
  // the update button only when this station's version is the older one
  $("btn-mismatch-update").hidden = !version || theirsOlder(mismatch) !== false;
  const called = mismatch.called ?? "";
  banner.dataset.called = called;
  const answer = $("btn-mismatch-answer");
  answer.hidden = !called || suggest || program || (lastStatus?.callsigns ?? []).includes(called);
  answer.textContent = `Answer as ${called} too`;
  const callIt = $("btn-mismatch-call");
  callIt.hidden = !suggest || !called;
  callIt.textContent = `Call ${called}`;
  banner.hidden = false;
}

// whether the other station's version is the older one: then it is the one to update
function theirsOlder(mismatch) {
  if (mismatch.theirs_protocol == null || mismatch.ours_protocol == null) return null;
  return mismatch.theirs_protocol < mismatch.ours_protocol;
}

// ── clipping (ADR-0132) ─────────────────────────────────────────────
//
// More than 0.1 % of the audio at full scale over ten seconds is said on every tab, Compact
// included, with the knob to turn; a dismissed warning comes back once the audio has stopped
// clipping and starts again.
const CLIP_DISMISSED_KEY = "aether.clipDismissed";
// what the last metrics said of clipping, for the Receive level line
let lastClipping = null;
// when storage is refused (a private window), dismissed for the page's life
let clipDismissedHere = false;

function readStored(key) {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function writeStored(key, value) {
  try {
    if (value === null) localStorage.removeItem(key);
    else localStorage.setItem(key, value);
  } catch {
    // remembered for this page only
  }
}

function applyClipping(c) {
  lastClipping = c;
  const banner = $("clip-banner");
  if (!c?.clips) {
    // the audio stopped clipping: the next time it clips is said again
    clipDismissedHere = false;
    writeStored(CLIP_DISMISSED_KEY, null);
    banner.hidden = true;
    return;
  }
  banner.hidden = clipDismissedHere || readStored(CLIP_DISMISSED_KEY) === "1";
}

function dismissClipping() {
  clipDismissedHere = true;
  writeStored(CLIP_DISMISSED_KEY, "1");
  $("clip-banner").hidden = true;
}

function wireClipping() {
  $("btn-clip-dismiss").addEventListener("click", dismissClipping);
}

// ── debug mode (ADR-0050) ───────────────────────────────────────────
//
// On by default during the field trials: the sessions a program runs go to the project
// with their audio. Nothing goes before the operator has chosen (§7): the daemon says it is
// still to ask (`status.debug.ask`), and this window asks over every tab until the answer
// (`debug.answer`) is kept beside the configuration — the daemon's, so a new browser or a
// reinstall does not ask again, and a station that had only the old one-line banner is asked
// once. The daemon's log lines (`debug`) say each upload as it goes.

// an answer has been taken, and the status that says so has not come yet: not asked again
let debugAnswered = false;

function renderDebug(debug) {
  const dialog = $("debug-dialog");
  if (!debug?.ask) debugAnswered = false;
  const ask = Boolean(debug?.on && debug?.ask) && !debugAnswered;
  if (!ask) {
    if (dialog.open) dialog.close();
    return;
  }
  const waiting = debug.waiting?.length ?? 0;
  const line = $("debug-dialog-waiting");
  line.hidden = waiting === 0;
  line.textContent = waiting === 1
    ? "1 session recorded since is waiting on this computer. It goes only if you keep debug mode on."
    : `${waiting} sessions recorded since are waiting on this computer. They go only if you keep debug mode on.`;
  if (!dialog.open) {
    $("debug-dialog-error").hidden = true;
    dialog.showModal();
    $("debug-dialog-keep").focus();
  }
}

async function answerDebug(send) {
  const buttons = [$("debug-dialog-keep"), $("debug-dialog-off")];
  for (const button of buttons) button.disabled = true;
  const error = $("debug-dialog-error");
  error.hidden = true;
  try {
    await call("debug.answer", { send });
    debugAnswered = true;
    // saved: the form and its baseline say so, so Setup shows nothing unsaved
    $("record-send").checked = send;
    if (liveConfig?.record) liveConfig.record.send_to_project = send;
    if (setupBaseline) setupBaseline["record.send_to_project"] = send;
    showUnsaved();
    log(
      send
        ? "debug mode kept on: the sessions programs run go to the Aether project"
        : "debug mode off: sessions are no longer sent to the Aether project",
      "info",
      "share",
    );
    $("debug-dialog").close();
  } catch (failed) {
    // left open: the answer is still to be given
    error.textContent = failed.message;
    error.title = failed.message;
    error.hidden = false;
  } finally {
    for (const button of buttons) button.disabled = false;
  }
}

function wireDebug() {
  $("debug-dialog-keep").addEventListener("click", () => answerDebug(true));
  $("debug-dialog-off").addEventListener("click", () => answerDebug(false));
  // a choice, not a window to wave away: Escape leaves it open (and a browser that closes it
  // anyway has it back with the next status)
  $("debug-dialog").addEventListener("cancel", (event) => event.preventDefault());
}

// ── VarAC in one step ───────────────────────────────────────────────
//
// Aether writes a VarAC profile beside the operator's own, VarAC_Aether.ini, that starts and
// reaches Aether as VarAC would VARA HF, and saves an Aether profile for VarAC, VarAC default.
// The modem finds VarAC and says what to offer (`varac.status`): set it up, or bring it up to
// date when a new version changes what it needs. Each offer is made until it is taken or
// dismissed; Setup step 5 does the same at any time.

let varac = null;
// the banner says what the last set-up did until it is closed
let varacDone = false;

const VARAC_OFFERS = {
  setup: "VarAC is on this computer. Set it up to run on Aether: a VarAC profile, VarAC_Aether, and an Aether profile, VarAC default.",
  update: "VarAC_Aether.ini needs updating for this version of Aether.",
  template: "The Aether profile VarAC default has new settings in this version.",
};

async function loadVarac(folder) {
  try {
    renderVarac(await call("varac.status", folder ? { folder } : {}));
  } catch {
    // a modem from before this method: nothing to offer
    renderVarac(null);
  }
}

function varacStateText(status) {
  if (!status.folder) return status.asked ? `no VarAC.ini in ${status.asked}` : "VarAC not found";
  if (!status.app) return "Aether's application not found";
  if (!status.profile?.exists) return "not set up";
  const stale = (status.profile.differences ?? []).length;
  if (stale) return `VarAC_Aether.ini: ${stale} setting${stale === 1 ? "" : "s"} out of date`;
  if (!status.aether_profile?.id) return "VarAC_Aether.ini ready, no VarAC default profile";
  if (status.offer === "template") return "VarAC default has new settings";
  return status.aether_profile.active ? "ready, VarAC default in use" : "ready";
}

function renderVarac(status) {
  varac = status;
  const shown = Boolean(status?.supported);
  $("varac-row").hidden = !shown;
  $("varac-state-row").hidden = !shown;
  if (!shown) {
    $("varac-banner").hidden = true;
    return;
  }
  const folder = $("varac-folder");
  if (document.activeElement !== folder) folder.value = status.folder ?? status.asked ?? "";
  const source = $("varac-source");
  const chosen = source.value;
  source.replaceChildren();
  for (const name of status.sources ?? []) {
    const option = document.createElement("option");
    option.value = name;
    option.textContent = name;
    source.append(option);
  }
  if ([...source.options].some((option) => option.value === chosen)) source.value = chosen;
  // the copy is made from it once; afterwards only the modem's settings are kept up to date
  source.disabled = Boolean(status.profile?.exists) || !source.options.length;
  const setup = $("btn-varac-setup");
  setup.disabled = !status.folder || !status.app;
  setup.textContent = status.profile?.exists ? "Update" : "Set up";
  const state = $("varac-state");
  state.textContent = varacStateText(status);
  state.dataset.state = status.offer === "update" || status.offer === "template" ? "warn" : "";
  const switchable = Boolean(status.aether_profile?.id) && !status.aether_profile.active;
  $("btn-varac-switch").hidden = !switchable;
  if (varacDone) {
    $("btn-varac-banner-switch").hidden = !switchable;
    return;
  }
  $("varac-banner").hidden = !status.show_offer;
  $("varac-banner-text").textContent = VARAC_OFFERS[status.offer] ?? "";
  $("btn-varac-banner-go").hidden = false;
  $("btn-varac-banner-go").textContent = status.offer === "setup" ? "Set up" : "Update";
  $("btn-varac-banner-switch").hidden = true;
  $("btn-varac-banner-later").title = "Dismiss: do not offer this again; Setup step 5 still does it";
}

async function setUpVarac() {
  const params = {};
  const folder = $("varac-folder").value.trim();
  if (folder) params.folder = folder;
  if (!$("varac-source").disabled && $("varac-source").value) params.source = $("varac-source").value;
  const buttons = [$("btn-varac-setup"), $("btn-varac-banner-go")];
  for (const button of buttons) button.disabled = true;
  try {
    const answer = await call("varac.setup", params);
    applyProfiles(answer);
    const written = answer.written ?? {};
    const ini = written.created ? "made" : written.changed?.length ? "updated" : "up to date";
    const profile = answer.aether_profile?.created ? "made" : "updated";
    varacDone = true;
    $("varac-banner-text").textContent = `VarAC_Aether.ini ${ini}, Aether profile VarAC default ${profile}. In VarAC: Switch profile, VarAC_Aether.`;
    $("btn-varac-banner-go").hidden = true;
    $("btn-varac-banner-later").title = "Dismiss: close this note";
    $("varac-banner").hidden = false;
    renderVarac(answer.varac);
  } catch (error) {
    $("varac-state").textContent = error.message;
    $("varac-state").dataset.state = "error";
    log(`VarAC was not set up: ${error.message}`, true, "varac");
  } finally {
    for (const button of buttons) button.disabled = false;
    if (varac) $("btn-varac-setup").disabled = !varac.folder || !varac.app;
  }
}

function switchToVaracDefault() {
  const id = varac?.aether_profile?.id;
  if (!id) return;
  withProfileSaved("switching to VarAC default", async () => {
    await loadProfile(id);
    loadVarac();
  });
}

async function closeVaracBanner() {
  $("varac-banner").hidden = true;
  if (varacDone) {
    varacDone = false;
    return;
  }
  try {
    renderVarac(await call("varac.dismiss"));
  } catch (error) {
    log(error.message, true);
  }
}

function wireVarac() {
  $("btn-varac-setup").addEventListener("click", setUpVarac);
  $("btn-varac-banner-go").addEventListener("click", setUpVarac);
  $("btn-varac-switch").addEventListener("click", switchToVaracDefault);
  $("btn-varac-banner-switch").addEventListener("click", switchToVaracDefault);
  $("btn-varac-banner-later").addEventListener("click", closeVaracBanner);
  $("varac-folder").addEventListener("change", () => loadVarac($("varac-folder").value.trim()));
}

// Winlink's programs found on this computer (`hostapps.find`, ADR-0133): every install of
// Winlink Express, RMS Trimode and RMS Packet, one row per setup — a Winlink Express callsign,
// a gateway — with the port it points at. A row's box says whether the setup is set up for
// Aether. Ticking it sets it up in one step after a window that says what will change: the
// program's settings written so it reaches Aether, its Aether profile made, the station
// switched to it. Unticking it goes back to VARA: the settings Aether wrote are put back
// (ADR-0133 §8). The modem finds off its loop: the first answer may be empty, and a
// `hostapps` event brings the result.

let hostapps = null;
// the keying chosen for a row not set up yet, by folder and setup
const hostappsKeying = new Map();
// a copy under way, and the setup to set up in it once it is found
let hostappsAfterCopy = null;
// what the window's buttons do, for the window open now
let hostappsDialogRun = null;

// who keys the radio, named for the program that would
const HOSTAPPS_KEYING = {
  program: (name) => [name, `${name} keys the radio on Aether's PTT ON and tunes it, as it did with VARA: nothing in its radio setup changes`],
  aether: (name) => ["Aether", `Aether keys the radio as ${name} did; ${name} gives up its keying, and its radio control when that is on the same port`],
};

// a profile's setting as the panel names it, with where it lives in Setup
function hostappsSetting(key, value, program) {
  const yes = value ? "on" : "off";
  if (key === "ptt.kind") {
    return value === "host"
      ? ["Keyed by", program, `Setup step 2: radio control External program. ${program} keys the radio on Aether's PTT ON`]
      : ["Keyed by Aether:", { cat: "CAT", serial: "serial line" }[value] ?? value, "Setup step 2: radio control"];
  }
  const named = {
    callsign: ["Callsign", value, "Setup step 1: the callsign the station answers to"],
    "host.enabled": ["External programs", yes, "Setup step 5: the VARA-compatible interface the program connects to"],
    "kiss.enabled": ["KISS programs", yes, "Setup step 5: the KISS port the program connects to"],
    "radio.bandwidth": ["Bandwidth", `${value} Hz`, "Setup step 4: 2300 Hz for VARA's 2300 and 2750"],
    "host.bind": ["External programs port", String(value).split(":").pop(), "Setup step 5: the port Aether listens on for the program, where the program points"],
    "ptt.port": ["Port", value, "Setup step 2: the radio's port"],
    "ptt.protocol": ["CAT", String(value).charAt(0).toUpperCase() + String(value).slice(1), "Setup step 2: the radio's command set"],
    "ptt.baud": ["Baud", String(value), "Setup step 2: the CAT port's speed, as the program had it"],
    "ptt.civ_address": ["CI-V", Number(value).toString(16).toUpperCase(), "Setup step 2: the Icom's CI-V address"],
    "ptt.line": ["Line", String(value).toUpperCase(), "Setup step 2: the serial line that keys the radio"],
    "regulatory.profile": ["Rules", value === "none" ? "None" : value, "Setup step 1: the rules check"],
    "regulatory.control": ["Control", String(value).charAt(0).toUpperCase() + String(value).slice(1), "Setup step 1: a gateway is under automatic control, so only its program answers calls"],
    "radio.wait_for_clear": ["Wait for clear", yes, "Setup step 4: nothing the station starts goes over another station"],
    "regulatory.sideband": ["Sideband", String(value).toUpperCase(), "Setup step 1: the dial is the program's channel less 1.5 kHz, on the upper sideband"],
  }[key];
  return named ?? [key, String(value), key];
}

function hostappsKey(folder, setup) {
  return `${folder}\u0000${setup}`;
}

// a folder as Windows compares one: in any case, either slash, no trailing slash
function samePath(a, b) {
  const key = (p) => String(p ?? "").replace(/\//g, "\\").toLowerCase().replace(/\\+$/, "");
  return key(a) === key(b);
}

async function findHostapps(params = {}) {
  $("hostapps-state").textContent = "looking…";
  $("hostapps-state").dataset.state = "";
  try {
    renderHostapps(await call("hostapps.find", params));
    return true;
  } catch (error) {
    if (error.code === "unknown_method") {
      // a modem from before the finder
      $("hostapps-group").hidden = true;
      return false;
    }
    $("hostapps-state").textContent = error.message;
    $("hostapps-state").dataset.state = "error";
    return false;
  }
}

// the plan a row will set up with: the keying chosen, else the default
function hostappsPlan(setup, keying) {
  const plans = setup.plans ?? [];
  return plans.find((plan) => plan.keying === keying) ?? plans[0] ?? null;
}

function hostappsTncText(setup) {
  const tnc = (setup.tncs ?? []).find((t) => t.kind === "vara_hf") ?? (setup.tncs ?? []).find((t) => t.kind === "kiss");
  if (!tnc) return ["none", "It points at no VARA HF or KISS TNC"];
  const where = tnc.serial ? tnc.serial : `${tnc.host}:${tnc.port}`;
  const said = {
    aether: [`${where} · Aether`, "It points at this Aether"],
    other_port: [where, "It points at this computer, on another port than Aether's"],
    other_host: [where, "It points at another computer"],
    serial: [where, "It points at a serial port"],
  }[tnc.pointing] ?? [where, "Where it points"];
  return said;
}

function hostappsNote(text, state = "") {
  const note = $("hostapps-note");
  note.textContent = text;
  note.title = text || "What the last setup did";
  note.dataset.state = state;
}

// the row of an install with nothing to set up (Winlink Express with no callsign yet, RMS
// Packet with no channel enabled): greyed, its notes saying why
function hostappsBareRow(install) {
  const why = (install.notes ?? []).join(". ") || "Nothing in it to set up";
  const tr = document.createElement("tr");
  const tickCell = document.createElement("td");
  const tick = document.createElement("input");
  tick.type = "checkbox";
  tick.disabled = true;
  tick.title = `Cannot be set up: ${why}`;
  tick.setAttribute("aria-label", `${install.name ?? install.program_name}: nothing to set up`);
  tickCell.append(tick);
  const cell = (text, title) => {
    const td = document.createElement("td");
    td.textContent = text;
    td.title = title;
    return td;
  };
  const folderCell = cell(install.folder, `${install.exe} — found by ${(install.found_by ?? []).join(", ")}`);
  folderCell.classList.add("path");
  tr.append(
    tickCell,
    cell(install.program_name, `${install.program_name}: ${why}`),
    cell("—", why),
    cell(install.version ?? "?", "The program's version"),
    cell(install.running ? "yes" : "no", install.running ? "Running now" : "Not running"),
    cell("—", why),
    cell("—", why),
    folderCell,
  );
  return tr;
}

function renderHostapps(answer) {
  hostapps = answer;
  const group = $("hostapps-group");
  group.hidden = !answer?.supported && !(answer?.installs ?? []).length;
  if (group.hidden) return;
  const installs = answer.installs ?? [];
  const state = $("hostapps-state");
  state.dataset.state = "";
  if (answer.finding && !answer.found) state.textContent = "looking…";
  else if (!installs.length) state.textContent = "none found";
  else {
    const programs = installs.length === 1 ? "1 install" : `${installs.length} installs`;
    state.textContent = `${programs}${answer.finding ? " · looking…" : ""}`;
  }
  const rows = $("hostapps-rows");
  rows.replaceChildren();
  const seen = new Set();
  for (const install of installs) {
    // an install with nothing to set up still has its row, saying why
    if (!(install.setups ?? []).length) {
      rows.append(hostappsBareRow(install));
      continue;
    }
    for (const setup of install.setups ?? []) {
      const key = hostappsKey(install.folder, setup.name);
      seen.add(key);
      const tr = document.createElement("tr");
      const tickCell = document.createElement("td");
      const tick = document.createElement("input");
      tick.type = "checkbox";
      const refused = (setup.plans ?? [])[0]?.refused;
      const done = setup.set_up;
      tick.disabled = Boolean(refused);
      tick.checked = Boolean(done);
      tick.title = refused
        ? `Cannot be set up: ${refused}`
        : done
          ? `Set up for Aether: profile ${done.profile}. Untick to go back to VARA`
          : `Tick to set up ${install.name} for Aether: a window says what will change first`;
      tick.setAttribute("aria-label", `${install.name} set up for Aether`);
      // the box shows what is so: it changes only once the setup, or going back, is done
      tick.addEventListener("click", (event) => {
        event.preventDefault();
        if (done) openHostappsRestore(install, setup);
        else openHostappsSetup(install, setup, hostappsKeying.get(key) ?? (setup.plans ?? [])[0]?.keying ?? null);
      });
      tickCell.append(tick);
      const cell = (text, title) => {
        const td = document.createElement("td");
        td.textContent = text;
        td.title = title;
        return td;
      };
      const [tncText, tncTitle] = hostappsTncText(setup);
      const tncCell = cell(tncText, tncTitle);
      tncCell.classList.add("mono");
      if (tncText.endsWith("Aether")) tncCell.dataset.state = "ok";
      const keyingCell = document.createElement("td");
      const keyings = (setup.plans ?? []).map((plan) => plan.keying).filter(Boolean);
      if (done) {
        const [text, title] = done.keying ? HOSTAPPS_KEYING[done.keying](install.program_name) : ["as it is", "Aether's keying was left as it is"];
        keyingCell.textContent = text;
        keyingCell.title = `${title}. To change who keys the radio, go back to VARA and set it up again`;
      } else if (keyings.length) {
        const select = document.createElement("select");
        select.className = "narrow";
        select.title = "Who keys the radio once it is set up";
        select.setAttribute("aria-label", `Keying for ${install.name}`);
        for (const keying of keyings) {
          const option = document.createElement("option");
          option.value = keying;
          [option.textContent, option.title] = HOSTAPPS_KEYING[keying]?.(install.program_name) ?? [keying, keying];
          select.append(option);
        }
        const chosen = hostappsKeying.get(key);
        if (chosen && keyings.includes(chosen)) select.value = chosen;
        select.addEventListener("change", () => hostappsKeying.set(key, select.value));
        keyingCell.append(select);
      } else {
        keyingCell.textContent = refused ? "—" : "as it is";
        keyingCell.title = refused ? refused : "The program keys by VOX or controls no radio: Aether's keying is left as it is";
      }
      const folderCell = cell(install.folder, `${install.exe} — found by ${(install.found_by ?? []).join(", ")}`);
      folderCell.classList.add("path");
      // one row an install: its callsigns share its TNC and radio, so one setup sets them all up
      const calls = setup.callsigns?.length ? setup.callsigns : [setup.name];
      const lastRun = setup.session ? `, last run as ${setup.session}` : "";
      const callTitle = calls.length > 1
        ? `In use: ${calls[0]}${lastRun}. Also set up for ${calls.slice(1).join(", ")}: every callsign of this install shares its TNC and radio. The profile starts as ${calls[0]}; once ${install.program_name} is attached, Aether answers to the callsign it names`
        : `${calls[0]}${lastRun}`;
      const callCell = cell(calls.join(", "), callTitle);
      callCell.classList.add("mono");
      // an install of several setups (RMS Packet's channels): each row names its own
      const several = (install.setups ?? []).length > 1;
      const program = several ? `${install.program_name} · ${setup.session ?? setup.name}` : install.program_name;
      tr.append(
        tickCell,
        cell(
          program,
          [refused ? `${program}: ${refused}` : program, ...(install.notes ?? [])].join(". "),
        ),
        callCell,
        cell(install.version ?? "?", "The program's version"),
        cell(install.running ? "yes" : "no", install.running ? "Running now: close it before you set it up or go back" : "Not running"),
        tncCell,
        keyingCell,
        folderCell,
      );
      rows.append(tr);
    }
  }
  for (const key of [...hostappsKeying.keys()]) if (!seen.has(key)) hostappsKeying.delete(key);
  $("hostapps-pane").hidden = !installs.length;
  afterHostappsCopy(answer);
}

// a copy asked for from the window: once it is copied and found, its setup is set up
function afterHostappsCopy(answer) {
  const copy = answer?.copy;
  const pending = hostappsAfterCopy;
  if (!pending || !copy || !samePath(copy.to, pending.to)) return;
  if (copy.state === "failed") {
    hostappsAfterCopy = null;
    hostappsNote(`not copied: ${copy.error}`, "error");
    log(`${pending.from} not copied: ${copy.error}`, true, "hostapps");
    return;
  }
  if (copy.state !== "done") return;
  const install = (answer.installs ?? []).find((i) => samePath(i.folder, copy.to));
  if (!install) return;
  hostappsAfterCopy = null;
  log(`${pending.from} copied to ${copy.to}: ${copy.files} files`, false, "hostapps");
  const go = () =>
    setupHostapp(install, pending.setup, pending.keying, pending.switchTo, true).catch((error) => {
      hostappsNote(`${install.name} in ${install.folder} not set up: ${error.message}`, "error");
    });
  if (pending.switchTo) withProfileSaved(`switching to the copy's profile`, go);
  else go();
}

// set a setup up: the program written, its profile made, and with `switchTo` the station
// switched to it. Throws what the modem refused.
async function setupHostapp(install, setupName, keying, switchTo, copied = false) {
  const before = liveConfig ? structuredClone(liveConfig) : null;
  hostappsNote(`setting up ${install.name}…`);
  let answer;
  try {
    answer = await call("hostapps.setup", { folder: install.folder, setup: setupName, keying, switch: switchTo });
  } catch (error) {
    hostappsNote("");
    log(`${install.name} in ${install.folder} not set up: ${error.message}`, true, "hostapps");
    throw error;
  }
  const done = answer.set_up;
  renderHostapps(answer.hostapps);
  log(`${install.name} in ${install.folder} set up for Aether: profile ${done.profile} ${done.created ? "made" : "brought up to date"}`, false, "hostapps");
  const wrote = done.pointed?.changes ?? [];
  if (wrote.length) {
    const kept = (done.pointed.written ?? []).map((w) => w.backup).join(", ");
    log(`${install.folder}: ${wrote.map((c) => `${c.key} ${c.to || "(empty)"}`).join(", ")} written; kept as it was in ${kept}`, false, "hostapps");
  }
  const byHand = (done.by_hand ?? []).map((a) => a.what);
  const parts = [`${install.name} set up${switchTo ? ", switched to it" : ""}`];
  if (copied) parts.push(`Start ${install.program_name} from ${install.folder}`);
  if (byHand.length) parts.push(`Still to do in ${install.program_name}: ${byHand.join("; ")}`);
  hostappsNote(parts.join(". "), byHand.length ? "warn" : "ok");
  if (switchTo) await afterProfileLoad(answer, `Switched to ${done.profile}.`, before);
  else applyProfiles(answer);
}

// a part of the window: a heading and what goes under it
function hostappsSection(heading, headingTitle, content, kind = "") {
  const section = document.createElement("section");
  section.className = "hostapps-section";
  if (kind) section.dataset.kind = kind;
  const h = document.createElement("h4");
  h.textContent = heading;
  h.title = headingTitle;
  section.append(h, content);
  return section;
}

// settings of a program's file, each as it is and as it will be
function hostappsChangeList(changes, empty) {
  const list = document.createElement("ul");
  list.className = "hostapps-changes";
  for (const change of changes) {
    const li = document.createElement("li");
    const key = document.createElement("span");
    key.className = "key";
    key.textContent = change.key;
    const from = document.createElement("span");
    from.className = "from";
    from.textContent = change.from || "(empty)";
    const to = document.createElement("span");
    to.className = "to";
    to.textContent = change.to || "(empty)";
    li.append(key, " ", from, " → ", to);
    li.title = `${change.file}, [${change.section}]: ${change.why}`;
    list.append(li);
  }
  if (!changes.length) {
    const li = document.createElement("li");
    li.className = "none";
    li.textContent = empty;
    list.append(li);
  }
  return list;
}

function hostappsChips(items) {
  const chips = document.createElement("div");
  chips.className = "hostapps-chips";
  for (const [text, title, kind] of items) {
    const chip = document.createElement("span");
    chip.className = "setting";
    if (kind) chip.dataset.kind = kind;
    chip.textContent = text;
    chip.title = title;
    chips.append(chip);
  }
  return chips;
}

function openHostappsDialog(view) {
  const dialog = $("hostapps-dialog");
  $("hostapps-dialog-title").textContent = view.title;
  const warning = $("hostapps-dialog-warning");
  warning.replaceChildren(
    ...view.warnings.map((text) => {
      const p = document.createElement("p");
      p.textContent = text;
      return p;
    }),
  );
  warning.hidden = !view.warnings.length;
  $("hostapps-dialog-body").replaceChildren(...view.body);
  const switchRow = $("hostapps-dialog-switch-row");
  switchRow.hidden = !view.switchText;
  switchRow.title = view.switchTitle ?? "";
  $("hostapps-dialog-switch").checked = true;
  $("hostapps-dialog-switch-text").textContent = view.switchText ?? "";
  const go = $("hostapps-dialog-go");
  go.textContent = view.go;
  go.title = view.goTitle;
  const copy = $("hostapps-dialog-copy");
  copy.hidden = !view.copyTo;
  copy.title = view.copyTitle ?? "";
  const copyNote = $("hostapps-dialog-copy-note");
  copyNote.hidden = !view.copyTo;
  copyNote.textContent = view.copyTo ? `A copy goes to ${view.copyTo}` : "";
  copyNote.title = view.copyTitle ?? "";
  $("hostapps-dialog-error").hidden = true;
  for (const button of [go, copy, $("hostapps-dialog-cancel")]) button.disabled = false;
  hostappsDialogRun = view.run;
  dialog.showModal();
  go.focus();
}

async function runHostappsDialog(choice) {
  const run = hostappsDialogRun;
  if (!run) return;
  const buttons = [$("hostapps-dialog-go"), $("hostapps-dialog-copy"), $("hostapps-dialog-cancel")];
  for (const button of buttons) button.disabled = true;
  const error = $("hostapps-dialog-error");
  error.hidden = true;
  try {
    await run(choice, $("hostapps-dialog-switch").checked);
    hostappsDialogRun = null;
    $("hostapps-dialog").close();
  } catch (failed) {
    // left open: close the program and press again, or Cancel
    error.textContent = failed.message;
    error.title = failed.message;
    error.hidden = false;
  } finally {
    for (const button of buttons) button.disabled = false;
  }
}

// the window before a setup: what changes in the program, what the profile holds, what is
// left by hand, and whether to switch to it now
function openHostappsSetup(install, setup, keying) {
  const plan = hostappsPlan(setup, keying);
  if (!plan || plan.refused) return;
  const name = install.program_name;
  const changes = plan.program_changes ?? [];
  const warnings = [];
  if (changes.length) {
    warnings.push(`This changes ${name}'s settings in ${install.folder}. The file as it is now is kept as ${changes[0].file}.aether.bak.`);
  }
  if (install.running) warnings.push(`${name} is running: close it before you press Set up.`);
  const profileItems = [];
  for (const [key, value] of Object.entries(plan.changes ?? {})) {
    const [label, shown, where] = hostappsSetting(key, value, name);
    profileItems.push([`${label} ${shown}`, where]);
  }
  // a note Aether carries out itself is in the list of what it writes already
  for (const note of plan.notes ?? []) if (!note.settable) profileItems.push([note.what, note.why, "note"]);
  const byHand = (plan.program_must ?? []).filter((a) => !a.settable).map((a) => [a.what, a.why, "by-hand"]);
  const body = [
    hostappsSection(
      `In ${name}`,
      `What Aether writes into ${name}'s settings, each as it is and as it will be. Hold the pointer on one to see why`,
      hostappsChangeList(changes, "Nothing to change: it reaches Aether as it is"),
    ),
    hostappsSection(
      `Aether profile ${plan.profile}`,
      "The Aether profile made, or brought up to date: the station's settings with these. Its sound card and levels stay as they are",
      hostappsChips(profileItems),
    ),
  ];
  if (byHand.length) {
    body.push(hostappsSection(`Still to do in ${name}`, `What you change in ${name} yourself: Aether cannot write it`, hostappsChips(byHand), "by-hand"));
  }
  const dial = plan.dial_hz ? (plan.dial_hz / 1e6).toFixed(4).replace(/0$/, "") : null;
  openHostappsDialog({
    title: `Set up ${install.name} for Aether`,
    warnings,
    body,
    switchText: dial ? `Switch to it now and set the dial to ${dial} MHz` : "Switch to it now",
    switchTitle: dial
      ? `Switch this station to ${plan.profile}. Aether reads no dial while ${name} keys the radio, so its rules check takes the dial as ${dial} MHz: ${name}'s channel less 1.5 kHz, on the upper sideband. The dial is set only by this switch: when you switch to the profile later, or move ${name} to another channel, set Dial is at on the Session tab`
      : `Switch this station to ${plan.profile}`,
    go: "Set up",
    goTitle: changes.length ? `Change ${name}'s settings and make the profile` : "Make the profile",
    copyTo: install.copy_to ?? null,
    copyTitle: install.copy_to
      ? `Copy ${install.folder} to ${install.copy_to} and set up the copy; this one stays as it is for VARA. The copy's mail is its own from then on. Start ${name} from ${install.copy_to} to use Aether`
      : "",
    run: async (choice, switchTo) => {
      if (choice === "copy") {
        const answer = await call("hostapps.copy", { folder: install.folder });
        hostappsAfterCopy = { from: install.folder, to: answer.to, setup: setup.name, keying: plan.keying, switchTo };
        hostappsNote(`copying ${install.folder} to ${answer.to}…`);
        log(`copying ${install.folder} to ${answer.to}`, false, "hostapps");
        renderHostapps(answer);
        return;
      }
      if (switchTo && profiles.dirty === true && profiles.active) {
        // the profile bar asks whether to save first, as any switch does
        withProfileSaved(`switching to ${plan.profile}`, () =>
          setupHostapp(install, setup.name, plan.keying, true).catch((error) => hostappsNote(error.message, "error")),
        );
        return;
      }
      await setupHostapp(install, setup.name, plan.keying, switchTo);
    },
  });
}

// the window before going back to VARA: what is put back, or why nothing is
function openHostappsRestore(install, setup) {
  const name = install.program_name;
  const done = setup.set_up;
  const others = (install.setups ?? []).filter((s) => s.set_up && s.name !== setup.name).map((s) => s.name);
  const back = install.going_back ?? {};
  const put = others.length ? [] : back.put_back ?? [];
  const warnings = [];
  const body = [];
  if (others.length) {
    body.push(
      hostappsSection(
        `In ${name}`,
        `${name}'s settings are shared by every setup of this install`,
        hostappsChangeList([], `Nothing changes: ${others.join(", ")} still uses Aether`),
      ),
    );
  } else {
    if (put.length) {
      warnings.push(`This changes ${name}'s settings in ${install.folder}. The file as it is now is kept as ${put[0].file}.aether-undo.bak.`);
    }
    if (install.running) warnings.push(`${name} is running: close it before you press Go back to VARA.`);
    body.push(
      hostappsSection(
        `In ${name}`,
        `The settings Aether wrote, put back as they were before. Hold the pointer on one to see why`,
        hostappsChangeList(put, "Nothing to put back: Aether changed nothing in it"),
      ),
    );
    const left = back.left ?? [];
    if (left.length) {
      body.push(
        hostappsSection(
          "Changed since, left as they are",
          `You changed these in ${name} after Aether set them up: they stay as you have them`,
          hostappsChips(left.map((c) => [`${c.key} ${c.from || "(empty)"}`, `${c.file}, [${c.section}]`, "note"])),
          "note",
        ),
      );
    }
  }
  body.push(
    hostappsChips([[`Aether profile ${done.profile} stays`, "The profile is kept: switch away from it, or delete it, in the Profile bar"]]),
  );
  openHostappsDialog({
    title: `Go back to VARA: ${install.name}`,
    warnings,
    body,
    go: "Go back to VARA",
    goTitle: put.length ? `Put ${name}'s settings back as they were` : `${install.name} is no longer set up for Aether`,
    run: async () => {
      const answer = await call("hostapps.restore", { folder: install.folder, setup: setup.name });
      renderHostapps(answer.hostapps);
      const keys = (answer.put_back ?? []).map((c) => `${c.key} ${c.to || "(taken out)"}`);
      log(
        `${install.name} in ${install.folder} back to VARA${keys.length ? `: ${keys.join(", ")} put back` : ""}`,
        false,
        "hostapps",
      );
      hostappsNote(`${install.name} back to VARA${keys.length ? `: ${keys.length} settings put back` : ""}. The Aether profile ${done.profile} stays`, "ok");
    },
  });
}

function wireHostapps() {
  $("btn-hostapps-find").addEventListener("click", () => findHostapps());
  $("btn-hostapps-add").addEventListener("click", async () => {
    const folder = $("hostapps-folder").value.trim();
    if (!folder) return;
    if (await findHostapps({ add: folder })) $("hostapps-folder").value = "";
  });
  $("hostapps-dialog-go").addEventListener("click", () => runHostappsDialog("go"));
  $("hostapps-dialog-copy").addEventListener("click", () => runHostappsDialog("copy"));
  $("hostapps-dialog-cancel").addEventListener("click", () => $("hostapps-dialog").close());
  $("hostapps-dialog").addEventListener("close", () => {
    hostappsDialogRun = null;
  });
}

function wireMismatch() {
  $("btn-mismatch-update").addEventListener("click", () => $("btn-check-updates")?.click());
  $("btn-mismatch-setup").addEventListener("click", () => {
    selectTab($("tab-setup"));
    document.querySelector('.step[data-step="4"]')?.scrollIntoView({ behavior: "smooth", block: "start" });
    $("radio-bandwidth").focus({ preventScroll: true });
  });
  $("btn-mismatch-dismiss").addEventListener("click", dismissMismatch);
  $("btn-audio-keep").addEventListener("click", keepMovedAudio);
  $("btn-audio-moved-dismiss").addEventListener("click", () => {
    audioMovedDismissed = $("btn-audio-keep").dataset.moved ?? null;
    $("audio-moved-banner").hidden = true;
  });
  $("btn-held-disconnect").addEventListener("click", () =>
    act(() => call("disconnect"), "closing the session the external program asked to end"),
  );
  $("btn-held-abort").addEventListener("click", () => act(() => call("abort"), "aborting the session"));
  $("btn-held-dismiss").addEventListener("click", dismissHeld);
  $("btn-mismatch-answer").addEventListener("click", async () => {
    const called = $("mismatch-banner").dataset.called;
    if (!called) return;
    // the station's own list: what programs claimed is theirs, not the station's (ADR-0106)
    const callsigns = [...(lastStatus?.own_callsigns ?? lastStatus?.callsigns ?? []), called];
    const ok = await act(
      () => call("callsigns.set", { callsigns }),
      `answering as ${callsigns.join(", ")} until the modem restarts`,
    );
    if (ok) dismissMismatch();
  });
  $("btn-mismatch-call").addEventListener("click", () => {
    const called = $("mismatch-banner").dataset.called;
    if (!called) return;
    $("remote").value = called;
    dismissMismatch();
    $("btn-connect").click();
  });
}

function dismissMismatch() {
  const banner = $("mismatch-banner");
  try {
    localStorage.setItem(MISMATCH_DISMISSED_KEY, banner.dataset.at ?? "0");
  } catch {
    // private window: dismissed for this page's life only
  }
  banner.hidden = true;
}

function renderKissClients(clients) {
  // rebuilt only when something changed, so a Disconnect button is not replaced under the
  // pointer between a press and its release
  const key = JSON.stringify(clients);
  if (key === kissClientsShown) return;
  kissClientsShown = key;
  const list = $("kiss-clients");
  list.hidden = clients.length === 0;
  list.replaceChildren(
    ...clients.map((c) => {
      const item = document.createElement("li");
      const since = c.since_ms
        ? new Date(c.since_ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })
        : "";
      const text = document.createElement("span");
      const dropped = c.dropped ? `, ${c.dropped} dropped` : "";
      text.textContent = `${c.app} · ${c.peer} · since ${since} · ${c.frames_in} in, ${c.frames_out} out${dropped}`;
      text.title =
        "What the program seems to be (a guess from what it sends), where it connected from, when, and its frames: sent to the air, handed to it, dropped";
      const button = document.createElement("button");
      button.className = "small ghost";
      button.textContent = "Disconnect";
      button.title = `Close this program's connection (${c.peer}); it may connect again`;
      button.addEventListener("click", () => kissDisconnect(c.id));
      item.append(text, button);
      return item;
    }),
  );
}

async function kissDisconnect(client) {
  try {
    const result = await call("kiss.disconnect", client == null ? {} : { client });
    const closed = result.disconnected ?? 0;
    log(`KISS: ${closed} connection${closed === 1 ? "" : "s"} closed`, false, "kiss");
  } catch (error) {
    log(`KISS: ${error.message}`, true, "kiss");
  }
  refreshStatus();
}

async function wizardSave() {
  const answer = await saveSetupChanges();
  if (answer) await finishSetupSave(answer);
}

/// Setup's form to the modem: the answer to `config.set`, or nothing when it was refused, the
/// reason on the save bar. Shared by Setup's *Save* and the profile bar's Save.
async function saveSetupChanges() {
  $("wz-save-note").textContent = "";
  const call_ = $("wz-call").value.trim().toUpperCase();
  if (!call_) {
    $("wz-save-note").textContent = "A callsign is required.";
    return null;
  }
  // the fields are what is saved: an interface fills them in when it is picked, and never
  // again — a VOX interface shown in the list used to save "no keying" over a CAT port set
  // below it
  try {
    return await call("config.set", formChanges());
  } catch (error) {
    $("wz-save-note").textContent = error.message;
    log(error.message, true);
    return null;
  }
}

/// What follows a save the modem took: the restart a setting needs, the note that says so,
/// and the form filled again from what the modem runs.
async function finishSetupSave(answer) {
  const profile = PROFILES[Number($("wz-profile").value)] ?? PROFILES[MANUAL];
  let note = `Saved. ${await applied(answer)}`;
  if (profile.ptt === "serial" && $("dev-ptt").value === "") {
    // the profile wants a keying line and none was chosen: the station is saved
    // receive-only, which is safe, but the operator should know why the radio
    // will not key
    note += " No keying port is chosen, so the radio will not key: pick the interface's serial port under Radio control below and save again.";
  }
  $("wz-save-note").textContent = note;
  markStep(6, true);
  log(`settings saved (${(answer.changed ?? []).join(", ")})`);
  loadConfig();
  refreshStatus();
}

// `said`, when given, is told the modem's refusal too (and "" on success): Compact's Tune, whose
// window has no Keying and drive box to show it.
async function transmitTest(method, seconds, label, said = null) {
  $("wz-tx-note").textContent = `${label}…`;
  try {
    await call(method, { duration_s: seconds });
    $("wz-tx-note").textContent = `${label} — watch the radio.`;
    said?.("");
    log(label);
    return true;
  } catch (error) {
    $("wz-tx-note").textContent = error.message;
    said?.(error.message);
    log(error.message, true);
    return false;
  }
}

// ── the transmit level ──────────────────────────────────────────────
//
// The slider is in decibels below full scale, because that is how drive is thought about;
// the file holds the amplitude, because that is what the modem multiplies by. The level is
// live in the modem and applied as audio leaves, so moving it during a tune tone moves the
// tone — the rig's ALC answers at once.

// the busy detector's threshold over the floor, from the configuration, for the chart's line
let busyThresholdDb = 6;

const TUNE_SECONDS = 10;
let tuneTimer = null;

// The exact level the slider was last set from, so a save that did not touch the slider
// sends the file's own number back rather than a rounded cousin of it.
let txLevelShown = { level: 0.25, db: -12 };

function txLevel() {
  const db = Number($("tx-level").value);
  if (db === txLevelShown.db) return txLevelShown.level;
  return Number(10 ** (db / 20).toFixed(4));
}

function showTxLevel(level) {
  const db = Math.max(-34, Math.min(0, Math.round(20 * Math.log10(Math.max(level, 1e-3)))));
  txLevelShown = { level, db };
  $("tx-level").value = String(db);
  $("tx-level-reading").textContent = `${db === 0 ? "" : "−"}${Math.abs(db)} dB`;
  // Setup shows it too: it is part of the profile, and a profile switch that changed it by
  // 16 dB went unnoticed on the air (ND1J, 2026-09-26)
  $("setup-tx-level").textContent = $("tx-level-reading").textContent;
  keyingSummary();
}

async function saveTxLevel() {
  try {
    await call("config.set", { "audio.tx_level": txLevel() });
    log(`transmit level ${$("tx-level-reading").textContent}`);
  } catch (error) {
    $("wz-tx-note").textContent = error.message;
    log(error.message, true);
  }
}

// The tone has two buttons and one path: the Session tab's Tuner tone and Compact's Tune (shown
// in Mini too, beside the display well), so a tone started in one view is stopped from the
// other.
function tuneButton(playing) {
  $("wz-tune").textContent = playing ? "Stop the tone" : "Tuner tone";
  $("btn-compact-tune").textContent = playing ? "Stop" : "Tune";
  for (const id of ["wz-tune", "btn-compact-tune"]) {
    $(id).setAttribute("aria-pressed", String(playing));
  }
  clearTimeout(tuneTimer);
  tuneTimer = playing ? setTimeout(() => tuneButton(false), TUNE_SECONDS * 1000 + 500) : null;
}

// Why Compact's Tune did not key, or its signal window did not open, in the display well in the
// state's place for a few seconds: a line of its own would move the readings and plots, and in
// Mini push them out of the window.
let wellSaidTimer = null;

function sayInWell(text) {
  const said = $("strip-said");
  clearTimeout(wellSaidTimer);
  said.textContent = text;
  said.title = text || "What the modem answered when it refused the tone, or why the signal window did not open";
  said.hidden = !text;
  $("strip").classList.toggle("saying", Boolean(text));
  if (text) wellSaidTimer = setTimeout(() => sayInWell(""), 8000);
}

// A drive check is real bursts, not a tone: measured at the sound card the waveform's peaks
// sit 5.8 dB (floor mode) to 7.0 dB (fastest) above a tone of the same average power, and it
// is peaks the rig's ALC answers to. Setting drive on the tone leaves the modem that far
// into limiting on traffic.
const DRIVE_BURSTS = 4;
// the daemon's own rhythm: six seconds of waveform, five of silence, so a hand on the drive
// control has time to read the meter, move, and see the next burst land
const DRIVE_BURST_S = 6;
const DRIVE_GAP_S = 5;
let driveTimer = null;

function driveButton(sending) {
  $("wz-drive").textContent = sending ? "Stop the bursts" : "Set drive";
  $("wz-drive").setAttribute("aria-pressed", String(sending));
  clearTimeout(driveTimer);
  // the whole check plus a little; the daemon stops on its own either way
  const total = DRIVE_BURSTS * DRIVE_BURST_S + (DRIVE_BURSTS - 1) * DRIVE_GAP_S + 4;
  driveTimer = sending ? setTimeout(() => driveButton(false), total * 1000) : null;
}

async function toggleDrive() {
  if ($("wz-drive").getAttribute("aria-pressed") === "true") {
    driveButton(false);
    try {
      await call("drive.set", { bursts: 0 });
      $("wz-tx-note").textContent = "Drive check stopped.";
    } catch (error) {
      $("wz-tx-note").textContent = error.message;
    }
    return;
  }
  $("wz-tx-note").textContent = "Drive check…";
  try {
    await call("drive.set", { bursts: DRIVE_BURSTS });
    $("wz-tx-note").textContent = `${DRIVE_BURSTS} bursts of ${DRIVE_BURST_S} s, ${DRIVE_GAP_S} s apart — watch the ALC, back the level off until it barely moves.`;
    log(`drive check, ${DRIVE_BURSTS} bursts at transmit level ${$("tx-level-reading").textContent}`);
    driveButton(true);
    setKeyingOpen(true);
  } catch (error) {
    $("wz-tx-note").textContent = error.message;
    log(error.message, true);
  }
}

// The peak the modem actually handed the sound card on its last transmission. This is the
// number the operator cannot read off the rig: an ALC meter shows that the rig is limiting,
// not by how much, and nothing on the radio shows what arrived before its own gain stages.
function applyTxPeak(dbfs) {
  const box = $("tx-peak");
  if (!box) return;
  if (typeof dbfs !== "number" || !isFinite(dbfs)) {
    box.textContent = "—";
    box.classList.remove("warn", "bad");
    return;
  }
  box.textContent = `${dbfs >= 0 ? "" : "−"}${Math.abs(dbfs).toFixed(1)} dB`;
  box.classList.toggle("bad", dbfs > -1);
  box.classList.toggle("warn", dbfs > -3 && dbfs <= -1);
}

// `said`: where else to say a refusal (Compact's display well), as `transmitTest` takes it.
async function toggleTune(said = null) {
  if ($("wz-tune").getAttribute("aria-pressed") === "true") {
    tuneButton(false);
    try {
      await call("tune", { duration_s: 0 });
      $("wz-tx-note").textContent = "Tone stopped.";
    } catch (error) {
      $("wz-tx-note").textContent = error.message;
      said?.(error.message);
    }
    return;
  }
  const started = await transmitTest(
    "tune",
    TUNE_SECONDS,
    `Tuner tone for ${TUNE_SECONDS} s`,
    said,
  );
  if (started) tuneButton(true);
}

// ── the rules ───────────────────────────────────────────────────────
//
// The modem judges every transmission against its regulatory profile before the radio is
// keyed (ADR-0018). The panel shows the verdict on this station's widest transmission at the
// dial it is on — LEGAL, WARNING or TX BLOCKED — in the header on every tab and beside the
// dial on the Session tab, with the reasoning one click away; what Setup still needs, in a
// banner; and on the Diagnostics tab everything the policy knows: the situation, the ceiling
// it holds the link to, the last decision the gate made and the dials where each waveform
// fits. The panel decides nothing itself: every word here is the modem's.

let regulatory = null;
let regRefreshTimer = null;

const VERDICT_WORD = {
  legal: "Legal",
  warning: "Warning",
  blocked: "TX blocked",
  none: "No rules",
  unknown: "—",
};

function verdictOf(reg) {
  if (!reg) return "unknown";
  if (reg.policy === "none") return "none";
  return reg.indicator?.verdict ?? "unknown";
}

function regSummary(reg) {
  if (!reg) return "";
  if (reg.policy === "none") return "No regulatory profile: you check every transmission yourself.";
  return reg.indicator?.summary ?? reg.error ?? "";
}

/// "7 101.500 kHz": kilohertz with a thin space between the thousands.
function khz(hz) {
  if (typeof hz !== "number") return "—";
  const [whole, frac] = (hz / 1000).toFixed(3).split(".");
  return `${whole.replace(/\B(?=(\d{3})+(?!\d))/g, " ")}.${frac} kHz`;
}

/// The e-CFR page of a Part 97 rule, from its citation: "§97.305(c)" → section 97.305.
function ecfrUrl(rule) {
  const m = /97\.(\d+)/.exec(rule ?? "");
  return m ? `https://www.ecfr.gov/current/title-47/section-97.${m[1]}` : null;
}

const CONTROL_WORD = { local: "local", remote: "remote", automatic: "automatic" };
const LICENSE_WORD = {
  novice: "Novice",
  technician: "Technician",
  general: "General",
  advanced: "Advanced",
  extra: "Amateur Extra",
};

/// What Setup (or the dial) still needs before this station may transmit, in a sentence, or
/// nothing when it needs nothing.
function regNeeds(reg) {
  if (!reg) return "";
  if (reg.policy === "unset") {
    return "Transmitting is blocked until you say which rules this station operates under — Setup, step 1.";
  }
  if (reg.policy === "broken") {
    return `The regulatory profile could not be read (${reg.error ?? "unknown error"}); nothing is transmitted until it can be.`;
  }
  switch (reg.indicator?.code) {
    case "no_control":
      return "Transmitting is blocked until you say how the station is controlled — local, remote or automatic — Setup, step 1.";
    case "no_license":
      return "Transmitting is blocked until you set your license class — Setup, step 1.";
    case "no_sideband":
      return "Transmitting is blocked until you set the sideband the radio transmits on — Setup, step 1.";
    case "region":
      return `${reg.indicator.summary}. ${reg.indicator.detail}`;
    case "no_dial":
      return canTune
        ? "The dial frequency is not known yet: the radio has not reported it. Nothing is transmitted until it does."
        : "The dial frequency is not known: this radio cannot report it, so say where it is on the Session tab (Dial is at) before transmitting.";
    default:
      return "";
  }
}

function applyRegulatory(reg) {
  regulatory = reg ?? null;
  const verdict = verdictOf(regulatory);
  const summary = regSummary(regulatory);
  const tone = verdict === "unknown" || verdict === "none" ? "" : verdict;

  const badge = $("reg-badge");
  badge.hidden = regulatory === null;
  badge.dataset.verdict = verdict;
  $("reg-badge-text").textContent = VERDICT_WORD[verdict];
  const hint = summary ? `${summary} — click for the reasoning` : "Whether this station may transmit here; click for the reasoning";
  if (badge.title !== hint) badge.title = hint;
  $("reg-badge").setAttribute("aria-label", `Rules: ${VERDICT_WORD[verdict]}. ${summary}`);

  const chip = $("dial-hero-reg");
  chip.hidden = regulatory === null;
  chip.dataset.verdict = verdict;
  $("dial-hero-reg-badge").dataset.verdict = verdict;
  $("dial-hero-reg-badge").textContent = VERDICT_WORD[verdict];
  $("dial-hero-reg-text").textContent = summary.replace(/^(FCC: |TX BLOCKED: |FCC warning: )/, "");

  const needs = regNeeds(regulatory);
  $("reg-banner").hidden = !needs;
  $("reg-banner-text").textContent = needs;
  $("reg-banner-text").title = needs || "What is missing";
  $("btn-reg-banner-setup").hidden = regulatory?.indicator?.code === "no_dial";

  $("reg-detail").style.setProperty("--tone", tone ? `var(--status-${tone === "legal" ? "link" : tone === "blocked" ? "error" : "warning"})` : "var(--border-strong)");
  if (!$("reg-detail").hidden) renderRegDetail();
  if (panelShown("diagnostics")) renderRegCard();
  checkRulesStep();
}

// A decision the gate made, from the `regulatory` event: logged, and the badge refreshed a
// moment later (the status carries the new ceiling and the last decision).
function onRegulatory(d) {
  const blocked = d.verdict === "blocked";
  const rf =
    typeof d.rf_low_hz === "number" && typeof d.rf_high_hz === "number"
      ? ` · on the air ${khz(d.rf_low_hz)}–${khz(d.rf_high_hz)}`
      : "";
  log(
    `${blocked ? "refused" : "permitted"} ${d.what}: ${d.summary}${rf}${d.detail ? `\n${d.detail}` : ""}`,
    blocked ? "warn" : "info",
    "rules",
  );
  clearTimeout(regRefreshTimer);
  regRefreshTimer = setTimeout(refreshStatus, 300);
}

// ── the reasoning, dropped from the header ──

function regFact(list, name, value, title, href = null) {
  const dt = document.createElement("dt");
  dt.textContent = name;
  const dd = document.createElement("dd");
  dd.title = title;
  if (href) {
    const a = document.createElement("a");
    a.href = href;
    a.target = "_blank";
    a.rel = "noopener";
    a.textContent = value;
    a.title = `${title} — opens the e-CFR`;
    dd.append(a);
  } else {
    dd.textContent = value;
  }
  list.append(dt, dd);
}

function describeDial(d) {
  if (typeof d.dial_hz !== "number") return "not known";
  const source = d.dial_source === "declared" ? "declared by you" : "read from the radio";
  return `${khz(d.dial_hz)} (${source}), ${(d.sideband ?? "?").toUpperCase()}`;
}

function renderRegDetail() {
  const reg = regulatory;
  const d = reg?.indicator ?? null;
  const verdict = verdictOf(reg);
  $("reg-detail-verdict").dataset.verdict = verdict;
  $("reg-detail-verdict").textContent = VERDICT_WORD[verdict];
  $("reg-detail-summary").textContent = regSummary(reg) || "The modem has not said yet.";
  $("reg-detail-text").textContent =
    reg?.policy === "none"
      ? (d?.detail || "The operator has chosen no regulatory profile: Aether makes no regulatory checks but one — an identifier carries only this station's callsigns (§97.119(a)) — and the control operator is responsible for every transmission.")
      : (d?.detail ?? "");
  const facts = $("reg-detail-facts");
  facts.replaceChildren();
  if (d && reg.policy === "rules") {
    if (typeof d.rf_low_hz === "number") {
      regFact(facts, "On the air", `${khz(d.rf_low_hz)} – ${khz(d.rf_high_hz)}`, "The RF range the transmission covers: the dial and the audio it occupies, on this sideband");
    }
    regFact(facts, "Occupies (FCC 26 dB)", `${Math.round(d.bandwidth_hz)} Hz of audio (${Math.round(d.audio_low_hz)}–${Math.round(d.audio_high_hz)} Hz)`, "Measured from the waveform out to 26 dB down, the wider reading of §97.3(a)(8): wider than the mode's nominal 500 or 2300 Hz, which is the width of its carriers");
    regFact(facts, "Dial", describeDial(d), "The dial the decision used, and where it came from");
    if (d.band) regFact(facts, "Band", d.band, "The amateur band the signal is in");
    if (d.segment) {
      regFact(facts, "Segment", `${khz(d.segment.low_hz)} – ${khz(d.segment.high_hz)}${d.segment_rule ? ` (${d.segment_rule})` : ""}`, "The segment the whole signal must stay inside, with the margin kept at its edges", ecfrUrl(d.segment_rule));
    }
    if (d.automatic_segment) {
      regFact(facts, "Automatic sub-band", `${khz(d.automatic_segment.low_hz)} – ${khz(d.automatic_segment.high_hz)}`, "The §97.221(b) segment an automatically controlled station is inside");
    }
    regFact(facts, "Control", CONTROL_WORD[d.control] ?? "not set", "How the station is controlled (§97.109)");
    regFact(facts, "License", LICENSE_WORD[d.license] ?? "not set", "The control operator's class (§97.301)");
    regFact(facts, "Margin", `${Math.round(d.margin_hz)} Hz at each edge`, "Room kept between the signal's edges and the segment's (Setup step 4)");
    if (d.rule) regFact(facts, "Rule", d.rule, "The rule that decided", ecfrUrl(d.rule));
    const ceiling = reg.ceiling;
    if (ceiling && typeof ceiling.rung === "number" && ceiling.rung < ceiling.of - 1) {
      regFact(facts, "Link held to", `rungs 0–${ceiling.rung}${ceiling.name ? ` (${ceiling.name})` : ""} of ${ceiling.of}`, "The fastest rung the rules allow here: the link never climbs past it");
    }
  }
  const extra = [d?.guidance, ...(d?.notes ?? [])].filter(Boolean).join(" ");
  $("reg-detail-guidance").textContent = extra;
  $("reg-detail-guidance").hidden = !extra;
}

function openRegDetail() {
  const panel = $("reg-detail");
  const header = document.querySelector("header.bar");
  panel.style.top = `${Math.round(header.getBoundingClientRect().bottom + 6)}px`;
  renderRegDetail();
  panel.hidden = false;
  for (const id of ["reg-badge", "dial-hero-reg"]) $(id).setAttribute("aria-expanded", "true");
}

function closeRegDetail() {
  $("reg-detail").hidden = true;
  for (const id of ["reg-badge", "dial-hero-reg"]) $(id).setAttribute("aria-expanded", "false");
}

function toggleRegDetail() {
  if ($("reg-detail").hidden) openRegDetail();
  else closeRegDetail();
}

function showRulesInSetup() {
  closeRegDetail();
  selectTab($("tab-setup"));
  $("step-1").scrollIntoView({ behavior: "smooth", block: "start" });
  const first = ["reg-profile", "reg-control", "reg-license"].find((id) => !$(id).value) ?? "reg-profile";
  $(first).focus({ preventScroll: true });
}

function showRulesInDiagnostics() {
  closeRegDetail();
  selectTab($("tab-diagnostics"));
  $("reg-card").scrollIntoView({ behavior: "smooth", block: "start" });
}

// ── the Diagnostics card ──

function safeRange(entry) {
  if (!entry) return "—";
  if (entry.dial_low_hz === entry.dial_high_hz) return `${khz(entry.dial_low_hz)} (channel)`;
  return `${khz(entry.dial_low_hz)} – ${khz(entry.dial_high_hz)}`;
}

function renderRegCard() {
  const reg = regulatory;
  const verdict = verdictOf(reg);
  $("reg-card-verdict").dataset.verdict = verdict;
  $("reg-card-verdict").textContent = VERDICT_WORD[verdict];
  const profile = reg?.profile ?? null;
  $("reg-card-source").textContent = profile
    ? `${profile.name} · rules as of ${profile.rules_as_of}`
    : reg?.policy === "none"
      ? "no profile: the operator checks every transmission"
      : reg?.policy === "unset"
        ? "no profile chosen yet"
        : "";
  const d = reg?.indicator ?? null;
  $("reg-card-summary").textContent = [regSummary(reg), d?.detail].filter(Boolean).join(" — ");

  const s = reg?.situation ?? {};
  const situation = $("reg-situation");
  situation.replaceChildren();
  if (reg) {
    const settings = liveConfig?.regulatory ?? {};
    regFact(situation, "Rules", profile ? profile.name : reg.policy === "none" ? "none" : "not chosen", "The regulatory profile in force (Setup step 1)");
    regFact(situation, "Control", CONTROL_WORD[s.control] ?? "not set", "How the station is controlled (§97.109), from Setup step 1 — never guessed from the network");
    regFact(situation, "License", LICENSE_WORD[s.license] ?? "not set", "The control operator's class (§97.301)");
    regFact(situation, "Dial", typeof s.dial_hz === "number" ? `${khz(s.dial_hz)} (${s.dial_source === "declared" ? "declared" : "from the radio"})` : "not known", "The dial the decisions use: read from the radio over CAT or rigctld, or declared on the Session tab");
    regFact(situation, "Sideband", (s.sideband ?? "not set").toUpperCase(), "The sideband the radio transmits on (Setup step 1)");
    regFact(situation, "Direction", reg.direction ?? "—", "Who began the exchange a transmission would belong to now: originate (this station), respond (another station called), operator (a test)");
    regFact(situation, "Margin", `${Math.round(s.margin_hz ?? settings.edge_margin_hz ?? 0)} Hz at each segment edge`, "Room kept between the signal's edges and a segment's (Setup step 4)");
    regFact(situation, "ITU region", String(s.itu_region ?? "—"), "The region whose tables apply");
  }

  const limits = $("reg-limits");
  limits.replaceChildren();
  if (reg?.policy === "rules") {
    const c = reg.ceiling;
    const held = c && typeof c.rung === "number" && c.rung < c.of - 1;
    regFact(
      limits,
      "Link ceiling",
      !c ? "not computed yet" : c.rung === null ? "no rung allowed here" : held ? `rung ${c.rung}${c.name ? ` (${c.name})` : ""} of ${c.of - 1}` : "every rung allowed",
      "The fastest rung the rules allow at this dial: the link's rate control and its negotiation never go past it",
    );
    if (c?.limit) regFact(limits, "Held by", c.limit.summary, c.limit.detail ?? "Why the link is held there", ecfrUrl(c.limit.rule));
    const widest = reg.occupied?.widest;
    if (widest) {
      const [lo, hi] = widest.audio.spectral;
      regFact(limits, "Widest waveform", `rung ${widest.rung}: ${Math.round(Math.max(hi, widest.audio.power[1]) - Math.min(lo, widest.audio.power[0]))} Hz`, "The widest thing this station sends at its fastest mode, measured");
    }
    const floor = reg.occupied?.floor;
    if (floor) {
      regFact(limits, "Tone floor", `${Math.round(floor.audio.spectral[1] - floor.audio.spectral[0])} Hz`, "The narrowest data this station sends: the tone floor, measured");
    }
    const last = reg.last;
    if (last?.decision) {
      const ago = formatDuration(last.age_s ?? 0);
      regFact(limits, "Last decision", `${ago} ago: ${last.decision.verdict === "blocked" ? "refused" : "permitted"} — ${last.decision.what}`, last.decision.summary);
    }
  }

  const body = $("reg-safe");
  body.replaceChildren();
  const rows = new Map();
  for (const [key, list] of [["widest", reg?.safe_dials?.widest ?? []], ["floor", reg?.safe_dials?.floor ?? []]]) {
    for (const entry of list) {
      const id = `${entry.band}|${entry.segment.low_hz}|${entry.segment.high_hz}`;
      if (!rows.has(id)) rows.set(id, { band: entry.band, segment: entry.segment, rule: entry.rule });
      rows.get(id)[key] = entry;
    }
  }
  for (const row of [...rows.values()].sort((a, b) => a.segment.low_hz - b.segment.low_hz)) {
    const tr = document.createElement("tr");
    const cell = (text, className = "", title = "", href = null) => {
      const td = document.createElement("td");
      if (className) td.className = className;
      if (title) td.title = title;
      if (href) {
        const a = document.createElement("a");
        a.href = href;
        a.target = "_blank";
        a.rel = "noopener";
        a.textContent = text;
        td.append(a);
      } else {
        td.textContent = text;
      }
      tr.append(td);
    };
    cell(row.band);
    cell(`${khz(row.segment.low_hz)} – ${khz(row.segment.high_hz)}`, "num");
    cell(safeRange(row.widest), "num", "Dial range for the widest waveform");
    cell(safeRange(row.floor), "num", "Dial range for the tone floor");
    cell(row.rule, "", "The rule the segment comes from", ecfrUrl(row.rule));
    body.append(tr);
  }
  $("reg-safe-wrap").hidden = rows.size === 0;
}

// ── a dial the radio cannot report ──

function applyDeclaredDial(status) {
  const reg = status.regulatory ?? null;
  const declared = liveConfig?.regulatory?.dial_hz ?? null;
  // a radio that reports its dial is always taken at its word: a declared one is only for
  // a radio that cannot (serial-line, CM108 or VOX keying)
  const row = $("declared-row");
  row.hidden = status.can_tune === true || hostOwnsTheDial(status) || !(reg?.policy === "rules" || declared);
  if (row.hidden) return;
  const input = $("declared-dial");
  if (document.activeElement !== input && declared && !input.value) {
    input.value = (declared / 1e6).toFixed(declared % 1000 === 0 ? 3 : 4);
  }
  $("btn-declared-clear").disabled = !declared;
  $("declared-note").textContent = declared
    ? `The rules place your signal from ${khz(declared)}; set it again whenever you move the dial.`
    : "This radio cannot report its dial: say where it is before transmitting.";
}

async function setDeclaredDial(clear = false) {
  const hz = clear ? null : parseMhz($("declared-dial").value);
  if (!clear && !hz) {
    $("declared-note").textContent = "A frequency in MHz is needed, such as 14.105.";
    $("declared-dial").focus();
    return;
  }
  try {
    await call("config.set", { "regulatory.dial_hz": hz });
    if (liveConfig) liveConfig.regulatory = { ...(liveConfig.regulatory ?? {}), dial_hz: hz };
    if (clear) $("declared-dial").value = "";
    log(clear ? "the declared dial is forgotten" : `the dial is declared at ${khz(hz)}`, false, "rules");
    refreshStatus();
  } catch (error) {
    $("declared-note").textContent = error.message;
    log(error.message, true, "rules");
  }
}

// Step 1 is done when the callsign is plausible and the rules are said: a profile — or "none"
// — and, under a profile, the control and the license class. Until then it is marked.
function rulesChosen() {
  const profile = $("reg-profile").value;
  if (profile === "none") return true;
  return Boolean(profile && $("reg-control").value && $("reg-license").value);
}

function checkRulesStep() {
  const call_ = $("wz-call").value.trim().toUpperCase();
  const plausible = $("host-enabled").checked || /^[A-Z0-9/-]{1,9}$/.test(call_);
  const chosen = rulesChosen();
  markStep(1, plausible && chosen);
  $("step-1").dataset.needs = String(!chosen);
  const link = document.querySelector('.step-link[data-step="1"]');
  if (link) link.dataset.needs = String(!chosen);
}

function wireRules() {
  $("reg-badge").addEventListener("click", toggleRegDetail);
  $("dial-hero-reg").addEventListener("click", toggleRegDetail);
  $("btn-reg-close").addEventListener("click", closeRegDetail);
  $("btn-reg-setup").addEventListener("click", showRulesInSetup);
  $("btn-reg-banner-setup").addEventListener("click", showRulesInSetup);
  $("btn-reg-diagnostics").addEventListener("click", showRulesInDiagnostics);
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && !$("reg-detail").hidden) closeRegDetail();
  });
  document.addEventListener("click", (event) => {
    const panel = $("reg-detail");
    if (panel.hidden) return;
    if (panel.contains(event.target) || $("reg-badge").contains(event.target) || $("dial-hero-reg").contains(event.target)) return;
    closeRegDetail();
  });
  window.addEventListener("resize", () => {
    if (!$("reg-detail").hidden) openRegDetail();
  });
  for (const id of ["reg-profile", "reg-control", "reg-license", "reg-sideband"]) {
    $(id).addEventListener("change", checkRulesStep);
  }
  $("btn-declared-set").addEventListener("click", () => setDeclaredDial(false));
  $("btn-declared-clear").addEventListener("click", () => setDeclaredDial(true));
  $("declared-dial").addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      setDeclaredDial(false);
    }
  });
}

// ── keying and drive: a card that folds, with its numbers in its head ──
//
// The card sat at the foot of the Session tab and was found by scrolling. It is now under
// the call row, folded by default, and its head always shows the transmit level, the last
// transmission's peak, how the radio is keyed and the three buttons — so a drive check is
// one click from anywhere on the tab, and pressing Set drive opens the card on the slider.

const KEYING_OPEN_KEY = "aether.keying.open";

function setKeyingOpen(open, remember = true) {
  $("btn-keying-toggle").setAttribute("aria-expanded", String(open));
  $("keying-body").hidden = !open;
  $("keying-card").dataset.open = String(open);
  if (!remember) return;
  try {
    localStorage.setItem(KEYING_OPEN_KEY, open ? "1" : "0");
  } catch {
    // the choice holds for this page only
  }
}

function keyingSummary() {
  const level = $("tx-level-reading").textContent;
  const peak = $("tx-peak").textContent;
  const keyed = lastStatus?.ptt ? ` · keyed by ${lastStatus.ptt}` : "";
  $("keying-summary").textContent = `level ${level} · last peak ${peak}${keyed}`;
}

function wireKeying() {
  let open = false;
  try {
    open = localStorage.getItem(KEYING_OPEN_KEY) === "1";
  } catch {
    // nothing kept
  }
  setKeyingOpen(open, false);
  $("setup-tx-goto").addEventListener("click", () => {
    selectTab($("tab-session"), true);
    setKeyingOpen(true);
    $("tx-level").focus();
  });
  $("btn-keying-toggle").addEventListener("click", () => {
    setKeyingOpen($("btn-keying-toggle").getAttribute("aria-expanded") !== "true");
  });
  keyingSummary();
}

// ── the log ─────────────────────────────────────────────────────────
//
// One entry a row: the time, where it came from (a tag: the panel, the session's state, the
// modem's own names — probe, test, audio — or the rules), and the words. Problems carry their
// colour; filters narrow it to problems, the rules' decisions or the sessions; the view
// follows new entries unless the reader has scrolled up to read.

const LOG_KEEP = 500;
const SESSION_TAGS = new Set(["state", "probe", "probed", "test", "sent", "session", "connect", "call", "disc", "role", "ladder"]);
let logFilter = "all";
let logFollow = true;

function logShows(entry) {
  switch (logFilter) {
    case "problems":
      return entry.dataset.level === "error" || entry.dataset.level === "warn";
    case "rules":
      return entry.dataset.tag === "rules";
    case "session":
      return SESSION_TAGS.has(entry.dataset.tag);
    case "beacons":
      return entry.dataset.tag === "beacon";
    default:
      return true;
  }
}

function countLog() {
  const pane = $("log");
  const total = pane.childElementCount;
  const shown = logFilter === "all" ? total : [...pane.children].filter((e) => !e.hidden).length;
  $("log-count").textContent =
    logFilter === "all" ? `${total} ${total === 1 ? "entry" : "entries"}` : `${shown} of ${total} entries`;
}

function showLogFollow() {
  const mark = $("log-live");
  mark.dataset.live = String(logFollow);
  mark.textContent = logFollow ? "following" : "held — scroll down to follow";
}

/// Add an entry. `level` is true for an error (as it always was), or "warn", "error", "info";
/// `tag` says where it came from.
function log(message, level = false, tag = "panel") {
  const pane = $("log");
  const entry = document.createElement("div");
  entry.className = "log-entry";
  entry.dataset.level = level === true ? "error" : typeof level === "string" ? level : "info";
  entry.dataset.tag = tag;
  const when = document.createElement("span");
  when.className = "when";
  when.textContent = clock(Date.now());
  const label = document.createElement("span");
  label.className = "log-tag";
  label.textContent = tag;
  label.title = `From: ${tag}`;
  const text = document.createElement("span");
  text.className = "log-text";
  text.textContent = message;
  text.title = message;
  entry.append(when, label, text);
  entry.hidden = !logShows(entry);
  pane.append(entry);
  while (pane.childElementCount > LOG_KEEP) pane.firstElementChild.remove();
  if (logFollow) pane.scrollTop = pane.scrollHeight;
  countLog();
}

function setLogFilter(filter) {
  logFilter = filter;
  for (const chip of document.querySelectorAll(".log-toolbar .chip")) {
    chip.setAttribute("aria-pressed", String(chip.dataset.filter === filter));
  }
  for (const entry of $("log").children) entry.hidden = !logShows(entry);
  logFollow = true;
  $("log").scrollTop = $("log").scrollHeight;
  showLogFollow();
  countLog();
}

function wireLog() {
  for (const chip of document.querySelectorAll(".log-toolbar .chip")) {
    chip.addEventListener("click", () => setLogFilter(chip.dataset.filter));
  }
  const pane = $("log");
  pane.addEventListener("scroll", () => {
    const atBottom = pane.scrollTop + pane.clientHeight >= pane.scrollHeight - 4;
    if (atBottom !== logFollow) {
      logFollow = atBottom;
      showLogFollow();
    }
  });
  $("btn-clear-log").addEventListener("click", () => {
    pane.replaceChildren();
    countLog();
  });
  showLogFollow();
  countLog();
}

// ── Help / About: the version and its updates ───────────────────────
//
// Under the desktop shell the About card reads the updater's own view — the version running,
// the channel, what the last check found and how far an install has got — and Check for
// Updates asks the shell's updater, the one the Help menu uses, whose window then shows what
// it found and installs it on a yes. The button is off while a check, a download or an
// install is under way. A browser has no updater: the card says so and links the releases.

const RELEASES_URL = "https://github.com/KK4ODA/aether-hf/releases";
let updateView = null;
let updateAnswerTimer = null;

function describeUpdate(view) {
  const percent = view.total ? ` — ${Math.round((100 * view.downloaded) / view.total)} %` : "…";
  switch (view.phase) {
    case "checking":
      return ["busy", "Checking for updates…", null];
    case "up-to-date":
      return view.checked === false
        ? ["idle", "Not checked yet since Aether HF started.", null]
        : ["current", "Up to date: this is the newest version on the channel.", view.current];
    case "no-stable-yet":
      return ["current", "No stable release yet: this beta is the newest. Choose betas in Setup step 5 to be offered the next one.", view.current];
    case "available":
      return view.incompatible
        ? ["available", `Update required: version ${view.version} speaks link protocol ${view.incompatible.theirs} and this one ${view.incompatible.ours} — stations on different protocols cannot connect. The updates window installs it.`, view.version]
        : ["available", `Version ${view.version} is available — the updates window has its notes and installs it.`, view.version];
    case "downloading":
      return ["busy", `Downloading ${view.version}${percent}`, view.version];
    case "installing":
      return ["busy", `Installing ${view.version}: the modem stops, and Aether HF starts again on it.`, view.version];
    case "restart-required":
      return ["available", `Installed ${view.version}: restart Aether HF to run it.`, view.version];
    case "complete":
      return ["complete", `Updated to ${view.version} from ${view.from}.`, view.version];
    case "incomplete":
      return ["error", `The update to ${view.version} did not finish; this is still the version before it.`, null];
    default:
      return ["error", view.message ?? "The updater reported a problem.", null];
  }
}

function applyUpdateView(view) {
  if (!view) return;
  updateView = view;
  clearTimeout(updateAnswerTimer);
  const [state, text, latest] = describeUpdate(view);
  $("about-update").dataset.state = state;
  $("about-update-status").textContent = text;
  $("about-version").textContent = view.current ?? "—";
  $("about-channel").textContent = view.channel ?? "—";
  $("about-latest").textContent = latest ?? "—";
  const busy = ["checking", "downloading", "installing"].includes(view.phase);
  $("btn-check-updates").disabled = busy;
}

function wireAbout() {
  const events = shellEvents();
  const button = $("btn-check-updates");
  if (events?.listen) {
    events
      .listen("update", (event) => applyUpdateView(event.payload))
      .then(() => events.emit("panel-update", { action: "view" }))
      .catch(() => {});
    button.addEventListener("click", async () => {
      button.disabled = true;
      $("about-update-status").textContent = "Asking the updater…";
      try {
        await events.emit("panel-update", { action: "check" });
      } catch (error) {
        $("about-update-status").textContent = `The updater could not be asked: ${error.message ?? error}`;
        button.disabled = false;
        return;
      }
      // a shell older than this panel has no one listening: say where the updater is
      clearTimeout(updateAnswerTimer);
      updateAnswerTimer = setTimeout(() => {
        $("about-update-status").textContent = "Use the Help menu above: Check for updates….";
        button.disabled = false;
      }, 4000);
    });
    return;
  }
  // a browser: no updater here
  $("about-update").dataset.state = "idle";
  $("about-update-status").textContent =
    "Updates are installed by the desktop application. In a browser, the releases page has every version.";
  $("about-update-note").textContent = "A gateway updates by its own package or tarball (docs/user/gateway-kit.md).";
  button.replaceChildren(document.createTextNode("Open the releases page"));
  button.title = "Open the project's releases page, with every version's installers and notes";
  button.addEventListener("click", () => window.open(RELEASES_URL, "_blank", "noopener"));
}

// Without a shell the version shown is the modem's own; the channel is the file's.
function applyAboutFromStatus(status) {
  if (shellEvents()?.listen) return;
  $("about-version").textContent = status.version ? `aetherd ${status.version}` : "—";
  $("about-channel").textContent = liveConfig?.update?.channel ?? "—";
}

// ── actions ─────────────────────────────────────────────────────────

function selectTab(tab, focus = false) {
  // the small views show the Status tab alone: a banner's Open Setup, or the first run's
  // wizard, opened in one goes to Full first, or nothing on screen changed (2026-11-14)
  if (currentView !== "full" && tab.dataset.panel !== "status") setView("full");
  for (const other of document.querySelectorAll(".tab")) {
    const selected = other === tab;
    other.setAttribute("aria-selected", String(selected));
    // one tab stop for the whole list; the arrow keys move within it
    other.tabIndex = selected ? 0 : -1;
    $(`panel-${other.dataset.panel}`).hidden = !selected;
  }
  if (focus) tab.focus();
  if (tab.dataset.panel === "status") {
    drawChart();
    drawStatusChart();
  }
  if (tab.dataset.panel === "stations") renderHeard();
  showUnsaved();
  if (tab.dataset.panel === "diagnostics") {
    renderRegCard();
    // the frames heard while another tab was open: they were kept, not drawn
    renderFrames();
  }
  scopesWanted();
}

// A chart drawn for one height is redrawn for the next when the window changes size: on the
// Status tab the charts take the room the window has.
let resizeRedraw = null;
window.addEventListener("resize", () => {
  clearTimeout(resizeRedraw);
  resizeRedraw = setTimeout(() => {
    if (panelShown("status")) {
      drawChart();
      drawStatusChart();
    }
  }, 120);
});

function wire() {
  const tabs = [...document.querySelectorAll(".tab")];
  for (const [index, tab] of tabs.entries()) {
    tab.addEventListener("click", () => selectTab(tab));
    tab.addEventListener("keydown", (event) => {
      const step = { ArrowRight: 1, ArrowLeft: -1, Home: -index, End: tabs.length - 1 - index }[
        event.key
      ];
      if (step === undefined) return;
      event.preventDefault();
      selectTab(tabs[(index + step + tabs.length) % tabs.length], true);
    });
  }
  $("remote").addEventListener("keydown", (event) => {
    if (event.key === "Enter") $("btn-connect").click();
  });

  $("btn-connect").addEventListener("click", async () => {
    const remote = $("remote").value.trim().toUpperCase();
    if (!remote) return;
    await act(() => call("connect", { remote }), `calling ${remote}`);
  });
  // while calling there is no session to close: the same button stops the call
  $("btn-disconnect").addEventListener("click", () =>
    lastStatus?.state === "connecting"
      ? act(() => call("abort"), "stopped calling")
      : act(() => call("disconnect"), "closing the session"),
  );
  wireUnsaved();
  wireDevices();
  $("btn-abort").addEventListener("click", () =>
    act(() => call("abort"), "dropping the session"),
  );
  $("btn-beacon").addEventListener("click", () =>
    act(() => call("beacon"), "beaconing"),
  );
  $("beacon-every").addEventListener("change", async () => {
    const minutes = Number($("beacon-every").value);
    const done = await act(
      () => call("beacon.every", { minutes }),
      minutes ? `beaconing every ${minutes} min, the first now` : "beacon repeat off",
    );
    if (!done) $("beacon-every").value = "0";
  });
  for (const chip of document.querySelectorAll("#heard-filters .chip")) {
    chip.addEventListener("click", () => setHeardFilter(chip.dataset.filter));
  }
  wireStepper();
  wireMismatch();
  wireDebug();
  wireVarac();
  wireHostapps();
  wireClipping();
  wirePower();
  wireDialMoved();
  $("radio-cwid-wpm").addEventListener("input", showCwidCap);
  $("radio-identify-by").addEventListener("change", showIdentifyBy);
  $("radio-cwid").addEventListener("change", () => {
    // the box is the setting only where the callsign leaves it to the operator
    if (cwidRequired === null) cwidSetting = $("radio-cwid").checked;
    showCwid();
  });
  $("btn-probe").addEventListener("click", async () => {
    const remote = $("remote").value.trim().toUpperCase();
    if (!remote) {
      $("remote").focus();
      return;
    }
    $("probe-result").textContent = `Probing ${remote}… 1/${PROBE_TRIES}`;
    delete $("probe-result").dataset.state;
    probeTarget = remote;
    const ok = await act(() => call("probe", { remote }), `probing ${remote}`);
    if (!ok) $("probe-result").textContent = "";
  });
  // Enter sends and the received-text note: ticked unless turned off, and remembered
  for (const [id, key] of [
    ["enter-sends", "aether.entersends"],
    ["rx-sound", "aether.rxsound"],
  ]) {
    const box = $(id);
    try {
      box.checked = localStorage.getItem(key) !== "off";
    } catch {
      box.checked = true;
    }
    box.addEventListener("change", () => {
      try {
        localStorage.setItem(key, box.checked ? "on" : "off");
      } catch {
        // storage blocked: the choice holds for this page only
      }
      unlockChime();
      if (id === "rx-sound" && box.checked) playReceivedNote(); // hear what it sounds like
    });
  }
  const chimeBox = $("chime-enabled");
  chimeBox.checked = chimeEnabled();
  chimeBox.addEventListener("change", () => {
    try {
      localStorage.setItem("aether.chime", chimeBox.checked ? "on" : "off");
    } catch {
      // storage blocked: the choice holds for this page only
    }
    unlockChime();
    if (chimeBox.checked) chime("up"); // hear what it sounds like
  });
  $("btn-test").addEventListener("click", async () => {
    if (testRunning) {
      await act(() => call("test.abort"), "stopping the test session");
      return;
    }
    const remote = $("remote").value.trim().toUpperCase();
    if (!remote) {
      $("remote").focus();
      return;
    }
    const sure = window.confirm(
      `Run a test session with ${remote}? It sends a probe, a message, a file and a short measurement at each rung — about five minutes, ten at most, all recorded. Stop test ends it at any time.`,
    );
    if (!sure) return;
    $("test-result").textContent = `Test session with ${remote}: starting…`;
    delete $("test-result").dataset.state;
    const ok = await act(() => call("test.start", { remote }), `test session with ${remote}`);
    if (!ok) $("test-result").textContent = "";
  });
  $("memory").addEventListener("change", pickDial);
  $("btn-memory-add").addEventListener("click", openMemoryForm);
  $("btn-memory-remove").addEventListener("click", removeMemory);
  $("btn-scan-stop").addEventListener("click", stopScan);
  $("btn-memory-save").addEventListener("click", saveMemoryForm);
  $("btn-memory-cancel").addEventListener("click", closeMemoryForm);
  for (const id of ["memory-mhz", "memory-name"]) {
    $(id).addEventListener("keydown", (event) => {
      if (event.key === "Enter") {
        event.preventDefault();
        saveMemoryForm();
      } else if (event.key === "Escape") {
        closeMemoryForm();
      }
    });
  }
  $("btn-record").addEventListener("click", toggleRecording);
  $("btn-mark").addEventListener("click", markRecording);
  $("btn-open-recordings").addEventListener("click", openRecordingsFolder);
  $("btn-copy-recordings").addEventListener("click", () => copyRecordingsPath(false));
  $("btn-copy-received").addEventListener("click", copyReceived);
  $("btn-clear-received").addEventListener("click", clearReceived);
  $("btn-copy-sent").addEventListener("click", copySent);
  $("btn-clear-sent").addEventListener("click", clearSent);
  $("outgoing").addEventListener("input", fitComposer);
  // a click anywhere in the Send box that is not a selection of what was sent puts the
  // cursor on the typing line
  $("composer").addEventListener("click", (event) => {
    if (event.target === $("outgoing")) return;
    const selection = window.getSelection();
    if (selection && !selection.isCollapsed && $("sent-log").contains(selection.anchorNode)) return;
    $("outgoing").focus();
  });
  loadSent();
  fitComposer();
  $("btn-reset-counters").addEventListener("click", async () => {
    await act(() => call("counters.reset"), "counters reset");
  });
  $("chart-tab-snr").addEventListener("click", () => selectStatusChart("snr", true));
  $("chart-tab-speed").addEventListener("click", () => selectStatusChart("speed", true));
  selectStatusChart(storedStatusChart());
  wireChannelAxes();
  // notes typed before an automatic recording starts go with it
  $("record-notes").addEventListener("change", () => {
    const notes = $("record-notes").value.trim();
    call("record.notes", { notes: notes || null }).catch(() => {});
  });
  $("btn-send").addEventListener("click", sendOutgoing);
  $("outgoing").addEventListener("keydown", (event) => {
    if (event.key !== "Enter" || event.shiftKey || event.isComposing) return;
    if (!$("enter-sends").checked) return;
    event.preventDefault(); // Enter sends; Shift+Enter still starts a new line
    sendOutgoing();
  });
  $("btn-heard-clear").addEventListener("click", clearHeard);
  $("btn-sessions-clear").addEventListener("click", clearSessions);
  $("btn-sessions-all").addEventListener("click", () => {
    sessionsFilter = null;
    renderSessions();
  });
  for (const button of document.querySelectorAll("#heard-table button.sort")) {
    button.addEventListener("click", () => sortHeard(button.dataset.sort));
  }
  $("radio-bandwidth").addEventListener("change", () => {
    // the narrow ladder has fifteen rungs and the wide one twenty (ADR-0014, ADR-0015): the
    // rungs a narrower ladder lacks are hidden, and a choice past it, or the fastest, becomes
    // its last entry — which saves as the fastest (`maxModeToSave`); the modem would clamp a
    // rung past its ladder, not refuse it
    const modes = $("radio-bandwidth").value === "500" ? 15 : 20;
    const fastest = $("radio-max-mode");
    const wasTop = maxModeAtTop();
    for (const option of fastest.options) option.hidden = Number(option.value) >= modes;
    const options = maxModeOptions();
    if ((wasTop || Number(fastest.value) >= modes) && options.length > 0) {
      fastest.value = options[options.length - 1].value;
    }
  });
  for (const button of document.querySelectorAll("#view-switch [data-view]")) {
    button.addEventListener("click", () => setView(button.dataset.view));
  }
  wireTheme();
  let view = "full";
  try {
    // before the three views, Compact was the smallest: Mini now
    view =
      localStorage.getItem("aether.view") ??
      (localStorage.getItem("aether.compact") === "1" ? "mini" : "full");
  } catch {
    // nothing kept
  }
  if (view !== "full") setView(view, true);
  window.addEventListener("resize", rememberWindowSize);
  window.addEventListener("resize", followMaximize);
  followMaximize();
  watchPlotSizes();
  // the stations' "3 min ago", the dial and the rules' verdict on it move on their own: a dial
  // turned on the radio shows its LEGAL / WARNING / TX BLOCKED within five seconds
  setInterval(() => {
    if (panelShown("stations")) renderHeard();
    if (socket && socket.readyState === WebSocket.OPEN) refreshStatus();
  }, 5000);
  // an identifier still owed counts down on the banner by the second, between the status reads
  setInterval(() => {
    if (setupIdentifier && lastStatus) syncBanner(lastStatus);
  }, 1000);
  wireShare();
  $("wz-profile").addEventListener("change", applyProfile);
  // a field set by hand is the operator's own setup: the list follows it
  for (const id of ["dev-in", "dev-out", "dev-ptt", "ptt-line", "ptt-protocol", "ptt-baud", "ptt-civ", "ptt-gpio", "ptt-address"]) {
    $(id).addEventListener("change", interfaceEdited);
  }
  for (const id of ["radio-busy-db", "radio-max-key", "radio-answer-gap", "radio-turnaround", "radio-cwid", "radio-cwid-wpm"]) {
    $(id).addEventListener("input", checkModemSettings);
  }
  for (const id of ["host-port", "update-channel", "host-enabled", "host-scans", "kiss-enabled", "kiss-host", "kiss-port"]) {
    $(id).addEventListener("input", checkAppSettings);
  }
  $("btn-kiss-disconnect").addEventListener("click", () => kissDisconnect(null));
  $("host-enabled").addEventListener("change", applyHostOwned);
  wireSignalCard();
  wireRules();
  wireKeying();
  wireLog();
  wireAbout();
  loadHistory();
  renderFrames(); // what was kept shows before the first new frame does
  drawStatusChart(); // the axes are there from the start, frames or none
  $("wz-call").addEventListener("input", () => {
    const value = $("wz-call").value.trim().toUpperCase();
    const plausible = /^[A-Z0-9\/-]{1,9}$/.test(value);
    checkRulesStep();
    $("wz-call").title = plausible
      ? `Will go on the air as ${value}`
      : "Your callsign: letters, digits, - and /, up to nine characters. An SSID (KK4ODA-1) or a suffix (KK4ODA/P) is fine";
    checkCwidRequired();
    writeConfig();
  });
  $("wz-ptt").addEventListener("click", () => transmitTest("ptt.test", 1.0, "Keyed for 1 s"));
  $("wz-tune").addEventListener("click", () => toggleTune());
  $("btn-compact-tune").addEventListener("click", () => toggleTune(sayInWell));
  $("wz-drive").addEventListener("click", toggleDrive);
  $("tx-level").addEventListener("input", () => showTxLevel(txLevel()));
  $("tx-level").addEventListener("change", saveTxLevel);
  $("wz-save").addEventListener("click", wizardSave);
  const picker = $("profile-picker");
  // opened, the list puts the keyboard on the active profile, as a select does. The toggle
  // event comes a moment after the click or key that opened it, so a key pressed in between
  // keeps its place
  picker.addEventListener("toggle", () => {
    if (!picker.open) return;
    $("profile-more").open = false;
    if (!$("profile-list").contains(document.activeElement)) firstProfileButton()?.focus();
  });
  picker.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && picker.open) {
      event.preventDefault();
      closeProfilePicker(true);
    } else if (event.target === $("profile-current")
               && (event.key === "ArrowDown" || event.key === "ArrowUp")) {
      event.preventDefault();
      picker.open = true;
      firstProfileButton()?.focus();
    } else {
      moveInProfileList(event);
    }
  });
  // Tab out of the list closes it; a click elsewhere does too (below)
  picker.addEventListener("focusout", (event) => {
    if (picker.open && event.relatedTarget && !picker.contains(event.relatedTarget)) picker.open = false;
  });
  $("profile-more").addEventListener("toggle", () => {
    if ($("profile-more").open) picker.open = false;
  });
  $("profile-confirm-delete").addEventListener("click", () => answerProfileConfirm(true));
  $("profile-confirm-cancel").addEventListener("click", () => answerProfileConfirm(false));
  $("profile-confirm").addEventListener("keydown", (event) => {
    if (event.key === "Escape") {
      event.preventDefault();
      answerProfileConfirm(false);
    }
  });
  $("profile-save").addEventListener("click", saveProfile);
  $("profile-save-as").addEventListener("click", () => openProfileForm("save-as"));
  $("profile-new").addEventListener("click", () => withProfileSaved("starting a new one", () => openProfileForm("new")));
  $("profile-from-preset").addEventListener("click", () =>
    withProfileSaved("starting a new one", () => openProfileForm("new", profilePresets[0]?.id)),
  );
  $("profile-preset").addEventListener("change", pickProfilePreset);
  $("profile-rename").addEventListener("click", () => openProfileForm("rename"));
  $("profile-duplicate").addEventListener("click", () => openProfileForm("duplicate"));
  $("profile-export").addEventListener("click", exportProfile);
  $("profile-import").addEventListener("click", () => {
    $("profile-more").open = false;
    $("profile-file").value = "";
    $("profile-file").click();
  });
  $("profile-file").addEventListener("change", () => {
    const file = $("profile-file").files?.[0];
    if (file) importProfileFile(file);
  });
  $("profile-name-ok").addEventListener("click", profileFormOk);
  $("profile-name-cancel").addEventListener("click", closeProfileForm);
  $("profile-name").addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      profileFormOk();
    } else if (event.key === "Escape") {
      closeProfileForm();
    }
  });
  $("profile-prompt-save").addEventListener("click", () => answerProfilePrompt("save"));
  $("profile-prompt-discard").addEventListener("click", () => answerProfilePrompt("discard"));
  $("profile-prompt-cancel").addEventListener("click", () => answerProfilePrompt("cancel"));
  // the More menu and the profile list close when the pointer goes elsewhere
  document.addEventListener("click", (event) => {
    for (const menu of [$("profile-more"), $("profile-picker")]) {
      if (menu.open && !menu.contains(event.target)) menu.open = false;
    }
  });
  $("btn-copy").addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(asToml(formChanges()));
      $("copy-note").textContent = "copied";
    } catch {
      $("copy-note").textContent = "could not copy — select it and copy by hand";
    }
    setTimeout(() => ($("copy-note").textContent = ""), 3000);
  });
}

// A report of the last test session, as the on-air issue form takes it: copied to the
// clipboard as a link that opens the form pre-filled, so contributing a session is a
// paste and an attachment. The sidecar itself is attached by hand: a link cannot
// carry a file, and the operator decides whether the audio goes with it.
function contributeUrl(results, status, operator) {
  const path = results.path ?? {};
  const where = (call, grid) => (grid ? `${call} (${grid})` : call);
  const km = path.km == null ? "distance?" : `~${path.km} km`;
  const rig = [operator.rig, operator.power_w != null ? `${operator.power_w} W` : "", operator.antenna]
    .filter(Boolean)
    .join(", ");
  const ladder = (results.ladder ?? [])
    .map((r) => `rung ${r.mode}: ${r.decoded}/${r.frames} at ${r.snr_db ?? "?"} dB`)
    .join("; ");
  const transfer = (name, t) =>
    t ? `${name}: ${t.bytes} bytes in ${t.seconds} s (${t.bps} bit/s)` : `${name}: not run`;
  const outcome = [
    `Outcome: ${results.outcome ?? "still running"}`,
    results.probe
      ? `Probe: they hear us at ${results.probe.heard_there_db ?? "?"} dB, heard at ${results.probe.heard_here_db} dB`
      : "Probe: no answer",
    transfer("Message", results.message),
    transfer("File", results.file),
    ladder ? `Ladder: ${ladder}` : "Ladder: not run",
    "",
    (results.adjustments ?? []).length ? `Adjusted: ${results.adjustments.join("; ")}` : "",
    "",
    "Sidecar: attach the .json the test session wrote beside its .wav in the recordings folder (the Session tab's Open folder, in Recording and last session). Attach the .wav too, zipped, if you are happy to share the audio.",
  ].join("\n");
  const params = new URLSearchParams({
    template: "on_air_report.yml",
    title: `Test session ${status.callsign ?? ""} ↔ ${results.remote}`,
    version: status.version ?? "",
    path: `${where(status.callsign ?? "", path.my_grid)} ↔ ${where(results.remote, path.their_grid)}, ${results.bandwidth_hz} Hz, ${results.started}, ${km}`,
    stations: rig,
    outcome,
  });
  return `https://github.com/KK4ODA/aether-hf/issues/new?${params}`;
}

// *Report my last test as a GitHub issue* (Log › Send files…): the last Test session's numbers
// in a pre-filled issue for the project — no upload code needed, so any volunteer can send one.
// The issue opens in the browser; under the desktop shell that is the opener's to do, and the link
// goes to the clipboard when it cannot.
async function reportTestSession() {
  const note = $("share-note");
  try {
    const [test, status] = await Promise.all([call("test.status"), call("status")]);
    if (!test.results) {
      note.textContent = "No test session has run yet: Session › Test session, with the other station's callsign in Call.";
      return;
    }
    const url = contributeUrl(test.results, status, liveConfig?.operator ?? {});
    const opener = window.__TAURI__?.opener;
    try {
      if (opener?.openUrl) await opener.openUrl(url);
      else if (!window.open(url, "_blank", "noopener")) throw new Error("blocked");
      note.textContent = `The report for the test with ${test.results.remote} is open in your browser: attach the .json from the recordings folder (Session › Recording › Open folder), and submit. Thank you.`;
    } catch {
      try {
        await navigator.clipboard.writeText(url);
        note.textContent = "The browser could not be opened from here — the link to the pre-filled report is on the clipboard: paste it into your browser, attach the .json, and submit. Thank you.";
      } catch {
        note.textContent = `Open this in your browser: ${url}`;
      }
    }
  } catch (error) {
    note.textContent = `Could not prepare the report: ${error.message ?? error}`;
  }
}

async function act(operation, description) {
  try {
    await operation();
    log(description);
    refreshStatus();
    return true;
  } catch (error) {
    const refusedByRules = error.code === "regulatory";
    log(error.message, refusedByRules ? "warn" : true, refusedByRules ? "rules" : "panel");
    if (refusedByRules) refreshStatus();
    return false;
  }
}

// ── panes ───────────────────────────────────────────────────────────

// ── files for another operator ──────────────────────────────────────
//
// A failed contact has two sides, and the side that was not heard cannot be read from here.
// Asking KE4QCM for his files (2026-10-05) meant a PowerShell line pasted into an email; then
// codes per station and a hidden upload row, and a first-time user still pressed *Prepare
// email* (the author, 2026-10-07). So the form is four plain choices, each with only its own
// fields, and the first one is ready to go: *Send my files to the Aether project* uploads one
// zip (`share.prepare`, `share.upload`) to the project's folder — no address, no code, no
// attachment. The address is built in and public; the script bounds what it takes a day.

// The Aether project's upload script (tools/drive_upload/): where *Send my files to the Aether
// project* goes, and whose owner a request from that station asks the files back to.
const PROJECT_UPLOAD_URL = "https://script.google.com/macros/s/AKfycbw5KhON9utE7jinNxv4g0ndw3k9wyw9miUGAZwPqLhoqh2tNZDBst8CiewQc5Q87avCIg/exec";
const PROJECT_CALL = "KK4ODA";

const SHARE_TO_KEY = "aether.shareTo";
const MY_EMAIL_KEY = "aether.myEmail";
// where an older request link said the files are to go — its upload script, its code and the
// station that asked; a request written now names the project instead
let uploadTarget = null;

// An upload script's address: a Google Apps Script web app, as the daemon accepts.
function isUploadAddress(url) {
  return /^https:\/\/script\.google\.com\/(a\/macros\/[^/?#\s]+|macros)\/s\/[^/?#\s]+\/exec$/.test(url);
}

// the other station's panel, as the desktop application serves it: not this page's own
// address, which a browser on another port or host would put in the link
const PANEL_URL = "http://127.0.0.1:8515/";

function remembered(key) {
  try {
    return localStorage.getItem(key) ?? "";
  } catch {
    return "";
  }
}

function remember(key, value) {
  try {
    localStorage.setItem(key, value);
  } catch {
    // a private window: remembered for this page's life only
  }
}

// The project's folder is there to send to once its address is built in.
function projectOpen() {
  return isUploadAddress(PROJECT_UPLOAD_URL);
}

// Whether this station is the project's own: its requests ask for the files to the project's
// folder, not to an email address.
function ownsProject() {
  const me = $("callsign").textContent.trim().toUpperCase().split(/[-/]/)[0];
  return projectOpen() && me === PROJECT_CALL;
}

// What the Send button sends to: an older request link's own script, or the project's folder.
function uploadDestination() {
  if (uploadTarget) return uploadTarget;
  return projectOpen() ? { endpoint: PROJECT_UPLOAD_URL, code: "", to: PROJECT_CALL } : null;
}

// "project" (send my files to the project), "email" (email my files), "ask" (ask a station for
// its files) or "report" (the last Test as a GitHub issue).
function shareMode() {
  const mode = $("share-mode").value;
  return ["project", "email", "ask", "report"].includes(mode) ? mode : "email";
}

const SHARE_FIELDS = {
  project: ["share-station-label", "share-station", "share-hours-label", "share-hours", "share-audio-row"],
  email: ["share-email-label", "share-email", "share-station-label", "share-station", "share-hours-label", "share-hours", "share-audio-row"],
  ask: ["share-station-label", "share-station", "share-hours-label", "share-hours", "share-audio-row"],
  report: [],
};

// The form shows the chosen task's fields and nothing else, and its button says what will
// happen.
function applyShareMode() {
  const mode = shareMode();
  // a request that names no project goes by email: the reply address is then needed
  const askByEmail = mode === "ask" && !ownsProject();
  const fields = new Set([...SHARE_FIELDS[mode], ...(askByEmail ? ["share-email-label", "share-email"] : [])]);
  for (const id of new Set(Object.values(SHARE_FIELDS).flat().concat(["share-email-label", "share-email"]))) {
    $(id).hidden = !fields.has(id);
  }
  const email = $("share-email");
  $("share-email-label").textContent = mode === "ask" ? "reply to" : "to";
  email.placeholder = mode === "ask" ? "your@email" : "their@email";
  email.title = mode === "ask"
    ? "Your own address: where the other station is to email its files"
    : "Who the files go to";
  email.value = remembered(mode === "ask" ? MY_EMAIL_KEY : SHARE_TO_KEY) || email.value;
  const station = $("share-station");
  $("share-station-label").textContent = mode === "ask" ? "station" : "sessions with";
  station.placeholder = mode === "ask" ? "their callsign" : "any station";
  station.title = mode === "ask"
    ? "The station whose files you want"
    : "Only the sessions with this station (its other SSIDs too); empty for every session";
  const audio = mode === "ask"
    ? "Ask for the recordings' audio too: what a test session's analysis needs, megabytes a minute"
    : "The recordings' audio too, which a session's analysis needs: megabytes a minute; untick to leave it out";
  $("share-audio-row").title = audio;
  $("share-audio").title = audio;
  const target = uploadDestination();
  const button = $("btn-share");
  if (mode === "project") {
    button.textContent = target?.to && target.to !== PROJECT_CALL ? `Send to ${target.to}` : "Send";
    button.title = "Write one zip of your logs and sessions and upload it to the Aether project's folder: no email, no attachment";
  } else if (mode === "email") {
    button.textContent = "Prepare email";
    button.title = "Write the zip and open an email to attach it to";
  } else if (mode === "ask") {
    button.textContent = "Write request";
    button.title = "Open an email to the other operator with a link that opens their Aether HF ready to send";
  } else {
    button.textContent = "Open the report";
    button.title = "Open a pre-filled GitHub issue with your last Test session's numbers, for the project";
  }
  $("share-upload-progress").hidden = true;
  $("share-note").textContent = {
    project: `Your logs and the sessions you choose, as one zip, to ${target?.to && target.to !== PROJECT_CALL ? `${target.to}'s upload folder` : `the Aether project (${PROJECT_CALL})`}. Never what was typed.`,
    email: "Writes one zip and opens an email to attach it to.",
    ask: ownsProject()
      ? "Writes an email to the other operator: its link opens their Aether HF ready to send the files to the project's folder."
      : "Writes an email to the other operator: its link opens their Aether HF ready to email the files to you.",
    report: "A GitHub issue for the project, pre-filled with your last Test session: a free GitHub account is needed. Attach the test's .json from the recordings folder.",
  }[mode];
}

// The choices on offer: the project's folder only once its address is built in.
function shareChoices() {
  const project = $("share-mode").querySelector('option[value="project"]');
  if (project) project.hidden = !projectOpen() && !uploadTarget;
}

function openShareForm(mode = projectOpen() ? "project" : "email", fill = {}) {
  const form = $("share-form");
  form.hidden = false;
  $("btn-share-open").setAttribute("aria-expanded", "true");
  shareChoices();
  $("share-mode").value = mode;
  applyShareMode();
  if (fill.to) $("share-email").value = fill.to;
  if (fill.station != null) $("share-station").value = fill.station;
  if (fill.hours) {
    const select = $("share-hours");
    const hours = String(fill.hours);
    if (![...select.options].some((o) => o.value === hours)) {
      const option = document.createElement("option");
      option.value = hours;
      option.textContent = `${hours} hours`;
      select.append(option);
    }
    select.value = hours;
  }
  // the stations this one has heard or worked, to pick from
  const list = $("share-stations");
  list.replaceChildren();
  const calls = new Set([...sessionList.map((s) => s.remote), ...heardList.map((s) => s.callsign)]);
  for (const call of calls) {
    const option = document.createElement("option");
    option.value = call;
    list.append(option);
  }
  if (fill.note) $("share-note").textContent = fill.note;
  if (fill.audio != null) $("share-audio").checked = fill.audio;
  $("btn-share").focus();
}

function closeShareForm() {
  $("share-form").hidden = true;
  $("btn-share-open").setAttribute("aria-expanded", "false");
}

// A mail link: the desktop shell's opener hands it to the mail program; a browser follows it.
async function openMail(url) {
  const opener = window.__TAURI__?.opener;
  if (opener?.openUrl) {
    await opener.openUrl(url);
    return;
  }
  const a = document.createElement("a");
  a.href = url;
  a.click();
}

function mailto(to, subject, body) {
  return `mailto:${encodeURIComponent(to)}?subject=${encodeURIComponent(subject)}&body=${encodeURIComponent(body)}`;
}

async function showSharedFile(path) {
  const opener = window.__TAURI__?.opener;
  if (opener?.revealItemInDir) {
    try {
      await opener.revealItemInDir(path);
      return true;
    } catch {
      // gone, or not allowed: the path below
    }
  }
  try {
    await navigator.clipboard.writeText(path);
  } catch {
    // shown in the note either way
  }
  return false;
}

async function prepareShare() {
  const mode = shareMode();
  if (mode === "report") {
    await reportTestSession();
    return;
  }
  if (mode === "project") {
    await sendByUpload();
    return;
  }
  const note = $("share-note");
  const email = $("share-email").value.trim();
  const station = $("share-station").value.trim().toUpperCase();
  const hours = Number($("share-hours").value) || 3;
  const me = $("callsign").textContent.trim();
  if (mode === "ask") {
    if (!station) {
      note.textContent = "Whose files? Enter their callsign.";
      $("share-station").focus();
      return;
    }
    const toProject = ownsProject();
    if (!toProject && !email) {
      note.textContent = "Your own email address is needed: it is where their files are to go.";
      $("share-email").focus();
      return;
    }
    if (!toProject) remember(MY_EMAIL_KEY, email);
    const audio = $("share-audio").checked;
    let link = `${PANEL_URL}#share?station=${encodeURIComponent(me)}&hours=${hours}`;
    // the audio is on unless the link says otherwise (the author, 2026-10-10: WC4Y's files
    // came without it); `&audio=1` is still written, for a panel from before that
    link += audio ? "&audio=1" : "&audio=0";
    link += toProject ? "&project=1" : `&to=${encodeURIComponent(email)}`;
    const period = hours === 1 ? "hour" : `${hours} hours`;
    const what = audio
      ? "It is your logs, the summaries of the sessions and their recordings — never what was typed."
      : "It is your logs and the summaries of the sessions — no audio, and never what was typed.";
    const body = [
      "Hi,",
      "",
      `Could you send me your Aether HF files from the last ${period}${audio ? ", with the recordings" : ""}? It is one button.`,
      "",
      "With Aether HF running, open this link — it opens the Log tab with the form filled in:",
      link,
      "",
      toProject
        ? `Then press Send. The files go straight to the Aether project's folder: no email, no attachment. (Or in Aether HF: Log tab > Send files… > "Send my files to the Aether project" > Send.)`
        : `Then press "Prepare email" and attach the zip it shows you. (Or in Aether HF: Log tab > Send files… > "Email my files to someone", to ${email}.)`,
      "",
      what,
      "",
      "73,",
      me,
    ].join("\n");
    try {
      await openMail(mailto("", `Aether HF: your files from our contact (${me} – ${station})`, body));
      note.textContent = `An email to ${station} is open in your mail program: add their address and send it.`;
    } catch (error) {
      note.textContent = `Could not open the mail program (${error.message ?? error}). The link to send them: ${link}`;
    }
    return;
  }
  if (!email) {
    note.textContent = "Who to? Enter their email address.";
    $("share-email").focus();
    return;
  }
  remember(SHARE_TO_KEY, email);
  note.textContent = "Writing the zip…";
  let result;
  try {
    result = await call("share.prepare", {
      hours,
      remote: station || null,
      audio: $("share-audio").checked,
    });
  } catch (error) {
    note.textContent = error.message;
    return;
  }
  const size = sizeOf(result.bytes);
  const sessions = `${result.sessions} recorded session${result.sessions === 1 ? "" : "s"}`;
  const body = [
    "Hi,",
    "",
    `Attached are my Aether HF files from the last ${hours === 1 ? "hour" : `${hours} hours`}${station ? `, sessions with ${station}` : ""}: ${sessions}, the logs and the diagnostic bundle (${result.name}, ${size}).`,
    "",
    "73,",
    result.callsign || me,
  ].join("\n");
  const shown = await showSharedFile(result.path);
  try {
    await openMail(mailto(email, `Aether HF files from ${result.callsign || me}${station ? ` — sessions with ${station}` : ""}`, body));
  } catch {
    // the file is written either way; the note says where
  }
  note.textContent = shown
    ? `Wrote ${result.name} (${size}, ${sessions}). Attach it to the email that opened — its folder is open too — and send.`
    : `Wrote ${result.path} (${size}, ${sessions}); the path is on the clipboard. Attach it to the email that opened, and send.`;
  log(`files for ${email}: ${result.name}, ${size}, ${sessions}`, "info", "share");
}

// A link from another station's request opens the form here, filled in:
// `#share?station=…&hours=…&audio=1` and `&project=1` (send to the project's folder) or
// `&to=…` (email them); an older link's `&up=…&code=…` names its own upload script.
function shareFromLink() {
  const hash = window.location.hash;
  if (!hash.startsWith("#share")) return;
  const params = new URLSearchParams(hash.slice(hash.indexOf("?") + 1));
  try {
    history.replaceState(null, "", window.location.pathname + window.location.search);
  } catch {
    // left in the address bar: harmless
  }
  selectTab($("tab-log"));
  const station = (params.get("station") ?? "").toUpperCase();
  const endpoint = params.get("up") ?? "";
  const code = params.get("code") ?? "";
  uploadTarget = isUploadAddress(endpoint) && /^[A-Za-z0-9_-]{4,64}$/.test(code)
    ? { endpoint, code, to: station }
    : null;
  // on unless the link says `audio=0`: an older link without the key asked for no audio, but
  // a recording without it cannot be analysed, so the box starts ticked either way
  const audio = params.get("audio") !== "0";
  const upload = uploadTarget != null || (params.get("project") === "1" && projectOpen());
  const asked = `${station || "A station"} asked for your files from your sessions with them${audio ? ", with the recordings" : ""}.`;
  openShareForm(upload ? "project" : "email", {
    to: params.get("to") ?? "",
    station,
    hours: Number(params.get("hours")) || 3,
    audio,
    note: upload
      ? `${asked} Press ${uploadTarget ? `Send to ${station}` : "Send"}: the zip goes straight to ${uploadTarget ? "their upload folder" : "the Aether project's folder"}.`
      : `${asked} Check the address, then Prepare email.`,
  });
}

const sizeOf = (bytes) =>
  bytes >= 1048576 ? `${(bytes / 1048576).toFixed(1)} MB` : `${Math.max(1, Math.round(bytes / 1024))} kB`;

// *Send my files to the Aether project* (or an older link's Send to <call>): the daemon writes
// the zip (`share.prepare`) and uploads it (`share.upload`) on a thread of its own; this follows
// `status.upload` until it is done. Email stays the way round when it fails.
async function sendByUpload() {
  const target = uploadDestination();
  const note = $("share-note");
  if (!target) {
    note.textContent = "The project's upload folder is not set up in this version: use Email my files to someone.";
    return;
  }
  const button = $("btn-share");
  const station = $("share-station").value.trim().toUpperCase();
  const hours = Number($("share-hours").value) || 3;
  const audio = $("share-audio").checked;
  const to = target.to || PROJECT_CALL;
  button.disabled = true;
  note.textContent = "Writing the zip…";
  try {
    const prepared = await call("share.prepare", { hours, remote: station || null, audio });
    await call("share.upload", {
      name: prepared.name,
      endpoint: target.endpoint,
      code: target.code,
      note: `${prepared.sessions} recorded session${prepared.sessions === 1 ? "" : "s"} from the last ${hours} h${station ? ` with ${station}` : ""}${audio ? ", with the audio" : ""}.`,
    });
    const bar = $("share-upload-bar");
    const label = $("share-upload-label");
    $("share-upload-progress").hidden = false;
    note.textContent = `Sending ${prepared.name} (${sizeOf(prepared.bytes)}) to ${to}…`;
    for (;;) {
      await new Promise((resolve) => setTimeout(resolve, 500));
      const upload = (await call("status")).upload ?? {};
      const total = upload.total || prepared.bytes;
      bar.value = total ? upload.sent / total : 0;
      label.textContent = `${sizeOf(upload.sent || 0)} of ${sizeOf(total)}`;
      if (upload.state === "done") {
        bar.value = 1;
        note.textContent = `Sent ✓ — ${prepared.name} (${sizeOf(prepared.bytes)}) is in ${upload.to || to}'s folder, and ${upload.to || to} has been told. Thank you.`;
        log(`files sent to ${upload.to || to}: ${prepared.name}, ${sizeOf(prepared.bytes)}`, "info", "share");
        return;
      }
      if (upload.state === "failed") {
        throw new Error(`${upload.error} The zip is kept: Email my files to someone sends it by hand.`);
      }
    }
  } catch (error) {
    note.textContent = error.code === "unknown_method"
      ? "This modem is older than the Send button: update Aether HF, or use Email my files to someone."
      : error.message;
    $("share-upload-progress").hidden = true;
    log(`files not sent to ${to}: ${error.message}`, "warn", "share");
  } finally {
    button.disabled = false;
  }
}

function wireShare() {
  $("btn-share-open").addEventListener("click", () =>
    $("share-form").hidden ? openShareForm() : closeShareForm(),
  );
  $("btn-share-cancel").addEventListener("click", closeShareForm);
  $("share-mode").addEventListener("change", applyShareMode);
  $("btn-share").addEventListener("click", prepareShare);
  $("share-form").addEventListener("keydown", (event) => {
    if (event.key === "Escape") closeShareForm();
  });
  window.addEventListener("hashchange", shareFromLink);
  shareFromLink();
}

let recordingPath = null;
// the last Mark pressed in the running recording, said beside it until the recording ends
let lastMark = null;

// The modem runs even when its keying interface or sound card would not open, so that
// Setup — the screen naming the very port or card at fault — can be reached. It says so
// here, on every tab, because a station that is quietly deaf or mute is worse than one
// that refused to start.
function applyFaults(status) {
  const banner = $("fault-banner");
  const faults = [];
  if (status.radio_stuck) {
    // first: a radio left transmitting is the one fault to act on at once (ADR-0143)
    faults.push(`The radio is still transmitting after Aether released it: ${status.radio_stuck}. If it does not stop, take it out of transmit at the radio.`);
  }
  if (status.ptt_fault) {
    faults.push(`Keying is unavailable — ${status.ptt_fault}. The modem is receiving only and will not transmit: choose the radio interface in Setup, step 2.`);
  }
  if (status.audio_fault) {
    faults.push(`Sound card unavailable — ${status.audio_fault}.`);
  }
  if (status.config_note) {
    faults.push(`Settings from a backup — ${status.config_note}`);
  }
  banner.textContent = faults.join(" ");
  banner.hidden = faults.length === 0;
  banner.title = status.audio_fault
    ? AUDIO_FAULT_TITLE
    : "Why the modem cannot hear or transmit, or which settings it had to start from, and what to do";
  applyAudioMoved(status.audio_card ?? null);
  applyPower(status.power ?? null);
  applyDialMoved(status.dial_moved ?? null);
  applyRadioMode(status.radio_mode ?? null);
}

// ── the radio's power setting against Setup's (ADR-0143) ─────────────
// A Kenwood or a Yaesu on CAT says its power setting; above Power in Setup step 1 it is said
// across every tab. × hides it until the radio's setting or Setup's changes.
const POWER_DISMISSED_KEY = "aether.powerDismissed";

function applyPower(power) {
  const banner = $("power-banner");
  if (!power?.over) {
    banner.hidden = true;
    return;
  }
  const watts = (w) => `${Math.round(w)} W`;
  $("power-banner-text").textContent =
    `The radio is set to ${watts(power.radio_w)}, more than the ${watts(power.setup_w)} in Setup step 1: turn its power down, or correct Power in Setup.`;
  banner.hidden = readStored(POWER_DISMISSED_KEY) === `${power.radio_w}/${power.setup_w}`;
  banner.dataset.pair = `${power.radio_w}/${power.setup_w}`;
}

function wirePower() {
  $("btn-power-dismiss").addEventListener("click", () => {
    writeStored(POWER_DISMISSED_KEY, $("power-banner").dataset.pair || null);
    $("power-banner").hidden = true;
  });
}

// ── the radio moved during a call, a probe or a session (report 24 §6) ─
// Aether never moves the radio during a contact, so a dial that changed then was moved by another
// program or at the radio, and what Aether sent after went out there. Kept until the next contact
// begins; × hides this move.
const DIAL_MOVED_DISMISSED_KEY = "aether.dialMovedDismissed";

function applyDialMoved(moved) {
  const banner = $("dial-moved-banner");
  if (!moved) {
    banner.hidden = true;
    return;
  }
  const mhz = (hz) => `${(hz / 1e6).toFixed(4)} MHz`;
  $("dial-moved-banner-text").textContent =
    `The radio was moved from ${mhz(moved.from_hz)} to ${mhz(moved.to_hz)} during the ${moved.during} with ${moved.remote}, by another program or at the radio: what Aether sent after went out on ${mhz(moved.to_hz)}.`;
  banner.dataset.at = String(moved.at_ms);
  banner.hidden = readStored(DIAL_MOVED_DISMISSED_KEY) === String(moved.at_ms);
}

function wireDialMoved() {
  $("btn-dial-moved-dismiss").addEventListener("click", () => {
    writeStored(DIAL_MOVED_DISMISSED_KEY, $("dial-moved-banner").dataset.at || null);
    $("dial-moved-banner").hidden = true;
  });
}

/// The radio's mode, where the keying interface can ask it: Setup step 2's reading, and a
/// banner on every tab while the radio is in a mode that does not send the audio on the
/// sideband, since nothing is transmitted until it does.
function applyRadioMode(mode) {
  const reading = $("radio-mode-reading");
  reading.textContent = mode ? `Radio: ${mode.mode}` : "";
  const banner = $("mode-banner");
  banner.hidden = !mode || mode.carries;
  if (!mode || mode.carries) return;
  const side = String(mode.sideband ?? "usb").toUpperCase();
  const blocked = "Nothing is transmitted until it is.";
  $("mode-banner-text").textContent = mode.fixing
    ? `The radio is in ${mode.mode}: Aether is setting it to ${mode.setting === "data" ? `${side}'s data mode` : side}. ${blocked}`
    : mode.refused
      ? `The radio is in ${mode.mode} and did not take Aether's change: set it to ${side} or its data mode. ${blocked}`
      : `The radio is in ${mode.mode}: set it to ${side} or its data mode. ${blocked}`;
  $("mode-banner-text").title = mode.refused
    ? `The radio's mode, and why it did not change: ${mode.refused}`
    : "The radio's mode, and what Aether is doing about it";
}

// what the fault banner says of a missing sound card, behind its tooltip
const AUDIO_FAULT_TITLE =
  "The modem has no sound card: it hears nothing and transmits nothing. It tries the card again every few seconds, so plugging it back in is enough, with no restart. " +
  "A radio interface in another USB port is a new device to Windows: the modem finds it when its name differs only by Windows' number (2- …), and otherwise Setup step 2 names it. " +
  "Windows gives a new device its own settings: in Sound settings set its format to 48000 Hz, set its input level, and turn off exclusive mode and audio enhancements.";

// the moved devices the operator put away with ×: shown again when they change
let audioMovedDismissed = null;

/// The configured devices in use under another name (ADR-0137): said, with Keep to save them.
function applyAudioMoved(card) {
  const moved = card?.fault ? [] : card?.moved ?? [];
  const banner = $("audio-moved-banner");
  banner.hidden = moved.length === 0 || JSON.stringify(moved) === audioMovedDismissed;
  if (moved.length === 0) return;
  $("audio-moved-text").textContent = `Sound card in another USB port: ${moved
    .map((m) => `${m.found} in place of ${m.configured}`)
    .join(", ")}`;
  $("btn-audio-keep").dataset.moved = JSON.stringify(moved);
}

/// Save the devices found under another name, as Setup step 2 would.
async function keepMovedAudio() {
  const moved = JSON.parse($("btn-audio-keep").dataset.moved ?? "[]");
  const changes = {};
  for (const m of moved) changes[m.direction === "input" ? "audio.input" : "audio.output"] = m.found;
  if (Object.keys(changes).length === 0) return;
  try {
    const answer = await call("config.set", changes);
    log(`sound card saved: ${moved.map((m) => m.found).join(", ")}. ${await applied(answer)}`);
  } catch (error) {
    log(error.message, true);
  }
}

let recordingsDir = null;

function applyRecordingsDir(dir) {
  recordingsDir = dir;
  const line = $("recordings-dir");
  line.textContent = dir ?? "set a recordings folder, or none is written";
  line.title = dir ?? "Where recordings and their reports are written on this machine";
  const have = Boolean(dir);
  $("btn-open-recordings").disabled = !have;
  $("btn-copy-recordings").disabled = !have;
}

// Under the desktop shell the opener shows the folder: it may open the folder the shell
// itself puts recordings in (its capability names that one, and only as a folder, so no
// file in it can be launched from here), and it may always show a file in its folder — the
// newest recording, or a folder of the operator's own choosing within its parent. Only a
// plain browser, which can do neither, gets the path on the clipboard, and says so.
async function openRecordingsFolder() {
  if (!recordingsDir) return;
  const note = $("record-note");
  const opener = window.__TAURI__?.opener;
  if (opener?.openPath) {
    try {
      await opener.openPath(recordingsDir);
      note.textContent = "";
      return;
    } catch {
      // a folder of the operator's own choosing: shown in its parent below
    }
  }
  if (opener?.revealItemInDir) {
    for (const item of [await newestRecording(), recordingsDir]) {
      if (!item) continue;
      try {
        await opener.revealItemInDir(item);
        note.textContent = "";
        return;
      } catch {
        // gone since, or not there: try the next
      }
    }
  }
  await copyRecordingsPath(true);
}

/// The newest recording's audio, from the session history: the file to show the folder at.
async function newestRecording() {
  try {
    const { sessions = [] } = await call("sessions.list");
    const name = sessions.find((s) => s.recording)?.recording;
    if (!name) return null;
    const separator = recordingsDir.includes("\\") ? "\\" : "/";
    return `${recordingsDir.replace(/[\\/]+$/, "")}${separator}${name}.wav`;
  } catch {
    return null;
  }
}

async function copyRecordingsPath(fallback = false) {
  if (!recordingsDir) return;
  try {
    await navigator.clipboard.writeText(recordingsDir);
    $("record-note").textContent = fallback
      ? "This build cannot open the folder for you — the path is on the clipboard; paste it into your file manager."
      : "Recordings folder path copied.";
  } catch {
    $("record-note").textContent = recordingsDir;
  }
}

// A message ends its line, so the other end shows each message on a line of its own —
// with the time it arrived — instead of running them together: the link is a byte stream
// and carries no message boundaries of its own.
async function sendOutgoing() {
  const box = $("outgoing");
  const text = box.value;
  if (!text.trim()) return;
  if ($("btn-send").disabled) {
    $("send-note").textContent = "Connect to a station first — the text stays here.";
    return;
  }
  const message = /[\r\n]$/.test(text) ? text : `${text}\n`;
  const bytes = new TextEncoder().encode(message).length;
  // the modem follows the message under this reference and says, in a `sent` event, when
  // the other station has all of it
  const ref = `p${Date.now().toString(36)}${Math.random().toString(36).slice(2, 8)}`;
  // The line is taken at once and the message shown on its way: what is typed while the
  // modem answers starts the next line. Cleared only after the answer, a quick typist's
  // next words were sent glued to the last message.
  box.value = "";
  fitComposer();
  const entry = {
    ref,
    at: Date.now(),
    to: lastRemote ?? "",
    text: message.replace(/\r?\n$/, ""),
    bytes,
    state: "pending",
  };
  addSent(entry);
  const ok = await act(() => call("send", { data: toBase64(message), ref }), `queued ${bytes} bytes`);
  if (!ok) {
    // not taken: the text goes back on the line, ahead of anything typed since, and the
    // message comes off the list
    sentEntries = sentEntries.filter((e) => e !== entry);
    saveSent();
    renderSent();
    box.value = text + box.value;
    fitComposer();
  }
}

// ── the Send box ─────────────────────────────────────────────────────
// What this station sends stays in the Send box, above the line being typed: each message
// with the time it went, in the accent colour, and a mark for what became of it — … on its
// way, ✓ once the other station has all of it (the modem's `sent` event, from the link's
// acknowledgements in order), ✗ if the session ended first. It used to vanish from the box
// the moment it was queued; the author asked for it to stay there, not in a box of its own
// (2026-09-25). Kept in this browser (the last two hundred): the daemon's log records that
// text was sent, delivered or not, and how much, never the text itself, and Clear takes
// nothing back from the session or its recording.

const SENT_KEY = "aether.sent";
/** The station of the session the text went to: the one the status last named. */
let lastRemote = null;
const SENT_KEEP = 200;
let sentEntries = [];

function loadSent() {
  try {
    const kept = JSON.parse(localStorage.getItem(SENT_KEY) ?? "[]");
    sentEntries = Array.isArray(kept) ? kept.slice(-SENT_KEEP) : [];
  } catch {
    sentEntries = [];
  }
  renderSent();
}

function saveSent() {
  try {
    localStorage.setItem(SENT_KEY, JSON.stringify(sentEntries.slice(-SENT_KEEP)));
  } catch {
    // private window or blocked storage: the list lives until the page does
  }
}

function addSent(entry) {
  sentEntries.push(entry);
  if (sentEntries.length > SENT_KEEP) sentEntries = sentEntries.slice(-SENT_KEEP);
  saveSent();
  renderSent();
}

const SENT_MARK = { pending: "…", delivered: "✓", failed: "✗", unknown: "?" };

function sentVerdict(entry) {
  const to = entry.to || "the other station";
  switch (entry.state) {
    case "pending":
      return `on its way — ${to} does not have all of it yet`;
    case "delivered":
      return `delivered: ${to} has all of it`;
    case "failed":
      return `not delivered: ${entry.reason || "the session ended first"}`;
    default:
      return "no word from the modem on this one: it restarted, or this window was closed when it was settled";
  }
}

function renderSent() {
  const pane = $("sent-log");
  pane.replaceChildren(
    ...sentEntries.map((entry) => {
      const line = document.createElement("div");
      line.className = "tx-line";
      // entries kept by beta.58 had no state: they were queued, and nothing more is known
      const state = entry.state ?? "unknown";
      line.dataset.state = state;
      const when = document.createElement("span");
      when.className = "when";
      when.textContent = `${new Date(entry.at).toLocaleTimeString()}  `;
      const body = document.createElement("span");
      body.className = "tx-text";
      body.textContent = entry.text;
      const mark = document.createElement("span");
      mark.className = "tx-mark";
      mark.textContent = SENT_MARK[state] ?? "";
      mark.setAttribute("aria-label", sentVerdict({ ...entry, state }));
      const to = entry.to ? ` to ${entry.to}` : "";
      line.title = `Sent${to} at ${new Date(entry.at).toLocaleString()}, ${entry.bytes} bytes — ${sentVerdict({ ...entry, state })}`;
      line.append(when, body, mark);
      return line;
    }),
  );
  pane.scrollTop = pane.scrollHeight;
}

/** The modem settled a message: the other station has all of it, or the session ended. */
function onSent(data) {
  const entry = sentEntries.find((e) => e.ref && e.ref === data.ref);
  if (!entry) return;
  entry.state = data.delivered ? "delivered" : "failed";
  entry.reason = data.reason ?? null;
  saveSent();
  renderSent();
}

/**
 * A `sent` event missed — the window was reloaded, or the modem restarted — is looked up in
 * the status: a message the modem still follows stays on its way, one it settled lately
 * takes that verdict, and one it has no word of is marked unknown. A message queued in the
 * last few seconds is left alone: a status asked for before it was sent would not know it.
 */
function reconcileSent(status) {
  const sent = status.sent;
  if (!sent) return;
  const pending = new Set(sent.pending ?? []);
  const recent = new Map((sent.recent ?? []).map((d) => [d.ref, d]));
  let changed = false;
  for (const entry of sentEntries) {
    if (entry.state !== "pending" || !entry.ref || Date.now() - entry.at < 5000) continue;
    const settled = recent.get(entry.ref);
    if (settled) {
      entry.state = settled.delivered ? "delivered" : "failed";
      entry.reason = settled.reason ?? null;
      changed = true;
    } else if (!pending.has(entry.ref)) {
      entry.state = "unknown";
      changed = true;
    }
  }
  if (changed) {
    saveSent();
    renderSent();
  }
}

/** The typing line grows with what is typed, a few lines at most, and says when it is empty. */
function fitComposer() {
  const box = $("outgoing");
  box.style.height = "auto";
  box.style.height = `${box.scrollHeight}px`;
  $("composer-input").dataset.empty = String(box.value === "");
}

/** Put the cursor on the typing line when a session comes up and nothing else has it. */
function focusComposer() {
  const onSession = $("tab-session").getAttribute("aria-selected") === "true";
  const free = !document.activeElement || document.activeElement === document.body;
  if (onSession && free) $("outgoing").focus();
}

async function copySent() {
  const text = sentEntries.map((entry) => entry.text).join("\n");
  try {
    await navigator.clipboard.writeText(text);
    $("send-note").textContent = "Sent text copied.";
  } catch {
    $("send-note").textContent = "Could not copy — select the text and press Ctrl+C.";
  }
}

function clearSent() {
  sentEntries = [];
  saveSent();
  renderSent();
}

// the messages, a line each, without the times in the gutter
async function copyReceived() {
  const text = [...$("incoming").children]
    .map((line) => line.querySelector(".rx-text")?.textContent ?? line.textContent)
    .join("\n");
  try {
    await navigator.clipboard.writeText(text);
    $("send-note").textContent = "Received text copied.";
  } catch {
    $("send-note").textContent = "Could not copy — select the text and press Ctrl+C.";
  }
}

function applyRecording(recording) {
  const was = recordingPath;
  recordingPath = recording?.path ?? null;
  if (recordingPath !== was) lastMark = null;
  const button = $("btn-record");
  button.textContent = recordingPath ? "Stop and save" : "Start recording";
  button.title = recordingPath
    ? "Stop recording and save the file"
    : "Start saving the radio's audio to a file; press again to stop and save";
  button.classList.toggle("danger", Boolean(recordingPath));
  $("btn-mark").disabled = !recordingPath;
  if (recordingPath) {
    const name = recordingPath.split(/[\\/]/).pop();
    const parts = [`● Recording ${name} — ${Math.round(recording.seconds)} s`];
    // what the radio itself said, read between sessions over CAT, rigctld or FLRig
    if (recording.reads_meter && recording.meter_readings > 0) {
      parts.push(`S-meter read ${recording.meter_readings} times`);
    }
    if (recording.marks > 0) {
      parts.push(lastMark ?? `${recording.marks} ${recording.marks === 1 ? "mark" : "marks"}`);
    }
    $("record-note").textContent = parts.join(" · ");
  } else if ($("record-note").textContent.startsWith("●")) {
    $("record-note").textContent = "";
  }
}

// a recording's time as minutes and seconds, as a stopwatch shows it
function recordingClock(seconds) {
  const whole = Math.max(0, Math.round(seconds));
  return `${Math.floor(whole / 60)}:${String(whole % 60).padStart(2, "0")}`;
}

async function markRecording() {
  try {
    const marked = await call("record.mark");
    lastMark = `mark ${marked.mark} at ${recordingClock(marked.t_s)}`;
    log(`recording: ${lastMark}`);
    refreshStatus();
  } catch (error) {
    $("record-note").textContent = error.message;
  }
}

async function toggleRecording() {
  if (recordingPath) {
    try {
      const summary = await call("record.stop");
      $("record-note").textContent =
        `Saved ${summary.wav.split(/[\\/]/).pop()}: ${Math.round(summary.seconds)} s, ${summary.frames} frames, ${summary.decoded} decoded.`;
      log(`recording saved: ${summary.wav}`);
    } catch (error) {
      $("record-note").textContent = error.message;
    }
    applyRecording(null);
    refreshStatus();
    return;
  }
  const notes = $("record-notes").value.trim();
  try {
    const started = await call("record.start", notes ? { notes } : {});
    log(`recording ${started.path}`);
    applyRecording({ path: started.path, seconds: 0 });
  } catch (error) {
    $("record-note").textContent = error.message;
  }
}

// A lamp says its state in words as well as in colour, for a screen reader and for
// anyone who cannot tell the colours apart.
function setLamp(id, on, label) {
  const lamp = $(id);
  lamp.classList.toggle("on", on);
  if (lamp.getAttribute("aria-label") !== label) lamp.setAttribute("aria-label", label);
  // the same words on hover: a lamp that lights for a reason should say the reason
  if (lamp.title !== label) lamp.title = label;
}

// The received pane shows reconstructed user text only. Payload bytes are decoded as
// UTF-8 with a strict, streaming decoder: a partial character at a frame boundary is
// held for the next frame, but a byte sequence that is not text — a binary or corrupted
// stream — throws rather than rendering as replacement-character soup, and is reported
// as a count instead. This is what keeps garbage out of the message window.
let rxDecoder = null;
let rxDropped = 0;
// The line text is being added to, or null once the last one has ended. A line ends at a
// line break (CR LF, CR or LF; a CR LF split between two frames is one break), and every
// message this panel sends ends with one, so each message starts a line with its own time.
let rxLine = null;
let rxCarriageReturn = false;
let rxNoteAt = 0;

function resetReceived() {
  rxDecoder = new TextDecoder("utf-8", { fatal: true });
  rxDropped = 0;
  rxLine = null;
  rxCarriageReturn = false;
}

// A line where a session begins, so one conversation is not read as the end of the last.
function markSession(remote) {
  const pane = $("incoming");
  const mark = document.createElement("div");
  mark.className = "rx-session";
  mark.textContent = `── ${remote} · ${new Date().toLocaleTimeString()} ──`;
  pane.append(mark);
  rxLine = null;
  pane.scrollTop = pane.scrollHeight;
}

// Empty the window. The session and the decoder go on: a message half arrived still
// finishes, on a line of its own.
function clearReceived() {
  $("incoming").replaceChildren();
  rxLine = null;
}

function onReceivedData(base64) {
  const bytes = bytesFromBase64(base64);
  if (!bytes || bytes.length === 0) return;
  if (!rxDecoder) resetReceived();
  let text;
  try {
    text = rxDecoder.decode(bytes, { stream: true });
  } catch {
    // not text: a compressed or binary stream, or a corrupted one. Never render it.
    rxDropped += bytes.length;
    rxDecoder = new TextDecoder("utf-8", { fatal: true });
    noteDropped();
    return;
  }
  if (text) appendReceived(text);
}

function appendReceived(text) {
  const pane = $("incoming");
  // keep the reader's place and any selection if they have scrolled up to read
  const atBottom = pane.scrollTop + pane.clientHeight >= pane.scrollHeight - 4;
  let body = text;
  if (rxCarriageReturn && body.startsWith("\n")) body = body.slice(1);
  rxCarriageReturn = body.endsWith("\r");
  const parts = body.replace(/\r\n?/g, "\n").split("\n");
  parts.forEach((part, index) => {
    if (index > 0) rxLine = null; // a line break ended the line before
    if (part === "" && index === parts.length - 1) return; // the next text starts a line
    if (!rxLine) rxLine = newReceivedLine(pane, part !== "");
    rxLine.append(part);
  });
  if (atBottom) pane.scrollTop = pane.scrollHeight;
}

// A new line of received text: the time it began to arrive in the gutter (a blank line has
// none), and the note that says text has come, once for a flurry of lines.
function newReceivedLine(pane, stamped) {
  const line = document.createElement("div");
  line.className = "rx-line";
  if (stamped) {
    const when = document.createElement("span");
    when.className = "when";
    when.textContent = `${new Date().toLocaleTimeString()}  `;
    line.append(when);
  }
  const body = document.createElement("span");
  body.className = "rx-text";
  line.append(body);
  pane.append(line);
  if (stamped && $("rx-sound").checked && Date.now() - rxNoteAt > 1500) {
    rxNoteAt = Date.now();
    playReceivedNote();
  }
  return body;
}

// one short high note: not either of the session chime's two-note figures
function playReceivedNote() {
  playNotes([[1175, 0]], 0.22, 0.18);
}

function noteDropped() {
  const pane = $("incoming");
  let tag = pane.lastElementChild;
  if (!tag || !tag.classList.contains("rx-drop")) {
    tag = document.createElement("div");
    tag.className = "rx-drop";
    pane.appendChild(tag);
  }
  tag.textContent = `[${rxDropped} bytes of non-text data were not shown]`;
  rxLine = null;
  pane.scrollTop = pane.scrollHeight;
}

/// The form's answers as a configuration file, for somebody editing one by hand.
function asToml(changes) {
  const quote = (value) => `"${value}"`;
  const lines = [`callsign = ${quote(changes.callsign ?? "N0CALL")}`, "", "[audio]"];
  for (const [key, name] of [
    ["audio.input", "input"],
    ["audio.output", "output"],
  ]) {
    lines.push(
      changes[key]
        ? `${name} = ${quote(changes[key])}`
        : `# ${name} = "…"   # system default`,
    );
  }
  lines.push(`tx_level = ${changes["audio.tx_level"] ?? 0.25}`, "", "[ptt]");
  if (changes["ptt.kind"] === "host") {
    lines.push(`kind = "host"`, `lead_ms = ${changes["ptt.lead_ms"] ?? 150}`);
  } else if (changes["ptt.kind"] === "rigctld") {
    lines.push(`kind = "rigctld"`, `address = ${quote(changes["ptt.address"] ?? "127.0.0.1:4532")}`);
  } else if (changes["ptt.kind"] === "flrig") {
    lines.push(`kind = "flrig"`, `address = ${quote(changes["ptt.address"] ?? "127.0.0.1:12345")}`);
  } else if (changes["ptt.kind"] === "cm108") {
    lines.push(
      `kind = "cm108"`,
      `device = ${quote(changes["ptt.device"])}`,
      `gpio = ${changes["ptt.gpio"] ?? 3}`,
    );
  } else if (changes["ptt.kind"] === "cat") {
    lines.push(
      `kind = "cat"`,
      `port = ${quote(changes["ptt.port"])}`,
      `protocol = ${quote(changes["ptt.protocol"])}`,
      `baud = ${changes["ptt.baud"]}`,
    );
    if (changes["ptt.civ_address"] != null) lines.push(`civ_address = ${changes["ptt.civ_address"]}`);
  } else if (changes["ptt.port"]) {
    lines.push(
      `kind = "serial"`,
      `port = ${quote(changes["ptt.port"])}`,
      `line = ${quote(changes["ptt.line"] ?? "rts")}`,
    );
  } else {
    lines.push(`kind = "none"   # VOX, or receive only`);
  }
  if (changes["operator.grid"] || changes["operator.rig"] || changes["operator.antenna"] || changes["operator.power_w"] != null) {
    lines.push("", "[operator]");
    if (changes["operator.grid"]) lines.push(`grid = ${quote(changes["operator.grid"])}`);
    if (changes["operator.rig"]) lines.push(`rig = ${quote(changes["operator.rig"])}`);
    if (changes["operator.power_w"] != null) lines.push(`power_w = ${changes["operator.power_w"]}`);
    if (changes["operator.antenna"]) lines.push(`antenna = ${quote(changes["operator.antenna"])}`);
  }
  lines.push("", "[radio]", "max_key_s = 30.0", "wait_for_clear = true");
  return lines.join("\n");
}

// ── base64, the way the control API uses it ─────────────────────────

function toBase64(text) {
  const bytes = new TextEncoder().encode(text);
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary);
}

function bytesFromBase64(text) {
  try {
    const binary = atob(text);
    return Uint8Array.from(binary, (c) => c.charCodeAt(0));
  } catch {
    return null;
  }
}

function clearNote(id) {
  const el = $(id);
  el.textContent = "";
  delete el.dataset.state;
}

// ── the splash ──────────────────────────────────────────────────────
//
// The logo, briefly, when the panel first opens — and not again on every reconnect after a
// restart, which is a plain refresh of the same instrument. A reader who has asked for less
// motion gets the mark for a moment and no fade.

function splash() {
  const overlay = $("splash");
  if (!overlay) return;
  let seen = false;
  try {
    seen = sessionStorage.getItem("aether-splashed") === "1";
    sessionStorage.setItem("aether-splashed", "1");
  } catch {
    // storage may be unavailable; the splash is then shown, which is the harmless case
  }
  if (seen) {
    overlay.remove();
    return;
  }
  const reduced = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
  // long enough to read the credit under the mark
  const dwell = reduced ? 1800 : 2600;
  setTimeout(() => {
    overlay.classList.add("gone");
    setTimeout(() => overlay.remove(), reduced ? 0 : 300);
  }, dwell);
}

splash();
wire();
setLink(false);
connect();
// under the splash, once the first status has laid the tab out
setTimeout(openWindow, 1500);
