// SPDX-License-Identifier: MIT OR Apache-2.0
// The panel's own checks: the real panel in headless Chrome, fed the manual's made-up station
// (screens.mjs), and what an operator reads asserted rather than photographed.
//
//     node tools/manual/panel_check.mjs
//
// Each check opens one of the manual's scenes and asks the page for the problems it finds; any
// problem fails the run. They hold what report 22 changed (2026-11-25): the settings an external
// program sets greyed beside what is in use, the Mode tile's two rows, the speed chart's lines
// both ways, and the banner for a held DISCONNECT. Needs what screens.mjs needs: Node 22 or
// later, Chrome or Chromium ($CHROME names one) and uv.

import {EXTERNAL_CALL, ME, SCENES, Cdp, launch, openScene, serve, sleep} from "./screens.mjs";
import {rm} from "node:fs/promises";

/// The held DISCONNECT in a small view (KK4ODA, 2026-11-25: not seen in Compact): shown, on
/// screen and under the header's display, not over it; its × hides it, and a new held
/// DISCONNECT (another time) shows it again. The status is read every 5 s, so it waits 6.
const HELD_COMPACT = `(async () => {
  const out = [], $ = (id) => document.getElementById(id);
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const held = $("held-banner"), x = $("btn-held-dismiss");
  if (!document.body.classList.contains("compact")) out.push("the page is not in a small view");
  const box = held.getBoundingClientRect();
  if (held.hidden || box.height === 0) out.push("the held banner is hidden");
  if (box.bottom > innerHeight) out.push("the held banner ends at " + Math.round(box.bottom) + " px, under the window's " + innerHeight);
  const well = document.querySelector(".well-row").getBoundingClientRect();
  if (box.top < well.bottom - 1) out.push("the held banner starts at " + Math.round(box.top) + " px, over the display well ending at " + Math.round(well.bottom));
  if (!x || x.tagName !== "BUTTON") return out.concat(["the held banner has no dismiss button"]);
  if (x.getAttribute("aria-label") !== "Dismiss" || !x.title) out.push("its × has no name or tooltip");
  const xb = x.getBoundingClientRect();
  if (xb.width === 0 || xb.right > innerWidth) out.push("its × is not on screen");
  x.click();
  await sleep(6000);
  if (!held.hidden) out.push("the held banner came back after its × for the same disconnect");
  if ($("session-banner").hidden) out.push("the session banner went with it");
  window.__screens.held = Date.now();
  await sleep(6000);
  if (held.hidden) out.push("a new held disconnect does not show after the last one was dismissed");
  return out;
})()`;

/// A new profile from a preset (2026-11-29): *New from a preset…* opens the name form on the
/// first preset with its name filled in, a typed name is kept when the preset changes, *New
/// profile…* starts from the defaults, and OK asks `profile.create` with the preset's id.
const FROM_PRESET = `(async () => {
  const out = [], $ = (id) => document.getElementById(id);
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const sent = [];
  const send = WebSocket.prototype.send;
  WebSocket.prototype.send = function (text) {
    sent.push(JSON.parse(text));
    return send.call(this, text);
  };
  const row = $("profile-preset-row"), select = $("profile-preset"), name = $("profile-name");
  const button = $("profile-from-preset");
  if (!button) return ["the More menu has no New from a preset"];
  if (button.disabled) out.push("New from a preset is greyed with presets to offer");
  if (!button.title) out.push("New from a preset has no tooltip");
  button.click();
  await sleep(300);
  if (row.hidden || $("profile-name-form").hidden) out.push("the form is not open");
  const options = [...select.options];
  if (options.length < 2 || options[0].value !== "")
    out.push("Start from lists " + options.map((o) => o.textContent).join(", "));
  if (options.some((o) => !o.title)) out.push("a Start from option has no tooltip");
  const first = options[1], second = options[2];
  if (select.value !== first.value) out.push("the form opened on '" + select.value + "', not the first preset");
  if (name.value !== first.textContent) out.push("the name reads '" + name.value + "', not the preset's");
  if (!select.title.startsWith(first.title)) out.push("the list's tooltip is not the preset's description");
  select.value = second.value;
  select.dispatchEvent(new Event("change"));
  if (name.value !== second.textContent) out.push("the name did not follow the preset: '" + name.value + "'");
  name.value = "Mail from the truck";
  select.value = first.value;
  select.dispatchEvent(new Event("change"));
  if (name.value !== "Mail from the truck") out.push("a typed name was replaced by '" + name.value + "'");
  $("profile-name-ok").click();
  await sleep(500);
  const create = sent.find((r) => r.method === "profile.create");
  if (!create) out.push("OK sent no profile.create");
  else if (create.params.preset !== first.value || create.params.name !== "Mail from the truck")
    out.push("profile.create was asked " + JSON.stringify(create.params));
  if (!row.hidden) out.push("Start from stays open after OK");
  $("profile-new").click();
  await sleep(300);
  if (row.hidden) out.push("New profile has no Start from");
  if (select.value !== "") out.push("New profile starts from '" + select.value + "', not the defaults");
  if (name.value !== "") out.push("New profile's name reads '" + name.value + "'");
  $("profile-name-cancel").click();
  $("profile-save-as").click();
  await sleep(300);
  if (!row.hidden) out.push("Save as shows Start from");
  $("profile-name-cancel").click();
  WebSocket.prototype.send = send;
  return out;
})()`;

