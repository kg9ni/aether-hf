# The link protocol, reviewed: an architecture study

This is an independent review of Aether HF's half-duplex link protocol, done on 2026-10-13.
It asks whether the architecture can reach the reliability of a mature HF modem and, if not,
what should replace it. It changes no production code. The research code is in
[`research/link_arch/`](../../../research/link_arch/), and the decision is
[ADR-0069](../../adr/0069-granted-slots.md), accepted for building on 2026-10-13.

## The three questions, answered first

**1. What is the deepest reason ADR-0068 still permits collisions?**

In Aether, the right to transmit is each station's private belief, and each station may act
on its own belief at times of its own choosing. ADR-0068 fixed *when a receiver answers a burst
it read*, by having the burst state it. That part is right, and it removes early answers
entirely. It left three things alone:

* **who may start a transmission.** The receiving station still sends unsolicited turn
  requests.
* **how late an answer may go.** Answers are sent at `max(now, due)`, after the daemon's
  holds and late decodes. By then the sender's fixed wait has expired and it repeats.
* **how authority moves.** OFFER/TAKEN and TURN change one station's role on a frame the other
  may never see.

In the simulator's field profile, requests are half of ADR-0068's overlaps and late answers the
other half. TLC finds both stations keying as ISS even with perfect carrier sense and every
late answer forfeited, and both stations waiting as IRS until the link times out. No message
exchange can make two stations agree on who may transmit over a lossy channel (the two-generals
result). Collisions can be ruled out only by bounding authority in time.
[01-root-cause.md](01-root-cause.md)

**2. What protocol would you design from scratch, keeping the PHY and HARQ?**

**Granted slots:**

* **One master.** The caller is the master for the whole session and the only station that
  ever keys on its own initiative.
* **Grants.** Each master transmission (a header, then up to six data frames with exact
  counts) grants the other station exactly one slot. The slot starts a fixed gap after the
  stated end, and holds an answer, an answer and *n* data frames, or an open window.
* **The forfeit.** The other station keys only inside a slot granted by a frame it decoded in
  time to start the slot on time. Otherwise it does not key at all, and the keying gate
  enforces this.
* **The master's next key.** The master keys again after the end the answer stated, or after
  the slot's latest end. Never earlier, never on silence alone.
* **What is gone.** There is no turn, no handover and no turn request. Data flows both ways in
  every exchange.
* **What is kept.** FEC, HARQ, selective repeat, the rate controller, the frame families and
  ADR-0068's exact counts.

[04-formal-spec.md](04-formal-spec.md)

**3. What is the smallest decisive experiment or counterexample?**

* **Formally**, one lost acknowledgement. In `ImplicitTurn_forfeit_perfect`, a burst offers
  the turn, the acknowledgement that takes it is lost, and both stations repeat as ISS at the
  same tick. Every timing rule is obeyed, and an 18-step TLC trace shows it. Under the same
  loss and latency model, `GrantedSlots_safe` holds NoOverlap over every reachable state
  (8 272, and 103 780 in the larger configuration). Its two mutants fail, which shows that the
  forfeit and the attribution carry the proof.
* **Empirically**, the same event as a scripted scenario. In `handover-lost`, the called
  station's first data transmission goes unheard. ADR-0068 overlaps 1.25 times a session;
  granted slots does not overlap.
* **On the harness**, the same scenario with two real daemons decides it, once the harness can
  attribute overlaps ([06-recommendation.md](06-recommendation.md) step 0).

## What the evidence says

| | Protocol 7 | ADR-0068 | ADR-0068, 6-frame | Granted slots | Fixed cycle |
|---|---|---|---|---|---|
| RF overlaps per session, field profile | 0.80 | 0.79 | 0.76 | **0** | 0 |
| Sessions completed, field / hostile | 99.4 / 93.9 % | 98.6 / 95.3 % | 97.9 / 94.5 % | **100.0 / 99.8 %** | 99.8 / 98.6 % |
| Adversarial scenarios completed (224 each) | 203 | 202 | 199 | **224** | 193 |
| Completion time against protocol 7, field (bulk / exchange / chat) | 1 | ×1.15 / ×1.22 / ×1.01 | ×1.11 / ×1.13 / ×1.01 | ×1.10 / ×1.10 / ×1.04 | ×1.34 / ×1.63 / ×1.48 |
| Model check | — | counterexamples | as ADR-0068 | **NoOverlap holds** | not modelled |

Simulation: 25 200 paired sessions, 5 040 per arm, plus 14 deterministic adversaries. The
protocol 7 and ADR-0068 arms are the model's real engine. **Simulation is not the air.** The
limitations are in [05-experiments.md](05-experiments.md) §9, and nothing here claims parity
with VARA.

**The tradeoff, stated plainly.** Granted slots is about 10 % slower than protocol 7 in the
field profile, and gives up 9–13 % of bulk goodput at +12 dB. That cost buys:

* zero overlaps;
* sessions that do not fall apart;
* one invariant in place of sixteen places where a station keys on its own belief.

