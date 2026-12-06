# KG9NI's RadioPost calls to the scanning gateway (2026-12-05)

KG9NI's RadioPost client called RadioPost Gateway at `KK4ODA-1` twelve times on 2026-12-05, beta.190
at both ends, all at 2300 Hz. `KK4ODA-1` accepted four of them. Two carried mail both ways: a short
exchange on 40 m at 05:14Z (60 s) and one on 20 m at 16:15Z (350 s). The other two were empty:
KG9NI's end stopped its call while `KK4ODA-1`'s acceptance was in the air or unread, and `KK4ODA-1`
sat in a session with nobody for 265 and 268 s, off its scan. In the two sessions recorded at both
ends no transmission overlapped the other station's. The path was lopsided on both bands: KG9NI
heard `KK4ODA-1` about 6 dB weaker than the other way. On 20 m the weak direction delivered less
than ITU Moderate fading does at its readings, under noise bursts at KG9NI's receiver. Four defects
came to light, none of them in the rate controller: the daemon reports bytes the other station
received as not delivered when a DISC acknowledges them (§8); a setup identifier goes out on
whatever dial the radio is on 30 s later, three times on another band (§7); a call whose radio
another program moves goes on with no word of it (§6); and KG9NI's capture pads clock jitter with
silence (§9).

* **Who**:
  * **KG9NI**: RadioPost client 0.1.0-beta.48 and beta.49 on Linux, Aether keying by the SignaLink's
    VOX and reading the dial from FLRig (`flrig_dial`, a kind of KG9NI's own build: the stock daemon
    has no such keying and no `radio.hold`, though the build says beta.190). linbpq shares the radio
    and scans 3.586, 3.596 and 7.1013 MHz. `turnaround_ms` and `answer_gap_ms` 700. No power, grid
    or antenna in Setup.
  * **`KK4ODA-1`**: RadioPost Gateway 0.1.0-beta.48, scanning 7.101, 3.590 and 14.107 MHz (`call_s`
    54), the FTDX10 through rigctld, 50 W into the T2D, identifying in the data signal.
