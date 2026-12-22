"""Offline comparison of direction locks on capture-controls --dial-test logs."""

import argparse
from pathlib import Path


class DirectionLock:
    """Drop conflicting signs until confirmed. Never synthesize steps."""

    def __init__(self, idle_ms, confirmations):
        self.idle_us = idle_ms * 1000
        self.confirmations = confirmations
        self.last = None
        self.direction = None
        self.pending = 0

    def accept(self, now, sign):
        if self.last is None or now - self.last >= self.idle_us:
            self.direction = sign
        self.last = now
        if sign != self.direction:
            self.pending += 1
            if self.pending < self.confirmations:
                return False
            self.direction = sign
        self.pending = 0
        return True


def phases(lines):
    streams = {}
    for line in lines:
        fields = line.split()
        if len(fields) < 5 or fields[2] != "raw" or not fields[1].startswith("phase="):
            continue
        phase = fields[1].split("=")[1]
        sign = fields[4].removeprefix("sign=")
        stream = streams.setdefault(phase, [])
        now = round(float(fields[0]) * 1_000_000)
        if phase not in ("+", "-") or sign not in ("+", "-") or (stream and now < stream[-1][0]):
            raise ValueError(f"invalid or out-of-order report: {line}")
        stream.append((now, sign))
    if not streams:
        raise ValueError("no raw dial reports")
    return streams


def score(stream, expected, idle_ms, confirmations):
    lock = DirectionLock(idle_ms, confirmations)
    kept = [sign for now, sign in stream if lock.accept(now, sign)]
    good = kept.count(expected)
    return good, len(kept) - good


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("logs", nargs="+", type=Path)
    args = parser.parse_args()
    for path in args.logs:
        streams = phases(path.read_text().splitlines())
        print(path, "kept expected/opposite by phase", *streams)
        for idle, count in [(0, 1), (50, 3), (100, 3), (100, 5), (200, 5), (200, 10)]:
            label = f"{idle}ms x{count}" if idle else "unfiltered"
            results = [score(stream, phase, idle, count) for phase, stream in streams.items()]
            print(f"{label:12}", *(f"{good}/{bad}" for good, bad in results))


if __name__ == "__main__":
    main()