It is faster than ADR-0068 on bulk and exchange traffic.

## Reading order

1. [01-root-cause.md](01-root-cause.md):
   * why collisions persist;
   * where authority lives;
   * every collision classified;
   * assumptions A–H, fact against conjecture;
   * protocol defects against radio limits.
2. [02-sequences.md](02-sequences.md): the current protocol, exchange by exchange, with the
   sixteen points where both stations may key.
3. [03-alternatives.md](03-alternatives.md): what PACTOR, ARDOP, VARA (documented only),
   STANAG 5066, 3G-HDL, Proximity-1, 802.4/WTRP and Mercury do, with citations; the four
   candidates; the comparison matrix.
4. [04-formal-spec.md](04-formal-spec.md):
   * granted slots, specified: assumptions, frames, rules, state machines, transition tables;
   * invariants;
   * TLC results with counterexample traces.
5. [05-experiments.md](05-experiments.md):
   * design, results and distributions, the time decomposition and the adversarial scenarios;
   * limitations;
   * methodology for the harness, HIL and a fair VARA comparison.
6. [06-recommendation.md](06-recommendation.md): the recommendation, its costs and risks, and
   a gated roadmap.
7. [07-protocol-8.md](07-protocol-8.md): protocol 8 as it is being built — frames bit by bit,
   timing, ending, the identifier, the engine's interface — and (§12) what building the model
   engine decided.
8. [08-steps-0-and-1.md](08-steps-0-and-1.md): the first two steps of ADR-0069 §5. The harness
   now attributes overlaps (protocol 7 against the ADR-0068 build). The model engine,
   `aether_model.link.granted`, passes its gate on the review's simulator: no radiated
   overlap in 5 040 sessions and 224 adversarial ones, ×1.09 of protocol 7 in the field
   profile, completion no lower anywhere.
9. [09-step-2.md](09-step-2.md): Step 2. The engine ported to `aether-link`, checked against
   the model input by input; the daemon runs it with the keying gate, the engine's account of
   its own transmissions, and the Morse identifier where the engine puts it. Then (§3) the
   radio's declared turnaround, configuration schema 12.
10. [10-step-3.md](10-step-3.md): Step 3, the harness A/B. Its criteria, made exact and
   committed before either arm ran (§1), then the runs and the verdict.