* **The files**, none committed: the debug zips `20261205-051615Z KK4ODA-1` and `20261205-051619Z
  KG9NI` (the 05:14Z session, both sides with audio), `20261205-060946Z KK4ODA-1` (the 06:04Z
  session, one side), and `20261205-162201Z KK4ODA-1` and `20261205-162207Z KG9NI` (the 16:09Z and
  16:15Z sessions; KG9NI's side of 16:15Z only). Each holds the station's log and its program's log.
  KG9NI's daemon log covers 00:54Z to 16:22Z. Fetched through temporary copies.
* **Read with** `tools/two_sides.py`, `tools/rung_reading.py`, `tools/air_account.py`, both
  sidecars' keyings merged on one clock, the model's tone receiver run on the audio, and
  `docs/research/rate-control-4/scratch/delay_profile.py`.
* **The clocks**: on 40 m the loops put the stations 32 ms from the recordings' stamps. On 20 m
  `two_sides.py` found too few clean changes of hands; the loops measured frame by frame sum to
  0.606 s, and equal legs put the clocks 98 ms from the stamps. §2 gives both.
* **Not in hand**: `KK4ODA-1`'s daemon log for 06:09:44–14:53Z (none of the zips covers it); KG9NI's
  sides of 06:04Z and 16:09Z, if any were recorded; KG9NI's power, antenna and receiver settings.

## 1. The calls of the day

| KG9NI called (UTC) | dial | how it ended | what `KK4ODA-1` did |
|---|---|---|---|
| 01:19:55 | 7.101 | stopped at 50 s | its visits to 7.101 fell between the tries; nothing noticed |
| 01:21:00 | 3.590, then moved (§6) | stopped at 170 s | noticed 4 tries on 3.590, decoded none |
| 01:27:32 | 3.590 | stopped at 33 s | noticed 5 tries, decoded none |
| 05:02:05 | 3.590 | stopped at 11 s | noticed its one try (confidence 1.51), decoded nothing |
| 05:02:28 | 3.590 | stopped at 78 s | four visits to 3.590 lay 1.5–4.6 s inside tries; nothing noticed |
| 05:13:55 | 7.101 | **connected** at its 2nd try, 22.5 s | the 05:14Z session (§3) |
| 05:57:42 | 3.590 | stopped at 47 s | its three visits to 3.590 fell between the tries (§5) |
| 06:04:01 | 3.590 | stopped at 20 s, 1.15 s into the acceptance | an empty session, 265 s (§4) |
| 06:04:32 | 7.101 | stopped at 41 s | parked on 3.590 in that empty session |
| 06:13:33 | 3.590, then moved (§6) | stopped at 60 s | not known: its log is missing |
| 16:09:34 | 14.107 | stopped at 26 s, acceptance unread | an empty session, 268 s (§4) |
| 16:15:04 | 14.107 | **connected** at its 1st try, 11 s | the 16:15Z session (§3) |

RadioPost's log says *you stopped the call* for each stop: the operator's Stop, or a script acting
for the station. The day before, 16 of 18 calls ended the same way. From 19:54Z on 2026-12-04, when
`KK4ODA-1`'s log begins, to 00:35:56Z, RadioPost Gateway was not running, and Aether under automatic
control answered nobody (ADR-0107; one call heard at 23:39:43Z at −18.2 dB).

The calls at 01:21Z and 01:27Z reached `KK4ODA-1`: its scan stayed 40–43 s on 3.590 MHz for 4 and 5
frames announced on the floor at confidence 1.14–1.38, and decoded none. At 05:02:28Z its visits
heard the middle of KG9NI's tries and noticed nothing. That is 80 m at night, the path of
2026-12-04's sessions, where the 06:04Z try below decoded at −13.0 dB.

## 2. Timing on the air

* **05:14Z (40 m)**: no overlap; the least clear air between the stations 0.850 s. `KK4ODA-1`'s
  answers reached the air 143–194 ms after their slots opened, at least 156 ms inside their limits.
  Loop sum 0.532 s.
* **16:15Z (20 m)**: no overlap; the least clear air 1.009 s. `KK4ODA-1`'s answers 192–262 ms after
  their slots by the stamps, about 100 ms less by equal legs; the least margin to the limit 88 ms by
  the stamps, about 188 by equal legs. `KK4ODA-1` keyed through rigctld in 88–103 ms; at 05:14Z it
  keyed by Yaesu CAT on its own port, measured at under a millisecond.
* KG9NI's receive audio stops 313–323 ms after its daemon keys, `KK4ODA-1`'s 25 ms after: the sound
  path's output latency and the SignaLink's VOX attack together, which the recordings cannot
  separate. KG9NI's receiver comes back 31–115 ms after the release (median 73 ms). The loops
  measure all of it, and `KK4ODA-1` decoded every header KG9NI sent.

## 3. The two sessions that carried mail

### 3.1 05:14Z, 40 m

KG9NI's second try was heard at −0.6 dB (its OFDM part) and accepted on the floor; KG9NI read the
acceptance at −5.0 dB and was connected at 05:14:18.2Z.

| what | queued | delivered | how |
|---|---|---|---|
| KG9NI's opening, 348 bytes | 05:14:18.24 | 05:14:43.90, 25.7 s | six blocks at rung 8 (BPSK ½), read at +0.2 to +3.2 dB: five at the first copy, the third by combining at its third copy |
| `KK4ODA-1`'s reply, 67 bytes | 05:14:39.63 | 05:14:50.63, 11.0 s | one frame at rung 3 (tone50-75), decoded at −14.5 dB |
| KG9NI's second, 134 bytes | 05:14:49.32 | 05:15:04.31, 15.0 s | two blocks at rung 8, the second by combining |
| `KK4ODA-1`'s last, 20 bytes | 05:14:59.93 | decoded by KG9NI at −6.6 dB (rung 1) | `KK4ODA-1` logged it *not delivered* (§8) |

KG9NI's RadioPost disconnected at 05:15:09.7Z and the session closed at 05:15:17.8Z, 59.6 s after it
came up. Both identifiers went in the data signal. The opening's rung 8 came from a reading of −0.6
dB, the start the rate review left waiting (rung 8 at −1.5 to −0.25 dB): here it carried.

### 3.2 16:15Z, 20 m

KG9NI's first try was heard at −1.9 dB and its tone part at −3.4 dB. KG9NI read the floor acceptance
at −12.1 dB and was connected at 16:15:15.3Z.

| what | queued | delivered | how |
|---|---|---|---|
| KG9NI's opening, 185 bytes | 16:15:15.33 | 16:17:21.07, 125.7 s | two blocks at rung 4 (tone100-105), both decoded at the first copy (−4.4, −3.9 dB) 12 s in; KG9NI read no answer for 114 s and sent them three more times (§3.3) |
| `KK4ODA-1`'s reply, 67 bytes | 16:15:27.70 | 16:17:30.98, 123.3 s | one frame at rung 3, four copies: two never detected, two failed (−10.2, −9.5); copies 2 and 4 decoded by combining |
| KG9NI's second, 245 bytes | 16:17:26.52 | 16:18:08.84, 42.3 s | three blocks at rung 4, each at the first copy (−4.3, −7.1, −8.7 dB) |
| `KK4ODA-1`'s last, 20 bytes | 16:17:47.27 | 16:20:33.66, 166.4 s | five copies at rung 1 (tone-36): two never detected, three failed at −16.8, −12.3 and −12.0 dB; then in pieces at rung 0 (tone-24), five sends: two never detected, one failed at −11.9, two decoded at −9.6 and −7.8 |

KG9NI's RadioPost disconnected at 16:20:29.5Z. The DISC went 26 s later, after one more exchange,
because KG9NI did not read `KK4ODA-1`'s answer at 16:20:36Z (the master grants what the slave may
still have before leaving, ADR-0039). The session closed at 16:21:05.5Z, 350 s after it came up.

