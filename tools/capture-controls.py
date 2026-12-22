#!/usr/bin/env python3
"""Temporary Linux hardware investigation tool; not an application dependency."""

import argparse
import fcntl
import os
from pathlib import Path
import selectors
import stat
import struct
import sys
import time

EVIOCGRAB = 0x40044590  # Linux x86_64 _IOW('E', 0x90, int)
IDENTITY = "HID_ID=0003:000028BD:00000202"
EVENT = struct.Struct("@llHHi")  # Native Linux input_event on this x86_64 host.


def is_remote(path):
    try:
        path = path.resolve(strict=True)
    except OSError:
        return False
    for ancestor in (path, *path.parents):
        try:
            if IDENTITY in (ancestor / "uevent").read_text().upper().splitlines():
                return True
        except OSError:
            pass
    return False


def discover():
    nodes = []
    for directory, pattern, device_directory in [
        ("/sys/class/input", "event*", "/dev/input"),
        ("/sys/class/hidraw", "hidraw*", "/dev"),
    ]:
        for path in Path(directory).glob(pattern):
            if is_remote(path):
                nodes.append(Path(device_directory) / path.name)
    return sorted(nodes)


def open_remote(path):
    fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK | os.O_CLOEXEC)
    try:
        metadata = os.fstat(fd)
        device = Path(f"/sys/dev/char/{os.major(metadata.st_rdev)}:{os.minor(metadata.st_rdev)}")
        if not stat.S_ISCHR(metadata.st_mode) or not is_remote(device):
            raise PermissionError(f"{path}: opened node is not USB 28bd:0202")
        return fd
    except BaseException:
        os.close(fd)
        raise


def decode_events(data):
    if len(data) % EVENT.size:
        raise ValueError("incomplete Linux input_event record")
    return list(EVENT.iter_unpack(data))


def usb_parent(path):
    node = (Path("/sys/class/input") / path.name).resolve(strict=True)
    for parent in node.parents:
        if (parent / "idVendor").exists():
            return parent
    raise OSError(f"{path}: cannot identify USB parent")


def grab_remote(events):
    if not events:
        raise OSError("no remote evdev nodes to grab")
    devices = {usb_parent(path) for _, path in events}
    if len(devices) != 1:
        raise OSError("multiple matching USB devices connected")
    for fd, path in events:
        try:
            fcntl.ioctl(fd, EVIOCGRAB, 1)
        except OSError as error:
            raise OSError(f"cannot grab {path}: {error}") from error


# Stable diagnostic labels for isolated reports in afsun-ordered.log.
LABELS = {
    (0x01, 0x1D): "A",  # Ctrl+Z
    (0x02, 0x00): "B",  # Shift
    (0x01, 0x12): "C",  # Ctrl+O
    (0x00, 0x2C): "D",  # Space
    (0x01, 0x00): "E",  # Ctrl
    (0x01, 0x11): "F",  # Ctrl+N
    (0x04, 0x00): "G",  # Alt
    (0x00, 0x3E): "H",  # F5
    (0x03, 0x1D): "I",  # Ctrl+Shift+Z
    (0x01, 0x16): "J",  # Ctrl+S
    (0x01, 0x56): "Dial -",
    (0x01, 0x57): "Dial +",
}


def report_label(data):
    if len(data) != 8 or data[0] != 6 or not any(data[1:]):
        return None
    if not any(data[3:]):
        label = LABELS.get((data[1], data[2]))
        if label:
            return label
    return f"Unknown or combined input {data.hex(' ')}"


class DialTest:
    """Compare sign streams independently. Raw reports are not detent counts."""

    def __init__(self):
        self.expected = "+"
        self.started = None
        self.counts = {}
        self.last = {}

    def prompt(self):
        action = "switch to -" if self.expected == "+" else "finish"
        print(f"READY: turn ONLY {self.expected}. Stop turning, then press Enter to {action}.",
              file=sys.stderr, flush=True)

    def advance(self):
        self.summary()
        if self.expected == "-":
            return True
        self.expected = "-"
        self.started = None
        self.prompt()
        return False

    def summary(self):
        for source in ("raw", "evdev"):
            good, bad = self.counts.get((self.expected, source), [0, 0])
            total = good + bad
            rate = f"{100 * bad / total:.2f}%" if total else "no data"
            line = f"Phase {self.expected} {source}: expected={good} opposite={bad} ({rate})"
            print(line, flush=True)
            if not sys.stdout.isatty():
                print(line, file=sys.stderr, flush=True)

    def record(self, now, path, data):
        prefix = f"trace phase={self.expected} read_us={round(now * 1000000)} {path}"
        if path.parent == Path("/dev/input"):
            for sec, usec, kind, code, value in decode_events(data):
                if kind in (0, 1):
                    print(f"{prefix} kernel_us={sec * 1000000 + usec} "
                          f"type={kind} code={code} value={value}", flush=True)
                if kind == 0 and code == 3:
                    raise ValueError("evdev dropped events; repeat test")
                if kind == 1 and value == 1 and code in (74, 78):
                    self.sign(now, path, "evdev", "+" if code == 78 else "-",
                              sec * 1000000 + usec)
        else:
            print(f"{prefix} report={data.hex()}", flush=True)
            label = report_label(data)
            if label in ("Dial +", "Dial -"):
                self.sign(now, path, "raw", label[-1], round(now * 1000000))

    def sign(self, now, path, source, sign, stamp):
        if self.started is None:
            self.started = now
            print(f"Recording {self.expected}. First signal {sign}.",
                  file=sys.stderr, flush=True)
        wrong = sign != self.expected
        if source == "raw":
            warning = "  <-- OPPOSITE" if wrong else ""
            print(f"{now - self.started:8.3f}s  Dial {sign}{warning}",
                  file=sys.stderr, flush=True)
        counts = self.counts.setdefault((self.expected, source), [0, 0])
        counts[int(wrong)] += 1
        previous = self.last.get((self.expected, path))
        self.last[self.expected, path] = stamp
        gap = "-" if previous is None else str(stamp - previous)
        print(f"{now - self.started:.6f} phase={self.expected} {source} {path} "
              f"sign={sign} gap_us={gap} {'opposite' if wrong else 'expected'}", flush=True)


