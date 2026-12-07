# ADR-0103: A called program hears its acceptance keyed before CONNECTED

**Status:** accepted, 2026-11-07, the author's go; §2.3 amended 2026-11-08 (§5); the harness's check amended 2026-12-06 (§6). Amends ADR-0096
§2.3 (which keyings a program that keys nothing hears). Host adapter only (`core/aetherd/src/host/server.rs`): **no wire
change, no model change, no configuration key.** It also logs the data port's connections
(§2.4), which changes no behaviour.

## 1. Context

RMS Trimode has a watchdog of its own. On 2026-11-07 at 15:02:06 KK4ODA-1's Trimode (beta.138, the
host program keying the radio) logged *No PTT from Vara. Connection appears to be hung* one second
after it heard `CONNECTED` for the mobile's call, and dropped the session. That was the day's only
such abort; its last PTT before it was 13 minutes old. The author repeated it on the Trimode bench
the same afternoon (beta.140, two `[sim]` daemons, a scratch Trimode and Winlink Express; CLAUDE.md
has the notes):

| Test | Since the last PTT Trimode was told of | At `CONNECTED` |
|---|---|---|
| A | none; Trimode had started its "Vara" 8 min before | session runs |
| B | none; Trimode had restarted it 1 min before | session runs |
| C | 16 min (the last session's closing identifier) | *Vara connection is active, but no PTT is being done* and *No PTT from Vara. Connection appears to be hung*, in the second of `CONNECTED` |

The host trace was the same at all three connects. The station takes the call, says `PENDING`,
and keys its acceptance. The `CONNECTED` goes during that keying, and the keying itself is never
told: the first `PTT ON` Trimode hears comes with the next transmission. The only difference was
how long ago the last PTT had been.

How Trimode judges this beyond its log lines is not known: the limit lies somewhere over 8 min,
or it skips the check until a run's first PTT. Either way the same fact is missing. When it hears
`CONNECTED`, the station has just transmitted, and Trimode has not been told.

Why it was not told:

* **When the program keys nothing** (the bench), ADR-0096 §2.3 counts a call whose `CONNECTED` is
  held (ADR-0051, ADR-0100) as a session the program was not told of, and says no `PTT` for it.
  That rule came from the night of 2026-10-25. There the `PENDING` waited with the `CONNECTED`,
  and an acceptance's `PTT ON` held back the `LISTEN OFF` of a Trimode that had heard nothing
  of the call. Since ADR-0096 §2.1, `PENDING` goes as the call is taken. A Trimode that heard it
  holds its scan and sends no `LISTEN` until `CONNECTED` or `CANCELPENDING` (ADR-0100), so a
  `PTT ON` has nothing to hold back. The rule outlived its reason for every call the program
  heard the `PENDING` of.
* **When the `CONNECTED` is not held** (the field gateway, early in a listening window), it went
  at once, before the acceptance keyed. The `PTT ON` came after it.

## 2. Decision

1. **A called session whose `PENDING` the program heard: its `CONNECTED` waits for the
   acceptance's `PTT ON`.** The program hears `PENDING`, `PTT ON`, `CONNECTED`, `PTT OFF`. Every
   program already hears this order for a call it places, where its call keys first. The
   `CONNECTED` goes at the first pass after the `PTT ON` is told (50 ms at most). The holds of
   ADR-0051 and ADR-0100 still apply on top, and whichever ends later decides.
2. **An acceptance that never keys does not hold the program for ever.** The rules or the keying
   gate may refuse it. The `CONNECTED` then goes `ACCEPTANCE_KEY_WAIT` (4 s) after the call was
   taken, with a warning in the log: *CONNECTED for the call from X said without PTT ON: its
   acceptance did not key within 4 s*. 4 s covers the slot the call grants: the call's end, the
   turnaround (at most 1.5 s), the answer gap (at most 2 s), and the keying.
3. **What a program that keys nothing hears.** ADR-0096 §2.3's "a call answered while its
   `CONNECTED` waits for the program to listen" now means a call whose `PENDING` it never heard:
   its `LISTEN` was off when the station took the call. While it is off, that call gets no `PTT`,
   and its `CONNECTED` waits for `LISTEN` as before. Once the program listens it hears
   `PENDING`, the acceptance's keying told late (`PTT ON`, and `PTT OFF` too if the keying is
   over), then `CONNECTED` (§5). A call it heard the `PENDING` of is its own business
   from the `PENDING` on. If such a call comes to nothing (`CANCELPENDING`), the closing
   identifier is not told: the program is back to scanning, and a `PTT ON` would hold its next
   `LISTEN`. A program that keys the radio hears every keying, as before. Only the order changes
   for it: `CONNECTED` after the acceptance's `PTT ON`.