### 3.3 One direction carried and the other did not

On 20 m `KK4ODA-1` decoded something in all 20 of KG9NI's transmissions; KG9NI decoded something in
7 of `KK4ODA-1`'s 20, detected only failed frames in 7, and detected nothing in 6. The first three
of `KK4ODA-1`'s answers after the opening (at 16:15:28, 16:15:45 and 16:16:15Z) reached KG9NI as
nothing, nothing and one failed frame, so KG9NI resent its two delivered blocks three times: 42.6 s
of its air for data `KK4ODA-1` already had.

Each side's decoded control frames read:

| | 40 m, 05:14Z | 20 m, 16:15Z |
|---|---|---|
| `KK4ODA-1` hearing KG9NI | median −1.4 dB (−2.6 to +2.8) | median −5.5 dB (−17.7 to −0.7) |
| KG9NI hearing `KK4ODA-1` | median −7.6 dB (−11.3 to −3.2) | median −8.7 dB (−12.5 to −6.1) |

The tone band's level on one scale gives the same 6 dB on 20 m (about −1.5 dB one way, −7.6 the
other). The direction that carried behaved as the bench says: rung 4 at the first copy down to −8.7
dB. The weak one did not. At −12 dB on ITU Moderate fading, tone-36 decodes 15 frames of 16 at the
first copy and tone-24 16 of 16 (`docs/research/rate-control-4/01-evidence.md` §4.2). Here tone-36
failed every copy it detected at −12.0 to −16.8 dB, and 6 of the reply's 14 transmissions were never
detected.

## 4. Two empty sessions after a stopped call

* **06:04Z, 80 m.** KG9NI called at 06:04:01.5Z. `KK4ODA-1` decoded the second try at −13.0 dB (echo
  0.0079), accepted it at 06:04:19.9Z, and keyed its floor acceptance at 06:04:20.37–23.79Z. KG9NI's
  end stopped the call at 06:04:21.53Z, 1.86 s after the try's release and 1.15 s into the
  acceptance. `KK4ODA-1` waited for a first header until its link timeout at 06:08:44Z, 265 s. KG9NI
  called again on 7.101 MHz at 06:04:32Z, and the gateway was parked on 3.590.
* **16:09Z, 20 m.** KG9NI's first try (16:09:38.5–45.1Z) was decoded at +0.6 dB (OFDM part) and −1.5
  dB (tone part); `KK4ODA-1` keyed its acceptance on the floor at 16:09:45.7–49.3Z. KG9NI never read
  it: it sent its second try at 16:09:51.3Z, of which `KK4ODA-1` saw only two announcements (1.09,
  1.07), and stopped at 16:10:00.5Z. `KK4ODA-1` timed out at 16:14:10Z, 268 s. It was the weak
  direction, not KG9NI's VOX: its receiver comes back 31–115 ms after a release (§2), well before an
  acceptance arrives.

A called station takes the link timeout from its acceptance, and on the floor that is four
exchanges, about 265 s. A caller that missed the acceptance tries again within its call, and a try
heard again is accepted again, so the called station hears from a caller that is still there within
one try's period, about 12 s. After 45 s with nothing heard it has none.

## 5. A call the scan did not meet

KG9NI called on 3.590 MHz at 05:57:42Z and stopped at 47 s. `KK4ODA-1` visited 3.590 at
05:57:50.3–54.4, 05:58:03.2–07.5 and 05:58:16.0–21.0Z, every 13.5 s, and KG9NI's tries came every
12.0 s (6.6 s keyed, about 5 s waiting). The visits fell mostly in the waits, and none noticed a
try. The 01:19:55Z call on 7.101 MHz met the scan the same way. The beat between the two periods
moves a visit 1.5 s a cycle, which is why the gateway asks a call to last 54 s (ADR-0129 §11). Of
the day's ten stopped calls, seven stopped before 54 s.