def capture(nodes, seconds, grab=False, labels=False, dial=None):
    descriptors = []
    events = []
    try:
        with selectors.DefaultSelector() as selector:
            # Fail before capturing if any interface cannot be opened.
            for path in nodes:
                fd = open_remote(path)
                descriptors.append(fd)
                selector.register(fd, selectors.EVENT_READ, path)
                if path.parent == Path("/dev/input"):
                    events.append((fd, path))
            if (labels or dial) and len(events) == len(nodes):
                raise OSError("this mode requires a remote hidraw node")
            if grab or labels or dial:
                grab_remote(events)
            start = time.monotonic()
            if dial:
                selector.register(sys.stdin, selectors.EVENT_READ, None)
                print("Remote evdev nodes grabbed. Ctrl-C cancels.", file=sys.stderr)
                dial.prompt()
            else:
                deadline = start + seconds
                status = "remote evdev nodes grabbed" if grab or labels else "remote shortcuts remain active"
                print(f"Capturing {seconds}s; {status}. Ctrl-C stops.", file=sys.stderr)
            while True:
                remaining = None if dial else deadline - time.monotonic()
                if remaining is not None and remaining <= 0:
                    return
                for key, _ in selector.select(remaining):
                    if key.data is None:
                        # Read one canonical terminal line without buffering later Enter presses.
                        line = os.read(key.fd, 4096)
                        if not line:
                            raise OSError("terminal closed")
                        if line == b"\n" and dial.advance():
                            return
                        continue
                    try:
                        data = os.read(key.fd, EVENT.size * 128)
                    except BlockingIOError:
                        continue
                    if not data:
                        raise OSError(f"{key.data}: device disconnected")
                    if dial:
                        dial.record(time.monotonic(), key.data, data)
                        continue
                    if labels:
                        if key.data.parent != Path("/dev/input"):
                            label = report_label(data)
                            if label:
                                print(label, flush=True)
                        continue
                    elapsed = time.monotonic() - start
                    if key.data.parent == Path("/dev/input"):
                        for sec, usec, kind, code, value in decode_events(data):
                            print(f"{elapsed:.3f} {key.data} time={sec}.{usec:06d} type={kind} code={code} value={value}", flush=True)
                    else:
                        print(f"{elapsed:.3f} {key.data} raw={data.hex(' ')}", flush=True)
    finally:
        # Linux releases EVIOCGRAB on close, including after partial setup.
        for fd in descriptors:
            os.close(fd)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seconds", type=int, help="capture all matching nodes for 1–600 seconds; default: list only")
    parser.add_argument("--grab", action="store_true", help="temporarily grab remote evdev nodes during capture")
    parser.add_argument("--labels", action="store_true",
                        help="print A-J and dial labels only, implies --grab and defaults to 120 seconds")
    parser.add_argument("--dial-test", action="store_true",
                        help="grab remote and compare + then - until Enter ends each phase")
    args = parser.parse_args()
    if args.dial_test:
        if args.labels or args.seconds is not None:
            parser.error("--dial-test cannot be combined with --labels or --seconds")
        if not sys.stdin.isatty():
            parser.error("--dial-test requires an interactive terminal")
    if args.labels and args.seconds is None:
        args.seconds = 120
    if args.grab and args.seconds is None and not args.dial_test:
        parser.error("--grab requires --seconds")
    if args.seconds is not None and not 1 <= args.seconds <= 600:
        parser.error("--seconds must be between 1 and 600")
    nodes = discover()
    if not nodes:
        parser.exit(1, "No USB 28bd:0202 nodes found.\n")
    if not args.labels:
        for node in nodes:
            print(node, flush=True)
    if args.dial_test or args.seconds is not None:
        capture(nodes, args.seconds, args.grab, args.labels, DialTest() if args.dial_test else None)


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        sys.exit(130)
    except (OSError, ValueError) as error:
        sys.exit(f"capture failed: {error}")
