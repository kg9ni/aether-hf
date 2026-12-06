# linbpq and Aether

linbpq (G8BPQ's node and BBS for Linux) talks to Aether through its VARA driver, the same way it
talks to VARA HF: Aether answers on VARA's published host interface. On the bench (two Aether
daemons joined by a simulated channel, linbpq 6.0.26.1, 2026-12-02) calls in reach the node, a
node user calls out with `ATTACH` and `C`, and linbpq's interlock keeps Aether quiet while another
modem has a session. On the air, KG9NI runs Aether as a port of his node on a TS-570DG and a
SignaLink shared through PipeWire with five other modems (2026-12-03): the node attaches and its
calls out go on the air. Not yet tried: a BBS forwarding session.

On the air Aether talks only to other Aether stations. A station calling your node through Aether
needs Aether too.

## The port in bpq32.cfg

```
PORT
 PORTNUM=2
 ID=Aether HF
 DRIVER=VARA
 INTERLOCK=1
 CONFIG
 ADDR 127.0.0.1 8300 PTT FLRIG
 BW2300
 RETRIES 6
ENDPORT
```

- `ADDR` names Aether's external programs port: Setup step 5, **External programs**, on, at
  127.0.0.1:8300 (`[host] enabled = true`, `bind`). The data port is the next one up, 8301. If a
  VARA instance already uses 8300, give Aether another pair and change the line to match.
  `PTT FLRIG` lets linbpq hold its scan while Aether transmits
  ([A node that scans](#a-node-that-scans)).
- `INTERLOCK` puts Aether in the same group as the other modems on the radio. While one of them
  has a session, linbpq tells the rest `LISTEN OFF`, and Aether answers no call and no probe.
- `BW2300` or `BW500` sets Aether's bandwidth, as for VARA HF. A scan entry's `VW` or `VN` does
  the same at each step.
- linbpq gives Aether the node's callsign and up to four application callsigns (`MYCALL`).
  Aether answers to those while linbpq is attached, and Setup step 1's callsign shows them.
- `RETRIES` is how many tries each call out from the node makes. linbpq passes the line to
  Aether, which takes 1 to 15; a larger number, such as the `RETRIES 20` of a VARA port, makes 15.
  Each try is a transmission and a wait for the answer, about 11 to 13 s; 15 tries keep calling for
  about three minutes. Without the line, the node's calls make Setup step 4's **Call tries**
  (two by default), which also decides calls from Aether's own panel.

## Aether's settings

- **Keying.** With a SignaLink, the audio keys the radio. Set Setup step 2's radio control to
  **None** (`[ptt] kind = "none"`): Aether keys nothing itself. Set step 4's **Turnaround** to the
  SignaLink's delay time plus 100 ms, so the other station waits for your radio to hear again.
- **The rules check** (step 1) judges each transmission at the radio's dial, which Aether cannot
  read with VOX keying while linbpq moves the radio. Set it to **None**, as with VARA: you check
  every frequency in the scan list yourself.
- **Calls out from the node** go under the node's callsign. linbpq asks for the logged-in user's
  callsign (`CONNECT <user> <call>`), and Aether calls only as a callsign the program registered
  with `MYCALL`. The far station sees the node's callsign, and the closing identifier names it.
- **The identifier after a probe or a call that came to nothing** waits while linbpq has turned
  Aether's answering off since, nine minutes at most (ADR-0055 §5). On a SignaLink it would
  otherwise key over the modem that holds the session.

## A node that scans

linbpq steps the radio through flrig (`RIGCONTROL`, a scan list) and tells each modem
`LISTEN OFF` and `LISTEN ON` around every step. Two settings make Aether work with it:

- **Setup step 5, Scans channels: on** (`[host] scans = true`). Aether then says `PENDING` as a
  call starts arriving, which stops linbpq's scan until the call is answered and the session
  ends, and it does not answer a call it heard partly on another frequency. On the bench, with
  linbpq stepping every 5 s, three calls in three connected, and the radio did not move from the
  `PENDING` to the end of each session.
- **A PTT method on the `ADDR` line**: `ADDR 127.0.0.1 8300 PTT FLRIG`. linbpq's VARA driver holds
  its scan while it keys the radio itself, not when a modem only says `PTT ON`. Without it, the
  bench's radio moved in the middle of 5 of 6 of Aether's own transmissions (answers to probes,
  and the identifier after them); with it, in none. With `PTT FLRIG` linbpq also keys the radio
  through flrig whenever Aether transmits, beside the SignaLink's VOX. Check once that the radio
  still sends the SignaLink's audio when it is keyed that way: on some radios a CAT-keyed
  transmission takes the microphone input.

While another modem in the `INTERLOCK` group has a session, linbpq stops scanning and keeps
Aether at `LISTEN OFF` until it ends.

## Another program beside linbpq

A program on Aether's control API, such as RadioPost, can use the station while linbpq is
attached. Two things decide whether its calls work.

**linbpq's scan does not stop for it.** linbpq stops scanning for its own calls and sessions only.
Another program's call or session reaches linbpq as `BUSY ON`, `PTT ON` and `PTT OFF`, and linbpq's
scan does not read `BUSY`. With `PTT FLRIG` it holds each step until Aether's transmission ends,
then takes it at once, before the other station's answer can come. On the bench (2026-12-04) the
far station answered a second program's calls and every answer was missed: none of 6 calls
connected, and linbpq moved the radio 4 to 101 ms after each of Aether's 36 transmissions.

So before using the other program, stop linbpq's scan. Log into the node as sysop (on the bench, a
telnet user whose `USER` line has `SYSOP`) and type:

```
RADIO 2 SCANSTOP
```

Set the radio to the other program's frequency in flrig. When its session is over, start the scan
again:

```
RADIO 2 SCANSTART
```

`2` is the `PORTNUM` of Aether's port. On the bench, with the scan stopped this way, 6 calls in 6
connected in 3 to 8 s, and the radio did not move during any session.

Aether says when the radio moves anyway. With CAT, rigctld or flrig keying it reads the dial before
each transmission, and a dial that changes during a call, a probe or a session is said once: a
`dial` line in its log, and the **Radio moved** banner in its panel, with the dial the radio went
to.

**The callsigns linbpq claims are linbpq's.** When linbpq attaches, its `MYCALL` claims the node's
callsign and those of its applications, and the first program to claim a callsign keeps it.
Another program needs a callsign linbpq does not claim: the base callsign, for example, when the
node is `KG9NI-7`. A program that asks for one of linbpq's is refused; RadioPost then says the
callsign is held by another program.

linbpq's interlock does not know of the other program's session either, so another modem of the
group can still answer a call during it.

## Sharing the sound card

Every modem that listens for calls keeps its sound card open the whole time it runs, Aether
included. Several modems can hear one SignaLink at once only if all of them open the same
sharing layer. One modem that opens the hardware directly (`hw:CARD=CODEC` or
`plughw:CARD=CODEC`) holds it alone, and every other modem's open fails. On Linux a device
another program holds also disappears from `aetherd --list-devices`, and Aether says there is no
device of that name.

Pick the layer your other modems already use, and name it in Setup step 2's modem devices
(`[audio] input` and `output`). Aether needs 32-bit float samples at 48 kHz; both layers below
convert for it.

**A sound server (PipeWire or PulseAudio).** Most desktop systems run one. Every modem goes
through the server, and the server holds the SignaLink. Give the SignaLink a name of its own in
`~/.asoundrc`, so every ALSA program can pick it whatever the desktop's default device is, then
pick `signalink` for both of Aether's devices. Run aetherd as your own user: the gateway kit's
service unit runs it as a system user, which cannot reach your desktop's sound server.

With **PipeWire** (`pactl info` says `Server Name: PulseAudio (on PipeWire …)`), use PipeWire's
own ALSA plugin (`pipewire-alsa`) and name the SignaLink's two nodes:

```
pcm.signalink {
    type pipewire
    playback_node "alsa_output.usb-Burr-Brown_from_TI_USB_Audio_CODEC-00.analog-stereo"
    capture_node "alsa_input.usb-Burr-Brown_from_TI_USB_Audio_CODEC-00.analog-mono"
    channels 2
    rate 48000
    hint { show on description "SignaLink, shared through PipeWire" }
}
```

`wpctl status` lists the nodes, and `wpctl inspect <id>` prints a node's `node.name`, which is
what goes in the quotes (`pactl list short sinks` and `pactl list short sources` print the same
names under `pipewire-pulse`). The ones above are a SignaLink's usual names, not yours. KG9NI's
station runs this way (PipeWire 1.6.2). On his station the PulseAudio recipe below, through
`pipewire-pulse`, left Aether's playback connected to nothing while the desktop's default output
was a headset: Aether keyed, the SignaLink heard no audio, and its VOX never keyed the radio.

A patchbay can undo the connection. qpwgraph's patchbay, when **Activated**, removes within about a
second any connection it does not list, so a connection made by hand or by `playback_node` comes
and goes. Add Aether's two outputs and two inputs to the patchbay, or deactivate it. To check,
start Aether, press **Tuner tone** under **Keying and drive** on the Session tab, and watch the
SignaLink's transmit lamp.

With **PulseAudio**, use the PulseAudio plugin (`libasound2-plugins` on Debian and Ubuntu):

```
pcm.signalink {
    type asym
    playback.pcm { type pulse device "alsa_output.usb-Burr-Brown_from_TI_USB_Audio_CODEC-00.analog-stereo" }
    capture.pcm { type pulse device "alsa_input.usb-Burr-Brown_from_TI_USB_Audio_CODEC-00.analog-mono" }
    hint { show on description "SignaLink, shared through the sound server" }
}
```

`pactl list short sinks` and `pactl list short sources` print the two names on your system. Tried
with PulseAudio and a stand-in sink and source (2026-12-02): Aether played and captured through
`signalink` while `aplay` and `arecord` did the same, both programs on the server at once.

Aether cannot see where the sound server sends its audio. On KG9NI's station it went on
transmitting into `signalink` with nothing connected to it, and said nothing. If the radio does
not key, look at the sound server's graph first.

**ALSA alone (no sound server).** `default:CARD=CODEC` is ALSA's own sharing for a USB codec:
dmix for playback and dsnoop for capture, with format conversion. Every modem has to name it, or
another name built on the same dmix and dsnoop. It cannot be mixed with a sound server: dmix
opens the hardware, so it fails while PipeWire holds it, and the other way round.

## Known limits

- Not tried here with a real radio, PipeWire, or dmix and dsnoop on a real codec. KG9NI's station
  runs a real radio through PipeWire.
- With five or more modems on one SignaLink through PipeWire, KG9NI's log shows frequent warnings
  of 10 to 50 ms gaps in the captured audio, and of its clock going back. Aether fills a gap with
  silence and only reports a clock going back; sessions still connect. Whether audio is lost or
  only its timestamps jitter is not known yet.
- A node user who calls out is seen under the node's callsign.
- `CLEANTXBUFFER`, which linbpq sends at a session's time limit, is not in VARA's published
  command list: Aether answers `WRONG`, linbpq ignores it, and the `DISCONNECT` after it ends the
  session.