## 6. The radio moved during two calls

linbpq's scan moved KG9NI's radio during two calls, by FLRig:

* **01:21Z**: called on 3.590 MHz; at 01:22:53Z the radio went to 7.1013, then 3.586, 3.596 and
  7.1013 MHz, until the stop at 01:23:50Z. RadioPost held the radio (`radio.hold`) throughout.
* **06:13Z**: called on 3.590 MHz at 06:13:33.8Z; at 06:13:37.3Z, 3.5 s into the first try, the
  radio went to 7.1013, then 3.586, 3.596 and 7.1013 MHz, 13–20 s apart. RadioPost beta.49 asked no
  hold. None of the four tries went whole on 3.590, so `KK4ODA-1` could not have answered.

Aether logged each move (*dial: moved to …*) and went on calling. `docs/user/linbpq.md` (*Another
program beside linbpq*) found the same on the bench on 2026-12-04: linbpq's scan stops only for its
own calls, and the sysop's `RADIO <port> SCANSTOP` is the way to keep it off the radio. The
`radio.hold` of KG9NI's build does not stop linbpq.

## 7. The setup identifier went out on another band

A call nobody answered is identified on its own once the station has been idle 30 s
(`SETUP_ID_WAIT_S`, ADR-0055 §4). The station remembers when the setup went and as which callsign,
and not on which dial. KG9NI's seven such identifiers on 2026-12-05:

| identified (UTC) | the call's dial | the identifier's dial |
|---|---|---|
| 01:24:17 | 3.590 | 3.596 |
| 01:28:29 | 3.590 | **14.107** |
| 05:04:10 | 3.590 | 3.590 |
| 05:58:52 | 3.590 | 3.590 |
| 06:05:38 | 7.101 | **3.586** |
| 06:14:51 | 3.590 | 3.586 |
| 16:10:21 | 14.107 | **10.143** |

Two went on the call's dial, two on another channel of the same band, and three on another band. At
01:28:25.9Z a program tuned the radio to 14.107 MHz; its `frequency.set` to 3.590 two seconds later
was refused: *the Morse identifier is waiting to go out on this frequency*, meaning 14.107. A queued
identifier holds whatever dial the radio is on (`dial_movable`, `holds_the_dial`). §97.119(a) asks a
station to identify on its transmitting channel, which is where the call's tries went.

## 8. The DISC's acknowledgement is not counted at the end