11. [11-step-4-first-air.md](11-step-4-first-air.md): Step 4, the first session on the air
   (WC4Y's Test of 2026-10-14), read from both stations' recordings on one clock: no overlap,
   the timing budgets measured on the mini PC, every silent slot and failed frame, the
   interference, and what to change, ranked.
12. [12-two-paths-80m.md](12-two-paths-80m.md): Step 4, three more sessions on the air (ND1J's
   Tests of 2026-10-15, one strong night path and two weak morning ones), read the same way:
   still no overlap; the keying and render times ADR-0071 learns; every silent slot, 21 of 22
   at headerless ladder rungs; and the author's questions on the speed ladder, a rung between
   rungs 3 and 5, the lopsided signal and the Morse identifier.
13. [13-wc4y-beta111.md](13-wc4y-beta111.md): Step 4, WC4Y's Test of 2026-10-17 on beta.111,
   read the same way: still no overlap; KK4ODA-1's sound card losing audio inside two received
   frames; the Test's ladder leftovers taking a fifth of it; both Morse identifiers at exactly
   20 wpm; and the Status tab checked reading by reading, which found the busy detector learning
   the other station's signal as its noise floor.
14. [14-wc4y-beta118.md](14-wc4y-beta118.md): Step 4, WC4Y's Test of 2026-10-21 on beta.118,
   read the same way: still no overlap; the new rung 4 carrying both transfers; a frame
   KK4ODA-1's sound card lost, recovered by putting the lost audio back as silence; and the busy
   detector at both ends, where the floor's hold let a session's frames in as noise and the busy
   trace, deaf too briefly after a release, could not show it.
15. [15-wc4y-2300-beta120.md](15-wc4y-2300-beta120.md): Step 4 at 2300 Hz, WC4Y's Test of
   2026-10-23 on beta.120, the first 2300 Hz session under granted slots: still no overlap in the
   session; the link held at the first OFDM rung, where a third of the frames were never
   detected, while every tone frame decoded, and why the rate controller could not see it; a
   beacon over the other station's closing identifier; a ladder rung credited with the rung
   before's report; and the busy detector's first session since ADR-0088.
16. [16-nd1j-500-beta121.md](16-nd1j-500-beta121.md): Step 4, ND1J's two Tests of 2026-10-23
   at 500 Hz on beta.121, read from both sides and the first read for the rate controller's
   review: still no overlap; every frame decoded at its first copy; the link settling at
   rung 11 in one Test and rung 12 in the other at the same readings, below a rung 13 that
   decoded every frame; a false detection whose span hid an answer; the busy detector's floor
   at the other station's signal after a bandwidth move; and KQ4SAX calling on 40 m while
   KK4ODA-1 listened on 80 m.
17. [17-five-tests-beta121.md](17-five-tests-beta121.md): Step 4, five Tests of 2026-10-23/24
   read from both sides: KQ4SAX's first complete sessions (40 m, 2300 Hz, a file at 1309 bit/s),
   WC4Y at 2300 Hz after ADR-0093 (161 against 61 bit/s) and ND1J on 40 m at 500 Hz. Still no
   overlap. Found: the panel saving `max_mode = 14` at 2300 Hz, which held KQ4SAX's link on
   rung 14 while rung 15 was asked for; a Test's call that does not move to the bandwidth its
   own probe learned; report 16's hidden frame again, a header at the slave and an answer at the
   master in one exchange; a learned answer gap raised by the Test's own probe; and three slow
   climbs back after a fade, for the rate controller's review.
18. [18-radiopost-40m-beta162.md](18-radiopost-40m-beta162.md): RadioPost mail on 40 m at
   2300 Hz from the mobile to the scanning gateway (2026-11-17): short replies sent at 64-QAM,
   which led to ADR-0130, and a scan that ended on a read-back the radio missed (ADR-0129 §13).
19. [19-radiopost-p2p-40m-beta164.md](19-radiopost-p2p-40m-beta164.md): RadioPost gateway and
   P2P sessions on 40 m under QRM (2026-11-18): the data identifier refused after a program's
   session, and a both-ways try's tone part read as a call heard again (both fixed).
20. [20-radiopost-scan-80m-40m-beta168.md](20-radiopost-scan-80m-40m-beta168.md): RadioPost mail
   checks to the three-dial scanning gateway (2026-11-21): the scan's lingers on a busy band
   (ADR-0129 §16, §17), and two waits a session from the programs' timing.
21. [21-wle-p2p-40m-beta174.md](21-wle-p2p-40m-beta174.md): three Winlink Express P2P
   sessions on the air through the external programs build (2026-11-24, 40 m, 500 Hz, both
   sides): clean slots; exchanges lost at the end to programs' replies that miss the next
   transmission and to a DISC that waits for an acknowledgement; a 50 kB file Winlink Express
   gave up on after exactly 5 minutes, and a drain that sent on for 70 s after; a false
   keyed-audio warning from the TX-500's monitor; and the five fixes the author decided.
22. [22-wle-p2p-80m-beta175.md](22-wle-p2p-80m-beta175.md): seven Winlink Express P2P sessions on
   80 m with beta.175 (2026-11-24, six at 500 Hz, one at 2300 Hz with a 161.6 kB file): the two
   *Disconnecting* messages were Winlink Express's own 300 s timer, held as ADR-0134 has it, the
   link healthy throughout; the first calls failed because home's Winlink Express was not
   attached, while Aether's advice named its own `KK4ODA-1`; the Host indicators removed on
   2026-11-23 by decision, with the value in use now said nowhere in Setup; throughput that
   followed the path (500 Hz the better choice at −1 dB); the *Receiving at* line and the Mode
   tile explained; a regression test plan, and seven questions for the author.
23. [23-trimode-80m-beta186.md](23-trimode-80m-beta186.md): a Winlink check-in through the
   scanning Trimode gateway on 80 m at 2300 Hz (2026-12-01, both sides with audio and two videos
   of the mobile's screen): clean slots; an exchange lost to a reply Winlink Express wrote in two
   pieces (ADR-0135 §6) and one to a first grant too small for a welcome in tone frames
   (ADR-0144); Trimode not hanging up after `FQ` for 30.3 s, as on 2026-11-07; a disconnect that
   ran as designed; and the first early `PENDING` seen working on the air.
24. [24-radiopost-kg9ni-beta190.md](24-radiopost-kg9ni-beta190.md): KG9NI's twelve RadioPost
   calls to the scanning gateway (2026-12-05, 80 m, 40 m and 20 m at 2300 Hz, two sessions with
   both sides): clean slots; a path 6 dB weaker one way, whose weak direction delivered less than ITU
   Moderate at its readings under noise bursts at KG9NI; two empty sessions of 265 s after calls
   stopped during the acceptance; calls the scan did not meet because they stopped before 54 s;
   linbpq moving the radio mid-call; setup identifiers sent on another band; a DISC's
   acknowledgement the daemon does not count; and capture jitter padded with silence.

## Reproduction

**The research code runs at `b0d422c`**, the last tree with protocol 7's engine
(`aether_model.link.engine.LinkEngine`), which ADR-0069's Step 5 deleted on 2026-10-20. Every
experiment compares against it, so the code is frozen there, as `tools/audit_probe_*.py` is at
the tree it probes, and excluded from lint. To run it, check that tree out beside this one:

```
git worktree add ../aether-research b0d422c
cd ../aether-research
python -m uv sync
```

Everything then runs from that tree's root. The commands are in
[05-experiments.md](05-experiments.md) §11. The committed results are in
`research/link_arch/results/`. The TLA+ models and TLC outputs are in `research/link_arch/tla/`.
`uv run pytest research/link_arch/tests -q -o addopts=""` checks the prototypes' invariants. The
production modem, its tests and the field builds are untouched.
