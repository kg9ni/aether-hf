# Aether HF

[![CI](https://github.com/KK4ODA/aether-hf/actions/workflows/ci.yml/badge.svg)](https://github.com/KK4ODA/aether-hf/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/KK4ODA/aether-hf?include_prereleases&label=release)](https://github.com/KK4ODA/aether-hf/releases)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

An open-source HF data modem for amateur radio: error-free ARQ links for Winlink, peer-to-peer
messaging and file transfer over real, noisy, fading HF paths. Winlink Express, Pat, VarAC and
RMS Trimode work with it unchanged, and it is the first modem of
[RadioPost](https://github.com/KK4ODA/RadioPost), email by amateur radio with no central
server. Its air interface is published, every transmission is checked against the licence's
rules before the radio keys, and the same modem runs as a desktop application on Windows,
Linux and macOS or headless on a Raspberry Pi gateway.

**Start here, on one printed page each:**
[Aether HF with VarAC](docs/user/one-page-varac.pdf) ·
[Aether HF with Winlink Express](docs/user/one-page-winlink-express.pdf). Installing, Setup, the
one-step setup of the program, the drive, and what to do when something is wrong, on Windows
(also on screen: [VarAC](docs/user/one-page-varac.md),
[Winlink Express](docs/user/one-page-winlink-express.md)).

> **Status: beta, on the air.** Signed builds ship from
> [Releases](https://github.com/KK4ODA/aether-hf/releases) (`0.2.0-beta.182` at the time of
> writing): a Windows installer, Linux `.deb` and AppImage packages, a macOS build for Apple
> Silicon not signed by Apple, and the standalone `aetherd` daemon for gateways, with in-place updates on a
> beta channel. Aether has been on the air with other stations on 80 m and 40 m since
> 2026-09-23: conversations, Test sessions, Winlink through an Aether gateway since
> 2026-11-06, RadioPost mail since 2026-11-12, VarAC, and Winlink Express peer to peer since
> 2026-11-24. Each problem the air turns up becomes a
> scenario in the test harness before it becomes a fix ([`field/LOG.md`](field/LOG.md),
> [`docs/research/link-architecture/`](docs/research/link-architecture/README.md)).
>
> **Both stations of a contact need Aether, with the same link protocol** (protocol 13 at the
> time of writing). When a release changes the protocol, the update window says *Update
> required*, and the panel warns when a station calls in another one.

## On the air

On 2026-11-12, between 14:13 and 14:29Z, a mobile station sent the same RadioPost mail to the
KK4ODA-1 gateway twice on 3.590 MHz: first at 500 Hz, then at 2300 Hz. The mobile ran a Kenwood
TS-480 at 65 W into a screwdriver antenna; the gateway runs a Yaesu FTDX10 at 50 W into a T2D.
The gateway read the mobile at +4 to +5 dB SNR (in 3 kHz) both times. At 2300 Hz all 119 data
frames decoded on their own. At 500 Hz 11 of 316 failed, 8 of them tries of the next rung up. No
transmission overlapped the other station's. These images are drawn from the gateway's own
recording of the two sessions ([`field/LOG.md`](field/LOG.md), 2026-11-12).

![The gateway's receive audio as a waterfall: three exchanges at 500 Hz and three at 2300 Hz](docs/images/air-80m-waterfall.png)

<table>
<tr>
<td width="50%"><img src="docs/images/air-80m-delivery.png" alt="Data decoded at the gateway against time: the 2300 Hz session finishes in 180 s, the 500 Hz session in 459 s"></td>
<td width="50%"><img src="docs/images/air-80m-constellation.png" alt="Constellations of frames off the air: 16-QAM 3/4 at 500 Hz and QPSK 2/3 at 2300 Hz"></td>
</tr>
<tr>
<td><sub><b>The same mail at both bandwidths</b>, minutes apart: at the same SNR, 2300 Hz delivered
it in 180 s, 2.5 times as fast as 500 Hz.</sub></td>
<td><sub><b>Frames off the air</b>, decoded again by the reference model from the gateway's
recording. The 500 Hz signal puts its power into a fifth of the band, about 13 dB a carrier,
enough for 16-QAM. The 2300 Hz signal spreads the same power wider and runs QPSK, yet carries
more.</sub></td>
</tr>
</table>

### VarAC through Aether

On 2026-11-19 two stations ran VarAC 16.1.8 through Aether on 7.082 MHz at 500 Hz: KK4ODA at
home and WD5EMA in the mobile. VarAC ran on the *VarAC_Aether* profile that Aether set up for it
([VarAC in one step](docs/manual/manual.md#varac-in-one-step)). The stations made four connected
sessions and sent broadcasts both ways, and KK4ODA heard WD5EMA's beacon.

![VarAC 16.1.8 on 7.082 MHz at 500 Hz with its profile VarAC_Aether: four broadcasts, two from WD5EMA heard at +8 and +7 dB and two of its own, and WD5EMA's beacon at +6 dB. Beside it Aether's main window in Compact, idle, a host program listening at 500 Hz, and Aether's signal window in Mini, its waterfall marked in red at the 500 Hz channel's edges](docs/images/air-40m-varac.png)

<sub>KK4ODA's screen at 13:38Z. Left, VarAC: two broadcasts from WD5EMA, two of its own (one to
*ALL*, one to WD5EMA), and WD5EMA's beacon. Right, Aether's window in Compact and its signal
window in Mini. While VarAC is attached it sets the callsign and the bandwidth, and it keys the
radio and sets its frequency, as it does with VARA. The GPS position in VarAC's status bar is
covered; the grid square is left.</sub>

### Winlink Express peer to peer

On 2026-11-24 at 18:42Z, Winlink Express at a portable station called Winlink Express at home in
a *Vara HF P2P* session, at 500 Hz on 40 m, with Aether as the modem at both ends. The portable
ran a Lab599 TX-500 at 10 W into a linked end-fed half-wave; home runs a Yaesu FTDX10 at 50 W into
a T2D. Aether's program finder had set up both copies of Winlink Express. Each kept its own radio
setup and keyed its radio when Aether said `PTT ON`, as it does with VARA.

The call connected at its first try, in 11 s. Home read the portable at −5 to +1 dB SNR (in
3 kHz), and the portable read home at +5 to +9 dB. Neither station had mail waiting, so the
session was the B2F handshake: home's greeting, the portable's `FF`, home's `FQ`, then each
station's identifier. Every frame decoded at its first copy, and no transmission overlapped the
other station's. The whole contact took 57 s, from the call to the last identifier
([report 21](docs/research/link-architecture/21-wle-p2p-40m-beta174.md)).

![Both stations of the P2P contact on one clock: the sequence of transmissions, from the call to the identifiers, over each station's receive audio as a waterfall](docs/images/air-40m-p2p.png)

<sub>Drawn from both stations' own recordings, joined on one clock. The portable's headers
and its data went on the tone floor (3.2 and 5.4 s frames), since home heard it weakly; home
answered in short OFDM frames, which the portable heard well. While the TX-500 transmits it sends
its own signal back to the sound card, so the portable's waterfall shows its own transmissions;
the FTDX10 goes quiet instead.</sub>

That evening the same two stations made seven more sessions on 80 m, six at 500 Hz carrying a few
kilobytes each. The last tried a 161.6 kB file at 2300 Hz on a path at about −1 dB, and showed
that Winlink Express gives up on a P2P session 300 s after it last sent anything, while the
modem is still delivering its message. Aether now holds that disconnect as long as what is queued
could go within 15 minutes, with a banner that offers **Disconnect** and **Abort**
([report 22](docs/research/link-architecture/22-wle-p2p-80m-beta175.md),
[ADR-0134](docs/adr/0134-a-programs-inactivity-timer-is-not-its-operator.md)).

## Works with Winlink apps

Winlink's own programs talk to Aether as they talk to VARA. They use VARA HF's published host
interface (commands on port 8300, data on 8301) or, for packet, a KISS port, so nothing in them
changes except where they point. On the air Aether talks only to Aether: both ends of a contact
run it.

| Program | What it is | With Aether |
|---|---|---|
| **Winlink Express** | Winlink's client | *Vara HF Winlink* sessions to an Aether gateway, and *Vara HF P2P* sessions to another Aether station |
| **RMS Trimode** | Winlink's HF gateway | Answers Winlink Express and Pat through Aether and forwards their mail to Winlink's servers, on one channel or scanning several; on the air since 2026-11-06, scanning since 2026-11-27 |
| **RMS Packet** | Winlink's VHF/UHF gateway | Both of its ways in (VARA FM and KISS packet) work on the bench; on the air it waits for Aether FM |

A Trimode gateway can scan its channels with Aether as its modem. Tick **Scans channels** in Setup
step 5: when a call starts to arrive, Aether holds Trimode on that channel until the call is
answered, and never answers a call it heard partly on another channel. On 2026-11-27 KK4ODA-1's
Trimode was scanning, stepping every 4.4 s, when a mobile's Winlink Express called it on 7.101 MHz
at 2300 Hz. The gateway stayed on 7.101 for the whole 6.7 s call and answered it at the first try:
connected 11 s after the call began, the gateway hearing the mobile at -3.3 to +1.3 dB SNR.

### The program finder

You don't copy settings from one program to the other. On Windows, Aether finds the programs and
turns their own settings into Aether profiles:

1. **It looks for every copy.** Setup step 5, *Winlink programs*, searches the usual folders
   (`C:\RMS Express`, `C:\RMS\…`), Windows' list of installed programs, Start-menu and desktop
   shortcuts and the programs running, plus any folder you add. A test copy, a second gateway or
   a copy on another drive each get a row of their own, told apart by their folder.
2. **One row per install.** Each copy of Winlink Express or RMS Trimode gets one row, with its
   callsigns (the one in use first); RMS Packet gets one per channel. Each row shows the version,
   whether the program is running, and the TNC port it points at (*Aether* when it is this
   Aether's).
3. **Tick a row and it is set up.** A window first says what will change in the program, what
   its Aether profile will hold, and anything you must still do yourself. **Set up** changes the
   program's settings so it reaches Aether (with the program closed, the old file kept beside
   it), makes the profile, named for the program and its folder (*Winlink Express TS480* for
   `C:\RMS Express_TS480`, so each copy for each radio has its own), and switches to it. **Make
   a copy first** sets up a copy of Winlink Express instead, mail included, and leaves the one you
   have for VARA. Each profile sets:
   - the callsign in use and the program's bandwidth (VARA's 2750 runs as 2300);
   - the port the program already uses, so Aether listens there;
   - for a gateway, automatic control and waiting for a clear channel;
   - who keys the radio.

   Set it up again after you change the program, and the profile catches up. Its sound card and
   levels are kept.
4. **Untick it to go back to VARA.** Aether puts back what it changed in the program.

**Who keys the radio.** By default the program keeps its radio setup and keys on Aether's
`PTT ON`, as it did with VARA. Aether keeps its rules check on, taking the program's channel as
the dial; only a gateway that scans several channels has it off, since Aether cannot tell which
channel it is on. Or Aether keys the radio the way the program did (CAT, or an RTS/DTR line);
Aether then turns the program's PTT off, and sets its radio to *Manual* when they share a
port, since only one program can hold it.

Aether changes a program's settings only when you set it up or go back, never while it runs, and
only the settings it shows. A setup above 30 MHz, or one whose only TNC is VARA FM or AGW, waits
for Aether FM and cannot be ticked.

![Setup step 5's Winlink programs: Find, Add folder, and four installs. Winlink Express in C:\RMS Express, with the callsigns N1CALL and N2CALL, is ticked, set up for Aether and keyed by Winlink Express; a test copy of Winlink Express on port 8310 and the RMS Trimode gateway N1CALL-1 are not, each with its Keying list; RMS Packet's VARA FM channel and packet port for N1CALL-10 cannot be ticked](docs/manual/screens/hostapps.png)

<sub>Setup step 5 on a computer with two copies of Winlink Express, an RMS Trimode gateway and RMS
Packet (example data). Winlink Express in `C:\RMS Express` is set up for Aether.</sub>

### What a session looks like

These pictures are from the bench, not the air: two Aether stations (`0.2.0-beta.167`) on one
computer, joined by Aether's simulated channel at 15 dB SNR, with test copies of Winlink Express
1.8.5.0 and RMS Trimode 1.4.4.0. Each Winlink Express window is cut above its closing line about
VARA's registration. In the gateway session the secure login's challenge and answer are covered.

**Peer to peer.** WD5EMA's Winlink Express opens a *Vara HF P2P* session to KK4ODA at 2300 Hz and
sends a message with a 6 kB attachment. Both copies of Winlink Express run as they do with VARA.

![Two Winlink Express "Vara HF Peer-to-Peer Session" windows. Left, WD5EMA calls KK4ODA at 2300 Hz and sends one message, 6460 bytes in 29 s, average SNR 14.2 dB. Right, KK4ODA receives it, average SNR 14.8 dB](docs/images/bench-wle-p2p.png)

<sub>Left, the calling station; right, the answering station. The message, 6,460 bytes, crossed
in 29 s.</sub>

**Through a gateway.** WD5EMA's Winlink Express opens a *Vara HF Winlink* session to the KK4ODA
gateway, which is RMS Trimode with Aether as its modem. Trimode greets it, the secure login
passes, and the client has nothing to send or collect (`FF`, `FQ`). Winlink Express asked for
2750 Hz, and Aether runs that as 2300 Hz: the log's *Signal bandwidth 2300 Hz* is what Aether
reported.

![Left, Winlink Express's "Vara HF Winlink Session" window: a connection to KK4ODA, RMS Trimode's welcome, the secure login with its challenge and answer covered, FF and FQ, average SNR 14.4 dB. Right, RMS Trimode 1.4.4.0's window: its Vara 2300 line shows WD5EMA, and its log shows the same session from the gateway's side, average SNR 14.1 dB](docs/images/bench-wle-trimode.png)

<sub>Left, the client; right, the gateway. Trimode's *Vara 2300* line is Aether: it sees the
same commands and ports it uses with VARA.</sub>

<table>
<tr>
<td width="50%"><img src="docs/images/bench-p2p-panel.png" alt="The calling station's Aether panel during the P2P transfer: connected to KK4ODA for the host program, sending at rung 17 (64-QAM 2/3), 1.44 kbit/s, SNR 14.8 dB"></td>
<td width="50%"><img src="docs/images/bench-gateway-panel.png" alt="The gateway's Aether panel during the gateway session: connected to WD5EMA for the host program, the header's host program · listening chip, SNR 14.1 dB"></td>
</tr>
<tr>
<td><sub><b>The P2P caller's Aether</b> during the transfer. The session belongs to the host
program, Winlink Express. Aether picks the rung, here 17 (64-QAM 2/3) at 1.44 kbit/s.</sub></td>
<td><sub><b>The gateway's Aether</b> during the session. <i>host program · listening</i> means
Trimode holds the callsign and is listening, so Aether answers calls to it.</sub></td>
</tr>
</table>

**RMS Packet** reaches Aether two ways. Its *Vara FM* settings point at the host-program port,
and its packet channels (*KISS ACKMODE* over TCP) at the KISS port. Both carried a Winlink
session on the bench. RMS Packet's users are on VHF and UHF, and it reports its channel to
Winlink as VARA FM, so it stays off the air until Aether FM.

The full setup is in the manual
([Finding Winlink's programs](docs/manual/manual.md#finding-winlinks-programs),
[A Winlink gateway](docs/manual/manual.md#22-a-winlink-gateway)) and the guides:
[host programs](docs/user/host-programs.md), [a Winlink gateway](docs/user/winlink-gateway.md)
and [RMS Packet](docs/user/rms-packet.md).

## Screenshots

Two stations (`0.2.0-beta.178`) on one machine, joined by the simulated channel at 12 dB SNR.
The calling station's Session tab during a Test session, as the Test measures the top of the
ladder: the dial and the rules' verdict, the call and the Test's progress, keying and drive, the
conversation and the recorder. The display well across the top shows the same on every tab:
what the station is doing, the rung and its rate, the SNR, and the TX, RX and Busy lamps.

![The Session tab of the calling station during a Test session](docs/images/panel-session.png)

<table>
<tr>
<td width="50%"><img src="docs/images/panel-status.png" alt="The Status tab during the Test's file transfer"></td>
<td width="50%"><img src="docs/images/panel-diagnostics.png" alt="The receiving station's Diagnostics tab, a 64-QAM 5/6 frame on its constellation"></td>
</tr>
<tr>
<td><sub><b>Status</b> while the Test sends its file: the link and the channel at a glance
(<b>Mode</b> a row each way, <i>Control</i> while the other station only answers), the speed
against the rate of the rung in use, the channel's bursts and acknowledgements, and the
counters.</sub></td>
<td><sub><b>Diagnostics</b> at the receiving station, on a 24 dB path: a 64-QAM frame's
constellation, the spectrum and waterfall with red lines at this station's occupied bandwidth,
and every number behind the receiver and the busy detector.</sub></td>
</tr>
<tr>
<td><img src="docs/images/panel-stations.png" alt="The Stations tab: stations heard and the session history"></td>
<td><img src="docs/images/panel-setup.png" alt="The Setup tab: profiles and the numbered steps"></td>
</tr>
<tr>
<td><sub><b>Stations</b>: everyone heard, with the bandwidth each runs and its beacons, and every
session: what crossed each way, the fastest rung each way, how each station heard the
other.</sub></td>
<td><sub><b>Setup</b>: one numbered flow from the callsign and the rules to the radio, the levels
and the modem, every setting kept in named profiles.</sub></td>
</tr>
<tr>
<td><img src="docs/images/panel-light.png" alt="The Session tab in the Light theme during a keyboard conversation"></td>
<td><img src="docs/images/panel-compact.png" alt="The Compact view during the Test's file transfer: Tune and the signal window's button beside the display, Mode sending at 16 and receiving control frames, the SNR, the throughput, the session's time, and the speed and channel plots"></td>
</tr>
<tr>
<td><sub><b>Light</b>, for a screen in daylight, during a conversation: what was sent stays in the
Send box and gets a ✓ once the other station has all of it.</sub></td>
<td><sub><b>Compact</b>: the state, <b>Tune</b> and the signal window's button, the four readings
that matter and both plots, small enough to sit beside the programs that use it.</sub></td>
</tr>
<tr>
<td><img src="docs/images/signal-window.png" alt="The undocked signal window's Compact view at the receiving station during a Test: the probe on the tone floor, then the session's OFDM bursts, between red lines at the signal's edges"></td>
<td><img src="docs/images/panel-log.png" alt="The Log tab during a Test session"></td>
</tr>
<tr>
<td><sub>The <b>undocked signal window</b> (Compact view): spectrum and waterfall in a window of
their own, with a Busy lamp and Tune, here at the receiving station during a Test: its probe on
the tone floor, then the session's OFDM bursts.</sub></td>
<td><sub><b>Log</b>: one line an entry, tagged and filtered, with <b>Send files…</b> for logs and
recordings.</sub></td>
</tr>
</table>

## Features

★ marks the features that set Aether apart; the first list sums them up, and the lists after it
cover everything else it does.

### What sets Aether apart

* **★ Open from end to end.** The air interface is a public specification
  ([`docs/spec/air-interface.md`](docs/spec/air-interface.md)) whose tables are generated from
  the reference model, so anyone can build a compatible station or check what is on the air.
  The source is MIT or Apache-2.0. Every rung, the fastest included, is open to every station:
  no licence key, no registration, no speed tier.
* **★ It checks the rules before it keys.** Every transmission, of every kind, is judged
  against the licence's rules at the dial the radio is on, before the key goes down: band,
  licence class, data segment, the signal's measured occupied bandwidth against the segment's
  edges, and local, remote or automatic control. FCC Part 97 is built in, 160 m to 6 m with
  the 60 m channels. Until Setup says which rules apply, nothing transmits.
  ([ADR-0018](docs/adr/0018-the-regulatory-gate.md),
  [`docs/user/fcc-regulatory-controls.md`](docs/user/fcc-regulatory-controls.md))
* **★ Collision-free by design.** The calling station grants every transmission slot; the
  other station keys only in a slot it decoded in time to start, and its keying gate refuses a
  late start rather than key into the caller. There is no turn to lose and no guess about who
  holds it. The rules were checked on a formal (TLA+) model and in 5 040 randomised and 224
  adversarial simulated sessions without an overlap, and the scenario harness counts every
  overlap on the air in every run ([ADR-0069](docs/adr/0069-granted-slots.md),
  [`04-formal-spec.md`](docs/research/link-architecture/04-formal-spec.md)).
* **★ It gets through deep below the noise.** The slowest rungs are a constant-envelope tone
  floor that sends at the transmitter's full peak power: 36 bit/s at 10 % frame error from
  −19 dB SNR on a steady channel and −11.7 to −14.5 dB on the ITU fading channels. Probes and
  beacons go there, and so does a call to a station heard weakly or not heard lately. A 2300 Hz
  session completes on the simulated fading
  channels down to −14 dB on ITU Moderate and Poor and −10 dB on Good
  ([`bench/README.md`](bench/README.md#the-tone-floor-tone_floorcsv-link_tone_floorcsv-p9-8--adr-0013)).
* **★ It chooses its speed by what actually arrives.** Each station picks the rung for its own
  data by how much each rung has delivered per second of airtime, with a frame the other
  station never heard counted as lost, and now and then tries the next rung up with a single
  frame ([ADR-0099](docs/adr/0099-one-rate-controller-at-the-sender-and-link-protocol-12.md)).
  A frame the path will not carry at any slower rung is cut into pieces that it will, so a
  transfer does not stall ([ADR-0086](docs/adr/0086-a-stuck-frame-goes-in-pieces.md)).
* **★ It learns the radio it drives.** Aether times its own radio's keying and its own
  rendering, and starts each answer that much early so it reaches the air on time. It tells the
  other station how long its radio takes to hear again (a VOX interface's hold), learns the
  same of stations that do not say, follows a station whose rig is off frequency or drifting,
  and keeps its busy detector's noise floor right while the radio's AGC turns the gain down and
  up ([ADR-0071](docs/adr/0071-the-keying-latency-counts-the-radio-and-the-render.md),
  [ADR-0079](docs/adr/0079-the-receiver-follows-a-session-station-off-frequency.md),
  [ADR-0078](docs/adr/0078-the-busy-detectors-floor-follows-the-radios-gain.md)).
* **★ A radio filter that cuts in costs little.** Both receivers read the noise across the
  band, so a receive filter that cuts into Aether's signal costs far less: with a receiver's IF
  shift turned fully left, 23 dB down across the top of a 2300 Hz signal, OFDM rungs 13 and 16
  went from no frame decoded to 30 of 30. The waterfall marks the signal's edges in red, so a
  filter that cuts shows at a glance, and a banner says when the receive audio clips
  ([ADR-0104](docs/adr/0104-the-receivers-read-the-noise-across-the-band.md),
  [ADR-0132](docs/adr/0132-the-receive-filter-is-not-read.md),
  [`noise_shape_cuts.csv`](bench/baselines/noise_shape_cuts.csv)).
* **★ Every contact can become a measurement.** A two-way probe says how each station hears
  the other without starting a session. A Test session measures a path end to end and records
  it. Recordings keep what the modem made of every frame beside the audio, replay through the
  receiver, and line up with the other station's; one button sends them to the project or asks
  the other station for its side.
* **★ Two bandwidths that find each other.** 2300 Hz for Winlink and the most data, 500 Hz for
  peer-to-peer contacts. A 2300 Hz station answers a 500 Hz call at 500 Hz, calls a station it
  knows runs 500 Hz at 500 Hz, falls back to 500 Hz after unanswered calls, and goes back to its
  own afterwards. Probes and beacons are heard across bandwidths.
* **★ Native everywhere, headless too.** One modem for Windows, Linux (x86-64 and ARM64) and
  macOS, with no emulation layer; the daemon alone runs a Raspberry Pi 4 gateway under systemd,
  and its panel can be watched from a browser over an SSH tunnel. A documented JSON control API
  drives everything the panel does.
* **★ One radio, several programs.** A Winlink gateway program on the host port and a RadioPost
  gateway on the control API can run on the same radio at once. Each program claims its own
  callsigns; a call is answered only while the program holding its callsign listens, and the
  session is that program's alone. Under automatic control only a program answers calls
  ([ADR-0106](docs/adr/0106-each-program-answers-for-its-own-callsigns.md),
  [ADR-0107](docs/adr/0107-under-automatic-control-only-a-program-answers-and-its-session-goes-with-it.md)).
* **★ Every number can be reproduced.** The Python reference model is the specification and
  the shipped Rust core is held bit-exact to it in CI. Every performance figure comes from a
  benchmark curve committed in [`bench/baselines/`](bench/baselines/). A scenario harness runs
  two real daemons through simulated band conditions every night, and more than a hundred
  short decision records ([`docs/adr/`](docs/adr/)) say why each choice was made.

### The modem

* Two waveforms, **2300 Hz** and **500 Hz**, changed live with no restart.
* A **twenty-rung ladder at 2300 Hz**, from 36 bit/s to about 5.5 kbit/s: the tone floor
  (rungs 0–1), four fast tone kinds at 50 and 100 baud (76–228 bit/s, rungs 2–5) and OFDM from
  BPSK 1/5 to 64-QAM 5/6 (rungs 6–19).
* A **fifteen-rung ladder at 500 Hz**, from 36 bit/s to about 1 kbit/s: the tone floor, three
  four-tone kinds (76, 112 and 139 bit/s) and OFDM to 64-QAM 5/6.
* ★ The **tone floor**: 16-FSK, one tone at a time with continuous phase, so the envelope is
  constant and the transmitter's whole peak power goes into it; three Costas sync blocks name
  each frame's kind. The same frames on both bandwidths, so a 500 Hz and a 2300 Hz station hear
  each other's calls, probes and beacons.
* **3GPP TS 38.212 LDPC** with CRC and rate matching, and **HARQ incremental redundancy**:
  retransmissions carry fresh parity that the receiver soft-combines with what it already has.
* Each frame states **exactly how many frames of its transmission follow**, outside the
  codeword, so a receiver knows when a burst ends without waiting on silence and copies still
  combine.
* **Peak reduction** (clip and filter) on the OFDM frames, and an **impulse blanker** against
  static crashes.
* A **matched-filter-bank preamble detector**, so at the bottom of the OFDM ladder the code,
  not acquisition, sets the limit; every curve is measured with up to ±100 Hz of tuning error
  and ±50 ppm of sound-card clock offset.
* A receiver that **weighs each OFDM carrier by its own noise**, so a narrowband interferer
  inside the passband costs the carriers it sits on, not the frame
  ([ADR-0043](docs/adr/0043-per-carrier-noise-and-the-rv-order.md)).
* An OFDM **channel estimate that takes the path's delay out before it interpolates** between
  pilots, so a channel whose phase turns quickly across the band is followed: 44 % more frames
  decoded on ITU Poor at both bandwidths, and no point of the bench more than a frame worse
  ([ADR-0131](docs/adr/0131-the-channel-estimate-takes-the-delay-out-before-it-interpolates.md),
  [`channel_estimate.csv`](bench/baselines/channel_estimate.csv)).
* Receivers that read **the shape of the noise across the band**, from the pilots and the
  tones, so a radio filter that cuts into the signal, noise and all, no longer reads as a bad
  channel ([ADR-0104](docs/adr/0104-the-receivers-read-the-noise-across-the-band.md)).
* **Pilot tracking that follows fast flutter** (polar and auroral paths) and **per-tone level
  tracking** on fading, each measured on the flutter channel too
  ([ADR-0082](docs/adr/0082-the-ofdm-receiver-follows-a-channel-that-moves-within-the-frame.md),
  [ADR-0080](docs/adr/0080-the-four-tone-receiver-reads-each-tones-level-from-the-data.md)).
* An **echo reading** on the tone floor's frames that keeps a long-delay NVIS path off the
  rungs its echo would break ([ADR-0087](docs/adr/0087-the-tone-floor-reads-the-paths-echo.md)).
* A **streaming receiver** that runs in a fraction of real time on a modest mini PC, and puts
  back the gaps a sound card drops so the station's clock stays true
  ([ADR-0089](docs/adr/0089-a-capture-skip-is-put-back-as-silence.md)).

### The link

* **Selective-repeat ARQ** with HARQ, sessions of any length, and bursts sized to fit the key
  watchdog.
* ★ **Granted slots** (above): the caller grants every slot, and the station that was called
  keys only in a slot it has read.
* ★ **Rate selection by measured delivery** at each sender, starting from what the call
  measured and trying the next rung up with one frame at a time.
* **Stuck frames re-encoded or split** into pieces a slower rung can carry.
* **Compression** (deflate over the session), negotiated at connect, off by default.
* **Calls** chosen by how well the station called was last heard: a weak station is called on the
  tone floor, a strong one in OFDM first, and one not heard lately both ways back to back. Setup
  step 4's *Call tries* sets how long a call lasts: two tries by default, up to 15
  ([ADR-0126](docs/adr/0126-the-capped-call.md)).
* A **link probe**: one frame and one answer, no session, giving the SNR each way; answered
  across bandwidths, and tried once more if the first goes unanswered.
* **Beacons**: the station's callsign on the tone floor, once or every 10–60 minutes while
  someone is at the station; never under automatic control.
* **Datagrams** outside sessions, for KISS programs, at a rung both bandwidths hear.
* An orderly **disconnect** that delivers what is queued for a minute at most, then closes, and
  closes at once when what is queued could not go in that minute at the session's rate; its last
  frame acknowledges the other station's last data, so no round is spent on it. **Abort** leaves
  at once, with the other station told.
* **Hand-overs that wait for the program**: after the other station's last data, a station gives
  its program about a third of a second to answer before it takes its turn, so a Winlink reply
  goes out in the next transmission rather than an exchange later (Winlink-shaped sessions about
  9 % shorter on the harness; [ADR-0135](docs/adr/0135-hand-overs-and-endings.md)).
* **Closing identification** handled for you: each station's identifier is the last thing it
  sends for a session, after the other's goodbye, never over it; a US callsign always identifies
  (§97.119), without its SSID. It goes in Morse, within the 20 wpm cap on an automatic
  identifier, or in Aether's own signal if Setup step 4 says so
  ([ADR-0127](docs/adr/0127-identify-in-the-data-signal.md)).
* **Several callsigns**: a station answers to its own, and each program attached answers for
  the callsigns it claims (an external program's `MYCALL`), with SSIDs and `/` suffixes.

### Working with the radio

* **Keying** by a serial port's RTS or DTR line, by the radio's own **CAT** command (Yaesu,
  Kenwood, Icom CI-V), through **rigctld** (Hamlib) or **FLRig**, by a **CM108-class** codec's
  GPIO pin (DRA, URI), by **VOX**, or by the **external program** on `PTT ON`/`PTT OFF`.
* Over CAT, rigctld or FLRig, Aether **reads the dial** once a second when idle and **tunes the
  radio** when a dial memory is picked; with FLRig or rigctld an external program can tune
  through the same radio at the same time.
* **Dial memories** seeded from the project's calling-frequency plan for 80 m to 6 m
  ([`docs/user/frequency-plan.md`](docs/user/frequency-plan.md)), and *Dial is at* for a radio
  that cannot report its dial.
* **Key 1 s** checks the PTT and says whether the radio's receive audio changed while keyed;
  **Tuner tone** for an antenna tuner; **Set drive** sends real bursts to set the level against
  the ALC; the last transmit peak shows the modem's headroom.
* A **receive level** meter (Setup step 3) that says *Good*, too quiet, or clipping.
* The spectrum and the waterfall mark the edges of Aether's signal in red, so a receive filter
  that cuts the signal shows at a glance, and a banner says when the receive audio clips.
* A **key watchdog** (30 s by default), whole bursts handed to the sound card at once, and the
  key released by the sound card's own clock, not a guess.
* **Every release checked** over CAT, rigctld or FLRig: the radio is asked whether it left
  transmit and the release sent again if not, since a Yaesu or a Kenwood answers nothing to it
  and RF in the CAT cable can garble it. A radio still transmitting after three releases is said
  in the Fault banner and released every 2 s until it receives
  ([ADR-0143](docs/adr/0143-a-release-is-checked-and-the-power-setting-read.md)).
* The **power setting** of a Kenwood or a Yaesu on CAT is read, and a banner says when it is
  above the power Setup gives for the station.
* **A sound card that comes back**: one missing at start or unplugged mid-run is tried again
  every second (every 10 s after a minute) and taken back when it returns; meanwhile nothing
  keys, the key is let go, and the panel and any external program are told. On Windows a USB
  codec plugged into another port comes back under a new name (*2- USB Audio CODEC*); Aether
  finds it and uses it, and **Keep** saves the name
  ([ADR-0137](docs/adr/0137-the-sound-card-comes-back.md)).
* ★ **Turnaround** declared in the call, so the other station waits for this radio to hear
  again; an **answer gap** for a VOX station that does not declare one, also **learned per
  station** from its calling again.
* ★ **Keying latency learned**: Aether measures its radio's keying command and its own
  rendering and places each answer to start on time.
* A **busy detector** on level, a narrowband signal's shape and decoded frames: calls, probes
  and beacons wait for a clear channel (and through the pauses of another session heard on the
  frequency); answers inside a session never wait.
* The receiver **follows a station off frequency** during a session and returns to the dial
  after.
* **Scanning** for a program that asks (RadioPost Gateway does): up to four dials, 4 to 5 s on a
  quiet one and about 19 s where a call is heard under way. The radio never moves during a
  contact, and the knob or the panel's Stop ends the scan
  ([ADR-0129](docs/adr/0129-the-station-scans-for-a-program.md)).
* The first transmission after an external program attaches is checked: if the receive audio
  does not fall while keyed, and is not the station's own signal coming back (a TX-500 returns
  it), the log says the radio may not be transmitting. The check listens in 1–2.5 kHz, clear of
  any interface's hum ([ADR-0136](docs/adr/0136-the-keyed-audio-watch-knows-its-own-signal.md)).

### The rules, built in

* ★ **FCC Part 97** as data: the bands from 160 m to 6 m in ITU Region 2, the data segments,
  privileges by licence class, the 60 m channels, the automatic-control sub-bands, power limits
  and the voluntary band plan, read from the e-CFR.
* ★ **What each rung occupies** is measured, both ways the rule can be read, and the wider
  decides; it is judged against the segment's edges with a margin, and near an edge the link is
  held to the rungs that fit.
* ★ **Local, remote or automatic control**, which Aether never guesses; under automatic control
  every transmission stays inside the §97.221(b) sub-bands (or on 6 m), and an **answer-only**
  mode takes calls and makes none.
* A **rules badge** in the header (*Legal*, *Warning*, *TX blocked*) with its reasoning, a
  Rules card in Diagnostics, and band-plan guidance where a legal transmission sits outside
  the band plan's digital areas.
* *None* for operators under another administration's rules, who check every transmission
  themselves.

### External programs and other software

* The **published TNC host interface** (command port 8300, data port 8301) that Winlink Express,
  Pat, VarAC and RMS Trimode already use: Winlink P2P and gateway sessions, VarAC chat, pings,
  files and CQs, and Trimode gateways that scan.
* **Programs that scan the radio themselves**: RMS Trimode on several channels and VarAC's
  Frequency Scanner move the radio without telling the modem. With **Scans channels** ticked,
  Aether keeps the program on the channel a call is arriving on, and never answers a call it
  heard partly on another channel. On the air with a scanning Trimode gateway since 2026-11-27.
* **VarAC in one step** (Windows): Aether finds VarAC and offers to set it up. It writes a VarAC
  profile, *VarAC_Aether*, a copy of yours with only the modem settings changed, and an Aether
  profile, *VarAC default*. Switch VarAC's profile to run it on Aether, and back to run it on
  VARA. After an update that changes what VarAC needs, Aether offers to bring both up to date.
* **Winlink's programs found** (Windows): Setup lists every install of Winlink Express, RMS
  Trimode and RMS Packet on the computer, one row per install, with the port each points at, and
  makes an Aether profile of the ones ticked from their own radio and TNC settings (callsign,
  bandwidth, keying, port). It changes a program's own settings (Winlink Express's *Auto Launch
  Vara*, the program Trimode starts as its VARA) only when asked, with the program closed, and
  keeps the old file.
* Either side can own the radio: **Aether keys** (CAT, rigctld, FLRig, serial, CM108, VOX), or
  the **external program keys** and tunes it on Aether's `PTT ON`/`PTT OFF`.
* **One place for each setting**: while a program is attached, its callsign and its `BW500`
  / `BW2300` / `BW2750` set the station's. Setup keeps showing the station's own, greyed, with
  what is in use beside it (*In use: 2300 Hz · external program*), and they come back when it
  leaves; the program sees only its own sessions.
* ★ **Several programs on one station**: a program on the host port and programs on the control
  API each claim their own callsigns, with answering off until they say. A call is answered only
  while the program holding its callsign listens, the session is that program's alone, and the
  others see the channel busy until it ends. A program that crashes stops being answered for,
  and its call or session ends with it
  ([ADR-0106](docs/adr/0106-each-program-answers-for-its-own-callsigns.md),
  [ADR-0107](docs/adr/0107-under-automatic-control-only-a-program-answers-and-its-session-goes-with-it.md)).
* While any program is attached it speaks for the station: the station's own callsigns no
  program holds are not answered, and Setup step 1 says whose callsign is in use (*In use:
  N1CALL-10 · RadioPost Gateway*)
  ([ADR-0108](docs/adr/0108-every-program-speaks-for-the-station-and-setup-says-whose-callsign-it-is.md)).
* `BUFFER` is said again every 50 s while the count stands still, so a program that waits on it
  (Pat's VARA driver gives up after a minute) does not drop a slow session
  ([ADR-0109](docs/adr/0109-a-count-that-stands-still-is-said-again.md)).
* A program's **inactivity timer is not taken for its operator**: Winlink Express hangs up a P2P
  session five minutes after it sent its message, and Aether holds that `DISCONNECT` while what is
  queued could still go within 15 minutes, with a banner offering **Disconnect** and **Abort**
  ([ADR-0134](docs/adr/0134-a-programs-inactivity-timer-is-not-its-operator.md)).
* A program **listening for calls** can ask for the widest bandwidth, so the station answers calls
  at 2300 Hz and 500 Hz alike while it listens (RadioPost's P2P listener does); the request goes
  with the program, and gives way to a bandwidth another program chose.
* A **KISS-over-TCP port** (127.0.0.1:8100) for APRS and packet programs and VarAC's broadcasts,
  several clients at once, with ACKMODE; each frame goes on the air as a datagram that any
  Aether station hears ([`docs/user/kiss.md`](docs/user/kiss.md)).
* A **control API**, JSON over WebSocket or `POST /v1/<method>`, with events for everything the
  station does; a program on it claims its callsigns and is told which sessions are its own.
  Loopback by default, and a token required on any other address
  ([`docs/spec/control-api.md`](docs/spec/control-api.md)).
* **One instance**: an external program launching Aether while it runs brings up its window.

### The station panel

* A **display well** across the top of every tab: the state and the other station, the dial,
  the rung each way during a session, the SNR, and the TX, RX and Busy lamps, plus the rules
  badge and a Modem lamp.
* **Full**, **Compact** and **Mini** views, with **Tune** and the signal window's button beside
  the display well in the small ones, and a **Light** theme for daylight and sunlight (lit lamps
  become filled blocks in glare). Each view keeps its size and the window its place.
* **Banners** across every tab, in Compact and Mini too: the session (and whose it is, when a
  program's), the identifier still owed after a call nobody answered, setup still needed,
  unsaved changes, a station in another bandwidth, protocol or SSID (with buttons that fix it), a
  program's disconnect held, clipped receive audio, the radio set above Setup's power, a sound
  card back in another USB port, and faults (a radio still transmitting after its release among
  them); an **×** puts one away until there is something new. A **chime** when a session comes
  up and when it ends.
* A chip naming the **programs using the station** and whether each is answering, with the
  callsigns each answers for in its tooltip.
* **Session**: the dial and its legality, call, probe, beacon and Test, keying and drive, the
  conversation, and the recorder.
* A **Send box that tracks delivery**: what was sent stays with its time and turns ✓ only when
  the other station has all of it, in order, or ✗ if the session ended first.
* **Status**: link and channel readings (**Mode** with a row each way, *Sending* and
  *Receiving*, which says *Control* while the other station only answers), the speed over ten
  minutes on a log scale against the rate of the rung each way, the SNR of every frame against
  the rung's threshold, the channel's level and busy periods with adjustable axes, and counters.
* **Stations**: the 200 stations heard most recently, with bandwidth, beacons and filters, and
  the last 500 sessions with what crossed each way, the fastest rung each way, how each station
  heard the other and how the session ended.
* **Diagnostics**: constellation, spectrum and waterfall (span, floor, gain, speed, palette,
  and red lines at this station's occupied bandwidth), undockable into a window of its own with
  its own Full, Compact and Mini views, a Busy lamp, Tune and *Keep on top*; the receiver's
  readings; every frame found, decoded or not; the rules' decisions.
* **Setup**: one numbered flow (callsign and rules, radio interface, receive level, modem,
  application, save), interface presets, and **profiles** saved, switched, exported and imported
  (what belongs to the computer stays out of them); unsaved changes are marked on every tab.
* **Log** with filters, and **Help / About** with the version, the paths and the updates.
* A tooltip on every control, reading and box, and screen-reader roles on the live readings.

### Measuring, recording and reporting

* ★ A **Test session** against any listening station: probe, call, message, file, a short
  measurement at each rung, disconnect, recorded as one report the project can replay
  ([`docs/user/field-test.md`](docs/user/field-test.md)).
* **Recordings** of the radio's audio at 48 kHz with a JSON record of every frame, the busy
  detector's readings, each rate decision and the keying; every session automatically if
  wanted, and on until the closing identifiers have gone.
* ★ With CAT, rigctld or FLRig a listening recording also keeps the radio's **S-meter** and dial,
  and on a Yaesu its AGC, mode, filter, RF gain, attenuator and preamp; **Mark** numbers the
  moments you change something on purpose.
* `aetherd --replay` runs a recording back through the receiver; `--busy-trace` re-runs the busy
  detector over one.
* ★ **Send files…**: one zip of logs, the diagnostic bundle and chosen sessions, uploaded to the
  project with a progress bar, emailed, or **requested from the other station** by a link that
  opens its form filled in; or a Test reported as a GitHub issue. A program's own log goes in
  too when the program offers it (RadioPost's does).
* **Debug mode** during the field trials: sessions a program runs (Winlink Express, Pat, VarAC,
  RadioPost) are sent to the project after they end. A window asks the first time Aether opens,
  and nothing is sent until it is answered; one switch turns it off.
* Logs of every run kept for 30 days, and a **diagnostic bundle** of the station's state.

### Installing, updating and running unattended

* A **Windows installer**, Linux **`.deb`** and **AppImage**, a macOS **Apple Silicon** build,
  and the **daemon alone** for Linux x86-64 and ARM64, Windows and macOS, with an SBOM and
  `SHA256SUMS` beside every release.
* **Signed in-place updates** on stable, beta or nightly channels; a protocol change is offered as
  *Update required*; **Restore the previous version** puts back the settings that version reads.
* Settings carried forward across versions by migration, with backups to go back to.
* Updates and uninstalls ask the modem to stop rather than kill it, so a CAT-keyed radio is not
  left keyed; the window asks before closing over a session, a call or a Test, and a stopping
  modem ends its session with a goodbye and its identifier.
* A **gateway kit**: headless install, a systemd unit, cross-compiling for ARM64, automatic
  control inside the §97.221(b) sub-bands, and step-by-step RMS Trimode and Winlink Express
  setups ([`docs/user/gateway-kit.md`](docs/user/gateway-kit.md),
  [`docs/user/winlink-gateway.md`](docs/user/winlink-gateway.md)).

### How it is built and tested

* ★ A **Python reference model** that designs and validates the waveform and generates the
  golden vectors the **Rust core** is held to bit for bit; CI regenerates every vector and fails
  on drift, and the protocol engine is replayed against the model input by input.
* A **calibrated HF channel simulator** (ITU-R F.1487, SNR in 3 kHz, streaming and seeded).
* ★ A **scenario harness** that runs two real daemons in lockstep through band conditions:
  fading paths from NVIS to polar, other data stations and RTTY contests, FT8 beside the
  passband, static crashes, AGC, VOX radios slow to switch, slow computers and dropped audio,
  with stand-ins for host programs and gateways; a quick set in CI, the whole set nightly and a
  gateway's day weekly, each run judged on invariants as well as results
  ([ADR-0042](docs/adr/0042-the-scenario-harness.md), [`bench/scenarios/`](bench/scenarios/)).
* **Strict tests**: no threshold is ever relaxed to make a suite pass; a known defect is a
  strict `xfail` that names it.
* **The panel checked in a browser**: the manual's screenshots are taken of the real panel fed
  made-up data, and CI drives the same scenes in headless Chrome and checks what each shows
  (`tools/manual/panel_check.mjs`).
* **Fuzzing** of every parser that takes bytes from outside: frames off the air, datagram
  fragments, the decompressor, the KISS port and the host program's commands
  ([`core/fuzz/`](core/fuzz/README.md)).
* The four places a change is tried before an operator relies on it, and what each can and
  cannot show: [From the model to the air](#from-the-model-to-the-air).

## Getting it

* **Desktop:** download the installer for Windows, Linux or macOS from
  [Releases](https://github.com/KK4ODA/aether-hf/releases) and follow
  [`docs/user/install.md`](docs/user/install.md). [The operator's manual](docs/manual/manual.md)
  covers the whole application, with schematics and screenshots, and every release carries it as
  a PDF. On first start the panel opens on Setup: the callsign and
  the rules, the radio interface (sound card, keying and CAT), the receive level and the
  modem's settings; the Session tab's *Set drive* sets the transmit level against the rig's ALC.
  The Windows installer is not yet Authenticode-signed, so SmartScreen will ask, and the macOS
  build is not signed by Apple and untested on a real Mac: the guide says how to open it.
* **Testing on the air:** [`docs/user/tester-guide.md`](docs/user/tester-guide.md) is the one
  page a tester needs: install, set up, connect through Winlink Express, Pat or VarAC, and what
  debug mode sends.
* **External programs** (programs written for VARA; not RadioPost): turn on *External programs*
  in Setup step 5 and point the program at `127.0.0.1`, port 8300. In Winlink Express that is a
  *Vara HF* session with its automatic launch off and Aether started first; in Pat, the `varahf`
  transport. On Windows, Setup step 5's *Winlink programs* reads Winlink Express, RMS Trimode and
  RMS Packet into profiles; Winlink Express is set up
  [on one page](docs/user/one-page-winlink-express.pdf). How to set up each one, with the program
  owning the radio or Aether owning it, is in
  [`docs/user/host-programs.md`](docs/user/host-programs.md); what each program sends and what
  has been verified is in [`docs/spec/host-interfaces.md` §7](docs/spec/host-interfaces.md).
* **VarAC, on Windows** ([on one page](docs/user/one-page-varac.pdf)): do Setup steps 1 to 3
  (callsign, sound card, receive level). When the banner says VarAC is on this computer, press
  **Set up**, then **Switch to VarAC default**. In VarAC, choose *Switch profile*, then
  *VarAC_Aether*: VarAC restarts and starts Aether. Close VARA HF first. Switching VarAC back to
  its usual profile runs it on VARA again. Setup step 5's **VarAC** row does the same when VarAC
  is not in `C:\VarAC`. The manual's
  [VarAC in one step](docs/manual/manual.md#varac-in-one-step) has the details.
* **linbpq** (G8BPQ's node and BBS on Linux): a VARA port in `bpq32.cfg` pointing at Aether's
  port, in the same `INTERLOCK` group as the other modems on the radio. Several modems share one
  sound card only through one sharing layer (PipeWire, PulseAudio, or ALSA's dmix and dsnoop).
  [`docs/user/linbpq.md`](docs/user/linbpq.md) has the port section, the settings for a node
  that scans, and the sound card recipe; it is tried on the bench, not yet on the air.
* **Finding an Aether gateway:** Aether gateways are in Winlink's channel list under the service
  code **`AETHER`**, never under `PUBLIC` (a VARA station could not connect to one). In Winlink
  Express, set *Settings › Winlink Express Setup › Service Codes* to `AETHER` (or
  `PUBLIC AETHER`), then *Channel Selection › Update Table Via Internet*; in Pat,
  `"service_codes": ["AETHER"]` and `pat rmslist`.
* **APRS and packet programs:** the KISS port ([`docs/user/kiss.md`](docs/user/kiss.md)).
* **The rules:** nothing is transmitted until Setup step 1 says which rules the station runs
  under, how it is controlled and the licence class. The operator stays responsible.
* **Where to operate:** [`docs/user/frequency-plan.md`](docs/user/frequency-plan.md) proposes a
  gateway dial on every band from 80 m to 6 m, inside the automatic-control segments, and a P2P
  dial outside them where the band plan has room; the panel offers both, named for which they
  are, as dial memories.
* **Gateway:** the `aetherd-…` archive and [`docs/user/gateway-kit.md`](docs/user/gateway-kit.md).
  A Winlink gateway on Windows — RMS Trimode at home, Winlink Express in the field — is set up
  step by step in [`docs/user/winlink-gateway.md`](docs/user/winlink-gateway.md). Set Trimode's
  service code to `AETHER` alone: an Aether gateway must not be listed as a gateway for another
  modem, since the signals are not compatible.

## RadioPost

[RadioPost](https://github.com/KK4ODA/RadioPost) is email by amateur radio with no central server:
ordinary email addresses, gateways any licensed amateur can run, post offices that clubs and
groups run, and forwarding by radio when the Internet is down. It is a separate project with its
own specifications, in beta and on the air, and it is not compatible with Winlink. Aether is its first
modem; RadioPost does not depend on it.

RadioPost programs drive a modem through RadioPost's modem interface (RPMI,
[RP-4](https://github.com/KK4ODA/RadioPost/blob/main/spec/rp-0004-modem-interface.md)), which
maps one to one onto Aether's control API
([RP-4 §9.1](https://github.com/KK4ODA/RadioPost/blob/main/spec/rp-0004-modem-interface.md#91-aether)).
From `0.2.0-beta.146` the two systems can share a station: a RadioPost gateway claims callsigns of
its own (`N1CALL-10`, say) beside RMS Trimode's `MYCALL` (`N1CALL-1`), and each answers only for
its own ([ADR-0106](docs/adr/0106-each-program-answers-for-its-own-callsigns.md)). A gateway
under automatic control answers only through its programs, and since `0.2.0-beta.149` Setup
names the program whose callsign the station is using, so nothing has to be typed twice
([ADR-0107](docs/adr/0107-under-automatic-control-only-a-program-answers-and-its-session-goes-with-it.md),
[ADR-0108](docs/adr/0108-every-program-speaks-for-the-station-and-setup-says-whose-callsign-it-is.md)).
One Aether serves both; there is no separate RadioPost build of the modem. RadioPost mail has
crossed the air through an Aether gateway since 2026-11-12; [On the air](#on-the-air) shows two of
that day's sessions.

## Coming: Arcana

[Arcana](https://github.com/KK4ODA/arcana), by the same author, is a library that works with no
Internet: encyclopedias, medical references, repair guides, amateur radio rules and maps, kept on
a drive or a Raspberry Pi and read from any device on the network. Through its
[integration API](https://github.com/KK4ODA/arcana/blob/main/docs/integration-api.md), Aether
will be able to **send a cited excerpt in a conversation**: search the library from the Session
tab's Send box and send a short passage, about a kilobyte, with its source, edition and licence on
one line, and its warnings, so a medical page never goes out without them. RadioPost will bring
the same library to mail
([its plans](https://github.com/KK4ODA/RadioPost#coming-an-offline-library-beside-your-mail)).

Neither needs the other: Aether works without Arcana, you let it in once from Arcana's
**Settings → Integrations**, and Arcana itself never transmits.

## Where things stand

A full technical audit was done on 2026-09-13 — read [`docs/AUDIT.md`](docs/AUDIT.md). In
short: the original prototype's DSP, FEC, sync, audio and protocol layers each had a
disqualifying defect, and its test suite had been relaxed until it passed. Every finding was
encoded as a strict `xfail` test and retired together with the module it documented as the
Phase 1 rewrite replaced it; the audit itself remains the record of why.

The plan is [`docs/ROADMAP.md`](docs/ROADMAP.md) (architecture, DSP decisions, protocol/API
design, testing strategy, release engineering, phased tasks), and the field requirements
distilled from how the community has received other open HF modems are in
[`docs/COMMUNITY-CONCERNS.md`](docs/COMMUNITY-CONCERNS.md).

| Phase | Scope | State |
|---|---|---|
| 0 — Audit & stabilization | tooling, strict tests, CI, calibrated simulator, ADRs | done |
| 1 — Core HF modem | LDPC (3GPP TS 38.212), OFDM TX/RX, sync, end-to-end loopback, benchmarks, golden vectors | done |
| 2 — Link robustness | ARQ, rate control, HARQ-IR, low-SNR modes, PAPR, impulse noise | done |
| 3 — Application integration | Rust core bit-exact with the model, `aetherd`, PTT/CAT, control API, host interface, gateway kit | done; Winlink Express, Pat, VarAC and RMS Trimode pass the bench |
| 4 — Desktop application | station panel, Tauri shell, setup, diagnostics, accessibility | done; the three-ham usability test is open |
| 5 — Release infrastructure | one version number, installers that bundle the daemon, signed updates on three channels, SBOM, benchmark gate | done — betas flow, `0.2.0-beta.2` through `.182` |
| 6 — Field validation | recordings, replay, simulated channel, field protocol, the air, on-air crowdsourcing (the Test session) | **in progress**: on the air with other stations since 2026-09-23, Winlink through an Aether gateway since 2026-11-06, RadioPost mail since 2026-11-12; granted slots (link protocol 8 onwards), the scenario harness and the rate controller's reviews came from those sessions |
| 7 — The 500 Hz waveform and the link probe | the bandwidth peer-to-peer contacts use, the bandwidth in the handshake, answer-only, a two-way probe | done |
| 9 — The modem's second rung | a faster start, the tone floor and the middle tone kinds, fading and NVIS receivers, an A/B bench against another modem, the deferred pilot/prefix/2750 Hz experiments, time diversity — each with its curve | **in progress**: the tone floor, fast tones and four-tone kinds, fast-fading and echo-aware receivers, stuck frames in pieces done; the A/B runs and P9-3 open; time diversity paused |
| 8 — Aether on a phone | the modem in a Pi-sized box the phone talks to, then a phone app, then the modem in the phone | back burner |
| 10 — Aether FM | an FM modem on the same link layer, with legacy packet and the level set by the far station's measurement | **started 2026-11-13**: the plan and its thirteen ADRs written, the daemon behind a PHY boundary (proven unchanged for HF), the FM channel model and its recording bench built; recordings of real radios wait for a dummy load and an attenuator |

## Architecture in one paragraph

Application adapters (the host interface for Winlink and chat programs, a KISS port, and the
control API that RadioPost's modem interface maps onto; AGWPE with FM) sit on a PHY-agnostic
link layer (session, granted slots, selective-repeat ARQ with HARQ-IR, rate selection,
compression, datagrams) and a modem framework (frame codec, scheduler, metrics), which drive a
pluggable PHY (HF OFDM and tone frames; FM later) over a hardware abstraction (audio, PTT, rig
control, or the channel simulator). Nothing reaches the transmitter without the regulatory
gate's leave. The Python model in `model/` is the specification: it designs and validates the
waveform and generates the golden vectors the Rust core in `core/` is held to, bit-exactly, in
CI. The desktop shell in `app/` supervises the daemon and serves its panel (ADR-0001, ADR-0005).
Diagrams and rationale:
[`docs/ROADMAP.md` §4](docs/ROADMAP.md#4-recommended-target-architecture).

## From the model to the air

A change to the modem is tried in four places before an operator relies on it. Each is slower
and harder to repeat than the one before, and each sees something the one before cannot.

Think of the rungs as a car's gears and the rate controller as its automatic gearbox. The model
tests the engine on a bench. The harness drives the whole car round a test track. The oracle
drives the track once in each gear and compares each lap with the automatic's. The air is the
open road, where the hills come when they come and a good automatic can beat any single gear.

| | The model | The harness | The oracle | The air |
|---|---|---|---|---|
| **What runs** | The Python reference model ([`model/`](model/)), which the Rust core must match bit for bit | Two copies of the real daemon, the program that ships | The harness, run again and again | Released betas at two stations, run by their operators |
| **The radio path** | Simulated signals handed straight to the receiver: no sound card, no clock | A channel server between the two daemons' audio: fading paths from NVIS to polar, noise, other stations, static crashes, AGC, radios slow to switch, stand-ins for host programs and gateways | One scenario on one draw of its fading, once with the rate controller choosing the rung and once at each fixed rung | The ionosphere, real radios, real noise and neighbours |
| **Speed** | As fast as the computer goes; the same seed gives the same answer every time | 2.5–5× faster than real time; two runs of one build can differ a little, so builds are compared over many draws | About eight harness runs for each case | Real time, and only when two operators are on |
| **When it runs** | Every push (the tests and the cross-validation vectors); every release is gated on its benchmark curves | Every push (a quick set), nightly (every scenario, three draws), weekly (a gateway's day) | By hand, when a rate question needs an answer | Test sessions, mail and P2P, from beta builds |
| **What it shows** | Whether a waveform or receiver change decodes more frames, at every SNR and on every channel class | Whole sessions: taking turns, timing, collisions, the programs around the modem; every run judged on rules that must always hold as well as on speed | How far the rate controller is from the best rung in hindsight | The paths operators actually meet; both stations' recordings, read frame by frame, settle what happened |
| **What it cannot show** | Timing, two stations taking turns, everything around the modem | How often operators meet each of its band conditions: they were written to hunt bugs, not to match the field | Paths that change during a session, where following the path beats any fixed rung; gains outside the choice of rung | The same path twice: a recording can be replayed through the receiver, but the session cannot be run again on another build |

A change goes through them in order:

1. **The model.** The change is made and measured in the Python model first.
2. **The port.** The Rust core takes it, and the vectors the model generates hold it there bit for
   bit.
3. **The harness.** The new build and the last one run the same scenarios on the same draws. Every
   run must complete without a daemon failing, a key held too long or two stations keyed over each
   other, and the new build must deliver at least as much
   ([ADR-0042](docs/adr/0042-the-scenario-harness.md), [`bench/scenarios/`](bench/scenarios/)).
4. **The air.** A beta, then sessions with other stations, read from both sides' recordings
   ([`docs/user/field-test.md`](docs/user/field-test.md)). A problem the air turns up becomes a
   harness scenario before it becomes a fix.

**Tuning waits for the air.** The model and the harness can say whether a change is safe and
whether it is faster on a given path. They cannot say which paths matter most. The rate controller
shows why: on 2026-11-17 the best fixed rung in hindsight delivered a median 14 % more than the
controller over 78 harness cases, but the controller sat too low on fast-fading and QRM paths and
too high on NVIS paths
([`docs/research/first-burst/02-oracle-breakdown.md`](docs/research/first-burst/02-oracle-breakdown.md)).
No one setting is best on all of them, and which way to trade is a question about the field, so
changes like that wait for sessions on the air.

## Repository layout

```
docs/          AUDIT.md · ROADMAP.md · COMMUNITY-CONCERNS.md · MAINTAINING.md ·
               adr/ (decisions) · spec/ (public air interface, control API, host interfaces) ·
               manual/ (the operator's manual, its schematics and screenshots) ·
               user/ (install, tester guide, gateway kit, Winlink gateway, frequency
               plan, FCC regulatory controls, host programs, KISS programs, field-test protocol) ·
               research/ (the reviews behind the larger decisions) · images/
model/         Python reference model: aether_model/{channel,waveform,fec,phy,frame,link,hal} + tests/
core/          the shipped Rust workspace: aether-fec · aether-phy · aether-link · aetherd
               (aetherd/data/: the regulatory profiles and the measured occupancy)
app/           ui/ (the station panel, no build step) · src-tauri/ (the desktop shell)
field/         the field log, findings from the air, and the recorded sessions that are now
               regression tests
deploy/        systemd unit for a gateway
tools/         benchmarks (bench_phy, bench_link, bench_tone, bench_calls …) · vector
               generators · release.py · the scenario harness (channel_server.py,
               session_matrix.py, soak.py) · field tools (field_ingest.py, two_sides.py,
               rung_reading.py, floor_trace.py, air_figures.py) · kiss_test_client.py ·
               make_occupancy.py · make_spec.py · drive_upload/ (the upload script for files
               from other stations)
bench/         committed baseline curves, including the release gate's; ab/ (the A/B bench);
               scenarios/ (the scenario harness's band conditions)
research/      frozen research code: the link review's simulator and TLA+ models
vectors/       golden test vectors (TX bit-exact, RX must decode)
Logos/         the artwork the icons are made from
```

## Working on it

The model needs Python ≥ 3.12 and [uv](https://docs.astral.sh/uv/) (`pip install uv`
works too; then use `python -m uv`). The core needs a stable Rust toolchain; the shell
additionally needs [Tauri's prerequisites](https://tauri.app/start/prerequisites/).

```bash
uv sync                      # creates .venv with numpy/scipy + dev tools
uv run pytest                # strict suite; `-m "not slow"` for the quick set
uv run ruff check . && uv run ruff format --check . && uv run mypy
uv run pre-commit install    # optional: run the same checks on every commit

cd core && cargo test --release --workspace        # acquisition is ~20x slower in debug
cargo clippy --all-targets --all-features -- -D warnings
```

`aetherd --config <file> --dry-run` runs the daemon with no radio; two daemons joined by
`[sim]` make a bench with no radio either (`docs/user/field-test.md` §1). The scenario harness
runs two daemons through a band condition in lockstep, 2.5–5× faster than the air:
`uv run python tools/session_matrix.py --tag quick` (CI's set), `--tag stress --jobs 4`, or
named scenarios from `bench/scenarios/` (its README says how to write one). CI runs all of the
above on Windows and Ubuntu and regenerates every cross-validation vector, failing on drift:
a mismatch means the core is wrong, never that the vectors are stale.

Conventions that matter:

* **SNR is always referenced to a 3 kHz noise bandwidth**; Doppler spread is the ITU-R
  F.1487 2σ value. `model/aether_model/channel.py` is calibrated to both and its tests are
  the guarantee behind every benchmark number.
* Minimum usable SNR (FER ≤ 10 %, random CFO and sample-rate offset), AWGN / ITU Poor: the
  tone floor's tone-24 (36 bit/s, both bandwidths) at −19.0 / −14.5 dB; the fastest tone rung,
  tone100-153 (228 bit/s, 2300 Hz), at −11.2 / −4.1 dB; then OFDM at 2300 Hz, BPSK 1/5 at
  −5.2 / −0.3 dB, QPSK 1/2 at +1.0 / +6.0 dB, 16-QAM 1/2 at +6.0 / +12.5 dB and 64-QAM 5/6 at
  +16.9 dB on AWGN. At 500 Hz the four-tone rungs reach −14.3, −13.0 and −11.1 dB on AWGN. The
  whole table, per channel class, is in [`bench/README.md`](bench/README.md).
* **No test threshold is ever relaxed to make a suite pass.** A known defect gets an
  `xfail(strict=True)` that names the finding; a target that genuinely changes gets an ADR.
* Numbers about the waveform come from `model/aether_model/waveform.py`, never from prose;
  the public [air-interface spec](docs/spec/air-interface.md)'s tables are generated from it.

## Contributing

See [`CONTRIBUTING.md`](CONTRIBUTING.md) for the rules and
[`docs/MAINTAINING.md`](docs/MAINTAINING.md) for how pull requests are reviewed. Issues and
pull requests are welcome; the roadmap is the queue, and the most useful contribution right
now is a Test session with another station, contributed from the Log tab (**Send files…** →
*Report my last test as a GitHub issue*) as [`docs/user/field-test.md`](docs/user/field-test.md)
describes. Protocol and DSP decisions go through short ADRs in `docs/adr/`. The
[code of conduct](CODE_OF_CONDUCT.md) is the hobby's own: be excellent to each other.

## Prior art and independence

Aether HF is designed from public standards, open literature and the open modems it has
learned from. Each decision record in [`docs/adr/`](docs/adr/) and each review in
[`docs/research/`](docs/research/) cites what it drew on.

* **The waveform.** OFDM with a Schmidl–Cox preamble. 3GPP TS 38.212 LDPC (base graph 2), with
  its CRC and its circular-buffer rate matching, which gives HARQ its incremental redundancy.
  Clip-and-filter peak reduction. The tone floor is M-FSK synchronised by Costas arrays
  (J. P. Costas, 1984), the idea that also synchronises MIL-STD-188-141 ALE and the published
  FT4/FT8 design. IEEE 802.11 LDPC, codec2/FreeDV's LDPC matrices and MIL-STD-188-110's serial
  tone were weighed and not taken
  ([ADR-0002](docs/adr/0002-waveform-parameters.md), [ADR-0003](docs/adr/0003-fec-family.md)).
* **The channel.** ITU-R F.1487's fading conditions on the Watterson model.
* **The link.** Granted slots came out of the counterexamples of a TLA+ model of the earlier
  protocol. The review compared them with PACTOR (ITU-R M.1798), MIL-STD-188-141B's 3G-HDL,
  STANAG 5066, Bluetooth's master/slave polling, 802.11's NAV and Mercury's carousel turns
  ([`03-alternatives.md`](docs/research/link-architecture/03-alternatives.md)).
* **Rate control.** Choosing each rung by measured delivery, with single-frame tries of the next
  rung up, is the approach of Wi-Fi's SampleRate and Minstrel. Its survey also read cellular
  outer-loop link adaptation, MIL-STD-188-110, STANAG 5066, ARDOP, FreeDATA and Mercury
  ([`02-survey.md`](docs/research/rate-control/02-survey.md)).
* **Open modems.** Mercury (Rhizomatica) is the one Aether learned from most directly: whole
  bursts handed to the sound card and the key held to a deadline
  ([ADR-0010](docs/adr/0010-whole-burst-to-the-card.md)), and `BUFFER` said again while it stands
  still ([ADR-0109](docs/adr/0109-a-count-that-stands-still-is-said-again.md)). ARDOP, FreeDATA
  and codec2/FreeDV's data modes were read for comparison.
* **The interfaces.** KISS follows Chepponis and Karn's *The KISS TNC* (1987). Keying and the
  dial follow the radio makers' CAT manuals, the CM108's data sheet, and the published protocols
  of rigctld and FLRig. Pat's open VARA driver was read to see what a host program expects of
  `BUFFER`. The closed host programs, Winlink Express, VarAC and RMS Trimode, are tested as
  they ship.
* **The rules.** FCC Part 97 from the e-CFR, and the band plan from the ARRL's. The calling
  frequencies also follow the IARU Region 1, 2 and 3 band plans.

**VARA is a black box.** Aether uses only VARA's published documents: the TNC command list,
the KISS notes, the quick guide and the published specification. Nothing in Aether comes from
VARA's signal, its timing on the air or a recording of it, and no design is argued from what
VARA seems to do. Aether's frames are not compatible with VARA's on the air, and its `VERSION`
answers with Aether's own name.

Aether HF is not affiliated with or endorsed by the authors of VARA, Winlink (Winlink Express,
RMS Trimode), Pat or VarAC. Their names are used only to say what Aether works with.

<!-- tota-support:start -->
## Support

Aether HF is free and stays free. It is written by KK4ODA, who also runs
[Tiles on the Air](https://tilesontheair.com), a free program for portable
operators, and both are kept going by the people who use them. If Aether HF is
useful to you, a contribution through the
[Tiles on the Air giving page](https://tilesontheair.com/Giving) helps keep this tool and Tiles
running. Nothing is ever locked behind it, and a bug report or an on-air
report helps just as much.
<!-- tota-support:end -->

## License

Dual-licensed under **MIT OR Apache-2.0** — see [`LICENSE-MIT`](LICENSE-MIT) and
[`LICENSE-APACHE`](LICENSE-APACHE). Contributions are accepted under the same terms.

## Authors

KK4ODA — author. Development is done with Claude Code as a co-developer; all design
decisions and on-air responsibility remain with the licensed operator.
