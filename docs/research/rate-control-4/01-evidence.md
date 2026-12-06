# The start review's evidence (Gate 0)

*2026-12-04. Gate 0 of `00-brief.md`: the instruments, the field sessions' starts, the harness
baseline on the weak tier, and two benches at low SNR. No rule of the engine changed.*

## 1. Instruments

* **The weak tier**, `bench/scenarios/start/`: ten RadioPost-shaped scenarios at 2300 Hz (connect,
  a 450-byte opening from the caller, a 2000-byte reply, disconnect), the caller with
  `call_tries = 6`, 600 s of air for each transfer:
  `weak-{moderate,poor,nvis}-{12,9,6}-2300` (both directions at the SNR named) and
  `weak-kg9ni-path-2300` (Moderate, −9 dB to the called station, −15 dB back).
* **The measure**, `start_summary.py`: for each run the opening's air time (the harness's
  `message` step: from the caller's `send` until the called station has delivered every byte),
  the reply's, and the rung and copies of the opening's first transmission, read from the
  caller's sidecar. With a second run folder it pairs by scenario and seed and prints the paired
  ratios (K1).
* **The low-SNR benches** (scratch drivers over `tools/bench_echo.py`'s `run` and `run_harq`):
  the tone-24 frame's echo reading, frame by frame, at −15 to 0 dB on eight paths; and each
  rung's delivery with HARQ (the engine's RVs, four copies at most) at −12 to 0 dB on six paths,
  and the OFDM rungs beside rung 5 at −3 to +3 dB. `bench/baselines/echo.csv` and
  `echo_harq.csv` have 10 and 20 dB only.

## 2. The field sessions' starts

The first rung is what the engine's controller chooses at the reading, with the start's control
families priced in as the engine prices them (`rung_reading._acceptance`): the master's headers
on the floor, the slave's asked on the floor under −2.1 dB. Checked against report 19: rung 5 at
−2 dB (session 4) and rung 8 at −1 dB (session 2), as the engine sent.

| reading | −12 | −11 | −10 | −9 | −8 to −5 | −4 to −2 | −1 | 0 to +1 | +2 to +3 |
|---|---|---|---|---|---|---|---|---|---|
| first rung today (AWGN curve 1 dB under) | 4 | 4 | 5 | 5 | 5 | 5 | 8 | 9 | 10 |
| by the four channels' mean (ADR-0128) | 2 | 2 | 2 | 4 | 4 | 5 | 5 | 5 | 5 |

So every reading from −10 to −2 dB starts a 2300 Hz session at rung 5 (tone100-153), which needs
−3.2, −4.3 and −4.1 dB on Good, Moderate and Poor. The sessions of `00-brief.md` §1, with report
19's session 2, the strong-side case of the same rule:

