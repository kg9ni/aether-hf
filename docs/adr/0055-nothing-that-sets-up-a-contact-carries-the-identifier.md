# ADR-0055: Nothing that sets up a contact carries the identifier

**Status:** accepted, 2026-10-10. Daemon only (`station.rs`: `IdentifierState.communication_began`,
`setup_at`, `append_cw_id(…, setup)`, `advance_identifier`, `sets_up_contact`, `SETUP_ID_WAIT_S`).
No wire change, no configuration key.

**Superseded in part by ADR-0075** (2026-10-15): §2.2 (the ten minutes), §2.3 (the DISC or
DISC_ACK carries it) and §2.5 (beacons and datagrams) no longer hold. A session is identified once,
at its end, each station's identifier the last thing it sends; beacons and datagrams carry none.
§2.1, §2.4 and the §4 amendment stand.

## 1. Context

The Morse identifier (`[radio] cw_id`) went on a transmission whenever ten minutes had passed since
the last one — and on the first transmission after a start, with no identifier yet. In the
sessions of 2026-10-09/10:

* KK4ODA-1 called KO4WX after a quiet spell, and the call carried the identifier: KO4WX's answer
  waited it out, and the call's next try came first.
* KK4ODA-1's first transmission after a restart was its answer to WC4Y's probe, and the answer
  carried the identifier (00:19:46), seconds of Morse on a frame the prober times its wait by.

§97.119(a) asks a station to identify **at the end of each communication, and at least every ten
minutes during a communication**. A call, an acceptance, a probe and its answer are the start of a
communication, not its end.

## 2. Decision

1. **A transmission that sets up a contact carries no identifier**: a connect request, an
   acceptance, a probe, a probe's answer (`sets_up_contact`, read from the frames' DATA header).
2. **The ten minutes count from the communication's first transmission** (`communication_began`):
   a call and the session it opens are one communication, so the interval is not met by an
   identifier an hour before it.
3. **The end of a session is identified, however it ended** — the DISC or DISC_ACK carries it, or
   it goes on its own after a link timeout — as before.
4. **A contact that goes no further than its setup is identified on its own** once the station has
   been idle `SETUP_ID_WAIT_S` (30 s) since: a probe answered and no call after it, a probe this
   station answered and no call came, a call never answered. A call that follows within the wait
   (the Test calls at once) makes it one communication, identified at its end.
5. Beacons and datagrams are communications of their own and carry the identifier when the
   interval says so, as before.

## 3. Consequences

* A session shorter than ten minutes is identified once, at its end, by each identifying station;
  before, the caller identified on its call too.
* The tests that used a call to provoke an identifier now use a beacon
  (`an_identifier_inside_a_burst_is_judged_as_the_cw_it_is`,
  `a_station_identifies_in_morse_when_asked_to_and_not_otherwise`,
  `the_identifier_does_not_repeat_inside_its_interval`); `a_session_ends_with_an_identifier_however_it_ends`
  expects one identifier for an orderly close instead of two.

## 4. Amendment, 2026-10-12: calling again continues the communication

KQ4SAX lost his session with KK4ODA-1 and called again under a new session number. The call
ended the old session (ADR-0056), the end of a session made the identifier due, and it went on
the air 10 ms after the new call's acceptance: 6.6 s of CW where a caller that read the
acceptance makes its first move. `bench/scenarios/80m-called-again-cwid-500` reproduces it: one
collision on each of three draws, the caller's first poll over the identifier. A session the same
station ends by calling again is not the end of the communication: the identifier is not made due,
and the communication's ten minutes keep counting from its first transmission (`session_ended`
in `aetherd/src/station.rs`). It is identified at the end of the session the call opens. Test:
`a_station_that_calls_again_is_not_identified_over`.

## 5. Amendment, 2026-12-02: the identifier waits for a program that stood the station aside