/// Debug mode's window when the modem goes (Barry's first start on a Mac, 2026-12-07: the
/// daemon answered once, went, and the window held every tab, its buttons answering only
/// "not connected to the modem"): it closes, no modal window is left over the panel, and it
/// asks again once the modem is back. The panel tries again 0.5, 1 and 2 s apart, so 5 s.
const DEBUG_LOST = `(async () => {
  const out = [], $ = (id) => document.getElementById(id);
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const dialog = $("debug-dialog");
  if (!dialog.open) return ["the debug window is not open before the modem goes"];
  window.__screens.modemGone();
  await sleep(500);
  if (dialog.open) out.push("the debug window stays open with the modem gone");
  if (document.querySelector("dialog:modal")) out.push("a modal window is left over the panel");
  if ($("strip-state").textContent.trim() !== "Not connected")
    out.push("the header reads '" + $("strip-state").textContent.trim() + "', not Not connected");
  window.__screens.modemBack();
  await sleep(5000);
  if (!dialog.open) out.push("the debug window does not ask again once the modem is back");
  return out;
})()`;

/// Problems found by an expression run in the page: each returns a list of sentences.
const CHECKS = [
  {
    scene: "debug-mode",
    what: "debug mode's window lets go of the panel when the modem goes, and asks again when it is back",
    page: DEBUG_LOST,
  },
  {
    scene: "setup",
    what: "a new profile from a preset: the form, the name it offers, and what OK asks the modem",
    page: FROM_PRESET,
  },
  {
    scene: "varac",
    what: "Scans channels: greyed while External programs is off, and a tick is a change to save",
    page: `(async () => {
      const out = [], $ = (id) => document.getElementById(id);
      const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
      const on = $("host-enabled"), scans = $("host-scans");
      if (!scans) return ["Setup step 5 has no Scans channels box"];
      if (on.checked) out.push("the scene has External programs on");
      if (!scans.disabled) out.push("Scans channels is not greyed while External programs is off");
      if (!scans.title || !scans.closest("label").title) out.push("Scans channels has no tooltip");
      on.click();
      await sleep(300);
      if (scans.disabled) out.push("Scans channels stays greyed with External programs on");
      scans.click();
      await sleep(300);
      const note = $("setup-unsaved").textContent;
      if (!note.includes("scans channels")) out.push("the unsaved note reads '" + note + "'");
      return out;
    })()`,
  },
  {
    scene: "setup-external",
    what: "an external program's callsign and bandwidth: Aether's own greyed, what is in use beside them",
    page: `(() => {
      const out = [], $ = (id) => document.getElementById(id);
      const call = $("wz-call"), callNote = $("wz-call-note");
      if (!call.classList.contains("in-use-elsewhere")) out.push("the callsign is not greyed");
      if (call.value !== ${JSON.stringify(ME)})
        out.push("the callsign shows " + call.value + ", not Aether's own");
      if (!callNote.textContent.trim().startsWith(${JSON.stringify(`In use: ${EXTERNAL_CALL}`)}))
        out.push("the callsign's note reads '" + callNote.textContent.trim() + "'");
      const bw = $("radio-bandwidth"), bwNote = $("radio-bandwidth-note");
      if (!bw.classList.contains("in-use-elsewhere")) out.push("the bandwidth is not greyed");
      if (bw.value !== "500") out.push("the bandwidth shows " + bw.value + ", not Aether's own 500");
      if (bwNote.hidden || !bwNote.textContent.trim().startsWith("In use: 2300 Hz"))
        out.push("the bandwidth's note reads '" + bwNote.textContent.trim() + "'");
      if (!$("bw-chip").textContent.includes("external"))
        out.push("the header's chip reads '" + $("bw-chip").textContent.trim() + "'");
      return out;
    })()`,
  },
  {
    scene: "setup",
    what: "no external program: nothing greyed, the callsign's note says what it is for",
    page: `(() => {
      const out = [], $ = (id) => document.getElementById(id);
      if ($("wz-call").classList.contains("in-use-elsewhere")) out.push("the callsign is greyed");
      if ($("wz-call-note").textContent.trim() !== "(for Aether standalone use)")
        out.push("the callsign's note reads '" + $("wz-call-note").textContent.trim() + "'");
      if ($("radio-bandwidth").classList.contains("in-use-elsewhere"))
        out.push("the bandwidth is greyed");
      const note = $("radio-bandwidth-note");
      if (!note.hidden && note.textContent.trim()) out.push("the bandwidth has a note: " + note.textContent);
      return out;
    })()`,
  },
  {
    scene: "status",
    what: "a session both ways: the Mode tile's two rows and the speed chart's two lines",
    page: `(() => {
      const out = [], $ = (id) => document.getElementById(id);
      const labels = [...document.querySelectorAll("#mode-tile .mode-rows .dir")]
        .map((e) => e.textContent.trim());
      if (labels.join("|") !== "Sending|Receiving") out.push("the Mode tile's rows are " + labels.join(", "));
      for (const id of ["v-mode-send", "v-mode-recv"]) {
        if (!/^\\d+$/.test($(id).textContent.trim())) out.push(id + " reads '" + $(id).textContent + "'");
      }
      // the lines over the latest minutes: pixels near each way's state colour in the plot's
      // right quarter, clear of the legend's swatches (which sit top left, as high as the lines)
      const canvas = $("chart-speed");
      const ctx = canvas.getContext("2d");
      const {width, height} = canvas;
      const left = Math.round(width * 0.75);
      const pixels = ctx.getImageData(left, 0, width - left, height).data;
      const style = getComputedStyle(document.body);
      const rgb = (name) => {
        const probe = document.createElement("span");
        probe.style.color = style.getPropertyValue(name).trim();
        document.body.append(probe);
        const m = getComputedStyle(probe).color.match(/\\d+(\\.\\d+)?/g).map(Number);
        probe.remove();
        return m.slice(0, 3);
      };
      const near = ([r, g, b]) => {
        let n = 0;
        for (let i = 0; i < pixels.length; i += 4) {
          if (pixels[i + 3] > 100 && Math.abs(pixels[i] - r) < 40 && Math.abs(pixels[i + 1] - g) < 40
              && Math.abs(pixels[i + 2] - b) < 40) n++;
        }
        return n;
      };
      const tx = near(rgb("--status-tx")), rx = near(rgb("--status-rx"));
      if (tx < 100) out.push("the 'sending at' line has " + tx + " pixels in the plot");
      if (rx < 100) out.push("the 'receiving at' line has " + rx + " pixels in the plot");
      return out;
    })()`,
  },
  {
    scene: "status",
    what: "a session with nothing moving: Sending's next rung in the tile's numerals, no state colour, the header's rung shown; a dash and no header rung after it",
    page: `(async () => {
      const out = [], $ = (id) => document.getElementById(id);
      const look = (id) => {
        const c = getComputedStyle($(id));
        return [c.fontFamily, c.fontWeight, c.fontSize, c.fontStyle, c.fontVariantNumeric, c.color].join(" | ");
      };
      const sending = look("v-mode-send");
      window.__screens.metrics({sending_rung: null, receiving_rung: null, mode: 3});
      await new Promise((done) => setTimeout(done, 300));
      const cell = $("v-mode-send"), name = $("v-mode-send-name");
      if (cell.textContent.trim() !== "3") out.push("in a session, Sending reads '" + cell.textContent + "', not the rung alone");
      if (!name.textContent.startsWith("next · ")) out.push("its name reads '" + name.textContent + "'");
      if (look("v-mode-send") !== sending)
        out.push("the next rung is drawn '" + look("v-mode-send") + "', the sending rung '" + sending + "'");
      const style = getComputedStyle(document.body);
      const probe = document.createElement("span");
      document.body.append(probe);
      const colours = ["--status-tx", "--status-rx", "--status-busy", "--status-warning", "--status-error", "--status-link"]
        .map((t) => style.getPropertyValue(t).trim()).filter(Boolean).map((v) => {
          probe.style.color = v;
          return getComputedStyle(probe).color;
        });
      probe.remove();
      for (const id of ["v-mode-send", "v-mode-send-name"]) {
        if (colours.includes(getComputedStyle($(id)).color)) out.push(id + " is drawn in a state colour");
      }
      const rung = $("strip-rung");
      if (rung.hidden || getComputedStyle(rung).display === "none")
        out.push("in a session, the header's rung is hidden");
      window.__screens.metrics({link: null});
      await new Promise((done) => setTimeout(done, 300));
      if (!rung.hidden || getComputedStyle(rung).display !== "none")
        out.push("after the session, the header's rung reads '" + rung.textContent + "'");
      if (cell.textContent.trim() !== "—") out.push("after the session, Sending reads '" + cell.textContent + "'");
      if (name.textContent) out.push("after the session, its name reads '" + name.textContent + "'");
      return out;
    })()`,
  },
  {
    scene: "status",
    with: {storage: {"aether.theme": "light"}},
    what: "the light theme, a session with nothing moving: Sending's next rung in the tile's numerals, no state colour, the header's rung shown; a dash and no header rung after it",
    page: `(async () => {
      const out = [], $ = (id) => document.getElementById(id);
      const look = (id) => {
        const c = getComputedStyle($(id));
        return [c.fontFamily, c.fontWeight, c.fontSize, c.fontStyle, c.fontVariantNumeric, c.color].join(" | ");
      };
      const sending = look("v-mode-send");
      window.__screens.metrics({sending_rung: null, receiving_rung: null, mode: 3});
      await new Promise((done) => setTimeout(done, 300));
      const cell = $("v-mode-send"), name = $("v-mode-send-name");
      if (cell.textContent.trim() !== "3") out.push("in a session, Sending reads '" + cell.textContent + "', not the rung alone");
      if (!name.textContent.startsWith("next · ")) out.push("its name reads '" + name.textContent + "'");
      if (look("v-mode-send") !== sending)
        out.push("the next rung is drawn '" + look("v-mode-send") + "', the sending rung '" + sending + "'");
      const style = getComputedStyle(document.body);
      const probe = document.createElement("span");
      document.body.append(probe);
      const colours = ["--status-tx", "--status-rx", "--status-busy", "--status-warning", "--status-error", "--status-link"]
        .map((t) => style.getPropertyValue(t).trim()).filter(Boolean).map((v) => {
          probe.style.color = v;
          return getComputedStyle(probe).color;
        });
      probe.remove();
      for (const id of ["v-mode-send", "v-mode-send-name"]) {
        if (colours.includes(getComputedStyle($(id)).color)) out.push(id + " is drawn in a state colour");
      }
      const rung = $("strip-rung");
      if (rung.hidden || getComputedStyle(rung).display === "none")
        out.push("in a session, the header's rung is hidden");
      window.__screens.metrics({link: null});
      await new Promise((done) => setTimeout(done, 300));
      if (!rung.hidden || getComputedStyle(rung).display !== "none")
        out.push("after the session, the header's rung reads '" + rung.textContent + "'");
      if (cell.textContent.trim() !== "—") out.push("after the session, Sending reads '" + cell.textContent + "'");
      if (name.textContent) out.push("after the session, its name reads '" + name.textContent + "'");
      return out;
    })()`,
  },
  {
    scene: "answering",
    what: "the other station only answering: Receiving says Control and the family, no dash, no line",
    page: `(() => {
      const out = [], $ = (id) => document.getElementById(id);
      if (!/^\\d+$/.test($("v-mode-send").textContent.trim()))
        out.push("Sending reads '" + $("v-mode-send").textContent + "'");
      if ($("v-mode-recv").textContent.trim() !== "Control")
        out.push("Receiving reads '" + $("v-mode-recv").textContent + "', not Control");
      if ($("v-mode-recv-name").textContent.trim() !== "tone floor")
        out.push("Receiving's family reads '" + $("v-mode-recv-name").textContent + "'");
      if (!$("mode-tile").title.includes("control frames only"))
        out.push("the tile's tooltip does not say control frames only");
      return out;
    })()`,
  },
  {
    scene: "banners",
    what: "idle after a held DISCONNECT: the banner with its two buttons, and no next rung outside a session",
    page: `(() => {
      const out = [], $ = (id) => document.getElementById(id);
      const held = $("held-banner");
      if (held.hidden) out.push("the held banner is hidden");
      if (!held.textContent.includes("inactivity timeout")) out.push("the held banner reads '" + held.textContent.trim() + "'");
      for (const [id, word] of [["btn-held-disconnect", "Disconnect"], ["btn-held-abort", "Abort"]]) {
        const button = $(id);
        if (!button || button.textContent.trim() !== word) out.push("no " + word + " button in it");
      }
      if ($("v-mode-send").textContent.trim() !== "—")
        out.push("idle, Sending reads '" + $("v-mode-send").textContent + "'");
      return out;
    })()`,
  },
  {
    scene: "compact-held",
    // a window shorter than its content, as an operator's own Compact can be once a banner
    // comes: the header kept whole, the banner under it
    define: {held: true, storage: {"aether.view": "compact"}, view: "compact"},
    squeeze: 200,
    what: "Compact during a held DISCONNECT: the banner shows, its × hides it, a new one shows again",
    page: HELD_COMPACT,
  },
  {
    scene: "mini-held",
    define: {held: true, storage: {"aether.view": "mini"}, view: "mini"},
    what: "Mini during a held DISCONNECT: the banner shows over the readings, the header whole",
    page: HELD_COMPACT,
  },
  {
    // KK4ODA-1, 2026-11-26: RadioPost Gateway's claim and two connections from the RadioPost
    // client, whose sentence the tooltip said twice
    scene: "two connections from one program",
    define: {
      timeline: "idle",
      claims: [{id: 5, app: "radiopost-gateway 0.1.0-beta.40", kind: "control",
                callsigns: ["KK4ODA-1"], listening: true, since_ms: Date.now() - 600_000}],
      programs: [
        {id: 3, app: "RadioPost client 0.1.0-beta.40", kind: "control", since_ms: Date.now() - 900_000},
        {id: 6, app: "RadioPost client 0.1.0-beta.40", kind: "control", since_ms: Date.now() - 300_000},
      ],
    },
    what: "a program on two connections: the header's tooltip says it once, with the count",
    page: `(async () => {
      const out = [], chip = document.getElementById("apps-chip");
      await new Promise((r) => setTimeout(r, 1500));
      const said = chip.title;
      const sentence = "RadioPost client 0.1.0-beta.40 is using the station and answers for no callsign of its own now";
      const times = said.split(sentence).length - 1;
      if (times !== 1) out.push("the client's sentence is said " + times + " times: '" + said + "'");
      if (!said.includes(sentence + " (2 connections)")) out.push("the count is not said: '" + said + "'");
      if (!said.includes("radiopost-gateway 0.1.0-beta.40 answers calls to KK4ODA-1")) out.push("the gateway is not named: '" + said + "'");
      if ((chip.textContent.match(/RadioPost client/g) || []).length !== 1) out.push("the chip names the client other than once: '" + chip.textContent + "'");
      return out;
    })()`,
  },
  {
    // KK4ODA, 2026-11-28: the header's "2300 Hz" read as the beacon's width; the beacon itself
    // goes on the tone floor's rung 0, 400 Hz wide, and says so beside the button
    scene: "a beacon just sent",
    define: {timeline: "idle",
             after: [`document.getElementById("tab-session").click()`]},
    what: "a beacon sent: beside the Beacon button for a while, its rung and width",
    page: `(async () => {
      const out = [], $ = (id) => document.getElementById(id);
      const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
      const note = $("beacon-sent");
      if (!note) return ["no note beside the Beacon button"];
      await sleep(6000);
      if (!note.hidden) out.push("the note shows a beacon sent before the page opened");
      window.__screens.beaconSent = Date.now();
      await sleep(6000);
      if (note.hidden) return out.concat(["the note does not show the beacon just sent"]);
      if (note.textContent !== "Beacon sent · rung 0 · 400 Hz") out.push("the note reads '" + note.textContent + "'");
      if (!note.title.includes("tone-24")) out.push("its tooltip does not name the kind: '" + note.title + "'");
      const box = note.getBoundingClientRect(), button = $("btn-beacon").getBoundingClientRect();
      if (box.left < button.right) out.push("the note is not to the right of the Beacon button");
      if (box.right > innerWidth || box.width === 0) out.push("the note is not on screen");
      if (Math.abs((box.top + box.bottom) / 2 - (button.top + button.bottom) / 2) > 8)
        out.push("the note is not on the Beacon button's row");
      if (!$("beacon-note").textContent.includes("rung 0 · 400 Hz")) out.push("the beacon line reads '" + $("beacon-note").textContent + "'");
      await sleep(15000);
      if (!note.hidden) out.push("the note is still there 15 s later");
      return out;
    })()`,
  },
  {
    // a scene of the check's own, not a screenshot (ADR-0137)
    scene: "sound card in another port",
    define: {timeline: "idle", audioCard: {
      fault: null, description: "in Microphone (2- USB Audio CODEC) (1 ch), out Speakers (2- USB Audio CODEC) (2 ch), 48000 Hz",
      input: "Microphone (2- USB Audio CODEC)", output: "Speakers (2- USB Audio CODEC)", tries: 0,
      moved: [
        {direction: "input", configured: "Microphone (USB Audio CODEC)", found: "Microphone (2- USB Audio CODEC)"},
        {direction: "output", configured: "Speakers (USB Audio CODEC)", found: "Speakers (2- USB Audio CODEC)"},
      ]}},
    what: "a codec found under Windows' new number: the banner names it, with Keep",
    page: `(() => {
      const out = [], $ = (id) => document.getElementById(id);
      const banner = $("audio-moved-banner");
      if (banner.hidden) out.push("the banner is hidden");
      const text = $("audio-moved-text").textContent;
      if (!text.includes("Speakers (2- USB Audio CODEC) in place of Speakers (USB Audio CODEC)"))
        out.push("the banner reads '" + text + "'");
      if ($("btn-audio-keep").textContent.trim() !== "Keep") out.push("no Keep button");
      if (!$("btn-audio-moved-dismiss")) out.push("no × to put it away");
      if (!$("btn-audio-keep").title) out.push("Keep has no tooltip");
      if (!$("fault-banner").hidden) out.push("a fault is shown with the card open");
      if (!$("mode-banner").hidden) out.push("the mode banner shows with the radio in DATA-U");
      return out;
    })()`,
  },
  {
    // ADR-0143: KK4ODA-2's TS-480HX at 200 W with 65 W in Setup, 2026-11-28
    scene: "power above Setup's",
    define: {timeline: "idle", power: {radio_w: 200, setup_w: 65, over: true}},
    what: "the radio set above Setup's power: the banner says both, and its × keeps it away",
    page: `(async () => {
      const out = [], $ = (id) => document.getElementById(id);
      const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
      const banner = $("power-banner"), x = $("btn-power-dismiss");
      if (banner.hidden) out.push("the power banner is hidden");
      const text = $("power-banner-text").textContent;
      if (!text.includes("set to 200 W, more than the 65 W in Setup step 1"))
        out.push("the power banner reads '" + text + "'");
      if (!banner.title || !x.title || x.getAttribute("aria-label") !== "Dismiss")
        out.push("the banner or its × has no tooltip or name");
      x.click();
      await sleep(6000);
      if (!banner.hidden) out.push("the power banner came back after its × for the same powers");
      if (!$("fault-banner").hidden) out.push("a fault is shown for a power warning");
      return out;
    })()`,
  },
  {
    scene: "radio moved during a call",
    define: {timeline: "idle", dialMoved: {from_hz: 3590000, to_hz: 7101300, during: "call", remote: "KK4ODA-1", at_ms: 1764950017000}},
    what: "the radio moved by another program during a call: the banner says from where to where, and its × keeps it away for that move",
    page: `(async () => {
      const out = [], $ = (id) => document.getElementById(id);
      const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
      const banner = $("dial-moved-banner"), x = $("btn-dial-moved-dismiss");
      if (banner.hidden) out.push("the moved-radio banner is hidden");
      const text = $("dial-moved-banner-text").textContent;
      if (!text.includes("moved from 3.5900 MHz to 7.1013 MHz during the call with KK4ODA-1"))
        out.push("the moved-radio banner reads '" + text + "'");
      if (!banner.title || !x.title || x.getAttribute("aria-label") !== "Dismiss")
        out.push("the banner or its × has no tooltip or name");
      x.click();
      await sleep(6000);
      if (!banner.hidden) out.push("the moved-radio banner came back after its × for the same move");
      if (!$("fault-banner").hidden) out.push("a fault is shown for a moved radio");
      return out;
    })()`,
  },
  {
    // KK4ODA-1, 2026-12-06: rigctld closed at 05:30 and the scan ended for the night (§19)
    scene: "scan waiting for the radio",
    define: {timeline: "idle", scan: true,
             scanSilent: "keying: cannot reach rigctld at 127.0.0.1:4532 (connection refused)"},
    what: "a scan whose radio answers nothing: the row says so in amber, with the cause and the way back in its tooltip",
    page: `(() => {
      const out = [], $ = (id) => document.getElementById(id);
      if ($("scan-row").hidden) out.push("the scan row is hidden");
      const held = $("scan-held");
      if (held.textContent !== "radio not answering") out.push("the scan row reads '" + held.textContent + "'");
      if (held.dataset.state !== "warn") out.push("the scan row's word is not amber");
      if (getComputedStyle(held).color === getComputedStyle($("scan-at")).color)
        out.push("the scan row's word has the readout's colour");
      if (!held.title.includes("cannot reach rigctld") || !held.title.includes("goes on by itself"))
        out.push("its tooltip reads '" + held.title + "'");
      return out;
    })()`,
  },
  {
    scene: "radio stuck in transmit",
    define: {timeline: "idle", radioStuck: "the radio still says it is transmitting after 3 releases (RX;): the release goes again every 2 s until it receives. RF in the CAT cable, a PTT line or VOX can hold a radio in transmit"},
    what: "a radio still transmitting after its release: said first in the fault banner, with no ×",
    page: `(() => {
      const out = [], $ = (id) => document.getElementById(id);
      const fault = $("fault-banner");
      if (fault.hidden) out.push("the fault banner is hidden");
      if (!fault.textContent.startsWith("The radio is still transmitting after Aether released it: the radio still says it is transmitting after 3 releases (RX;)"))
        out.push("the fault banner reads '" + fault.textContent + "'");
      if (fault.querySelector("button")) out.push("the fault banner can be put away");
      if (!$("power-banner").hidden) out.push("a power banner with no power reading");
      return out;
    })()`,
  },
  {
    // ADR-0055 §5: linbpq's interlock stood the station aside after it answered a probe (KG9NI,
    // 2026-12-02); the external program attached is the stand-in's claim 4
    scene: "identifier held for a program",
    define: {timeline: "idle", external: true,
      setupIdentifier: {as: "N1CALL", in_s: 0, after: "probe answer", waiting: false,
                        held_by: 4, latest_in_s: 500}},
    what: "an identifier held for the external program: the banner names it and the most it waits",
    page: `(() => {
      const out = [], $ = (id) => document.getElementById(id);
      const banner = $("session-banner");
      if (banner.hidden) out.push("the session banner is hidden");
      const text = $("session-banner-text").textContent;
      const wanted = "Identifying as N1CALL once the external program answers calls again (9 min at most), after answering a probe that no call followed.";
      if (text !== wanted) out.push("the banner reads '" + text + "'");
      return out;
    })()`,
  },
  {
    // ADR-0055 §6: KG9NI's identifier was owed on 3.590 MHz while a program had the radio on
    // 40 m (2026-12-05, report 24 §7); the stand-in's radio is on 7.101 MHz
    scene: "identifier on the call's dial",
    define: {timeline: "idle",
      setupIdentifier: {as: "N1CALL", in_s: 15, after: "call", waiting: false, held_by: null,
                        latest_in_s: null, dial_hz: 3590000}},
    what: "an identifier owed on another dial: the banner names the dial it goes on",
    page: `(() => {
      const out = [], $ = (id) => document.getElementById(id);
      const text = $("session-banner-text").textContent;
      const wanted = "Identifying as N1CALL on 3.5900 MHz in 15 s, after a call nobody answered.";
      if (text !== wanted) out.push("the banner reads '" + text + "'");
      return out;
    })()`,
  },
  {
    scene: "sound card gone",
    define: {timeline: "idle",
      audioFault: "the playback device went away (The requested device is no longer available)",
      audioCard: {fault: "the playback device went away", description: "", input: null,
                  output: null, moved: [], tries: 3}},
    what: "no sound card: the fault banner says so, its tooltip says what to do, no moved banner",
    page: `(() => {
      const out = [], $ = (id) => document.getElementById(id);
      const fault = $("fault-banner");
      if (fault.hidden) out.push("the fault banner is hidden");
      if (!fault.textContent.startsWith("Sound card unavailable"))
        out.push("the fault banner reads '" + fault.textContent + "'");
      if (!fault.title.includes("48000 Hz")) out.push("its tooltip does not name Windows' format");
      if (!$("audio-moved-banner").hidden) out.push("the moved banner shows with no card");
      return out;
    })()`,
  },
  {
    // the home station of 2026-12-02, left in LSB after a phone contact
    scene: "radio left in LSB",
    define: {timeline: "idle", radioMode: {mode: "LSB", data: null, carries: false,
      sideband: "usb", setting: "data", fixing: true, refused: null, read_s_ago: 1}},
    what: "a radio in LSB: the banner says Aether is setting it back, Setup step 2 shows its mode",
    page: `(() => {
      const out = [], $ = (id) => document.getElementById(id);
      const banner = $("mode-banner");
      if (banner.hidden) out.push("the banner is hidden");
      const text = $("mode-banner-text").textContent;
      if (text !== "The radio is in LSB: Aether is setting it to USB's data mode. Nothing is transmitted until it is.")
        out.push("the banner reads '" + text + "'");
      if (!$("btn-mode-setup").title) out.push("Setup step 2 has no tooltip");
      if ($("radio-mode-row").hidden) out.push("Radio mode is hidden on a CAT-keyed station");
      if ($("radio-mode-reading").textContent !== "Radio: LSB")
        out.push("the reading is '" + $("radio-mode-reading").textContent + "'");
      if ($("radio-mode").value !== "data") out.push("Radio mode is '" + $("radio-mode").value + "'");
      return out;
    })()`,
  },
  {
    scene: "radio that refuses its mode",
    define: {timeline: "idle", radioMode: {mode: "CW", data: null, carries: false,
      sideband: "usb", setting: "data", fixing: false,
      refused: "the radio answered NG (it refused the command)", read_s_ago: 1}},
    what: "a radio that did not take the change: the banner asks the operator, with the reason in its tooltip",
    page: `(() => {
      const out = [], $ = (id) => document.getElementById(id);
      const text = $("mode-banner-text");
      if ($("mode-banner").hidden) out.push("the banner is hidden");
      if (!text.textContent.startsWith("The radio is in CW and did not take Aether's change: set it to USB or its data mode."))
        out.push("the banner reads '" + text.textContent + "'");
      if (!text.title.includes("answered NG")) out.push("its tooltip does not say why: '" + text.title + "'");
      return out;
    })()`,
  },
];