4. **The daemon's log says when a program opens or closes a data connection**: *data port:
   connection n opened by the program*, *closed by the program*, *let go for a newer one* or
   *failed*. The `host data:` trace lines say the same in order. The bench showed that Trimode
   decides how the session ends as it writes `FQ`, before any `BUFFER` the adapter says for it.
   The published interface gives it no other way to ask the modem to hang up once `FQ` is sent.
   One untested reading is that it closes the data port. The next gateway session's log will
   say whether it does. Nothing acts on it.

### Not taken

* **Holding `CONNECTED` until the acceptance's `PTT OFF`**, so that the whole keying is told
  first. That would answer a watchdog timed from the release too. It costs the program up to
  5.6 s, a floor acceptance's length. Trimode's lines do not say it times from the release.
  If the message comes back with this fix in place, this is the next step.
* **A `PTT` for keying that did not happen**, to keep the watchdog fed. That would be a lie in
  the published interface, and a program that keys the radio would transmit for nothing.
* **Telling a program the keying of the panel's sessions.** Those sessions are not the program's
  business (ADR-0096 §2.3), and the 2026-10-25 failure stands.

## 3. Consequences

* A called program hears `CONNECTED` 0.3–3.5 s after the call was taken, where it had heard it at
  once when it was listening. Its first bytes go in the same slot as before: the master's first
  header comes after the acceptance ends.
* VarAC answering a ping or a connect, and Winlink Express listening for P2P, now hear `PTT ON`
  before `CONNECTED` on the called side. Each already hears that order for its own calls. The
  bench check of both is owed.
* Tests (`host/server.rs`): `the_acceptances_keying_is_told_before_connected`,
  `a_connected_whose_acceptance_never_keys_goes_after_the_wait`,
  `a_program_with_listen_off_hears_no_keying_for_the_call`,
  `the_log_says_when_a_program_opens_and_closes_the_data_port`.
  `pending_goes_at_once_and_a_held_connected_follows_at_the_next_window` now expects the
  acceptance's `PTT ON` during the hold and its `PTT OFF` after. The tests that publish a called
  `connected` now key its acceptance, as the station does.
* The harness: every host stand-in (`tools/session_matrix.py`, `Host`) counts it a fault to be
  told `CONNECTED` for a call it heard the `PENDING` of with no `PTT ON` between. In the six
  host-program scenarios, beta.140's daemon has the fault at every answered call and this build
  at none (§4).
