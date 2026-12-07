"""Run whole sessions between two real daemons through simulated band conditions (ADR-0042).

    python tools/session_matrix.py [scenarios…] [--tag quick] [--jobs 2]
                                   [--daemon core/target/release/aetherd] [--daemon-b PATH]
                                   [--out runs/] [--csv results.csv] [--seeds 1]
                                   [--variant K] [--drop-passing-audio]
                                   [--fail-on any|invariants]

Every scenario (``bench/scenarios/*.toml`` unless named; the format is the README there) is
one on-air situation: the path, the other signals and the static each station hears, the
radios at both ends, and what the operator does. For each, this starts the channel server
(``channel_server.py``) and two daemons on it (``aetherd --channel``), drives them through the
script over the control API, as the panel would, and judges the outcome: whether they
connected, whether every message arrived whole, how the Test ended, whether the session ended
by its DISC, and how often both radios were keyed at once — which no recording at either end
can show, and which the channel server sees directly.

``--seeds N`` runs every scenario under N seeds: its own, then ``seed + 1000``, ``+ 2000``…, the
variants named ``<name>-s<seed>``; ``--variant K`` runs only the K-th (the nightly job runs
them side by side). One run of a scenario is one draw of its fading and its
neighbours, and a night's single failure says little; several draws say whether it is the path
or the build. The CSV's ``base`` column names the scenario a variant came from
(``scenario_trend.py`` groups by it).

``--daemon-b`` runs the called station on another build: an old release against this tree is
how a change is checked for working with the stations already on the air.

The exit status is 1 when any run failed (``--fail-on any``, the default) or only when a run
broke an invariant (``--fail-on invariants``: a daemon that exited or panicked, a stuck key, a
harness fault, a host told what it must not be, an identifier out of place — the CSV's
``invariants`` column). The nightly uses the second: a single draw that misses its time budget
on a hard path is a warning on a green run, not an email.

The stations' clock is the audio's, and the channel hands it out as fast as the daemons can
take it, so a twenty-minute session takes a few minutes. Each run keeps both daemons' logs and
recordings and the channel's report under ``--out``.
"""

from __future__ import annotations

import argparse
import base64
import contextlib
import csv
import functools
import json
import os
import random
import re
import shutil
import socket
import subprocess
import sys
import threading
import time
import tomllib
import urllib.error
import urllib.request
from dataclasses import dataclass, field
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from air_account import account as air_account
from air_account import summary as air_summary

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_DAEMON = (
    ROOT / "core" / "target" / "release" / ("aetherd.exe" if os.name == "nt" else "aetherd")
)
SCENARIOS = ROOT / "bench" / "scenarios"
STUCK_KEY_S = 32.0
"""Longer keyed at once than this is a stuck key: the watchdog's 30 s, and its release."""
STALL_S = 60.0
"""Wall-clock seconds with the air standing still before a run is called stalled: a session runs
at several times real time, so a minute without a second of air is nothing a slow pass explains."""
STOP_WAIT_S = 30.0
"""How long the runner waits for a daemon, and the channel, to stop before killing it: a daemon
asked to stop mid-session takes up to its ``WIND_DOWN`` (22 s) to end the session on the air, and
one killed sooner leaves its log and its recordings cut short."""
WLE_TIMER_S = 300.0
"""Winlink Express's P2P inactivity timer (1.8.6.0, report 22 §1): ``DISCONNECT`` 300 s of wall
clock after it last wrote on the data port or was handed data, whatever the modem says, and again
every 300 s while it waits. The host port holds it while the transfer can finish within 15
minutes at the session's rate and acts on it otherwise (ADR-0134 §6), on the wall clock too, so a
scenario that meets it runs in real time."""

PAT_BUFFER_TIMEOUT_S = 60.0
"""Pat's wait on the modem's count (Pat-Vara 1.2.0, ``vara/conn.go``): its ``Write`` and ``Flush``
restart a one-minute timer at each ``BUFFER`` line, and give up on the session when it runs out
("write: buffer timeout"). Wall clock, as Pat's own timer and the host port's repeat are
(ADR-0109): a run held to the wall clock (``realtime``) is where a slow path can show it."""
POLL_S = 0.02
"""How often the runner looks: a host program answers within milliseconds of a delivery, and
at several times real time a quarter second of wall clock was a second of air."""


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


def reserve_ports(count: int) -> list[int]:
    """``count`` control ports and as many host-port pairs (the data port is the command
    port's next), all free at once: chosen one at a time, a station's data port could be the
    next station's control port, and a host's data then went to the wrong daemon."""
    held: list[socket.socket] = []
    controls: list[int] = []
    hosts: list[int] = []
    try:
        while len(controls) < count:
            s = socket.socket()
            s.bind(("127.0.0.1", 0))
            held.append(s)
            controls.append(int(s.getsockname()[1]))
        while len(hosts) < count:
            s = socket.socket()
            s.bind(("127.0.0.1", 0))
            port = int(s.getsockname()[1])
            nxt = socket.socket()
            try:
                nxt.bind(("127.0.0.1", port + 1))
            except OSError:
                s.close()
                nxt.close()
                continue
            held += [s, nxt]
            hosts.append(port)
    finally:
        for s in held:
            s.close()
    return [p for pair in zip(controls, hosts, strict=True) for p in pair]