async function main() {
  const server = await serve();
  const origin = `http://127.0.0.1:${server.address().port}`;
  const {chrome, profile, url} = await launch();
  const cdp = new Cdp(url);
  await cdp.open();
  let failed = 0;
  try {
    for (const check of CHECKS) {
      // a check's own scene, where the manual has no picture of it
      const scene = check.define ?? {...SCENES[check.scene], ...check.with};
      const opened = await openScene(cdp, origin, check.scene, scene);
      if (check.squeeze) {
        await opened.send("Emulation.setDeviceMetricsOverride", {width: 640,
          height: check.squeeze, deviceScaleFactor: 1, mobile: false});
      }
      await sleep(scene.settle ?? 1500);
      const found = await opened.evaluate(check.page);
      const errors = await opened.evaluate("window.__screens.errors");
      await opened.close();
      const problems = [...found, ...errors, ...opened.problems];
      if (problems.length) failed += 1;
      console.log(`${problems.length ? "FAIL" : "ok  "} ${check.scene}: ${check.what}`);
      for (const problem of problems) console.log(`       ${problem}`);
    }
  } finally {
    chrome.kill();
    server.close();
    await sleep(500);
    await rm(profile, {recursive: true, force: true}).catch(() => {});
  }
  if (failed) process.exit(1);
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