| session | reading the start used | first rung | what the session's frames show decoding |
|---|---|---|---|
| 2026-11-12 00:51Z, 40 m | about −9 dB (the slave's reading of the call, protocol 12) | 5 | rung 5: nothing in four rounds; rung 2: the pieces carried the opening |
| 2026-11-18 session 2, 40 m (report 19 §5.1) | −1 dB (acceptance) | 8 | rung 8: 1 of 12 first copies; rung 5: 3 of 3; rung 3: 6 of 6 later copies |
| 2026-11-18 session 4, 40 m, QRM (report 19 §4) | −2 dB | 5 | rung 5: 1 of 12 alone; rungs 2, 3 and 4: 12 of 15 sends decoded alone |
| 2026-12-04 05:12Z, 80 m night, KG9NI | −9.6 dB read, the acceptance states whole decibels | 5 | rung 5: block 0 at its first copy; blocks 1 and 2 nothing in three combinable copies each (their first copies were filed under no block) |
| 2026-12-04 05:15Z, 80 m night, KG9NI | −8.8 dB | 5 | rung 5: nothing in 14 copies; rung 1 (tone-36): 6 of 15 alone; rung 0: 1 of 1 |

Only KK4ODA-1's side of the KG9NI sessions exists, so `c1_replay.py` was not run on them; their
first rung is read from the frames KK4ODA-1 received, and it is the table's. The sessions of
2026-11-12 and 11-18 were not fetched again: the first is read from ADR-0107's account, the
second from report 19, whose replays explained every transmission of new blocks.

The KG9NI path reads like an echo path. Of KK4ODA-1's nine decoded floor frames from −10.1 to
−1.9 dB, five read an echo share over 0.004 (the 05:12Z call 0.031 at −9.6 dB; the 05:15Z call
0.0007 at −8.8 dB). At −9 dB ITU Moderate and Poor read over 0.004 in 6 % of frames, the 7 ms
paths in 65 % (§4.1). Nine frames are few.

## 3. The harness baseline

Today's daemon (the core as of 2026-12-03, `main` at f0f5266), the ten weak-tier scenarios × 3 draws (seeds s, s+1000,
s+2000): 30 of 30 connected on their first or second try, no radiated overlap. The opening's
air time and the rung its first transmission went at (the call's reading moves a few decibels
around the path's SNR, so the first rung differs between draws):

| scenario | opening, median (range) | first rungs | copies of the opening's blocks | reply, 2000 B |
|---|---|---|---|---|
| Moderate −12 dB | 68 s (55–96) | 2, 4, 4 | 5, 8, 7 | 310–430 s |
| Moderate −9 dB | 65 s (44–84) | 2, 4, 2 | 5, 5, 4 | 202–234 s |
| Moderate −6 dB | 34 s (34–74) | 5, 5, 8 | 4, 4, 12 | 181–205 s |
| Poor −12 dB | 84 s (55–172) | 3, 4, 4 | 10, 7, 9 | 369–438 s |
| Poor −9 dB | 44 s (39–52) | 5, 5, 5 | 6, 6, 5 | 196–253 s |
| Poor −6 dB | 20 s (17–20) | 5, 5, 5 | 3, 3, 3 | 186–249 s |
| NVIS −12 dB | 156 s (129–233) | 4, 2, 4 | 26, 6, 16 | 503–537 s |
| NVIS −9 dB | 78 s (78–89) | 2, 2, 4 | 4, 4, 10 | 340–383 s |
| NVIS −6 dB | 68 s (64–93) | 5, 5, 4 | 9, 8, 8 | 264–292 s |
| KG9NI's path (Moderate, −9 and −15 dB) | 44 s (39–44) | 5, 5, 5 | 5, 6, 6 | lost in 600 s, every draw |

* **On ITU Moderate and Poor the start works.** Rung 5 at −9 dB crosses in one or two combined
  copies a block. The field's KG9NI blocks did not combine at the same frame readings in three.
* **On NVIS it does not.** A start at rung 4 (tone100-105) failed its first copies, decoded by
  combining after three or four, and the one block left over went in pieces after its fourth:
  233 s and 26 copies in one draw, 129 s and 6 copies in the draw that started at rung 2.
* **The KG9NI scenario loses the other direction.** The opening crosses; the reply, sent back
  over −15 dB, is lost in every draw. A Moderate path does not stand for that night; its echo
  readings (§2) say NVIS would.
* **One draw starts in OFDM.** Moderate −6 dB, seed 43203: the call read high, the first rung
  was 8 (BPSK ½), and its six blocks took 12 copies and 74 s against 34 s at rung 5 in the other
  draws. Report 19's session 2 is the same case on the air.

## 4. The low-SNR benches

### 4.1 The echo reading at low SNR

48 tone-24 frames a point (`scratch/low_snr.py`, `scratch/echo_low.csv`). The share of single
frames that read an echo share over 0.004, and the median reading:

| path | −15 dB | −12 dB | −9 dB | −6 dB | −3 dB | 0 dB |
|---|---|---|---|---|---|---|
| AWGN | 40 % (0.0000) | 25 % (−0.0005) | 2 % (−0.0006) | 0 % | 0 % | 0 % |
| ITU Good | 19 % | 30 % (+0.0023) | 15 % (+0.0003) | 6 % | 2 % | 0 % |
| ITU Moderate | 34 % | 15 % (−0.0016) | 6 % (−0.0009) | 2 % | 0 % | 0 % |
| ITU Poor | 27 % | 15 % (−0.0014) | 6 % (+0.0002) | 2 % | 0 % | 0 % |
| two rays 3 ms apart | 35 % | 29 % | 12 % | 4 % | 0 % | 0 % (+0.0007) |
| two rays 5 ms apart | 38 % | 33 % | 25 % (+0.0015) | 50 % (+0.0041) | 35 % | 46 % (+0.0038) |
| ITU NVIS (7 ms) | 47 % | 38 % (+0.0014) | 65 % (+0.0058) | 81 % (+0.0083) | 96 % | 96 % (+0.0113) |
| two rays 7 ms apart | 52 % | 48 % (+0.0033) | 65 % (+0.0065) | 73 % (+0.0069) | 92 % | 98 % (+0.0111) |

From −9 dB up one floor frame tells a 7 ms echo from a fading path most of the time; at −12 dB
and below the noise makes them alike. The reading falls with the SNR on an echo path: NVIS reads
0.0058 at −9 dB and 0.014 at 10 dB, against `ECHO_LIMIT`'s 0.0073 for rung 5, which was drawn
at 10 and 20 dB. The controller takes no reading under −6 dB (`echo_min_snr_db`), so on KG9NI's
path it took none.

### 4.2 What each rung delivers with HARQ

16 blocks a point, each sent until it decodes or four times at the RVs the engine uses
(`scratch/harq_low.py`, `scratch/harq_low.csv`), priced per second of a weak session's exchange:
six frames a transmission, both stations' control frames on the floor and the two gaps, 7.45 s
an exchange (`scratch/harq_worth.py`). Bytes a second, the best rung starred, and rung 5 against
the best:

| path | −12 dB | −9 dB | −6 dB | −3 dB | 0 dB |
|---|---|---|---|---|---|
| AWGN | 5* 18.2 | 5* 22.7 | 5* 22.7 | 5* 22.7 | 5* 22.7 |
| ITU Good | 4* 9.9 (rung 5 −16 %) | 5* 15.8 | 5* 18.2 | 5* 19.1 | 5* 22.7 |
| ITU Moderate | 5* 8.7 | 4* 13.0 (−7 %) | 5* 15.8 | 5* 20.2 | 5* 22.7 |
| ITU Poor | 4* 7.7 (−1 %) | 4* 12.4 (−8 %) | 4* 15.5 (−6 %) | 5* 22.7 | 5* 22.7 |
| two rays 5 ms apart | 5* 6.7 | 4* 9.9 (−10 %) | 4* 13.7 (−1 %) | 5* 15.1 | 5* 17.3 |
| ITU NVIS (7 ms) | 2* 5.5 (rung 5 1.1, −80 %) | 4* 7.3 (−3 %) | 3* 9.7 (−10 %) | 3* 10.9 (−17 %) | 3* 10.9 (−15 %) |

On every fading path without a 7 ms echo, rung 5 delivers within 16 % of the best from −12 to
0 dB, and is the best at most points. Its first copies seldom decode, but by the third most
blocks are through: on Moderate at −12 dB 1, 6, 7 and 2 blocks at the first to fourth copies, all
16 in 42 copies. On NVIS at −12 dB only 3 of 16 were, in 63 copies; at
−9 dB and up rung 5 delivers again, 3 to 17 % under rung 3 or 4.

So the start's choice of rung 5 is right where the harness found the start working, and wrong
where it found it failing. The field's KG9NI blocks behaved as NVIS's do: three combinable
copies, none decoded.

### 4.3 The floor's edge

At the floor's edge the start chooses rung 5 at −3 dB, rung 8 (BPSK ½) at −1.5 to −0.25 dB,
rung 9 (QPSK ⅓) at 0 to +1.5 dB and rung 10 from +1.75 dB. The same bench at −3, 0 and +3 dB
(`scratch/harq_edge.csv`), priced the same way:

| path | −3 dB: rung 5, 8, 9 | 0 dB: rung 5, 8, 9 | +3 dB: rung 5, 9, 10 |
|---|---|---|---|
| AWGN | **22.7**, 14.6, 20.0 | 22.7, 29.2, **40.1** | 22.7, 40.1, **61.4** |
| ITU Good | **19.1**, 14.2, 11.2 | 22.7, 19.5, 23.7 (rung 10 **25.9**) | 22.7, 30.5, **37.8** |
| ITU Moderate | **20.2**, 6.9, 11.2 | 22.7, 17.3, 23.7 (rung 10 **25.2**) | 22.7, 32.1, **37.8** |
| ITU Poor | **22.7**, 9.3, 11.2 | 22.7, 15.6, **26.7** | 22.7, 32.1, **44.7** |
| two rays 5 ms apart | **15.1**, 2.4, 3.3 | **17.3**, 8.1, 10.4 | **20.2**, 20.0, 17.2 |
| ITU NVIS (7 ms) | 9.1, 1.4, 0.0 (rung 3 **10.9**) | 9.3, 3.8, 2.6 (rung 3 **10.9**) | 9.3, 8.2, 1.9 (rung 3 **10.9**) |

On AWGN and the three ITU fading paths the start is right at −3 dB (rung 5) and from 0 dB up
(OFDM). Between, at −1 dB, it chooses rung 8, which at −3 and at 0 dB delivered less than rung 5
on Good, Moderate and Poor, by 14 to 66 %, and less still on the echo paths; report 19's session 2 and the harness's Moderate −6 dB draw 43203
(§3) are that case. With ordinary control frames both ways (1.92 s an exchange, against 7.45 s)
OFDM gains: at −3 dB rung 10 passes rung 5 on Moderate (24.7 against 23.5). On the echo paths
OFDM is wrong at every point up to +3 dB: rung 5 stays the best on the 5 ms path, rung 3 on
NVIS. Sixteen blocks a point: a difference under about 15 % is within one point's draw.

## 5. The tiers' scenarios

A proposal, for the author to fix with the candidates. Of the 41 scenarios at 2300 Hz in
`bench/scenarios/` (the nightly set):

* **K2, the typical tier (19).** From 0 dB up, no interferer, no path the ITU tables do not
  name: `quick-awgn-2300`, `80m-steady-mail-2300`, `40m-good-throughput-2300`,
  `40m-winlink-exchange-2300`, `20m-dx-moderate-2300`, `40m-gateway-client-vanishes-2300`,
  `40m-long-attachment-cwid-2300`, `80m-gateway-fq-hangup-2300`, `40m-trimode-gateway-2300`,
  `40m-wle-program-callsign-2300`, `40m-wle-abort-and-recall-2300`,
  `40m-gateway-three-clients-2300`, `40m-gateway-busy-when-called-2300`,
  `40m-closing-identifiers-2300`, `40m-closing-identifiers-ve3-2300`,
  `40m-drift-and-clocks-2300`, `40m-abort-and-recall-2300`, `40m-beacons-around-a-session-2300`,
  `15m-opening-closes-2300`.
* **K3, survival (22 at 2300 Hz, and every 500 Hz scenario).** The interferers and hostile paths
  (`15m-equatorial-flutter-2300`, `20m-ft8-neighbours-2300`, `20m-long-path-echo-2300`,
  `20m-polar-path-2300`, `40m-agc-carrier-edge-2300`, `40m-good-2300-rtty-crashes`,
  `40m-hidden-vara-2300`, `40m-moderate-2300-vara-qrm`, `40m-rtty-contest-2300`,
  `80m-band-closes-2300`, `80m-thunderstorm-agc-2300`); the nine scanning and Trimode scenarios,
  whose measure is the call; and `80m-weak-wide-test-2300` and `80m-trimode-weak-welcome-2300`,
  weak Moderate paths at −6 to −2 dB whose openings are reported beside K1's.

The weak tier itself, `bench/scenarios/start/`, sits outside the nightly's glob.

## 6. What Gate 0 found

* **The loss is the echo, not the fading** (withdrawn for KG9NI's path by §7: its audio shows no
  7 ms echo). On ITU Good, Moderate and Poor the start's rung 5 is
  the best or within 16 % of it from −12 to 0 dB (§4.2), and the harness's openings there cross
  in 17 to 172 s (§3). On a 7 ms echo at −12 dB rung 5 delivers 3 blocks in 16 in four copies,
  and the harness's NVIS openings take 64 to 233 s. KG9NI's blocks failed as NVIS's do, and his
  path's floor frames read like an echo path's (§2). The other two sessions of `00-brief.md`
  §1 are not explained by it: 2026-11-12 kept no echo reading, and report 19's session 4 lost
  rung 5 to a partial-band interferer.
* **The echo is readable at the start, from about −9 dB.** One floor frame reads over 0.004 on
  65 % of 7 ms paths at −9 dB and 2 to 15 % of fading paths (§4.1). The controller takes no
  reading under −6 dB, and its limit for rung 5 (0.0073) was drawn at 10 and 20 dB, where an
  echo reads more than twice what it reads at −9 dB.
* **A stuck block keeps its rung.** On NVIS the opening's blocks stayed at rung 4 or 5 for four
  copies before they split, the controller's choice having stepped down meanwhile (§3).
* **At the edge, rung 8 is a poor first rung.** At −1.5 to −0.25 dB the start chooses rung 8,
  which delivered 14 to 66 % less than rung 5 at −3 and 0 dB on the ITU fading paths (§4.3).
* **K1 as fixed cannot show a fix for the echo.** Six of its nine path scenarios are Moderate and
  Poor, where the start is already right: a candidate that fixes the echo paths and leaves the
  rest alone puts six ratios of nine near 1.0, and the tier's median near 1.0. The criterion
  needs the author's look before any run.
* **The KG9NI scenario stands for the wrong path.** Its opening crosses in 44 s on Moderate and
  its reply is lost at −15 dB. The echo readings say an NVIS path would stand for that night
  (§7 finds no NVIS echo in the audio).

Not checked: the field sessions of 2026-11-12 and 11-18 were not replayed again; KG9NI's own
side was not uploaded; nothing here was run at 500 Hz.

## 7. The KG9NI path, measured from the audio

*Added the same day, before any candidate was registered.* The candidates were to act on the
echo, so KK4ODA-1's recordings of the two KG9NI sessions were read for the echo itself. They do
not show one.

* **The delay profile** (`scratch/delay_profile.py`). Each decoded frame is made again from its
  payload, and the received baseband is fitted to it by least squares in 0.2 s windows over
  delays of −10 to +16 ms. On the model's channel at −9 dB, eight tone-36 frames show ITU NVIS's
  second ray 7 ms from the first at −2 dB, and a single ray on ITU Moderate, over a floor of −8
  to −10 dB. On the air, 6 decoded frames of the 05:12Z session and 13 of the 05:15Z session
  show a main ray, energy 2 to 5 ms after it at −3 to −6 dB in some frames, and nothing at 7 ms
  above the floor (−8 to −9 dB). The frames read from −1.9 to −8.2 dB show one ray, its energy
  within 1.5 ms. The spread is ITU Poor's (2 ms) to the 5 ms bench path's, where rung 5 is the
  best rung or within 10 % of it (§4.2).
* **Nothing else in the audio stands out** (`scratch/frame_fit.py`, `scratch/frame_spectra.py`).
  Over the strongest frame (−5.6 dB) the main ray stays within 0.15 ms in nine windows of ten, so
  neither sound card's clock drifts enough to matter. The band under KG9NI's data frames is
  Gaussian (kurtosis 3.0 over 700–2300 Hz, no 10 ms block 6 dB over the median), so there is no
  impulse noise. The one rung-5 frame that decoded met a frequency-selective path: notches of
  −22 dB 600 Hz apart across its 1600 Hz, as a spread of 1.7 ms makes.
* **The path delivered less than ITU Poor at its readings, at every rung tried.** Rung 1
  (tone-36) decoded 6 of 15 frames alone at a median reading of −10.9 dB; at −12 dB ITU Poor
  decodes 14 of 16 alone and ITU NVIS 9 of 16. Rung 5 decoded 1 of 9 copies in the 05:12Z session
  at readings of −6.9 to −11.5 dB (median −8.6), where ITU Poor at −9 dB delivers every block by
  its second copy. In the 05:15Z session its copies read −5.7 to −8.5 dB in the first
  transmission and mostly −11 to −14 dB from 98 s on: that path faded as the session went.
* **The weak tier's calls do not tell NVIS apart either.** The 27 baseline calls read from 6 dB
  under to 5 dB over the scenario's SNR. At their readings of −11 to −15 dB, 3 of 8 NVIS calls and
  4 of 8 Moderate calls read an echo over 0.004 (§4.1 found no separation at −12 dB). On the NVIS
  −9 dB scenario all three calls read 3 to 6 dB low, and the start chose rungs 2, 2 and 4. A rule
  acting on an echo read from −9 dB would have changed the opening's first rung in at most 1 of
  the 9 NVIS draws.

So KG9NI's loss was a path that delivered less than the ITU paths at the readings the engine
took, at rung 1 as at rung 5. It was not a 7 ms echo, and §1's other sessions were not explained
by one either. No path in the harness delivers that little at those readings, so a candidate for
the start cannot be judged against it. The echo candidates (an echo read from −9 dB at the start,
stuck blocks moved once the echo refuses their rung, the acceptance stating the echo) have no
case to act on, on the air or in the weak tier.

Not checked: KG9NI's own side (his readings of KK4ODA-1's frames, his transmit chain); what makes
a path's readings overstate what its data frames meet, as his seemed to.

## 8. KG9NI's side, 2026-12-05

The two-sided recordings this review waits for came on 2026-12-05
(`docs/research/link-architecture/24-radiopost-kg9ni-beta190.md`). On 20 m the path was 6 dB
weaker from `KK4ODA-1` to KG9NI than back. The strong direction delivered as the bench says: rung 4
at the first copy down to −8.7 dB. The weak direction did not: tone-36 failed every copy it detected
at −12.0 to −16.8 dB, where ITU Moderate decodes 15 of 16 at −12 dB (§4.2), and 6 of 14 data
transmissions were never detected. Noise bursts of 1–1.5 s, 8–10 dB over the noise, were in 10 % of
KG9NI's unkeyed audio, and two undetected transmissions met one each. No echo: the delay profile at
KG9NI is noise at those levels. A harness path for this review would need such bursts. On 40 m the
start's rung 8 from a −0.6 dB reading carried KG9NI's 348-byte opening in 25.7 s.