* **On the Trimode bench (2026-11-07 evening, beta.141 at both ends).** Test C passes. A connect
  16 min 46 s after the gateway's last keying drew neither *no PTT is being done* nor *No PTT
  from Vara* (beta.140's test C drew both in the second of `CONNECTED`), and the session ran to
  its end. The trace read `PENDING`, `PTT ON`, `CONNECTED`, `PTT OFF` at the first connect and
  `PENDING`, `PTT ON`, `PENDING`, `CONNECTED`, `PTT OFF` at the second (a hold at the end of a
  listening window, said after `PENDING_SETTLE`). §2.4's reading is ruled out: Trimode kept one
  data connection from its Vara's start to its own exit and sent nothing after either `FQ`, so
  Winlink Express's forced disconnect 30 s after `FQ` still ends the session. Still owed: a
  gateway session on the air with `[host] trace = true`.

## 4. Measured

The gateway and host-program scenarios, one draw each (the scenario's own seed), on this build
and on beta.140's daemon, with the same harness and stand-ins:

| Scenario | beta.140: answered calls told `CONNECTED` with no `PTT ON` since the `PENDING` | beta.140 air | this build: faults | this build air |
|---|---|---|---|---|
| `40m-trimode-gateway-2300` | 1 of 1 | 79.2 s | none | 79.1 s |
| `80m-gateway-fq-hangup-2300` | 1 of 1 | 103.1 s | none | 107.2 s |
| `40m-gateway-busy-when-called-2300` | 2 of 2 | 148.1 s | none | 148.1 s |
| `40m-gateway-three-clients-2300` | 3 of 3 | 309.2 s | none | 244.2 s |
| `80m-trimode-gateway-client-vanishes-500` | 2 of 2 | 1012.2 s | none | 951.2 s |
| `80m-varac-chat-and-ping-500` | 2 of 2 (the ping and the connect) | 113.1 s | none | 113.1 s |
| `40m-gateway-client-vanishes-2300` (no host program: a control) | — | 344.2 s | none | 344.1 s |

Every run passes on this build, none with a radiated overlap. In every run the called program
hears `PENDING`, `PTT ON`, `CONNECTED`. The air times differ only where the run took another
course after the change had done its work. The FQ hang-up runs are line for line the same to
55 s: the same `CONNECTED` second and the welcome in the same transmission. They part at the
client's reply (57–58 s against 61 s), as two runs of one build do. The scenario's
`80m-trimode-gateway-client-vanishes-500` seed runs past the baseline's range (737–771 s) on both
builds. Its second call goes unanswered for over a minute on that NVIS path, and that is the
draw, not the adapter.

## 5. Amendment, 2026-11-08: the call taken in a deaf blip

As first built, §2.3 left the call whose `PENDING` the program never heard without any `PTT`: its
`PENDING` and `CONNECTED` went together at the program's next `LISTEN ON`, and the acceptance's
keying, which went while the program's `LISTEN` was off, was never told. That is the same fact
missing at `CONNECTED` that §1 found, on about one call in seven a scanning Trimode answers (half a
second deaf in every 3.6). CI found it on a Windows runner, where the harness's Trimode stand-in
failed `40m-trimode-gateway-2300` and `40m-gateway-busy-when-called-2300` with *CONNECTED with no
PTT ON since the PENDING*, on a commit that changed only the panel.

Now the acceptance is followed whatever the program heard (`Acceptance` in `host/server.rs`:
when the call was taken, whether it keyed, whether the program was told). A `CONNECTED` held for
`LISTEN` waits for the acceptance to key, as the others do, at most `ACCEPTANCE_KEY_WAIT`. When it
goes it is preceded by `PENDING`, then, if the keying was not told as it went, `PTT ON`, and
`PTT OFF` straight after it if the keying is over; still keyed, its `PTT OFF` is told when it
comes. That `PTT ON` holds back nothing of ADR-0096's: the program has just said `LISTEN ON` and
heard `PENDING`, so it holds its scan for the call and sends no `LISTEN` while it believes the
transmitter keyed. It is a real keying, reported late, not one invented to feed the watchdog.

Tests: `a_program_with_listen_off_hears_the_acceptance_keyed_once_it_listens` (in place of
`a_program_with_listen_off_hears_no_keying_for_the_call`, which held the first build's §2.3) and
`an_acceptance_over_before_the_program_listens_is_told_whole`;
`a_connected_waits_for_a_scanning_host_to_be_listening_again` now keys the acceptance, as the
station does. Harness: both scenarios over six draws each pass, 12 of 12; no call in them landed in
a deaf blip on this machine (every hold was for the end of a window), so the unit tests are what
hold the late tell, and the Windows runners' quick set is where the race shows.

## 6. Amendment, 2026-12-06: the call told again after CANCELPENDING

The harness's check (§3) counted only a `PTT ON` after the latest `PENDING`. A call can be told
twice. When the program's `LISTEN OFF` crosses the `PENDING` the adapter says `CANCELPENDING`, then
tells the call again once the program listens (ADR-0100 §4). The acceptance keys under the first
`PENDING`, and the program hears that keying as it goes. By §5's rule a keying already told is not
told again, so the program heard `PENDING`, `PTT ON`, `CANCELPENDING`, `PENDING`, `CONNECTED`, with
the `PTT OFF` before or after the second `PENDING`. The Trimode stand-in called each such call a
fault: 4 runs of the nightly's soak (2026-12-01, 12-04, 12-06) and 18 calls of the weekly's gateway
day of 2026-12-06. Every one of the 22 was this sequence. The key was still up at the second
`PENDING` in 8 of them and already released in 14 (a 2300 Hz acceptance lasts about 0.8 s).

The stand-in now carries a `PTT ON` told under a `PENDING` that `CANCELPENDING` withdrew over to
the next `PENDING`, once (`Host.keyed_before_cancel`). Nothing in the adapter changes. Replayed on
the 40 program traces of those runs, the old rule finds the 22 faults and the new one none. Five
planted traces still fault: no keying at all; a keying released before the `PENDING`; a call
withdrawn with no keying and told again; a keying before a `PENDING` that was then withdrawn; and
a later new call after a withdrawn one was connected. Not checked: how the real Trimode takes a
`CONNECTED` after `CANCELPENDING` with its acceptance's keying heard only before it. Its *No PTT
from Vara* check times from the last `PTT` it heard (the Trimode bench, 2026-11-07); in the 22
calls the acceptance's `PTT ON` came 1.4–2.7 s before `CONNECTED`.
