# ADR-0146: A called station unheard since its acceptance leaves after an exchange

**Status:** accepted, 2026-12-05 (report 24 §4, the author: "go ahead with 1, 2, 3 and 4"). Model
first, then the port and the granted vectors; judged on the harness (§4). **No wire change:** each station decides its own
silence, so a station of 0.2.0-beta.191 and one with this rule connect as before. No
configuration key, no schema bump.

## 1. Context

On 2026-12-05 KG9NI stopped two RadioPost calls to `KK4ODA-1` as the gateway's acceptance went
out. At 06:04Z the gateway decoded the second try at −13 dB, keyed its floor acceptance at
06:04:20.37–23.79Z, and KG9NI's end stopped the call at 06:04:21.53Z. At 16:09Z the gateway's
floor acceptance went at 16:09:45.7–49.3Z, KG9NI never read it, sent a second try and stopped at
16:10:00.5Z. Both times the gateway waited for a first header until its link timeout, 265 s and
268 s: four exchanges of the floor's size (`link_timeout_exchanges`, ADR-0012). At 06:04:32Z KG9NI
called again on 7.101 MHz, and the gateway was held on 3.590 MHz by the empty session.

A called station reckons its link timeout from the last frame it decoded of the session, the
call first. While it has read nothing more, the caller is in one of three states:

1. It stopped calling. Nothing more will come.
2. It missed the acceptance. It tries again within its call, about every 12 s, and a try heard
   again is accepted again (ADR-0126 §9), which restarts the wait.
3. It read the acceptance and keyed its first transmission at once, and the called station read
   none of it. Its next transmission comes after the slot it granted.

Only the third makes a wait of more than a try's period worth having, and it needs one exchange,
not four.

## 2. Decision

While a called station has decoded nothing of its caller but the call since its acceptance,
silence ends its session after one exchange of the size in use, 45 s at least
(`GrantConfig.unheard_caller_exchanges` 1, `unheard_caller_s` 45), never more than the link
timeout. Any decoded frame of the session other than a try of the call (a header, a data frame,
a DISC) restores the link timeout for the rest of the session. The session ends as a link
timeout does: the same reason, the left session remembered for the whole link timeout (so a
caller's header that comes late is answered with a DISC, ADR-0052), and the closing identifier
after an exchange and the caller's declared identifier (ADR-0075).

Right after an acceptance on the floor the exchange is 55.4 s in the model (`max_burst_s` 26)
and about 66 s in the daemon; the link timeout there is 221.5 s and 265 s.

The first version of this rule was 45 s alone, as report 24 §12 proposed. Measured in the model
(a caller's first transmission after the acceptance never detected at the called station, both
airs, −12 to +10 dB, 300 and 4 000 bytes queued), a caller with a full transmission to send on a
weak floor path keyed its next transmission 40.3 s after the acceptance ended. At 45 s from the
try the called station had left 36 to 41 s after the acceptance in 6 of the 16 cases, ending
sessions that were alive. With one exchange it stayed in all 16.

## 3. Consequences

* A called station whose caller stopped is back to idle, and a scanning gateway back to its scan,
  one exchange after the last try it heard: about 70 s on the floor where it was about 270 s.
  KG9NI's next call, begun at 06:04:32Z, would still have found the gateway held when it began;
  in the 16:09Z case the gateway is free about 200 s sooner.
* A caller that read the acceptance and whose next two transmissions are both lost to the called
  station loses the session where before it had four exchanges. Such a path carries little; the
  caller's own link timeout and its next call are what is left to it.
* The granted vectors' existing sessions change only in the called station's next deadline
  between its acceptance and the first frame it reads of its caller; no transmission, event or
  delivery changed. The new session `caller-stops` has a caller that aborts as its call is
  answered and one whose first transmission after the acceptance is lost.

Tests: `test_a_called_station_whose_caller_stopped_leaves_after_unheard_caller_s`,
`test_a_called_station_that_hears_its_caller_keeps_the_whole_link_timeout` and
`test_a_called_station_that_reads_none_of_its_callers_first_transmission_stays_for_the_next`
(`model/tests/test_granted.py`); the harness scenario `80m-caller-stops-during-acceptance-2300`.

## 4. On the harness

The new scenario `80m-caller-stops-during-acceptance-2300` (80 m Moderate at −4 dB; the caller
calls, aborts as the called station accepts, and calls again once the called station is idle):
the called station was idle 66.1 and 66.2 s after the stop with this rule, 264.4 and 264.5 s
without it, two draws each. The scenario now asks for 120 s, which the build before fails.

Sixteen scenarios, two draws each, against the build before (`db46cdc`) on the same draws: the
quick set, the gateway and Trimode scenarios with a client that vanishes or a gateway busy when
called, the weak 500 Hz and 2300 Hz scenarios, NVIS, QSB, a VOX caller, and two band closings.
31 of 32 runs passed with this rule and 30 of 32 before; no radiated overlap with it (3 before,
in one draw of `40m-gateway-busy-when-called-2300`). Over the 29 runs both passed the air time
was the same at the median (×1.000) and ×0.975 in geometric mean.

The run that failed with this rule, `80m-trimode-gateway-client-vanishes-500` draw s1046 (500 Hz
on ITU NVIS at 8 dB), failed before the rule could act: the caller did not decode the
acceptance of its second try, though it heard it at +11.5 dB over its floor. Run again, the same
draw failed with the rule switched off too (its first call once, its message once in 400 s), and
the build before failed it twice of three. The scenario is at the edge of its budget on that
path, as the working notes record; the rule is not what breaks it.

