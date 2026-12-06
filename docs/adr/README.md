# Architecture decision records

Short, numbered, immutable once accepted (amend by a new ADR that supersedes). Template:
context → decision → alternatives considered → consequences.

| # | Title | Status |
|---|---|---|
| [0001](0001-language-and-stack.md) | Python reference model, Rust production core, Tauri desktop shell | accepted |
| [0002](0002-waveform-parameters.md) | Aether HF v1 waveform — OFDM numerology and starting parameters | accepted (starting point) |
| [0003](0003-fec-family.md) | FEC = 3GPP TS 38.212 LDPC BG2 with rate matching | accepted |
| [0004](0004-papr-reduction.md) | Peak-to-average power reduction | accepted |
| [0005](0005-front-end-without-a-build-step.md) | The front-end is plain ES modules, with no build step | accepted (amends 0001 §3) |
| [0006](0006-link-probe.md) | The link probe — a beacon with a destination, answered with the SNR heard | accepted |
| [0007](0007-faster-climb.md) | The faster climb — a learned margin is given back at an accelerating rate | accepted |
| [0008](0008-faster-start.md) | The faster start — a session begins where the connect frames measured it | accepted |
| [0009](0009-the-floor.md) | The floor — a frame family for the SNR region below the mode table | superseded by 0013 (the tone floor replaced it) |
| [0010](0010-whole-burst-to-the-card.md) | A whole burst goes to the sound card at once, and the key follows the card's clock | accepted |
| [0011](0011-profiles.md) | Profiles — a station's settings as one portable file, projected through a settings registry | accepted |
| [0012](0012-holding-the-link.md) | Holding the link on a fading path — the timeout spans whole exchanges, silence steps the mode down, the ACK waits for the announced frame | accepted |
| [0013](0013-the-tone-floor.md) | The tone floor — a steady-envelope FSK family under both ladders; the ladder; crossing the floor boundary by what the rungs are worth | accepted |
| [0014](0014-fast-tones.md) | Fast tones — the floor's frame with its data at 50 and 100 baud, the 2 300 Hz ladder's middle rungs; link protocol 3 | accepted |
| [0015](0015-narrow-middle-kinds.md) | The narrow middle kinds — four tones at 100 baud inside the floor's 400 Hz, the 500 Hz ladder's middle rungs; contradicted sync symbols; link protocol 4 | accepted; QPSK ⅓'s rung 4 taken by 0081 |
| [0016](0016-calls-on-the-floor.md) | Calls, probes and beacons start on the tone floor; a reading from the floor is a lower bound | accepted (amends 0006 and 0009's connect rule) |
| [0017](0017-a-burst-fits-the-key.md) | A burst fits the key; a session ends on the air; the Test climbs before it carries | accepted; the Test's order superseded by 0074 |
| [0018](0018-the-regulatory-gate.md) | The regulatory gate — nothing is keyed without the policy's leave; the rules as data; the occupancy measured | accepted |
| [0019](0019-datagrams-and-the-kiss-port.md) | Datagrams, and a KISS port that answers as VARA's does — another program's frame outside sessions; the VARA frame types; Winlink priority | accepted |
| [0020](0020-what-a-failure-says.md) | What a failure says — the receiver learns only from frames that could tell it something: trusted SNRs, self-decodable or combined failures, not the sender's own choices | accepted |
| [0021](0021-every-control-frame-says-how-it-hears.md) | Every control frame says how its sender hears the other station — a disconnect tells a station that only received how it was heard | accepted |
| [0022](0022-the-end-of-a-session-waits-out-the-identifier.md) | The end of a session waits out the other station's identifier — no repeated DISC, answer or closing identifier over a Morse ID | accepted; the identifier waits superseded by 0075 |
| [0023](0023-leaving-and-handing-over.md) | Leaving and handing over — a receiver's Disconnect leaves between bursts, the TURN waits for the longest first frame, and the caller keeps the turn | accepted |
| [0024](0024-beacons-for-host-programs.md) | A beacon carries the name a host program gave it and its sender's bandwidth; no beacon under automatic control | accepted |
| [0025](0025-the-host-program-can-own-the-radio.md) | The host program can own the radio — keying on PTT ON, as VARA is keyed | accepted |
| [0026](0026-the-bandwidth-follows-the-host-and-the-caller.md) | The bandwidth follows the host program and the caller; LISTEN decides whether calls are answered | accepted |
| [0027](0027-chat-handover.md) | In a chat the receiving station asks for the turn — and the sender does not hand it over unasked | accepted |
| [0028](0028-a-polls-wait-covers-a-late-answer.md) | A poll's wait covers the answer to a poll heard and not decoded | accepted |
| [0029](0029-a-turn-heard-again.md) | A TURN heard again is answered, the turn is taken back only on evidence, and an acknowledgement is not acknowledged | accepted |
| [0030](0030-a-sender-waits-out-a-frame-it-hears-arriving.md) | A sender waits out a frame it hears arriving — no burst or poll repeated over its late answer | accepted |
| [0031](0031-a-re-encoded-frame-stays-unacknowledged.md) | A frame re-encoded and left out of its burst stays unacknowledged — no frame lost, no sender silenced, no session closed with a frame missing | accepted |
| [0032](0032-an-unanswered-poll-steps-down.md) | An unanswered poll steps the recommendation down, from the second in a row — the polls reach the tone floor within the retries | accepted |
| [0033](0033-the-link-timeout-follows-the-link-down.md) | The link timeout follows the link down to the floor — reckoned again whenever a station sends | accepted |
| [0034](0034-an-answer-that-did-not-read-its-frame.md) | A POLL or TURN answered without being read goes again at once, on the floor — an acknowledgement to a TURN, or a floor one to an ordinary POLL, answered the preamble alone | accepted |
| [0035](0035-the-bandwidth-trap.md) | The bandwidth trap — probes are answered across bandwidths, a station known to run 500 Hz is called at 500 Hz, and a call that cannot be answered is said on the panel | accepted |
| [0036](0036-the-answer-gap.md) | The answer gap — a station waits a set time after another station's frame before it keys, so a VOX-keyed station hears its answers | accepted |
| [0037](0037-the-turnaround-measured.md) | The turnaround, measured — no receive recovery window; the busy detector forgets the channel before its own transmission; the turnaround is recorded | accepted |
| [0038](0038-nd1j-two-sessions.md) | ND1J's two sessions — a hopeless frame is re-encoded sooner, a frame of nobody's session is no part of a burst, the keyed tail follows the sound card, and a waiting beacon does not go into a session | accepted |
| [0039](0039-disconnect-patience.md) | A sender's Disconnect gives up on what the path will not carry; the occupied width says which measure it is | accepted |
| [0040](0040-a-faint-arrival-holds-the-acknowledgement.md) | A faint arrival where the next frame of a burst would begin holds the acknowledgement | accepted |
| [0041](0041-the-burst-countdown.md) | Each frame of a burst says how many follow it, in a turn of its mode chips; link protocol 5 | accepted |
| [0042](0042-the-scenario-harness.md) | Whole sessions between real daemons through simulated band conditions; a receiver's DISC answers its burst at once | accepted |
| [0043](0043-per-carrier-noise-and-the-rv-order.md) | Each carrier weighed by its own noise, the reported SNR without the interfered pilots, and a frame's second copy RV 0 again | accepted |
| [0044](0044-the-turn-request-in-every-session.md) | The station without the turn asks for it in every session, not only under a host's CHAT ON | accepted |
| [0045](0045-the-answer-after-a-burst-said-to-be-over.md) | The answer after a burst said to be over waits only the turnaround; the request's quiet in the family in use | accepted |
| [0046](0046-the-countdown-in-pairs.md) | The burst countdown counts in pairs and never short; link protocol 6 | accepted |
| [0047](0047-the-turn-in-the-acknowledgement.md) | The turn offered at the end of a burst, taken in the acknowledgement; link protocol 7 | accepted |
| [0048](0048-an-acknowledgement-is-an-acceptance.md) | A caller that reads an acknowledgement of its own session has been accepted | accepted |
| [0049](0049-a-frame-stands-on-two-clean-blocks.md) | A tone frame stands on two clean sync blocks | accepted |
| [0050](0050-debug-mode.md) | Debug mode sends the host program's sessions to the project | accepted |
| [0051](0051-a-connection-waits-for-a-scanning-host-to-listen.md) | A connection the station answered waits for a scanning host (RMS Trimode) to be listening again before its CONNECTED is sent | accepted |
| [0052](0052-a-session-ends-at-both-ends.md) | A session ends at both ends, and takes its data with it | accepted |
| [0053](0053-the-callers-first-poll-offers-the-turn.md) | The caller's first poll offers the turn | accepted |
| [0054](0054-each-stations-answer-gap-is-learned.md) | Each station's answer gap is learned from its asking again | accepted |
| [0055](0055-nothing-that-sets-up-a-contact-carries-the-identifier.md) | Nothing that sets up a contact carries the Morse identifier: it goes at the end of each communication and every ten minutes during one; a station calling again continues the communication (§4); a setup's identifier waits for a program that stood the station aside (§5) and goes on the dials the setup went on (§6) | accepted; §2.2, §2.3 and §2.5 superseded by 0075 |
| [0056](0056-weak-calls-are-accepted-on-the-floor-and-a-repeat-call-ends-a-dead-session.md) | A weak call is accepted on the floor, and a station that calls again ends its dead session | accepted |
| [0057](0057-a-call-to-another-ssid-is-shown.md) | A call to another SSID of the station's callsign is shown, and an unanswered call suggests one | accepted |
| [0058](0058-an-unanswered-wide-call-goes-on-at-500-hz.md) | An unanswered wide call goes on at 500 Hz | accepted |
| [0059](0059-acknowledgements-go-on-the-floor-once-one-was-lost.md) | Acknowledgements go on the tone floor once one was lost | accepted |
| [0060](0060-a-lost-first-frame-no-longer-takes-its-burst-with-it.md) | A lost first frame no longer takes its burst with it | accepted |
| [0061](0061-a-frame-still-arriving-holds-the-acknowledgement.md) | A frame still arriving holds the acknowledgement | accepted |
| [0062](0062-acknowledgements-on-the-floor-from-the-start-measured-and-not-kept.md) | Acknowledgements on the floor from the start — measured and not kept | rejected |
| [0063](0063-an-acknowledgement-gives-back-a-turn-taken-on-noise.md) | An acknowledgement gives back a turn taken on noise | accepted |
| [0064](0064-the-tone-floor-searches-150-hz.md) | The tone floor searches ±150 Hz | accepted |
| [0065](0065-a-phantom-starts-no-burst.md) | A phantom starts no burst, and a left session's DISC waits out what it hears arriving | accepted |
| [0066](0066-a-session-starts-at-the-rung-the-call-measured.md) | A session starts at the rung the call measured, with what came with the call | accepted |
| [0067](0067-an-unconfirmed-frames-end-block-is-its-own.md) | An unconfirmed tone frame's end block is still its own | accepted |
| [0068](0068-the-answer-goes-when-the-burst-says.md) | The answer goes when the burst says, never when the receiver guesses | superseded by 0069 except §2.1 (the exact counts) |
| [0069](0069-granted-slots.md) | Granted slots — one master per session; the other station keys only in a slot it was granted | accepted for building (from the architecture review in `docs/research/link-architecture/`) |
| [0070](0070-a-frame-whose-first-block-faded-stands-on-its-other-two.md) | A tone frame whose first sync block faded stands on its other two | accepted |
| [0071](0071-the-keying-latency-counts-the-radio-and-the-render.md) | A station's keying latency counts its radio and its render | accepted |
| [0072](0072-a-disconnect-waits-a-minute-at-most-and-says-so.md) | A disconnect waits a minute at most, and says so | accepted |
| [0073](0073-a-header-where-no-copy-can-be-read-alone-and-rungs-counted-by-their-data.md) | A header where no copy can be read alone, and rungs counted by their data | accepted |
| [0074](0074-the-test-measures-the-link-then-the-rungs.md) | The Test measures the link, then the rungs | accepted; the pinned frame's re-encode superseded by 0077 |
| [0075](0075-the-morse-identifier-is-the-last-thing-a-session-sends.md) | The Morse identifier is the last thing a session sends: once, at the end, by each station; forced for US callsigns | accepted |
| [0076](0076-the-test-pays-only-for-what-it-measures-and-a-frame-is-no-noise.md) | The Test pays only for what it measures, and a frame is no noise | accepted; the ladder's leftovers superseded by 0077 |
| [0077](0077-the-ladder-measures-with-frames-of-its-own.md) | The ladder measures with frames of its own: link protocol 9 | accepted |
| [0078](0078-the-busy-detectors-floor-follows-the-radios-gain.md) | The busy detector's floor follows the radio's gain, read from the noise across its whole passband | accepted |
| [0079](0079-the-receiver-follows-a-session-station-off-frequency.md) | The receiver follows a session's station off frequency | accepted |
| [0080](0080-the-four-tone-receiver-reads-each-tones-level-from-the-data.md) | The four-tone receiver reads each tone's level from the data | accepted |
| [0081](0081-tone4x100-93-the-500-hz-rung-between-the-tones-and-ofdm.md) | tone4x100-93, the 500 Hz rung between the four-tone kinds and OFDM: link protocol 10 | accepted |
| [0082](0082-the-ofdm-receiver-follows-a-channel-that-moves-within-the-frame.md) | The OFDM receiver follows a channel that moves within the frame | accepted |
| [0083](0083-a-tone-frame-is-not-refused-for-its-faded-sync-tones.md) | A tone frame is not refused for its faded sync tones | accepted |
| [0084](0084-a-burst-that-failed-in-part-moves-the-margin-by-its-share.md) | A burst that failed in part moves the margin by its share; thresholds per channel class measured and rejected | accepted |
| [0085](0085-a-stranded-frame-goes-at-the-most-robust-rung-of-its-new-family.md) | A stranded frame goes at the most robust rung of its new family | accepted |
| [0086](0086-a-stuck-frame-goes-in-pieces.md) | A stuck frame goes in pieces: link protocol 11 | accepted |
| [0087](0087-the-tone-floor-reads-the-paths-echo.md) | The tone floor reads the path's echo, and the rungs it breaks stay off the ladder | accepted |
| [0088](0088-the-busy-detector-holds-through-a-session-starts-clean-and-is-recorded.md) | The busy detector holds through a session, starts clean, and is recorded | accepted |
| [0089](0089-a-capture-skip-is-put-back-as-silence.md) | A capture skip is put back as silence | accepted |
| [0090](0090-the-header-on-the-floor-after-one-silent-slot-measured-and-not-kept.md) | The header on the floor after one silent slot — measured and not kept | rejected |
| [0091](0091-a-beacon-waits-out-the-other-stations-closing-identifier.md) | A beacon waits out the other station's closing identifier | accepted |
| [0092](0092-a-measurement-whose-slot-went-silent-is-measured-again.md) | A measurement whose slot went silent is measured again | accepted |
| [0093](0093-the-first-ofdm-rung-is-held-to-the-learned-margin.md) | The first OFDM rung is held to the learned margin on both airs | accepted |
| [0094](0094-the-rate-controller-chooses-by-measured-delivery.md) | The rate controller chooses by measured delivery, at the sender | accepted for building (amended at Gate 5) |
| [0095](0095-a-weak-frame-hides-no-strong-one-and-a-spans-end-is-outside-it.md) | A weak frame hides no strong one, and a span's last half symbol is outside it | accepted |
| [0096](0096-a-scanning-gateway-hears-pending-first-and-a-reconnecting-host-is-served.md) | A scanning gateway hears PENDING first, and a host that reconnects is served | accepted |
| [0097](0097-a-host-program-that-starts-aether-as-vara-starts-a-stand-in.md) | A host program that starts Aether as VARA starts a stand-in | accepted |
| [0098](0098-only-a-left-sessions-slave-answers-its-header.md) | Only the station that was a left session's slave answers its header | accepted |
| [0099](0099-one-rate-controller-at-the-sender-and-link-protocol-12.md) | One rate controller, at the sender, and link protocol 12 | accepted for building |
| [0100](0100-a-held-connected-waits-no-longer-than-a-pending-programs-scan.md) | A held CONNECTED waits no longer than a pending program's scan | accepted |
| [0101](0101-an-answer-does-not-say-what-bandwidth-its-sender-runs.md) | An answer does not say what bandwidth its sender runs | accepted |
| [0102](0102-a-programs-call-goes-in-the-bandwidth-it-chose.md) | A program's call goes in the bandwidth it chose | accepted |
| [0103](0103-a-called-program-hears-its-acceptance-keyed-before-connected.md) | A called program hears its acceptance keyed before CONNECTED | accepted |
| [0104](0104-the-receivers-read-the-noise-across-the-band.md) | The receivers read the noise across the band | accepted |
| [0105](0105-the-receive-filter-is-read-at-the-signals-edges.md) | The receive filter is read at the signal's edges | superseded by 0132, its clipping warning (§2.2) kept |
| [0106](0106-each-program-answers-for-its-own-callsigns.md) | Each program answers for its own callsigns and owns the sessions under them | accepted |
| [0107](0107-under-automatic-control-only-a-program-answers-and-its-session-goes-with-it.md) | Under automatic control only a program answers calls, and a program's session goes with it | accepted |
| [0108](0108-every-program-speaks-for-the-station-and-setup-says-whose-callsign-it-is.md) | Every program speaks for the station, and Setup says whose callsign it is | accepted |
| [0109](0109-a-count-that-stands-still-is-said-again.md) | A count that stands still is said again | accepted |
| [0110](0110-a-decompressed-stream-grows-at-most-a-hundred-times.md) | A decompressed stream grows at most a hundred times what came off the air | accepted |
| [0111](0111-the-2300-hz-air-guesses-closer-and-learns-faster.md) | The 2300 Hz air guesses closer and learns faster | accepted |
| [0112](0112-aether-fm-is-a-second-air-in-this-repository.md) | Aether FM is a second air in this repository (the FM proposal's FM-1) | accepted |
| [0113](0113-the-daemon-reaches-its-physical-layer-through-one-boundary.md) | The daemon reaches its physical layer through one boundary (FM-2) | accepted; built (step 10.1) |
| [0114](0114-a-program-may-say-who-it-is-without-claiming-a-callsign.md) | A program may say who it is without claiming a callsign | accepted |
| [0115](0115-the-fm-channel-model.md) | The FM channel model, a radio at each end, calibrated against recordings (FM-3) | proposed |
| [0116](0116-the-fm-waveform.md) | The FM waveform, chosen on the calibrated model by criteria set now (FM-4) | proposed |
| [0117](0117-the-far-station-calibrates-the-level.md) | The far station calibrates the level, in the call and on the data (FM-5) | proposed |
| [0118](0118-fm-learned-profiles.md) | What an FM station learns and keeps, per radio and per peer (FM-6) | proposed |
| [0119](0119-the-fm-link-protocol.md) | The FM link protocol is granted slots with FM's numbers (FM-7) | proposed |
| [0120](0120-fm-channel-access.md) | FM channel access is the squelch, a slot time and a reservation (FM-8) | proposed |
| [0121](0121-the-fm-repeater-profile.md) | The repeater profile is off by default and learns each repeater (FM-9) | proposed |
| [0122](0122-vhf-and-uhf-rules.md) | The regulatory gate learns 2 m, 1.25 m and 70 cm (FM-10) | proposed; its readings confirmed |
| [0123](0123-fm-identification.md) | On FM a station identifies with its callsign in the digital signal (FM-11) | proposed; its reading confirmed |
| [0124](0124-fm-host-interfaces.md) | Aether FM's host interfaces are HF's, with the air named (FM-12) | proposed |
| [0125](0125-legacy-packet-beside-aether-fm.md) | Legacy packet runs beside Aether FM, built from public specifications (FM-13) | proposed |
| [0126](0126-the-capped-call.md) | The capped call — a call in control frames, chosen by what was heard, over in 20 s (link protocol 13) | accepted: the default from beta.160 (§10), today's call deleted; the harness's second round (§9) and its remaining costs accepted by the author |
| [0127](0127-identify-in-the-data-signal.md) | A station may identify in its data signal instead of Morse (a Setup choice) | accepted and built (C1–C6 pass), beta.161; Morse the default |
| [0128](0128-the-first-burst-starts-safe.md) | The first burst after a call starts safe and tries the bold rung with one frame | closed, not adopted (ADR-0145): failed F2–F4 as built and as variant J; its switch deleted |
| [0129](0129-the-station-scans-for-a-program.md) | The station scans its channels for the program that asks, and never leaves one a caller may be on | accepted for building (§8): the harness first (§6), then the air; §14 a broadcast keeps the radio where it was heard; §15 an answer goes back to the dial it answers |
| [0130](0130-a-short-transmission-goes-at-the-most-robust-rung-that-carries-it.md) | A short transmission goes at the most robust rung that carries it | accepted |
| [0131](0131-the-channel-estimate-takes-the-delay-out-before-it-interpolates.md) | The channel estimate takes the delay out before it interpolates | accepted, built 2026-11-25 (§10), on in the model and the core; harness A/B §11 |
| [0132](0132-the-receive-filter-is-not-read.md) | The receive filter is not read; the waterfall shows it | accepted |
| [0133](0133-the-finder-reads-winlinks-programs-into-profiles.md) | Aether finds Winlink's programs and reads their settings into profiles | accepted for building; §8 a tick sets a program up, §9 one row per install |
| [0134](0134-a-programs-inactivity-timer-is-not-its-operator.md) | A program's inactivity timer is not its operator: Winlink Express's five-minute `DISCONNECT` is held while its data is still going | accepted, beta.175; §6 (beta.176) holds only a transfer that can finish within 15 minutes, and says so in the window |
| [0135](0135-hand-overs-and-endings.md) | Hand-overs wait for the program's reply, and a session ends in one exchange: exact wants, a DISC that acknowledges, a drain that gives up | accepted, beta.175; no protocol bump. §6 (2026-12-02): a reply written in pieces goes whole (missed K3 on the harness; kept by the author). §7 (2026-12-05): the DISC's acknowledgement reaches the program |
| [0136](0136-the-keyed-audio-watch-knows-its-own-signal.md) | The keyed-audio watch knows the station's own signal coming back | accepted, beta.175 |
| [0137](0137-the-sound-card-comes-back.md) | The sound card comes back by itself, and the same codec in another USB port is found under its new Windows name | accepted |
| [0138](0138-a-scanning-program-holds-for-a-call-arriving.md) | A scanning program holds for a call arriving, and a call heard across its deaf step is not answered | accepted |
| [0139](0139-a-programs-beacon.md) | A program's beacon goes as its own callsign, within its window, on its dial; `beacon-sent` says what became of it | accepted |
| [0140](0140-a-beacon-says-whether-calls-are-answered.md) | A beacon says whether calls to its callsign are answered now | accepted |
| [0141](0141-the-radios-own-transmitting-holds-what-the-station-starts.md) | The radio's own transmitting holds a beacon, a call or a probe the station starts by itself | accepted; owed on the FTDX10 and the TS-480 |
| [0142](0142-a-beacon-says-where-its-station-is.md) | A beacon says where its station is, as precisely as its operator chose | accepted |
| [0143](0143-a-release-is-checked-and-the-power-setting-read.md) | A release is checked and sent again while the radio says it is transmitting; the radio's power setting is read against Setup's | accepted; owed on the TS-480HX and the FTDX10 |
| [0144](0144-the-first-grant-is-counted-in-the-slaves-family.md) | Before the slave has answered, its room is counted in the family its rate controller will choose for its first data | accepted; passed its criteria on the harness |
| [0145](0145-the-start-stays-until-both-sides-of-a-weak-path-are-recorded.md) | The start stays as it is until both sides of a weak path are recorded; ADR-0128's switch is deleted | accepted |
| [0146](0146-a-called-station-unheard-since-its-acceptance-leaves-after-an-exchange.md) | A called station that has read nothing of its caller but the call since its acceptance leaves after one exchange, not four | accepted |
| [0147](0147-a-control-api-radio-lease-holds-a-scanning-host.md) | A control-API radio lease holds a scanning host (`PENDING` / `CANCELPENDING`); `flrig_dial` tunes without `set_ptt` | accepted on KG9NI fork `ernie/radio-lease` |