KG9NI decoded `KK4ODA-1`'s last 20 bytes (rung 1, −6.6 dB) in the transmission that ended at about
05:15:09.5Z. Its RadioPost disconnected at 05:15:09.71Z, and the DISC went at once,
05:15:10.2–13.7Z. A master's DISC carries the acknowledgement of the slave's last data (ADR-0135).
`KK4ODA-1` decoded the DISC and logged *sent: 20 bytes of text not delivered: peer disconnected*.
The engine reads the acknowledgement: in `_slave_control` (the port's `slave_control`) a DISC with
its `flag` goes through `_take_ack` before `_end_session`. It does both while handling one frame,
and `_end_session` empties the queue and emits `disconnected`. The daemon then runs `session_ended`,
which marks every send still waiting as undelivered, before `note_arrivals` compares what was sent
with what is undelivered (`station.rs`: the event loop's `disconnected` branch, then its last
lines). So the acknowledgement ADR-0135 added for this case never reaches the log or the `sent`
event the control API gives the program that sent the bytes.

## 9. KG9NI's capture pads clock jitter

KG9NI's capture timestamps jump forward 10–84 ms and, within about 30 ms, back by as much. ADR-0089
pads each forward jump of 10 ms to 0.5 s with zeros and only counts a backward one. In the 16:15Z
session: six pads, 68 ms in all, 83 ms of backward steps, 65 `capture_small` events, and a recording
78 ms longer than its wall-clock span. Zero runs of 10.7–14.5 ms sit in the audio at 58.2, 121.9,
190.8, 192.3, 247.0 and 366.5 s. None cost a frame here: every frame's outcome in the sidecar
repeats in the model's receiver, and cutting the 11.5 ms pad at 247.0 s raised that tone-36 frame's
reading from −11.9 to −10.1 dB, still failed. `KK4ODA-1`'s 84 ms of pads during the 16:09Z wait
match its wall clock exactly, so there they are real losses. KG9NI's daemon also took two slow
passes in sessions (1071 ms at 05:57:55Z, its playback 709 ms while transmitting; 591 ms at
16:17:27Z), and was restarted six times in the day.

## 10. The 20 m path at KG9NI

* **Noise bursts.** Bursts at 200–600 Hz, reaching 1.8 kHz, 1–1.5 s long, 8–10 dB over the noise, in
  10 % of KG9NI's unkeyed 0.25 s blocks on 20 m (at `KK4ODA-1` 3 %, KG9NI's own signal included; on
  40 m none at either). They are in KG9NI's audio before the session too, with neither station on
  the air. Two of `KK4ODA-1`'s transmissions that reached KG9NI at about −5 dB by the band's level
  (184 and 304 s on KG9NI's clock) were not detected, and a burst fell in each. KG9NI's busy lines
  say *the passband is peaked* all day.
* **The receive passband** rolls off above 2 kHz on 20 m: −7 dB at 2–2.5 kHz and −15 dB at 2.7–3 kHz
  against the middle. Rungs 0 to 3 (400 and 800 Hz wide around 1.5 kHz), the only ones `KK4ODA-1`
  sent there, stay under it; rungs 4 and 5 (1.6 kHz wide) and OFDM reach into it.
* **No echo.** Fitted to the decoded tone frames, the delay profile at `KK4ODA-1` has its main ray
  within 1–2 ms and 10–25 % of the energy more than 3 ms away for frames from −0.7 to −7 dB. At
  KG9NI, frames at −6 to −8 dB show one main ray and a floor 10–13 dB down; frames at −10 to −12.5
  dB a floor 7–10 dB down and no ray that repeats. That is noise at low SNR. On 40 m at KG9NI: 35 %
  more than 3 ms away, the strongest such ray −9.3 dB at +3.1 ms.

Three things could make the 6 dB: the power each station runs; the T2D at `KK4ODA-1`, a terminated
antenna whose loss lowers what it radiates while a receiver limited by the band's noise loses
little; and KG9NI's local noise, the bursts above. These sessions do not separate them.

## 11. For the rate review

ADR-0145 reopens the start's review on two-sided recordings of a weak 2300 Hz path. The 16:15Z
session is one, and its weak direction is the slave's: `KK4ODA-1`'s replies, read at −7.8 to −16.8
dB, delivered 67 bytes in 123 s and 20 bytes in 166 s. The readings overstate what the frames met,
as on 2026-12-04's 80 m path, and this side shows a likely reason: bursts that a frame's own reading
averages away. A path in the harness that delivers what this one did at these readings would need
such bursts. The rate controller is unchanged (the author's rule of 2026-11-17).

## 12. What is left to the author

1. **§8, a bug.** Count the DISC's acknowledgement before the session's end is swept: the engine
   keeps what was undelivered when the session ended (model first, the port, the granted vectors'
   digests), and the daemon resolves the waiting sends against it before `session_ended`.
   Recommended: it is what ADR-0135 says the DISC does.
2. **§4.** A called station that has heard nothing of its caller since its acceptance leaves after
   45 s, in place of the floor's 265 s link timeout. A link rule: model first, judged on the harness
   with a scenario of a caller that stops during the acceptance. Recommended: it would have freed
   the gateway 220 s sooner twice that day, and its 06:04:32Z call would have found it scanning.
3. **§7.** The setup identifier remembers the dial of the setup transmission, and a tune back to
   that dial is never refused for it. Where the station can tune, it tunes there for the identifier
   (as a beacon does for its `dial_hz`, ADR-0139); where it cannot, the log says the dial differs.
4. **§6.** A call or session whose radio another program moves says so once, in the log and on the
   panel, with the dial it went to. And a note to KG9NI: `RADIO <port> SCANSTOP` before RadioPost
   calls, as the linbpq guide has it.
5. **§9.** ADR-0089 pads only a net loss: a forward jump answered by a backward one within the
   jitter's span is the clock, and the samples were all there. Its first evidence on Linux.
6. **RadioPost (§1, §5).** Seven of ten stopped calls stopped before 54 s, and two stopped within 2
   s of the end of a try, when an acceptance is most likely in the air. The client could show the
   call's remaining time and keep Stop from cutting into the 6 s after a try. That is RadioPost's
   repository.
7. **KG9NI's station.** The power, antenna, receiver settings (AGC, filter, noise blanker) and the
   source of the 20 m bursts would settle §10's asymmetry; and KG9NI's builds change the stock
   daemon (keying, the radio hold), so their behaviour may differ from the release's.
8. **Missing files.** `KK4ODA-1`'s kept log for 06:09–14:53Z (`logs/aetherd-<start>.log` beside its
   configuration) would say what it heard of the 06:13Z call; §6 already explains why it could not
   answer it.