KG9NI runs linbpq with several modems on one SignaLink, which transmits whatever audio it is
played. linbpq's interlock tells every modem but the one in a session `LISTEN OFF`, and
`LISTEN ON` when the session ends (`docs/research/linbpq/00-plan.md`). On the bench Aether
answered a probe for linbpq at 14:08:35, linbpq turned its answering off at 14:08:49 because its
other modem had a session, and the identifier owed for the answer (§2, item 4) keyed at 14:09:05,
16 s into that session. On a SignaLink it would have transmitted over the other modem.

The rule now: when the program that holds the callsign the setup went as has turned its answering
off **after** the setup transmission and not on again, the identifier waits for it to answer
calls again. It goes regardless `SETUP_ID_HOLD_MAX_S` (540 s, nine minutes) after the contact's
first transmission, a minute inside §97.119(a)'s ten, and the log says so. A program that turned
its answering off **before** the station transmitted stood nothing aside: Winlink Express calling
out, a program that never listened, or linbpq's own user attached to the port. Their identifiers
go after `SETUP_ID_WAIT_S` as before. RMS Trimode turns its answering off for half a second in
every 3.5 s, so an identifier it holds waits half a second at most.

The status says it (`status.identifier.setup.held_by`, the claim's connection, and
`latest_in_s`), the panel's banner reads *Identifying as … once the external program answers
calls again*, and the log says once *held: …* and, at the limit, *going now though …*.

Not changed: an identifier that waits the full nine minutes still keys over the other modem's
session if that session is longer; the station cannot tell what holds the radio. Test:
`an_owed_identifier_waits_while_the_program_that_answered_stands_the_station_aside`.

## 6. Amendment, 2026-12-05: the identifier goes on the dial its setup went on

The station kept when a setup went and as which callsign, and not on which dial. KG9NI's seven
setup identifiers of 2026-12-05 went out on the call's dial twice, on another channel of the same
band twice, and on another band three times: linbpq's scan moved the radio through FLRig during
and after the calls, and RadioPost tuned it for its next listen (report 24 §7). At 01:28:28Z a
program's tune back to the call's dial was refused, *the Morse identifier is waiting to go out on
this frequency*, the frequency being the band the radio had been moved to. §97.119(a) asks for the
identifier on the transmitting channel.

The rule now:

1. Each setup transmission's dial is kept as the rules check read it before the key: one within
   50 Hz (`KNOB_TOLERANCE_HZ`) is one dial, and at most four (`SETUP_DIALS_MAX`) are kept, in the
   order the setup first went on each.
2. When the identifier falls due it goes once on each of those dials. As each starts, the station
   tunes the radio to its dial where the keying can tune (CAT, rigctld, FLRig), and restarts its
   receiver, as a scan's move does. Not under another program's transmission on the radio, nor in
   the 10 s after it (ADR-0129 §18): the identifier waits with the tune.
3. After the last, the radio goes back to the dial it was on before the first tune, if it is still
   where the station put it. A radio moved again meanwhile is left where it was moved.
4. A `frequency.set` to the dial of the identifier queued is never refused for it. A tune to any
   other dial is refused while it waits, as before.
5. Where the radio cannot be tuned, or refuses the tune, the identifier goes out where the radio
   is, and the log says once that the dials differ.
6. A call, probe or session that begins before the identifiers have all gone takes the radio where
   it is: the dials left are dropped, and the radio is not put back.

The log says each tune (*the radio tuned to 3.5900 MHz, where the call went, for the identifier;
back to 14.1070 MHz after*) and the return. `status.identifier.setup.dial_hz` names the dial, and
the panel's banner says it when the radio is elsewhere (*Identifying as N1CALL on 3.5900 MHz in
15 s*).

Not changed: a radio another program moves between the tune and the key still carries the
identifier where that program put it. The rules check reads the dial before the key only when its
reading is over 2 s old, so the station may not see such a move. In stock Aether a keying that can
read the dial can also tune it, so item 5 is reached when a tune is refused. Tests in
`station/scan.rs`: `a_setup_identifier_goes_on_each_dial_its_call_went_on`,
`a_tune_to_the_identifiers_dial_is_not_refused_for_it` and
`an_identifier_the_radio_cannot_be_tuned_for_says_where_it_goes`.
