#!/usr/bin/env python3
"""Temporary Linux hardware investigation tool; not an application dependency."""

import argparse
import os
from pathlib import Path
import selectors
import stat
import struct
import sys
import time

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


def capture(nodes, seconds):
    descriptors = []
    try:
        with selectors.DefaultSelector() as selector:
            # Fail before capturing if any interface cannot be opened.
            for path in nodes:
                fd = open_remote(path)
                descriptors.append(fd)
                selector.register(fd, selectors.EVENT_READ, path)
            start = time.monotonic()
            deadline = start + seconds
            print(f"Capturing {seconds}s; remote shortcuts remain active. Ctrl-C stops.", file=sys.stderr)
            while (remaining := deadline - time.monotonic()) > 0:
                for key, _ in selector.select(remaining):
                    try:
                        data = os.read(key.fd, EVENT.size * 128)
                    except BlockingIOError:
                        continue
                    if not data:
                        raise OSError(f"{key.data}: device disconnected")
                    elapsed = time.monotonic() - start
                    if key.data.parent == Path("/dev/input"):
                        for sec, usec, kind, code, value in decode_events(data):
                            print(f"{elapsed:.3f} {key.data} time={sec}.{usec:06d} type={kind} code={code} value={value}", flush=True)
                    else:
                        print(f"{elapsed:.3f} {key.data} raw={data.hex(' ')}", flush=True)
    finally:
        for fd in descriptors:
            os.close(fd)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seconds", type=int, help="capture all matching nodes for 1–600 seconds; default: list only")
    args = parser.parse_args()
    if args.seconds is not None and not 1 <= args.seconds <= 600:
        parser.error("--seconds must be between 1 and 600")
    nodes = discover()
    if not nodes:
        parser.exit(1, "No USB 28bd:0202 nodes found.\n")
    for node in nodes:
        print(node, flush=True)
    if args.seconds is not None:
        capture(nodes, args.seconds)


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        sys.exit(130)
    except (OSError, ValueError) as error:
        sys.exit(f"capture failed: {error}")
