#!/usr/bin/env python3
"""Offline-only candidate analysis for the XP-Pen dial center.

This tool never opens devices and never emits input. Candidate edges are
diagnostic hypotheses, not a decoder suitable for live remapping.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
from pathlib import Path
import re
import sys

REPORT = re.compile(r"^(\d+) us ID=([0-9a-fA-F]{2}) \[([^]]+)\]")
INPUT = re.compile(
    r"^(\d+) us INPUT (\S+) type=(\d+) code=(\d+) value=(-?\d+)"
)
NEUTRAL = bytes((6, 0, 0, 0, 0, 0, 0, 0))


@dataclass(frozen=True)
class Raw:
    us: int
    report_id: int
    data: bytes


@dataclass(frozen=True)
class InputEvent:
    us: int
    path: str
    kind: int
    code: int
    value: int


@dataclass(frozen=True)
class Candidate:
    us: int
    label: str
    detail: str


def parse_trace(text: str) -> tuple[list[Raw], list[InputEvent]]:
    reports: list[Raw] = []
    events: list[InputEvent] = []
    for line in text.splitlines():
        if match := REPORT.match(line):
            us, report_id, values = match.groups()
            try:
                data = bytes(int(value.strip(), 16) for value in values.split(","))
            except ValueError:
                continue
            reports.append(Raw(int(us), int(report_id, 16), data))
        elif match := INPUT.match(line):
            us, path, kind, code, value = match.groups()
            events.append(
                InputEvent(int(us), path, int(kind), int(code), int(value))
            )
    return sorted(reports, key=lambda report: report.us), events


def classify(text: str, window_us: int = 25_000) -> tuple[list[Candidate], bool]:
    """Apply a deliberately permissive offline hypothesis.

    A neutral close to an EV_KEY event or immediately after a known key/dial
    report is treated as an ordinary release. Other neutrals toggle candidate
    center state. The latter is intentionally not safe: repeated idle neutrals
    can produce false edges, which replay is meant to expose.
    """
    reports, events = parse_trace(text)
    key_releases = [event for event in events if event.kind == 1 and event.value == 0]
    neutral_indices = [
        index
        for index, report in enumerate(reports)
        if report.report_id == 6 and len(report.data) == 8 and report.data == NEUTRAL
    ]
    correlated: dict[int, list[InputEvent]] = {}
    # Each release record is assigned to only its nearest neutral snapshot.
    # This tolerates either read order without reusing one event to suppress
    # several adjacent neutral reports.
    for event in key_releases:
        nearby = [
            (abs(event.us - reports[index].us), index)
            for index in neutral_indices
            if abs(event.us - reports[index].us) <= window_us
        ]
        if nearby:
            _, index = min(nearby)
            correlated.setdefault(index, []).append(event)
    rows: list[Candidate] = []
    context: str | None = None
    center_down = False
    for index, report in enumerate(reports):
        if report.report_id != 6 or len(report.data) != 8:
            continue
        if report.data != NEUTRAL:
            context = (
                "dial"
                if report.data[1] & 1 and any(value in report.data[2:] for value in (0x56, 0x57))
                else "key"
            )
            continue

        near = correlated.get(index, [])
        if near:
            rows.append(
                Candidate(report.us, "ordinary-release", f"{len(near)} EV_KEY event(s) within ±{window_us} us")
            )
            context = None
        elif context in ("key", "dial"):
            rows.append(
                Candidate(report.us, "ambiguous-release", f"follows {context}; no correlated EV_KEY event")
            )
            context = None
        else:
            center_down = not center_down
            rows.append(
                Candidate(report.us, "candidate-press" if center_down else "candidate-release", "unmatched neutral")
            )
            context = None
    return rows, any(event.kind == 1 for event in events)


def summary(rows: list[Candidate]) -> str:
    presses = sum(row.label == "candidate-press" for row in rows)
    releases = sum(row.label == "candidate-release" for row in rows)
    return f"candidate press edges={presses}, release edges={releases}, paired clicks={min(presses, releases)}"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trace", nargs="+", type=Path)
    parser.add_argument("--window-us", type=int, default=25_000)
    parser.add_argument("--sweep", action="store_true", help="compare 1, 5, 25 and 100 ms correlation windows")
    args = parser.parse_args(argv)
    if args.window_us < 0:
        parser.error("--window-us must not be negative")
    windows = (1_000, 5_000, 25_000, 100_000) if args.sweep else (args.window_us,)
    failed = False
    for path in args.trace:
        try:
            text = path.read_text(errors="replace")
        except OSError as error:
            print(f"{path}: {error}", file=sys.stderr)
            failed = True
            continue
        print(f"{path}")
        for window in windows:
            rows, event_stream_present = classify(text, window)
            print(f"  window={window} us · {summary(rows)}")
            if not event_stream_present:
                print("  evdev correlation unavailable in this capture; unmatched means unknown")
            if not args.sweep:
                for row in rows:
                    print(f"  {row.us:>12} us  {row.label:<18} {row.detail}")
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