def call(port: int, method: str, params: dict | None = None, timeout: float = 15.0) -> dict:
    request = urllib.request.Request(
        f"http://127.0.0.1:{port}/v1/{method}",
        data=json.dumps(params or {}).encode(),
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(request, timeout=timeout) as response:
            return dict(json.loads(response.read()))
    except urllib.error.HTTPError as refused:
        # a refusal is an answer, with its reason in the body
        return dict(json.loads(refused.read() or b"{}"))


def incompressible(n: int, salt: int) -> bytes:
    """Bytes the station's deflate cannot shrink, so a message takes the bursts its size says."""
    out = bytearray()
    x = 0x9E3779B97F4A7C15 ^ salt
    while len(out) < n:
        x ^= (x << 13) & 0xFFFFFFFFFFFFFFFF
        x ^= x >> 7
        x ^= (x << 17) & 0xFFFFFFFFFFFFFFFF
        out += x.to_bytes(8, "little")
    return bytes(out[:n])


STATION_TOML = """\
schema_version = {schema}
callsign = "{callsign}"

[audio]
sample_rate = 48000
tx_level = {tx_level}

[ptt]
kind = "{ptt}"

[radio]
bandwidth = {bandwidth}
wait_for_clear = {wait_for_clear}
answer_gap_ms = {answer_gap_ms}{turnaround}{call_tries}
max_mode = {max_mode}
cw_id = {cw_id}{cw_id_interval}{identify_by}

[host]
enabled = {host}
bind = "127.0.0.1:{host_port}"
trace = true{host_scans}

[control]
enabled = true
bind = "127.0.0.1:{control}"

[update]
check = false

[record]
auto = true
dir = "{record}"
# never the project's upload folder from a bench (debug mode, ADR-0050)
send_to_project = false
{operator}"""


IDENTIFY_BY: str | None = None
"""``--identify-by``: every station of a build that reads it identifies this way (ADR-0127),
unless its scenario says otherwise."""


@functools.cache
def schema_of(daemon: Path) -> int:
    """The configuration schema a daemon reads, from its own example file: a build from before
    a key cannot read a file that has it, and the A/B runs older builds beside this one."""
    try:
        example = subprocess.run(
            [str(daemon), "--example-config"], capture_output=True, text=True, timeout=30
        ).stdout
    except OSError:
        return 11
    found = re.search(r"^schema_version = (\d+)", example, re.MULTILINE)
    return int(found.group(1)) if found else 11


@dataclass
class Station:
    who: str
    callsign: str
    control: int
    process: subprocess.Popen[bytes]
    log: Path
    host_port: int = 0
    schema: int = 0
    """The configuration schema its build reads: 13 and up place the Morse identifier last
    (ADR-0075), which the account of the air is held to."""
    identifies: bool | None = None
    """Whether it sends a closing identifier, by its own rule (``status.identifier``), read at
    the end of the run; ``None`` for a build that does not say."""

    def status(self) -> dict:
        return dict(call(self.control, "status")["result"])

    def counter(self, name: str) -> int:
        return int(self.status().get("counters", {}).get(name, 0))

    def resources(self) -> tuple[float, int, int] | None:
        """Resident memory (MB), open files and threads, from ``/proc`` (Linux only): what a
        gateway running for days would run out of."""
        proc = Path(f"/proc/{self.process.pid}")
        try:
            status = (proc / "status").read_text(encoding="utf-8")
            fds = len(os.listdir(proc / "fd"))
        except OSError:
            return None
        fields = dict(line.split(":", 1) for line in status.splitlines() if ":" in line)
        try:
            rss_mb = int(fields["VmRSS"].split()[0]) / 1024
            threads = int(fields["Threads"])
        except (KeyError, ValueError):
            return None
        return round(rss_mb, 1), fds, threads


@dataclass
class Run:
    scenario: dict
    dir: Path
    progress: Path
    channel: subprocess.Popen[bytes] | None = None
    stations: dict[str, Station] = field(default_factory=dict)
    notes: list[str] = field(default_factory=list)
    delivered_ok: bool = True
    connected: bool = False
    test: dict | None = None
    probe: str | None = None
    transfers: list[str] = field(default_factory=list)
    final_states: list[str] = field(default_factory=list)
    exited: list[str] = field(default_factory=list)
    hosts: dict[str, Host] = field(default_factory=dict)
    # a program's connection to a station that scans, held for the scan's life (ADR-0129)
    scanners: dict[str, object] = field(default_factory=dict)
    scan_s: float | None = None
    outage_until: float = 0.0
    resources: dict[str, list[tuple[float, int, int]]] = field(default_factory=dict)
    air_read: float = 0.0
    # what went wrong with the run itself, judged a failure whatever the scenario expects: the
    # air standing still, or the runner's own error
    faults: list[str] = field(default_factory=list)
    stalled_at: float | None = None
    # the last `host-send`'s bytes, and how much each program had been handed at a `host-abort`
    last_sent: bytes = b""
    received_mark: dict[str, int] = field(default_factory=dict)
    pin: int | None = None
    """A rung every station's own data is pinned at (``--pin``; a station's ``pin_rung`` in the
    scenario overrides it): the rate controller's review runs each scenario at each fixed rung,
    and the best in hindsight is what a controller's choices are judged against."""

    def sample(self) -> None:
        """Note each daemon's memory, files and threads (after each round of a script)."""
        for who, st in self.stations.items():
            got = st.resources()
            if got is not None:
                self.resources.setdefault(who, []).append(got)

    def command(self, line: str) -> None:
        """Tell the channel server something, at the air time it next reads (each second)."""
        with (self.dir / "channel.cmd").open("a", encoding="utf-8") as f:
            f.write(line + "\n")

    def air_s(self) -> float:
        """The air time the channel server has reached, to a tenth of a second (its
        ``PROGRESS_EVERY``). It only moves on: a read that finds the file empty or half written
        (a prefix of the digits, never more than the last reading) keeps the last good one. A
        read of 0.0 at the start of a wait had counted its budget from zero, and a step at 150 s
        of air timed out at once."""
        with contextlib.suppress(OSError, ValueError):
            self.air_read = max(self.air_read, float(self.progress.read_text(encoding="utf-8")))
        return self.air_read

    def note_call(self, who: str, began: float, ended: float | None = None) -> None:
        """How long a call took, from its ``CONNECT`` to its session up, in ``transfers``
        (``call a 12 s``, or ``call a lost``): what a call's own timing changes
        (``docs/research/calling/``)."""
        if not self.connected:
            self.transfers.append(f"call {who} lost")
            return
        end = self.air_s() if ended is None else ended
        self.transfers.append(f"call {who} {max(end - began, 0.0):.1f} s")

    def wait(self, what: str, done: object, air_s: float, *, note: bool = True) -> bool:
        """Poll ``done()`` until it holds or ``air_s`` more seconds of air have passed; a
        wait that runs out is noted unless ``note`` is false (a plain pause). Air that stands
        still for a minute is a fault of the run, said once: every wait after it fails at once."""
        if self.stalled_at is not None:
            return False
        until = self.air_s() + air_s
        stalled_since = time.monotonic()
        last = self.air_s()
        while True:
            try:
                if done():  # type: ignore[operator]
                    return True
            except (OSError, ValueError, KeyError):
                pass
            now = self.air_s()
            if now >= until:
                if note:
                    self.notes.append(f"{what}: not within {air_s:.0f} s of air")
                return False
            if now > last:
                last, stalled_since = now, time.monotonic()
            elif time.monotonic() - stalled_since > STALL_S:
                self.stalled_at = now
                self.faults.append(f"the air stopped at {now:.0f} s ({what})")
                return False
            if self.channel and self.channel.poll() is not None:
                self.notes.append(f"{what}: the channel ended at {now:.0f} s")
                return False
            time.sleep(POLL_S)


HOST_PORT_WAIT_S = 30.0
"""How long a host program waits for a station's host port to open: a daemon on a loaded machine
takes seconds to start its host interface, and a refused connection ended the whole run."""


def _connect(port: int) -> socket.socket:
    deadline = time.monotonic() + HOST_PORT_WAIT_S
    while True:
        try:
            return socket.create_connection(("127.0.0.1", port), timeout=10)
        except ConnectionRefusedError:
            if time.monotonic() >= deadline:
                raise
            time.sleep(0.2)


class Host:
    """A host program on a station's VARA-compatible ports, as the programs on the bench were
    seen to speak them (``host-interfaces.md`` §7): the command port's lines and the data
    port's bytes, read on threads of their own, and — for ``trimode`` — RMS Trimode's
    scanning, ``LISTEN`` off for half a second in every three and a half of air, which is
    what ADR-0051 was found by. A ``CONNECTED`` it is told while deaf is a fault, as Trimode
    ignores one. Told ``PENDING``, it holds its scan for the call as Trimode does ("Holding
    scanner for 120 seconds"): it finishes the deaf step it is in without saying ``LISTEN ON``
    and sends no ``LISTEN`` until ``CONNECTED`` or ``CANCELPENDING`` (KK4ODA-1, 2026-11-06,
    ADR-0100); a ``PENDING`` left without either for 20 s is a fault. A ``PENDING`` that lands in
    the last quarter of its window still meets the ``LISTEN OFF`` its scan had decided, as the
    gateway's crossed it that night; it then holds with ``LISTEN`` off, ignores a ``PENDING``, and
    a ``CONNECTED`` is a fault ("Ignoring CONNECTED while LISTEN=FALSE", the Trimode bench,
    2026-11-19), until ``CANCELPENDING`` restarts its scan, ``LISTEN ON`` 1.5 s later
    (ADR-0100 §4). Any program told ``CONNECTED`` for a call it heard the
    ``PENDING`` of, with no ``PTT ON`` between them, is a fault: Trimode judges a link hung when it
    hears ``CONNECTED`` with no PTT for minutes, and the acceptance's keying had never been told
    (KK4ODA-1, 2026-11-07, ADR-0103). ``varac`` opens as VarAC 15.0.18 did on the bench (``CHAT ON``, its
    ``-T`` alias in ``MYCALL``, never ``CWID``) and pings with ``host-ping``. ``pat`` opens as Pat's
    VARA driver does (Pat-Vara 1.2.0, ``vara/vara.go``: ``LISTEN OFF`` unless it is the station
    called), says the call's bandwidth and ``WINLINK SESSION`` before each ``CONNECT``, and waits on
    the modem's count as Pat does (:data:`PAT_BUFFER_TIMEOUT_S`): connected with bytes the modem
    holds and no ``BUFFER`` line for a minute of wall clock is a fault, and it hangs up as Pat
    does then. A ``CONNECTED`` without both callsigns is a fault too: Pat panics on one.

    ``varac`` with ``dials=`` scans as VarAC's Frequency Scanner (15.0.18) may: a ``dwell`` on each
    channel, moving the radio over its own CAT. VarAC's notes say what a plan holds (a stay per
    frequency, hours, a beacon, a tune) and not what it tells the modem or what stops it, so both
    are options until the bench says: ``moves=silent`` moves the radio and tells the modem nothing,
    ``moves=listen`` turns ``LISTEN`` off for the half second it moves, as Trimode does;
    ``holds=none`` stays only while connected, ``holds=pending`` also from a ``PENDING`` to its
    ``CONNECTED`` or ``CANCELPENDING``, ``holds=busy`` also while the modem says ``BUSY ON``. A
    hold over, it stays a whole dwell more, or ``after_hold=S`` seconds: VarAC 15.0.18 moved 1.2 s
    after a ``CANCELPENDING`` (R2, R3) and 1.3 s after a ``DISCONNECTED`` (R4) whose stay had run
    out while it was held. ``busy_hold=S`` is VarAC 15.0.18's own busy rule, as the bench found it
    (``docs/research/varac-scanner/01-results.md``, R1): each ``BUSY ON`` lengthens the stay it
    falls in by S seconds, once, and the scan goes on while the channel stays busy. VarAC 15.0.18
    is ``moves=silent holds=pending busy_hold=10 after_hold=1.2``, its stays 6.1 s at its 5 s
    setting and 11.2 s at 10 s (the harness takes 31.1 s for 30 s); it retunes while the modem keys outside a
    ``PENDING`` or a session (R5), as the stand-in does."""

    def __init__(
        self,
        run: Run,
        station: Station,
        kind: str,
        mycall: str = "",
        dials: tuple[int, ...] = (),
        dwell_s: float = 3.0,
        moves: str = "listen",
        holds: str = "pending",
        busy_hold_s: float = 0.0,
        after_hold_s: float | None = None,
        greet: int = 0,
    ) -> None:
        self.run, self.station, self.kind = run, station, kind
        # a gateway's welcome (`greet=N`): N bytes written the moment the program is told
        # CONNECTED, as Trimode wrote its 222-byte welcome 0.18 s after it on 2026-12-01
        # (report 23); when it went, on the air clock
        self.greet, self.greeted_at = greet, None
        # how a VarAC scanner (`varac dials=…`) tells the modem of a move, and what holds it
        self.moves, self.holds = moves, holds
        # the modem's last BUSY line: a VarAC scanner with `holds=busy` stays while it is ON
        self.busy = False
        # VarAC's own busy rule (`busy_hold=`): each BUSY ON lengthens the stay it falls in, once
        self.busy_hold_s = busy_hold_s
        self.busy_detections = 0
        # how long a VarAC scanner stays once a hold is over (`after_hold=`): a whole dwell unset
        self.after_hold_s = after_hold_s
        # Trimode's channels (`dials=`): each deaf step moves the radio to the next, as
        # KK4ODA-1's moved its FTDX10 between 3590.0 and 7101.0 kHz every 4.4 s (2026-11-25),
        # over a CAT link of its own the station cannot read (`move` in the channel server).
        # One dial, or none, is a scan that never moves the radio.
        self.dials, self.dial_index = dials, 0
        self.dwell_s = dwell_s
        # the callsign the program says in MYCALL: the station's own unless the script names
        # another (report 22 §2: Winlink Express as KK4ODA on a station whose own is KK4ODA-1)
        self.mycall = mycall or station.callsign
        self.cmd = _connect(station.host_port)
        self.data = _connect(station.host_port + 1)
        # connected: from now on a read waits as long as the session does (a reader that
        # timed out after 10 s quit, and a slow path's reply was never counted)
        self.cmd.settimeout(None)
        self.data.settimeout(None)
        self.lines: list[str] = []
        # every line both ways and every data write and read, at its air time, as Trimode's
        # VARA log keeps them ("In:"/"Out:"): written beside the station's files at the end
        self.log: list[tuple[float, str, str]] = []
        self.received = 0
        # what it was handed, in order: `host-exact` compares a span of it with what was sent
        self.data_in = bytearray()
        self.calls_from = 0  # CONNECTEDs heard before a `host-call`
        self.dialled_at = 0.0  # the air time of the program's last CONNECT
        self.connected_at = 0.0  # and of the last CONNECTED it heard
        self.listening = False
        # Trimode's own scan state, which is not always what it last said: deaf for the half
        # second after its LISTEN OFF, listening again after it even while a held scan keeps it
        # from saying LISTEN ON
        self.deaf = False
        # holding its scan for a pending call with LISTEN off, its LISTEN OFF having crossed the
        # PENDING: deaf until CANCELPENDING restarts its scan (`restart_at`, air time)
        self.held_deaf = False
        self.restart_at: float | None = None
        self.pending_at: float | None = None
        # when the PENDING arrived on the wall clock, which is the one the adapter judges the end
        # of a window by: it times the program's LISTEN lines on its own clock
        self.pending_wall: float | None = None
        # told PTT ON since the PENDING: the acceptance's keying comes before CONNECTED
        self.keyed_since_pending = False
        # told PTT ON after a PENDING that CANCELPENDING then withdrew: the acceptance of the call
        # the adapter tells again once the program listens (ADR-0100 §4)
        self.keyed_before_cancel = False
        # and when it was last told PTT ON: a program that keys the radio (`ptt = "host"`) may
        # hear the acceptance's keying just before the PENDING (host-interfaces.md §2.2), and
        # Trimode judges a link hung only after minutes without one
        self.last_ptt_on: float | None = None
        self.keys_radio = run.scenario.get("stations", {}).get(station.who, {}).get("ptt") == "host"
        self.connected = False
        # Pat's own count of the bytes the modem holds — the last BUFFER, and what it wrote since —
        # and when its wait's timer last started, on the wall clock
        self.buffer_count = 0
        self.buffer_wall = time.monotonic()
        self.problems: list[str] = []
        # Winlink Express's quiet time, on the wall clock (`wle`): since it last wrote or was handed
        # data; and the air times of the DISCONNECTs its timer sent
        self.quiet_wall = time.monotonic()
        self.timer_disconnects: list[float] = []
        self.lock = threading.Lock()
        self.closed = False
        threading.Thread(target=self._read_cmd, daemon=True).start()
        threading.Thread(target=self._read_data, daemon=True).start()
        bw = "BW500" if run.scenario.get("bandwidth") == 500 else "BW2300"
        if kind == "trimode":
            opening = [f"MYCALL {self.mycall}", bw, "PUBLIC ON", "CWID ON", "LISTEN ON"]
        elif kind == "varac":
            opening = [
                bw,
                "CHAT ON",
                "LISTEN ON",
                "IGNOREKISSDCD ON",
                "LISTEN CQ",
                "VERSION",
                f"MYCALL {self.mycall} {self.mycall}-T",
                bw,
            ]
        elif kind == "pat":
            opening = [
                "PUBLIC ON",
                "CWID ON",
                "COMPRESSION TEXT",
                f"MYCALL {self.mycall}",
                "LISTEN OFF",
            ]
            if station.who == "b":
                opening.append("LISTEN ON")  # `pat --listen varahf`
        else:  # a Winlink Express client
            opening = [
                "PUBLIC ON",
                "CWID ON",
                "COMPRESSION TEXT",
                bw,
                f"MYCALL {self.mycall}",
                "LISTEN ON",
            ]
        for line in opening:
            self.send(line)
        if kind == "trimode":
            threading.Thread(target=self._scan, daemon=True).start()
        if kind == "varac" and len(self.dials) > 1:
            threading.Thread(target=self._varac_scan, daemon=True).start()
        if kind == "pat":
            threading.Thread(target=self._pat_waits, daemon=True).start()
        if kind == "wle":
            threading.Thread(target=self._wle_timer, daemon=True).start()

    def send(self, line: str) -> None:
        if line.startswith("LISTEN"):
            self.listening = line != "LISTEN OFF"
        self.note("Out:", line)
        self.cmd.sendall((line + "\r").encode())

    def dial(self, called: str) -> None:
        """The program's call: Pat sets the call's bandwidth and the session's kind first
        (``vara/transport.go``); the others just ``CONNECT``."""
        if self.kind == "pat":
            self.send("BW500" if self.run.scenario.get("bandwidth") == 500 else "BW2300")
            self.send("WINLINK SESSION")
        self.dialled_at = self.run.air_s()
        self.send(f"CONNECT {self.mycall} {called}")

    def write(self, payload: bytes) -> None:
        """Bytes on the data port, as a program hands the modem its data."""
        self.note("Data out:", f"{len(payload)} bytes")
        with self.lock:
            self.buffer_count += len(payload)
            self.buffer_wall = time.monotonic()
            self.quiet_wall = time.monotonic()
        self.data.sendall(payload)

    def note(self, what: str, line: str) -> None:
        with self.lock:
            self.log.append((self.run.air_s(), what, line))

    def save_log(self, path: Path) -> None:
        with self.lock:
            rows = [f"{t:9.2f} {what} {line}" for t, what, line in self.log]
        path.write_text("\n".join(rows) + "\n", encoding="utf-8")

    def _read_cmd(self) -> None:
        buffer = b""
        while not self.closed:
            try:
                chunk = self.cmd.recv(4096)
            except OSError:
                return
            if not chunk:
                return
            buffer += chunk
            while b"\r" in buffer:
                raw, buffer = buffer.split(b"\r", 1)
                line = raw.decode(errors="replace").strip()
                self.note("In:", line)
                with self.lock:
                    self.lines.append(line)
                if line == "PENDING":
                    if self.held_deaf and self.kind == "trimode":
                        pass  # "Ignore PENDING notification while LISTEN=OFF"
                    elif self.pending_at is None:
                        self.pending_at = self.run.air_s()
                        self.pending_wall = time.monotonic()
                        # A call told again after CANCELPENDING keyed its acceptance under the
                        # PENDING withdrawn, and the adapter tells that keying once: it counts
                        # here, whether the key is still up or not (18 false faults on the
                        # weekly's gateway day of 2026-12-06, 4 in the nightly's soak since 12-01).
                        self.keyed_since_pending = self.keyed_before_cancel
                        self.keyed_before_cancel = False
                elif line == "PTT ON":
                    self.keyed_since_pending = True
                    self.last_ptt_on = self.run.air_s()
                elif line == "CANCELPENDING":
                    withdrawn = self.pending_at is not None
                    self.keyed_before_cancel = withdrawn and self.keyed_since_pending
                    self.pending_at = None
                    self.pending_wall = None
                    if self.held_deaf:
                        # "Pending Vara connection cancelled. Restarting scanner"
                        self.restart_at = self.run.air_s() + 1.5
                elif line in ("BUSY ON", "BUSY OFF"):
                    if line == "BUSY ON" and not self.busy:
                        self.busy_detections += 1
                    self.busy = line == "BUSY ON"
                elif line.startswith("BUFFER"):
                    with self.lock, contextlib.suppress(ValueError):
                        self.buffer_count = int(line.split()[1])
                        self.buffer_wall = time.monotonic()
                elif line.startswith("CONNECTED"):
                    with self.lock:
                        self.quiet_wall = time.monotonic()
                    if self.greet and self.greeted_at is None:
                        self.greeted_at = self.run.air_s()
                        self.write(incompressible(self.greet, salt=self.greet))
                    if self.kind == "pat" and len(line.split()) < 3:
                        self.problems.append(
                            f"{self.station.who}: {line!r} at {self.run.air_s():.1f} s, which Pat "
                            "panics on (two callsigns expected)"
                        )
                    with self.lock:
                        self.buffer_count = 0
                        self.buffer_wall = time.monotonic()
                    if self.deaf and self.kind == "trimode":
                        self.problems.append(
                            f"{self.station.who}: CONNECTED while deaf at {self.run.air_s():.1f} s"
                        )
                    elif self.held_deaf and self.kind == "trimode":
                        self.problems.append(
                            f"{self.station.who}: CONNECTED at {self.run.air_s():.1f} s while it "
                            "held its scan with LISTEN off"
                        )
                    keyed_lately = (
                        self.keys_radio
                        and self.last_ptt_on is not None
                        and self.run.air_s() - self.last_ptt_on <= 10.0
                    )
                    if (
                        self.pending_at is not None
                        and not self.keyed_since_pending
                        and not keyed_lately
                    ):
                        self.problems.append(
                            f"{self.station.who}: CONNECTED at {self.run.air_s():.1f} s with no "
                            "PTT ON since the PENDING"
                        )
                    self.pending_at = None
                    self.pending_wall = None
                    self.connected = True
                    self.connected_at = self.run.air_s()
                elif line.startswith("DISCONNECTED"):
                    self.connected = False
                    self._check_identified()

    def _check_identified(self) -> None:
        """ADR-0075: a host hears ``DISCONNECTED`` once its station's closing identifier has
        gone out — told sooner, VarAC changes frequency and Trimode scans over the Morse."""
        if self.station.schema < 13:
            return
        with contextlib.suppress(OSError, KeyError, ValueError):
            if (self.station.status().get("identifier") or {}).get("pending"):
                self.problems.append(
                    f"{self.station.who}: DISCONNECTED at {self.run.air_s():.1f} s, before its "
                    "closing identifier"
                )

    def _read_data(self) -> None:
        while not self.closed:
            try:
                chunk = self.data.recv(65536)
            except OSError:
                return
            if not chunk:
                return
            self.note("Data in:", f"{len(chunk)} bytes")
            self.received += len(chunk)
            self.data_in += chunk
            with self.lock:
                self.quiet_wall = time.monotonic()

    def _wle_timer(self) -> None:
        """Winlink Express's P2P inactivity timer (:data:`WLE_TIMER_S`): connected, and quiet that
        long since its last write or the last data it was handed, it sends ``DISCONNECT``, and
        again every :data:`WLE_TIMER_S` while it waits for ``DISCONNECTED``."""
        while not self.closed:
            time.sleep(0.25)
            with self.lock:
                due = self.connected and time.monotonic() - self.quiet_wall >= WLE_TIMER_S
                if due:
                    self.quiet_wall = time.monotonic()
            if due:
                self.timer_disconnects.append(self.run.air_s())
                self.note("Timer:", "P2P session inactivity timeout. Disconnecting.")
                self.send("DISCONNECT")

    def _pat_waits(self) -> None:
        """Pat's wait on the count: connected, with bytes the modem holds, a minute of wall clock
        without a ``BUFFER`` line ends its session ("write: buffer timeout"), once."""
        while not self.closed:
            time.sleep(0.25)
            with self.lock:
                waiting = self.connected and self.buffer_count > 0
                quiet = time.monotonic() - self.buffer_wall
                count = self.buffer_count
            if waiting and quiet > PAT_BUFFER_TIMEOUT_S:
                self.problems.append(
                    f"{self.station.who}: Pat's buffer timeout at {self.run.air_s():.1f} s — "
                    f"{count} bytes held and no BUFFER for {quiet:.0f} s of wall clock"
                )
                with self.lock:
                    self.buffer_count = 0
                self.send("DISCONNECT")

    def _holding(self) -> bool:
        """Trimode holds its scan for a pending call: up to 120 s, a fault after 20."""
        if self.pending_at is None:
            return False
        held = self.run.air_s() - self.pending_at
        if held > 20.0 and not any("PENDING" in p for p in self.problems):
            self.problems.append(
                f"{self.station.who}: PENDING at {self.pending_at:.1f} s and no CONNECTED "
                "or CANCELPENDING in 20 s"
            )
        if held > 120.0:
            self.pending_at = None
            self.pending_wall = None
            return False
        return True

    def _scan(self) -> None:
        """Trimode's scan: dwell 3 s, deaf 0.5 s, in air time; it stops while connected and
        holds — no LISTEN said — while a call is pending. Its first dwell, up to a whole cycle,
        is drawn from the scenario's seed: a script places its first call a fixed time after the
        program attaches, and with the scan always starting the same way that call's first try
        was decoded at the same point of the scan on every draw (inside a deaf window on all of
        them while the air clock moved in whole seconds, inside a listening one after). Drawn,
        it meets the scan where a real client's would, deaf on one draw in seven."""
        seed = f"{self.run.scenario.get('seed', 1)}:{self.station.who}:scan"
        dwell = random.Random(seed).uniform(0.0, self.dwell_s + 0.5)
        while not self.closed:
            began = self.run.air_s()
            began_wall = time.monotonic()
            while not self.closed and self.run.air_s() < began + dwell:
                if self.restart_at is not None and self.run.air_s() >= self.restart_at:
                    # its scan restarted after CANCELPENDING: listening, a fresh window
                    self.restart_at = None
                    self.held_deaf = False
                    self.send("LISTEN ON")
                    began, began_wall = self.run.air_s(), time.monotonic()
                time.sleep(POLL_S)
            dwell = self.dwell_s
            # the step was decided before a PENDING that came in the window's last quarter
            pending_wall = self.pending_wall
            ended_wall = time.monotonic()
            crossed = (
                self.pending_at is not None
                and pending_wall is not None
                and pending_wall >= began_wall + 0.75 * (ended_wall - began_wall)
            )
            if self.closed or self.connected or (self._holding() and not crossed):
                continue
            self.send("LISTEN OFF")
            self.deaf = True
            if len(self.dials) > 1:
                # the deaf step retunes the radio; taken pessimistically, a LISTEN OFF that
                # crossed a PENDING moves it too
                self.dial_index = (self.dial_index + 1) % len(self.dials)
                dial = self.dials[self.dial_index]
                self.note("Move:", f"radio to {dial} Hz")
                self.run.command(f"move {self.station.who} {dial}")
            began = self.run.air_s()
            while not self.closed and self.run.air_s() < began + 0.5:
                time.sleep(POLL_S)
            self.deaf = False
            if not self.closed and not self._holding():
                self.send("LISTEN ON")
            elif crossed:
                # held for the call with its LISTEN off: deaf until CANCELPENDING
                self.held_deaf = True

    def _varac_held(self) -> bool:
        """What keeps a VarAC scanner on its channel (``holds=``): a session always, and a
        ``PENDING`` or ``BUSY ON`` when asked."""
        if self.connected:
            return True
        if self.holds == "pending":
            return self._holding()
        if self.holds == "busy":
            return self.busy
        return False

    def _varac_scan(self) -> None:
        """VarAC's Frequency Scanner as the options say (the class's note): a dwell on each
        channel in air time, its first drawn from the seed, then a move; held, it stays, and
        stays a whole dwell more once the hold is over."""
        seed = f"{self.run.scenario.get('seed', 1)}:{self.station.who}:varac-scan"
        stay = random.Random(seed).uniform(0.0, self.dwell_s)
        while not self.closed:
            began = self.run.air_s()
            seen = self.busy_detections
            while not self.closed and self.run.air_s() < began + stay:
                if self.busy_hold_s and self.busy_detections > seen:
                    # "Extending hold time by 10 as the frequency was busy"
                    seen = self.busy_detections
                    stay += self.busy_hold_s
                    self.note("Scan:", f"busy: the stay {self.busy_hold_s:g} s longer")
                time.sleep(POLL_S)
            stay = self.dwell_s
            if self.closed:
                return
            if self._varac_held():
                while not self.closed and self._varac_held():
                    time.sleep(POLL_S)
                if self.after_hold_s is not None:
                    stay = self.after_hold_s
                continue
            self.dial_index = (self.dial_index + 1) % len(self.dials)
            dial = self.dials[self.dial_index]
            if self.moves == "listen":
                self.send("LISTEN OFF")
                self.deaf = True
            self.note("Move:", f"radio to {dial} Hz")
            self.run.command(f"move {self.station.who} {dial}")
            if self.moves == "listen":
                began = self.run.air_s()
                while not self.closed and self.run.air_s() < began + 0.5:
                    time.sleep(POLL_S)
                self.deaf = False
                if not self.closed:
                    self.send("LISTEN ON")

    def heard(self, prefix: str) -> int:
        with self.lock:
            return sum(1 for line in self.lines if line.startswith(prefix))

    def close(self) -> None:
        self.closed = True
        for sock in (self.cmd, self.data):
            with contextlib.suppress(OSError):
                sock.close()


def start(run: Run, daemon_a: Path, daemon_b: Path) -> None:
    sc = run.scenario
    port_file = run.dir / "channel.port"
    run.channel = subprocess.Popen(
        [
            sys.executable,
            str(ROOT / "tools" / "channel_server.py"),
            "--scenario",
            str(run.dir / "scenario.toml"),
            "--port-file",
            str(port_file),
            "--report",
            str(run.dir / "channel.json"),
            "--progress-file",
            str(run.progress),
            "--command-file",
            str(run.dir / "channel.cmd"),
        ],
        stdout=(run.dir / "channel.log").open("wb"),
        stderr=subprocess.STDOUT,
    )
    # 30 s: four servers starting at once on a loaded four-core runner have taken over 10
    for _ in range(600):
        if port_file.exists() and port_file.read_text().strip():
            break
        time.sleep(0.05)
    channel = f"127.0.0.1:{port_file.read_text().strip()}"
    stations = sc.get("stations", {})
    names = stations_of(sc)
    ports = reserve_ports(len(names))
    for i, who in enumerate(names):
        # the called station runs --daemon-b; every client, --daemon
        binary = daemon_b if who == "b" else daemon_a
        cfg = stations.get(who, {})
        callsign = cfg.get("callsign", DEFAULT_CALLSIGNS.get(who, f"N4{who.upper()}AA"))
        control, host_port = ports[2 * i], ports[2 * i + 1]
        record = (run.dir / who / "recordings").resolve()
        record.mkdir(parents=True, exist_ok=True)
        config = run.dir / who / "station.toml"
        schema = schema_of(binary)
        # a radio's declared turnaround (schema 12, granted slots): what its operator set
        turnaround = f"\nturnaround_ms = {int(cfg.get('turnaround_ms', 0))}" if schema >= 12 else ""
        # a call's tries (schema 14, link protocol 13: ADR-0126), the operator's setting
        call_tries = f"\ncall_tries = {int(cfg.get('call_tries', 2))}" if schema >= 14 else ""
        # how it identifies (schema 15, ADR-0127): the scenario's, or --identify-by for all
        method = cfg.get("identify_by", IDENTIFY_BY or "morse")
        identify_by = f'\nidentify_by = "{method}"' if schema >= 15 else ""
        # the external program moves the radio between channels as it scans (schema 16,
        # ADR-0138 §6): RMS Trimode with several channels; an older build assumes it does
        host_scans = (
            f"\nscans = {str(bool(cfg.get('host_scans', False))).lower()}" if schema >= 16 else ""
        )
        # the Morse identifier's interval, gone with schema 13 (ADR-0075): an older build reads
        # it, and a scenario may set it for one
        cw_id_interval = (
            f"\ncw_id_interval_s = {float(cfg.get('cw_id_interval_s', 600.0))}"
            if schema < 13
            else ""
        )
        config.write_text(
            STATION_TOML.format(
                schema=min(schema, 16),
                turnaround=turnaround,
                host_scans=host_scans,
                call_tries=call_tries,
                identify_by=identify_by,
                cw_id_interval=cw_id_interval,
                callsign=callsign,
                tx_level=cfg.get("tx_level", 0.25),
                bandwidth=cfg.get("bandwidth", sc.get("bandwidth", 2300)),
                wait_for_clear=str(cfg.get("wait_for_clear", True)).lower(),
                answer_gap_ms=int(cfg.get("answer_gap_ms", 0)),
                max_mode=int(
                    cfg.get(
                        "max_mode", 14 if cfg.get("bandwidth", sc.get("bandwidth")) == 500 else 19
                    )
                ),
                control=control,
                record=record.as_posix(),
                cw_id=str(cfg.get("cw_id", False)).lower(),
                host=str(bool(cfg.get("host", False))).lower(),
                host_port=host_port,
                # `ptt = "host"`: the host program keys the radio (ADR-0025), as KK4ODA-1's RMS
                # Trimode does; the channel's rig keys all the same, and the station is judged
                # as a host-keyed one (no rules check, no answer with no program attached)
                ptt=cfg.get("ptt", "none"),
                # the station's grid square, which its beacons carry (ADR-0142)
                operator=f'\n[operator]\ngrid = "{cfg["grid"]}"\n' if cfg.get("grid") else "",
            ),
            encoding="utf-8",
        )
        log = run.dir / who / "aetherd.out"
        process = subprocess.Popen(
            [str(binary), "--config", str(config), "--channel", channel],
            stdout=log.open("wb"),
            stderr=subprocess.STDOUT,
        )
        run.stations[who] = Station(who, callsign, control, process, log, host_port, schema)
    for st in run.stations.values():
        for _ in range(200):
            try:
                st.status()
                break
            except OSError:
                time.sleep(0.1)
    # a fixed rung for the oracle: the station's own, or the run's
    for who, st in run.stations.items():
        pin = stations.get(who, {}).get("pin_rung", run.pin)
        if pin is None:
            continue
        answer = call(st.control, "rate.pin", {"rung": int(pin)})
        if not answer.get("ok"):
            run.faults.append(f"harness: {who}: rate.pin {pin} refused: {answer}")


def stations_of(scenario: dict) -> list[str]:
    """``a``, ``b``, then any more stations the scenario names — the channel server's order."""
    named = scenario.get("stations", {})
    return ["a", "b", *sorted(k for k in named if k not in ("a", "b") and len(k) == 1)]


DEFAULT_CALLSIGNS = {"a": "W4ODA", "b": "KK4XYZ", "c": "N4CCC", "d": "N4DDD", "e": "N4EEE"}


def all_idle(run: Run) -> bool:
    """Every station idle, with no closing identifier still to go out (ADR-0075): a master's
    goes after the session has ended, and a run stopped first would cut it off."""

    def settled(status: dict) -> bool:
        return status["state"] == "idle" and not (status.get("identifier") or {}).get("pending")

    return all(settled(st.status()) for st in run.stations.values())


def step(run: Run, text: str) -> bool:
    a, b = run.stations["a"], run.stations["b"]
    word, _, arg = text.partition(" ")
    if word == "wait":
        run.wait("wait", lambda: False, float(arg), note=False)
        return True
    if word == "beacon":
        before = b.counter("beacons_heard")
        call(a.control, "beacon")
        return run.wait("beacon heard", lambda: b.counter("beacons_heard") > before, 60)
    if word == "probe":
        before = a.counter("probe_replies")
        call(a.control, "probe", {"remote": b.callsign})
        answered = run.wait("probe answered", lambda: a.counter("probe_replies") > before, 30)
        run.probe = "answered" if answered else "unanswered"
        return True  # a probe is one frame and no retry: reported, not required
    if word == "scan":
        # `scan b 3590000,7101000,10145000`: station b scans those dials for a program holding
        # a connection to its control API, which the scan belongs to (ADR-0129)
        from control_ws import ControlSocket

        who, _, dials = arg.partition(" ")
        owner = run.scanners.get(who)
        if owner is None:
            owner = ControlSocket(run.stations[who].control)
            run.scanners[who] = owner
            owner.request("hello", {"app": "session_matrix"})
        got = owner.request("scan.start", {"dials": [int(d) for d in dials.split(",")]})
        if not got.get("ok"):
            run.notes.append(f"scan refused: {got.get('error')}")
            return False
        run.scan_s = float(got["result"]["scan_s"])
        return True
    if word == "scan-stop":
        owner = run.scanners.get(arg)
        if owner is not None:
            owner.request("scan.stop")
        return True
    if word == "record":
        # `record b`: station b records from now to the end of the run, idle or not — its
        # sidecar keeps every frame announced and every move of a scan
        call(run.stations[arg].control, "record.start")
        return True
    if word == "knob":
        # `knob b 7074000`: the dial turned at station b's radio
        who, _, hz = arg.partition(" ")
        run.command(f"knob {who} {int(hz)}")
        return True
    if word == "tune":
        # `tune b 7074000`: another program, or the panel, tunes station b's radio
        who, _, hz = arg.partition(" ")
        call(run.stations[who].control, "frequency.set", {"hz": int(hz)})
        return True
    if word == "call":
        # `call c N0NE call_s=200`: station c calls one that is not there and the script goes
        # on: tries another station hears and may not read, on its dial (ADR-0129 §17)
        who, remote, *options = arg.split()
        params = {"remote": remote}
        for option in options:
            key, _, value = option.partition("=")
            if key == "call_s":
                params["call_s"] = float(value)
        call(run.stations[who].control, "connect", params)
        return True
    if word == "connect":
        began = run.air_s()
        params: dict = {"remote": b.callsign}
        # `connect call_s=54`, or `connect call_s=scan`: as long as the station scanned says
        for option in arg.split():
            key, _, value = option.partition("=")
            if key == "call_s":
                params["call_s"] = run.scan_s if value == "scan" else float(value)
        call(a.control, "connect", params)
        run.connected = run.wait(
            "connected",
            lambda: a.status()["state"] == "connected" and b.status()["state"] == "connected",
            float(run.scenario.get("connect_within_s", 180)),
        )
        run.note_call("a", began)
        return run.connected
    if word in ("message", "reply"):
        sender, receiver = (a, b) if word == "message" else (b, a)
        n = int(arg)
        # a program takes a moment to answer what it was handed: `[script] think_s` of air
        # before each message after the first (Winlink Express, 0.17-0.26 s on 2026-11-24;
        # ADR-0135). Unset, it answers the moment the last byte arrived, as before.
        think = float(run.scenario.get("script", {}).get("think_s", 0.0))
        if think > 0 and run.transfers:
            run.wait("think", lambda: False, think, note=False)
        before = receiver.counter("bytes_delivered")
        data = incompressible(n, salt=len(run.notes) + n)
        began = run.air_s()
        call(sender.control, "send", {"data": base64.b64encode(data).decode()})
        ok = run.wait(
            f"{word} {n}",
            lambda: receiver.counter("bytes_delivered") - before >= n,
            float(run.scenario.get("transfer_s", 300)),
        )
        took = max(run.air_s() - began, 0.1)
        run.transfers.append(
            f"{word} {n} B {took:.0f} s {8 * n / took:.0f} bps" if ok else f"{word} {n} B lost"
        )
        run.delivered_ok &= ok
        return ok
    if word == "test":
        params = {"remote": b.callsign}
        params.update(run.scenario.get("test", {}))
        started = call(a.control, "test.start", params)
        if not started.get("ok"):
            run.notes.append(f"test refused: {started}")
            run.test = {"outcome": "refused"}
            return False
        budget = float(params.get("budget_s", 600)) + 120
        run.wait(
            "test",
            lambda: call(a.control, "test.status")["result"]["running"] is False,
            budget,
        )
        run.test = call(a.control, "test.status")["result"].get("results") or {}
        return True
    if word == "host":
        # `host a client` / `host b trimode`: a program attaches to the station's host port;
        # `host b wle KK4ODA` says MYCALL KK4ODA where the station's own callsign is another;
        # `host b trimode dials=3590000,7101000 dwell=3.9` scans two channels, moving the radio
        words = arg.split()
        options = dict(w.split("=", 1) for w in words if "=" in w)
        who, kind, mycall = [*(w for w in words if "=" not in w), "", ""][:3]
        # `host b varac dials=7105000,14105000 dwell=30 moves=silent holds=pending`: VarAC's
        # Frequency Scanner, its unknowns as options (Host's note)
        dials = tuple(int(d) for d in options.get("dials", "").split(",") if d)
        run.hosts[who] = Host(
            run,
            run.stations[who],
            kind or "client",
            mycall,
            dials=dials,
            dwell_s=float(options.get("dwell", 3.0)),
            moves=options.get("moves", "listen"),
            holds=options.get("holds", "pending"),
            busy_hold_s=float(options.get("busy_hold", 0.0)),
            after_hold_s=float(options["after_hold"]) if "after_hold" in options else None,
            greet=int(options.get("greet", 0)),
        )
        run.wait("host attached", lambda: False, 2, note=False)
        return True
    if word == "host-connect":
        # `host-connect [c]`: a client (a unless named) calls the gateway, b
        who = arg or "a"
        ha, hb = run.hosts[who], run.hosts["b"]
        was_a, was_b = ha.heard("CONNECTED"), hb.heard("CONNECTED")
        ha.dial(hb.mycall)
        run.connected = run.wait(
            "host connected",
            lambda: ha.heard("CONNECTED") > was_a and hb.heard("CONNECTED") > was_b,
            float(run.scenario.get("connect_within_s", 180)),
        )
        run.note_call(who, ha.dialled_at)
        return run.connected
    if word == "host-ping":
        # `host-ping [c]`: VarAC's ping — a CONNECT to the other program's `-T` alias, its one
        # 14-byte report back, then the caller's DISCONNECT (host-interfaces.md §7)
        who = arg or "a"
        ha, hb = run.hosts[who], run.hosts["b"]
        was = [h.heard(w) for h in (ha, hb) for w in ("CONNECTED", "DISCONNECTED")]
        before = ha.received
        began = run.air_s()
        ha.send(f"CONNECT {run.stations[who].callsign} {b.callsign}-T")
        run.connected = run.wait(
            "ping connected",
            lambda: ha.heard("CONNECTED") > was[0] and hb.heard("CONNECTED") > was[2],
            float(run.scenario.get("connect_within_s", 180)),
        )
        if not run.connected:
            return False
        hb.write(b"Report: -03 dB")
        ok = run.wait(
            "ping report",
            lambda: ha.received - before >= 14,
            float(run.scenario.get("transfer_s", 300)),
        )
        ha.send("DISCONNECT")
        ended = run.wait(
            "ping disconnected",
            lambda: ha.heard("DISCONNECTED") > was[1] and hb.heard("DISCONNECTED") > was[3],
            120,
        )
        took = max(run.air_s() - began, 0.1)
        run.transfers.append(f"ping {took:.0f} s" if ok and ended else "ping lost")
        run.delivered_ok &= ok
        return ok and ended
    if word == "host-calls":
        # `host-calls N [c]`: the client (a unless named) calls b N times, each at a moment drawn
        # from the seed, 5–40 s after the last call is over, so the calls fall at every point of
        # a scanning program's cycle. Each answered call is a ping's session (the report, then the
        # caller's DISCONNECT); each is told in `transfers` ("calls 7 of 10 answered") and how
        # long the answered ones took (`call a 12.0 s`). A call answered on the wrong channel is
        # the channel server's to count (the dial invariant)
        n_text, _, who = arg.partition(" ")
        who = who or "a"
        ha, hb = run.hosts[who], run.hosts["b"]
        draw = random.Random(f"{run.scenario.get('seed', 1)}:{who}:calls")
        calls_answered = 0
        for _ in range(int(n_text)):
            run.wait("between calls", lambda: False, draw.uniform(5.0, 40.0), note=False)
            was = [h.heard(w) for h in (ha, hb) for w in ("CONNECTED", "DISCONNECTED")]
            ha.dial(hb.mycall)
            run.wait(
                "call over",
                lambda was=was: ha.heard("CONNECTED") > was[0] or ha.heard("DISCONNECTED") > was[1],
                float(run.scenario.get("connect_within_s", 180)),
                note=False,
            )
            if ha.heard("CONNECTED") > was[0]:
                calls_answered += 1
                run.transfers.append(f"call {who} {ha.connected_at - ha.dialled_at:.1f} s")
                run.wait("both up", lambda was=was: hb.heard("CONNECTED") > was[2], 30, note=False)
                hb.write(b"Report: -03 dB")
                run.wait("report", lambda: False, 10, note=False)
                ha.send("DISCONNECT")
            # over on both sides, the gateway's session too, if it took one alone
            run.wait(
                "calls ended",
                lambda was=was: (
                    ha.heard("DISCONNECTED") > was[1]
                    and (hb.heard("CONNECTED") == was[2] or hb.heard("DISCONNECTED") > was[3])
                ),
                240,
            )
        run.transfers.append(f"calls {calls_answered} of {n_text} answered")
        run.connected = calls_answered > 0
        return True
    if word == "host-call":
        # `host-call c`: the client calls the gateway and the script goes on — a call made
        # into a gateway busy with another client's session; `host-wait c` sees it through
        ha = run.hosts[arg]
        ha.calls_from = ha.heard("CONNECTED")
        ha.dial(run.hosts["b"].mycall)
        return True
    if word == "host-wait":
        ha = run.hosts[arg]
        run.connected = run.wait(
            f"{arg} connected",
            lambda: ha.heard("CONNECTED") > ha.calls_from,
            float(run.scenario.get("connect_within_s", 180)),
        )
        run.note_call(arg, ha.dialled_at, ha.connected_at)
        return run.connected
    if word == "host-greeting":
        # `host-greeting`: the gateway's welcome (`host b trimode greet=N`) reaches the client;
        # its time is counted from when the gateway's program was told CONNECTED
        ha, hb = run.hosts["a"], run.hosts["b"]
        ok = run.wait(
            "greeting",
            lambda: ha.received >= hb.greet,
            float(run.scenario.get("transfer_s", 300)),
        )
        took = run.air_s() - (hb.greeted_at if hb.greeted_at is not None else run.air_s())
        run.transfers.append(f"greeting {hb.greet} B {took:.1f} s" if ok else "greeting lost")
        run.delivered_ok &= ok
        return ok
    if word in ("host-send", "host-reply"):
        # `host-send N [c]`: the client (a unless named) to the gateway; host-reply back.
        # `think=S`: the program writes S s after the last step ended, and `split=K gap=S`: in
        # two pieces, the first K bytes and the rest S s later, as Winlink Express wrote its
        # reply 0.24 s after the welcome reached it, in two pieces 66 ms apart (2026-12-01,
        # report 23). Both are wall-clock waits: hold such a scenario to the wall clock
        # (`realtime = true`), where they are air
        words = arg.split()
        options = dict(w.split("=", 1) for w in words if "=" in w)
        size, who = [*(w for w in words if "=" not in w), ""][:2]
        n = int(size)
        tx, rx = (run.hosts[who or "a"], run.hosts["b"])
        if word == "host-reply":
            tx, rx = rx, tx
        before = rx.received
        if "think" in options:
            time.sleep(float(options["think"]))
        began = run.air_s()
        run.last_sent = incompressible(n, salt=n + len(run.transfers))
        first = min(n, int(options.get("split", n)))
        tx.write(run.last_sent[:first])
        if first < n:
            time.sleep(float(options.get("gap", 0.0)))
            tx.write(run.last_sent[first:])
        ok = run.wait(
            f"{word} {n}",
            lambda: rx.received - before >= n,
            float(run.scenario.get("transfer_s", 300)),
        )
        took = max(run.air_s() - began, 0.1)
        run.transfers.append(
            f"{word} {n} B {took:.0f} s {8 * n / took:.0f} bps" if ok else f"{word} {n} B lost"
        )
        run.delivered_ok &= ok
        return ok
    if word == "host-write":
        # `host-write N [c]`: the client (a unless named) writes a message of N bytes and the
        # script goes on, whatever becomes of it: Winlink Express writes a message whole
        size, _, who = arg.partition(" ")
        n = int(size)
        run.hosts[who or "a"].write(incompressible(n, salt=n + len(run.transfers)))
        run.transfers.append(f"host-write {n} B")
        return True
    if word == "host-unanswered":
        # `host-unanswered CALL [S]`: a's program calls CALL, which no program at b holds, and
        # hears DISCONNECTED (the call over, unanswered) within S s; b says why, a mismatch
        # `program`: no external program attached to answer it (report 22 §2)
        call_to, _, within = arg.partition(" ")
        ha = run.hosts["a"]
        was_c, was_d = ha.heard("CONNECTED"), ha.heard("DISCONNECTED")
        ha.dial(call_to)
        over = run.wait(
            f"{call_to} unanswered",
            lambda: ha.heard("DISCONNECTED") > was_d or ha.heard("CONNECTED") > was_c,
            float(within or 240),
        )
        if not over or ha.heard("CONNECTED") > was_c:
            run.transfers.append(f"call {call_to} answered" if over else f"call {call_to} hung")
            return False
        mismatch = (b.status().get("bandwidth") or {}).get("mismatch") or {}
        said = mismatch.get("what") == "program" and mismatch.get("called") == call_to
        run.transfers.append(
            f"call {call_to} unanswered, b said {mismatch.get('what') or 'nothing'}"
        )
        return said
    if word == "host-abort":
        # `host-abort [a]`: the program aborts its session; both programs hear DISCONNECTED
        # within 120 s, and what b's program was handed from then on is counted afresh
        # (`host-exact`)
        who = arg or "a"
        ha, hb = run.hosts[who], run.hosts["b" if who == "a" else "a"]
        was_a, was_b = ha.heard("DISCONNECTED"), hb.heard("DISCONNECTED")
        ha.send("ABORT")
        ended = run.wait(
            "aborted",
            lambda: ha.heard("DISCONNECTED") > was_a and hb.heard("DISCONNECTED") > was_b,
            120,
        )
        run.received_mark = {h.station.who: len(h.data_in) for h in run.hosts.values()}
        run.transfers.append("aborted" if ended else "abort lost")
        return ended
    if word == "host-exact":
        # `host-exact b`: what b's program was handed since the abort is exactly the last
        # `host-send`'s bytes: nothing of the aborted session's queue came with it (ADR-0052)
        h = run.hosts[arg or "b"]
        got = bytes(h.data_in[run.received_mark.get(h.station.who, 0) :])
        exact = got == run.last_sent
        run.transfers.append(
            "exactly the new message"
            if exact
            else f"{len(got)} B, not the {len(run.last_sent)} sent"
        )
        return exact
    if word == "host-closed":
        # `host-closed [S]`: both programs hear DISCONNECTED within S s (600 unless given)
        ha, hb = run.hosts["a"], run.hosts["b"]
        was_a, was_b = ha.heard("DISCONNECTED"), hb.heard("DISCONNECTED")
        ok = run.wait(
            "both programs told DISCONNECTED",
            lambda: ha.heard("DISCONNECTED") > was_a and hb.heard("DISCONNECTED") > was_b,
            float(arg or 600),
        )
        run.transfers.append(f"closed at {run.air_s():.0f} s" if ok else "not closed")
        return ok
    if word == "host-disconnect":
        ha, hb = run.hosts[arg or "a"], run.hosts["b"]
        was_a, was_b = ha.heard("DISCONNECTED"), hb.heard("DISCONNECTED")
        ha.send("DISCONNECT")
        return run.wait(
            "host disconnected",
            lambda: ha.heard("DISCONNECTED") > was_a and hb.heard("DISCONNECTED") > was_b,
            120,
        )
    if word == "host-hangup":
        # `host-hangup [b]`: a gateway's end of a B2F session as it reads under VARA — after
        # its `FQ` it hangs up once the modem says the last of its data is sent (Trimode's
        # "disconnect on confirmed sent"): the first `BUFFER 0` after its last write, then
        # `DISCONNECT`, and both programs hear `DISCONNECTED`
        who = arg or "b"
        h, other = run.hosts[who], run.hosts["a" if who != "a" else "b"]

        def confirmed() -> bool:
            with h.lock:
                last = max((i for i, row in enumerate(h.log) if row[1] == "Data out:"), default=-1)
                return any(row[1:] == ("In:", "BUFFER 0") for row in h.log[last + 1 :])

        if not run.wait("BUFFER 0 after the last write", confirmed, 120):
            return False
        was_h, was_o = h.heard("DISCONNECTED"), other.heard("DISCONNECTED")
        began = run.air_s()
        h.send("DISCONNECT")
        ended = run.wait(
            "hung up",
            lambda: h.heard("DISCONNECTED") > was_h and other.heard("DISCONNECTED") > was_o,
            120,
        )
        run.transfers.append(f"hang-up {run.air_s() - began:.0f} s" if ended else "hang-up lost")
        return ended
    if word == "send":
        # queued and left to go: what happens to it is for the steps after to see; `send b N`
        # queues it at the called station, `send c N` at station c (a third pair's session)
        who, _, n = arg.rpartition(" ")
        sender = run.stations.get(who, a)
        call(sender.control, "send", {"data": base64.b64encode(incompressible(int(n), 7)).decode()})
        return True
    if word == "message?":
        # a message that may fail — through an outage, say: reported, not judged
        n = int(arg)
        before = b.counter("bytes_delivered")
        call(a.control, "send", {"data": base64.b64encode(incompressible(n, 11)).decode()})
        ok = run.wait(
            text,
            lambda: b.counter("bytes_delivered") - before >= n,
            float(run.scenario.get("transfer_s", 300)),
            note=False,
        )
        run.transfers.append(f"{text} {'arrived' if ok else 'lost (allowed)'}")
        return True
    if word == "outage":
        # the channel reads its commands once a second of air: the outage ends a second late
        run.outage_until = run.air_s() + float(arg) + 1.0
        run.command(f"outage {arg}")
        return True
    if word == "stall":
        # one station's loop stops for S s of air (``stall b 4``): a slow or busy computer
        run.command(f"stall {arg}")
        return True
    if word == "at":
        # until this second of air: a script lined up with a signal's fixed ``windows``
        until = float(arg)
        run.wait(f"air at {arg} s", lambda: run.air_s() >= until, max(until - run.air_s(), 0) + 5)
        return True
    if word in ("clear", "busy"):
        # ``clear a 4``: a's busy detector reads clear, and stays clear 2 s of air, within 4 s of
        # air (ADR-0078: the floor after an AGC let go); ``busy a 2``: it reads busy within 2 s
        who, _, within = arg.partition(" ")
        st = run.stations[who]
        began = run.air_s()
        want = word == "busy"
        since: list[float] = []

        def settled() -> bool:
            now = run.air_s()
            if bool(st.status().get("channel_busy")) != want:
                since.clear()
                return False
            if not since:
                since.append(now)
            return want or now - since[0] >= 2.0

        ok = run.wait(f"{word} {who}", settled, float(within) + (0.0 if want else 2.0))
        took = (since[0] if since else run.air_s()) - began
        run.transfers.append(f"{word} {who} {took:.1f} s" if ok else f"{word} {who} not seen")
        return ok
    if word == "wait_clear":
        # until the outage is over: a call made in it is heard by nobody
        until = run.outage_until
        run.wait("outage over", lambda: run.air_s() >= until, max(until - run.air_s(), 0) + 5)
        return True
    if word == "wait_idle":
        # both stations back to idle by themselves — the link timeout, after an outage
        return run.wait("back to idle", lambda: all_idle(run), float(arg))
    if word == "until":
        # ``until b connected 60``: until that station's state is that, within S s of air — a
        # call answered, to stop the caller while the acceptance is on the air (report 24 §4);
        # the time it took is in `transfers` (a step's entry there seeds later messages' bytes,
        # so the older steps add none)
        who, state, within = arg.split()
        st = run.stations[who]
        began = run.air_s()
        ok = run.wait(f"{who} {state}", lambda: st.status()["state"] == state, float(within))
        took = run.air_s() - began
        run.transfers.append(
            f"until {who} {state} {took:.1f} s" if ok else f"until {who} {state} not seen"
        )
        return ok
    if word == "abort":
        # ``abort b``: the called station drops the session; it answers the caller's next
        # header with a DISC, and the caller closes the session (ADR-0052, ADR-0075)
        call((b if arg == "b" else a).control, "abort")
        if arg == "a":
            # the caller alone: in an outage the other station never hears it go, and stays in
            # the session until its link timeout or the caller's next call
            return run.wait("aborted", lambda: a.status()["state"] == "idle", 120)
        return run.wait("aborted", lambda: all_idle(run), 120)
    if word == "disconnect":
        leaving = {"": (a,), "a": (a,), "b": (b,), "both": (a, b)}[arg]
        for st in leaving:
            call(st.control, "disconnect")
        return run.wait("disconnected", lambda: all_idle(run), 120)
    raise SystemExit(f"unknown step {text!r}")


def session_ends(run: Run) -> list[str]:
    """How each station's last session ended, from its history — asked while it runs."""
    ends = []
    for st in run.stations.values():
        try:
            sessions = call(st.control, "sessions.list")["result"].get("sessions", [])
            ends.append(sessions[0]["end"] if sessions else "none")
        except (OSError, KeyError, IndexError, ValueError):
            ends.append("unknown")
    return ends


def identifier_faults(run: Run, report: dict, *, last: bool) -> list[str]:
    """ADR-0075 on the account of the air, for each station of a build that places the Morse
    identifier last (schema 13 and up): an identifier goes only alone or behind a DISC_ACK —
    never inside a session, on a beacon or a datagram — and nothing of a session is keyed after
    the identifier that closed it (a DISC_ACK said again carries it again). With ``last`` (the
    scenario's ``[expect] identifiers_last``): every session a station that identifies was in
    ends with its identifier, and one that does not identify sends none."""
    faults = []
    accounts = report.get("stations", {})
    for who, st in run.stations.items():
        if st.schema < 13:
            continue
        sent = sorted(accounts.get(who, {}).get("transmissions", []), key=lambda t: t["air_s"])
        # each session's own transmissions — its frames, and the identifier that closes it —
        # by the session number the station's account gives them, the last one standing
        lasts: dict[int, dict] = {}
        identified: set[int] = set()
        took_part: set[int] = set()
        for tx in sent:
            frames = tx.get("frames") or []
            kind = frames[0].get("kind", "?") if frames else "id"
            # the identifier in the data signal (ADR-0127): its frames are judged as the Morse
            # identifier is — alone, or behind a DISC_ACK, the last of the transmission
            idents = [f for f in frames if f.get("kind") == "Ident"]
            if kind == "Ident":
                kind = "id"
            if idents and any(
                f.get("kind") != "Ident" for f in frames[len(frames) - len(idents) :]
            ):
                faults.append(f"{who}: identification frames not last at {tx['air_s']:.1f} s")
            if idents and not tx.get("cw_id"):
                faults.append(f"{who}: identification frames uncounted at {tx['air_s']:.1f} s")
            session = int(tx.get("session", 0))
            if tx.get("role") in ("Master", "Slave"):
                took_part.add(session)
            if tx.get("cw_id"):
                if kind not in ("id", "DiscAck"):
                    faults.append(f"{who}: an identifier on {kind} at {tx['air_s']:.1f} s")
                identified.add(session)
                lasts[session] = tx
            elif kind in SESSION_FRAMES:
                lasts[session] = tx
        for session in sorted(identified):
            tx = lasts[session]
            if not tx.get("cw_id"):
                kind = (tx.get("frames") or [{}])[0].get("kind", "?")
                faults.append(
                    f"{who}: {kind} of session {session} at {tx['air_s']:.1f} s, after its "
                    "identifier"
                )
        if not last or st.identifies is None:
            continue
        if st.identifies:
            for session in sorted(took_part - identified):
                faults.append(f"{who}: session {session} did not end with its identifier")
        elif identified:
            faults.append(f"{who}: an identifier from a station that sends none")
    return faults


SESSION_FRAMES = frozenset({"Header", "Answer", "Disc", "DiscAck", "Data"})
"""The frames a session's own transmissions carry: what may not follow its closing identifier."""


def judge(run: Run, ends: list[str]) -> dict:
    sc = run.scenario
    expect = sc.get("expect", {})
    report = {}
    with contextlib.suppress(OSError, ValueError):
        report = json.loads((run.dir / "channel.json").read_text(encoding="utf-8"))
    collisions = len(report.get("collisions", []))
    # always judged, whatever the scenario expects: what must never happen
    invariants = list(run.exited) + run.faults
    for st in run.stations.values():
        with contextlib.suppress(OSError):
            if "panicked" in st.log.read_text(encoding="utf-8", errors="replace"):
                invariants.append(f"{st.who} panicked")
    for name, keyed in report.get("stations", {}).items():
        longest = max((iv[1] - iv[0] for iv in keyed.get("keyed", [])), default=0.0)
        if longest > STUCK_KEY_S:
            invariants.append(f"{name} keyed {longest:.0f} s at once")
    for host in run.hosts.values():
        invariants += host.problems
    invariants += identifier_faults(run, report, last=bool(expect.get("identifiers_last")))
    # an acceptance keyed on a dial other than its call's, or after a move since (ADR-0129 S1)
    invariants += [f"dial: {fault}" for fault in report.get("dial_faults", [])]
    clean = all("timeout" not in e and e not in ("none", "unknown") for e in ends)
    idle = all(s == "idle" for s in run.final_states)
    # then what this scenario expects of its path, which one unlucky draw can miss
    failures = list(invariants)
    # Winlink Express's timer (report 22 §1): `wle_timer` — one of the programs' timers fired at
    # least once, so the run met what it is about (the receiving program's never does while it is
    # handed data); `wle_held` — no DISCONNECTED reached a program within a minute of any of its
    # timer DISCONNECTs, unless the program's own DISCONNECT (the script's) came before it: a
    # session already closing at its own asking ends that way; `wle_closes` — one did, within two
    # minutes of its first
    wle = [h for h in run.hosts.values() if h.kind == "wle"]
    if expect.get("wle_timer") and not any(h.timer_disconnects for h in wle):
        failures.append("Winlink Express's timer never fired")
    for host in wle:
        fired = host.timer_disconnects
        with host.lock:
            ended = [t for t, what, line in host.log if what == "In:" and line == "DISCONNECTED"]
            asked = [t for t, what, line in host.log if what == "Out:" and line == "DISCONNECT"]
        own = [d for d in asked if all(abs(d - t) > 0.5 for t in fired)]
        if expect.get("wle_held") and any(
            t <= e <= t + 60.0 and not any(d <= e for d in own) for t in fired for e in ended
        ):
            failures.append(f"{host.station.who}: a timer DISCONNECT ended the session")
        if (
            expect.get("wle_closes")
            and fired
            and not any(fired[0] <= e <= fired[0] + 120.0 for e in ended)
        ):
            failures.append(f"{host.station.who}: the hopeless transfer went on after the timer")
    if expect.get("connected") and not run.connected:
        failures.append("did not connect")
    if expect.get("delivered") and not run.delivered_ok:
        failures.append("a message did not arrive")
    want_test = expect.get("test")
    got_test = (run.test or {}).get("outcome")
    if want_test and got_test != want_test:
        failures.append(f"test {got_test}")
    if expect.get("clean_end") and not clean:
        failures.append(f"ended {'/'.join(ends)}")
    if expect.get("idle") and not idle:
        failures.append(f"left {'/'.join(run.final_states)}")
    if "max_collisions" in expect and collisions > int(expect["max_collisions"]):
        failures.append(f"{collisions} collisions")
    message_bps = ((run.test or {}).get("message") or {}).get("bps")
    if "min_message_bps" in expect and (
        message_bps is None or message_bps < float(expect["min_message_bps"])
    ):
        failures.append(f"message at {message_bps} bit/s")
    # from the first round's end to the last: growth that a long run would turn into a crash
    grew = []
    for who, samples in run.resources.items():
        (rss0, fd0, th0), (rss1, fd1, th1) = samples[0], samples[-1]
        grew.append(f"{who} {rss0:.0f}→{rss1:.0f} MB {fd0}→{fd1} files {th0}→{th1} threads")
        if len(samples) < 2:
            continue
        if "max_rss_growth_mb" in expect and rss1 - rss0 > float(expect["max_rss_growth_mb"]):
            failures.append(f"{who} memory grew {rss1 - rss0:.0f} MB")
        if "max_fd_growth" in expect and fd1 - fd0 > int(expect["max_fd_growth"]):
            failures.append(f"{who} open files grew {fd0}→{fd1}")
        if "max_thread_growth" in expect and th1 - th0 > int(expect["max_thread_growth"]):
            failures.append(f"{who} threads grew {th0}→{th1}")
    test = run.test or {}
    # what each station's receiver lost while it could not hear — keyed in its own silence, held
    # by its VOX, recovering — beyond the radiated overlaps counted apart
    deaf = {
        name: sum(float(v) for k, v in st.get("deaf_hits_s", {}).items() if k != "transmitting")
        for name, st in report.get("stations", {}).items()
    }
    return {
        "scenario": sc.get("name"),
        "pass": not failures,
        "why": "; ".join(failures + run.notes) or "",
        # the judgements that failed, without the notes `why` adds
        "failures": "; ".join(failures),
        # those of them no path excuses (`--fail-on invariants`)
        "invariants": "; ".join(invariants),
        "air_s": round(report.get("seconds", run.air_s()), 1),
        "collisions": collisions,
        "both_keyed_s": report.get("both_keyed_s"),
        # the keyed overlap split (ADR-0069 §5): signal against signal, a VOX hold, keyed
        # silence; and what each radiated overlap was, from the daemons' accounts
        "rf_overlaps": len(report.get("rf_overlaps", [])),
        "radiated_s": (report.get("overlap_s") or {}).get("radiated"),
        "vox_s": (report.get("overlap_s") or {}).get("vox"),
        "guard_s": (report.get("overlap_s") or {}).get("guard"),
        "deaf_s": " ".join(f"{name} {s:.3f}" for name, s in deaf.items()),
        "mechanisms": air_summary(air_account(report)) if report else "",
        "probe": run.probe or "",
        "test": got_test or "",
        "message_bps": (test.get("message") or {}).get("bps"),
        "file_bps": (test.get("file") or {}).get("bps"),
        "highest_rung": test.get("highest_passed"),
        "ends": " / ".join(ends),
        "transfers": "; ".join(run.transfers),
        "resources": "; ".join(grew),
    }


SEED_STEP = 1000
"""How far apart a scenario's ``--seeds`` variants are: the channel server derives the other
signals' and the static's seeds as ``seed * 1000 + i``, so neighbouring seeds would share
draws."""


def with_seed(text: str, seed: int) -> str:
    """The scenario's text with its top-level ``seed`` and ``name`` changed for a variant —
    edited as text, not rewritten, so the file kept beside the run reads as the original."""
    scenario = tomllib.loads(text)
    name = f"{scenario['name']}-s{seed}"
    out = re.sub(r"(?m)^seed\s*=.*$", f"seed = {seed}", text, count=1)
    if out == text and "seed" not in scenario:
        out = f"seed = {seed}\n" + text
    out = re.sub(r"(?m)^name\s*=.*$", f"name = {json.dumps(name)}", out, count=1)
    variant = tomllib.loads(out)
    if variant.get("seed") != seed or variant.get("name") != name:
        raise ValueError(f"{scenario['name']}: could not set the seed")
    return out


def variants(path: Path, ks: list[int]) -> list[tuple[Path, int | None]]:
    """``(path, seed)`` for variants ``ks`` of a scenario: variant 0 is the scenario as written
    (seed ``None``), variant ``k`` its seed plus ``k * SEED_STEP``."""
    base = int(tomllib.loads(path.read_text(encoding="utf-8")).get("seed", 1))
    return [(path, base + SEED_STEP * k if k else None) for k in ks]


def run_one(
    path: Path,
    out: Path,
    daemon_a: Path,
    daemon_b: Path,
    seed: int | None = None,
    pin: int | None = None,
) -> dict:
    text = path.read_text(encoding="utf-8")
    base = tomllib.loads(text).get("name", path.stem)
    if seed is not None:
        text = with_seed(text, seed)
    scenario = tomllib.loads(text)
    name = scenario.get("name", path.stem)
    run_dir = out / name
    shutil.rmtree(run_dir, ignore_errors=True)
    run_dir.mkdir(parents=True)
    (run_dir / "scenario.toml").write_text(text, encoding="utf-8")
    run = Run(scenario, run_dir, run_dir / "channel.progress", pin=pin)
    t0 = time.monotonic()
    ends: list[str] = []
    try:
        start(run, daemon_a, daemon_b)
        script = scenario.get("script", {})
        keep_going = bool(script.get("continue_on_failure", False))
        # ``setup`` once, then ``steps`` ``repeat`` times — a gateway's day is the same
        # sessions over and over, and the resources are sampled after every round
        rounds = [script.get("setup", [])] + [script.get("steps", [])] * int(
            script.get("repeat", 1)
        )
        stopped = False
        for i, steps in enumerate(rounds):
            for text in steps:
                if not step(run, text) and not keep_going:
                    stopped = True
                    break
            if i:
                run.sample()
            if stopped:
                break
        # the last frames and the sessions' history settle: an abort's DISC goes out after
        # the burst it cut, and the other station needs to hear it
        run.wait("settle", lambda: all_idle(run), 30, note=False)
        run.wait("settle", lambda: False, 2, note=False)
        ends = session_ends(run)
        for st in run.stations.values():
            try:
                status = st.status()
                run.final_states.append(str(status["state"]))
                enabled = (status.get("identifier") or {}).get("enabled")
                st.identifies = None if enabled is None else bool(enabled)
            except (OSError, KeyError, ValueError):
                run.final_states.append("unknown")
    except Exception as error:
        # one run's fault is that run's failure: a daemon that stopped answering raised out of a
        # step, and the whole shard went with it — its other runs and its CSV (nightly 34)
        run.faults.append(f"harness: {type(error).__name__}: {error}")
    finally:
        for owner in run.scanners.values():
            owner.close()  # type: ignore[attr-defined]
        for who, host in run.hosts.items():
            host.close()
            with contextlib.suppress(OSError):
                host.save_log(run.dir / who / "host.log")
        if run.channel and run.stalled_at is not None:
            # the daemons are waiting on a channel that will not move: let them go first
            run.channel.terminate()
        for st in run.stations.values():
            if st.process.poll() is not None:
                run.exited.append(f"{st.who} exited ({st.process.returncode})")
            st.process.terminate()
        if run.channel:
            try:
                run.channel.wait(timeout=STOP_WAIT_S)
            except subprocess.TimeoutExpired:
                run.channel.terminate()
        for st in run.stations.values():
            try:
                st.process.wait(timeout=STOP_WAIT_S)
            except subprocess.TimeoutExpired:
                st.process.kill()
    # the channel writes its account when the stations leave it
    result = judge(run, ends)
    result["base"] = base
    result["seed"] = scenario.get("seed", 1)
    result["pin"] = "" if pin is None else pin
    result["wall_s"] = round(time.monotonic() - t0, 1)
    (run_dir / "result.json").write_text(json.dumps(result, indent=1), encoding="utf-8")
    return result


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("scenarios", nargs="*", type=Path)
    ap.add_argument("--tag", help="only scenarios carrying this tag")
    ap.add_argument("--daemon", type=Path, default=DEFAULT_DAEMON)
    ap.add_argument("--daemon-b", type=Path, help="the called station's build (default: --daemon)")
    ap.add_argument("--out", type=Path, default=ROOT / "runs")
    ap.add_argument("--csv", type=Path, help="append one line per scenario here")
    ap.add_argument("--jobs", type=int, default=1)
    ap.add_argument("--seeds", type=int, default=1, help="runs of each scenario, seeds apart")
    ap.add_argument(
        "--variant", type=int, help="run only this variant of each (0 = as written; CI's matrix)"
    )
    ap.add_argument(
        "--drop-passing-audio",
        action="store_true",
        help="delete a passing run's recordings (a night of three seeds is gigabytes of WAV)",
    )
    ap.add_argument(
        "--pin",
        type=int,
        help="pin every station's own data at this rung (the rate controller's oracle)",
    )
    ap.add_argument(
        "--identify-by",
        choices=("morse", "data"),
        help="how every station of a schema-15 build identifies, unless its scenario says",
    )
    ap.add_argument(
        "--fail-on",
        choices=("any", "invariants"),
        default="any",
        help="exit 1 when any run failed, or only when one broke an invariant (the nightly)",
    )
    args = ap.parse_args()
    global IDENTIFY_BY  # one setting for every run, set once before any starts
    IDENTIFY_BY = args.identify_by
    paths = args.scenarios or sorted(SCENARIOS.glob("*.toml"))
    if args.tag:
        paths = [
            p
            for p in paths
            if args.tag in tomllib.loads(p.read_text(encoding="utf-8")).get("tags", [])
        ]
    if not paths:
        print("no scenarios", file=sys.stderr)
        return 2
    if not args.daemon.exists():
        print(f"no daemon at {args.daemon}: cargo build --release in core/", file=sys.stderr)
        return 2
    args.out.mkdir(parents=True, exist_ok=True)
    daemon_b = args.daemon_b or args.daemon

    def one(v: tuple[Path, int | None]) -> dict:
        result = run_one(v[0], args.out, args.daemon, daemon_b, v[1], pin=args.pin)
        if result["pass"] and args.drop_passing_audio:
            for wav in (args.out / str(result["scenario"])).rglob("*.wav"):
                wav.unlink(missing_ok=True)
        return result

    ks = [args.variant] if args.variant is not None else list(range(max(args.seeds, 1)))
    runs = [v for p in paths for v in variants(p, ks)]
    results = []
    if args.jobs > 1:
        from concurrent.futures import ThreadPoolExecutor

        with ThreadPoolExecutor(args.jobs) as pool:
            results = list(pool.map(one, runs))
    else:
        for v in runs:
            results.append(one(v))
            r = results[-1]
            print(f"{'PASS' if r['pass'] else 'FAIL'}  {r['scenario']}  {r['why']}", flush=True)
    columns = list(results[0])
    print()
    print(" | ".join(columns))
    for r in results:
        print(" | ".join(str(r.get(c, "")) for c in columns))
    if args.csv:
        new = not args.csv.exists()
        with args.csv.open("a", newline="", encoding="utf-8") as f:
            w = csv.DictWriter(f, fieldnames=columns)
            if new:
                w.writeheader()
            w.writerows(results)
    if os.environ.get("GITHUB_ACTIONS"):
        for r in results:
            if r.get("invariants"):
                print(f"::error title={r['scenario']}::{r['invariants']}")
            elif not r["pass"]:
                print(f"::warning title={r['scenario']}::{r['failures']}")
    return exit_status(results, args.fail_on)


def exit_status(results: list[dict], fail_on: str = "any") -> int:
    """1 when a run failed — any judgement, or with ``invariants`` only what no path excuses."""
    if fail_on == "invariants":
        return 1 if any(r.get("invariants") for r in results) else 0
    return 0 if all(r["pass"] for r in results) else 1


if __name__ == "__main__":
    raise SystemExit(main())
