"""Interactive vertical wheel check for HP and MOSART USB mice on x86_64 Linux."""

import argparse
from contextlib import ExitStack
import ctypes
import hashlib
import time
import fcntl
import os
from pathlib import Path
import selectors
import struct
import sys

EVENT = struct.Struct("@llHHi")
EVIOCGID = 0x80084502
EVIOCSMASK = 0x40104593
EV_REL = 2
REL_WHEEL = 8
REL_WHEEL_HI_RES = 11
MICE = {"hp": (3, 0x03F0, 0x094A), "mosart": (3, 0x062A, 0x4101)}


def mouse_only(rel, keys):
    # Require vertical wheel and left mouse button, reject keyboard key ranges.
    return bool(rel & (1 << REL_WHEEL) and keys & (1 << 272) and not keys & ((1 << 256) - 1))


def discover(model="hp"):
    matches = []
    for node in Path("/sys/class/input").glob("event*"):
        device = node / "device"
        try:
            identity = tuple(int((device / "id" / key).read_text(), 16)
                             for key in ("bustype", "vendor", "product"))
            if identity != MICE[model]:
                continue
            bits = int((device / "capabilities/rel").read_text().split()[-1], 16)
            words = (device / "capabilities/key").read_text().split()
            keys = sum(int(word, 16) << (64 * i) for i, word in enumerate(reversed(words)))
            if mouse_only(bits, keys):
                matches.append(Path("/dev/input") / node.name)
        except FileNotFoundError:
            continue
    if len(matches) != 1:
        raise ValueError(f"expected one {model} wheel, found {len(matches)}")
    return matches[0]


def configure(fd, model="hp", *, wheel_only=True):
    identity = struct.unpack("@HHHH", fcntl.ioctl(fd, EVIOCGID, bytes(8)))
    if identity[:3] != MICE[model]:
        raise ValueError("device changed, refusing capture")
    # EVIOCGBIT for relative axes and key capabilities on the actual descriptor.
    rel = int.from_bytes(fcntl.ioctl(fd, 0x80084522, bytes(8)), "little")
    keys = int.from_bytes(fcntl.ioctl(fd, 0x80604521, bytes(96)), "little")
    if not mouse_only(rel, keys):
        raise ValueError("refusing a non-mouse or shared keyboard node")
    if not wheel_only:
        return
    # Per-reader masks. Leave the desktop's event stream untouched.
    for kind, bits in [(0, 1 | (1 << EV_REL)), (EV_REL, (1 << REL_WHEEL) | (1 << REL_WHEEL_HI_RES))]:
        mask = ctypes.c_ulong(bits)
        arg = struct.pack("@IIQ", kind, ctypes.sizeof(mask), ctypes.addressof(mask))
        fcntl.ioctl(fd, EVIOCSMASK, arg)


def wheel_events(data):
    for sec, usec, kind, code, value in EVENT.iter_unpack(data):
        if kind == 0 and code == 3:
            raise ValueError("dropped events, repeat test")
        if kind == EV_REL and code in (REL_WHEEL, REL_WHEEL_HI_RES) and value:
            yield sec * 1000000 + usec, code, value


MOSART_DESCRIPTOR = "cf45f7a293a6a80389cfeba60f98ef0d87ba1d510de065c407fc33ff41a435d0"


def device_path(fd):
    dev = os.fstat(fd).st_rdev
    return Path(f"/sys/dev/char/{os.major(dev)}:{os.minor(dev)}").resolve(strict=True)


def raw_node(hid):
    descriptor = (hid / "report_descriptor").read_bytes()
    nodes = list((hid / "hidraw").glob("hidraw*"))
    if hashlib.sha256(descriptor).hexdigest() != MOSART_DESCRIPTOR or len(nodes) != 1:
        raise ValueError("unrecognized MOSART mouse interface")
    return nodes[0].resolve(strict=True)


def raw_wheel(report):
    # ID 3, buttons, two packed 12-bit axes, signed wheel, horizontal pan.
    if report[0] != 3:
        return 0
    if len(report) not in (7, 8):
        raise ValueError("unexpected mouse report length")
    return struct.unpack_from("b", report, 5)[0]


class WheelFilter:
    """One history per wheel axis code so paired high-res events stay paired."""

    def __init__(self, milliseconds=10):
        if milliseconds < 0:
            raise ValueError("reversal window must be nonnegative")
        self.window = milliseconds * 1000
        self.last = {}

    def accept(self, stamp, code, value):
        if code not in (REL_WHEEL, REL_WHEEL_HI_RES) or not value:
            return True
        previous = self.last.get(code)
        if previous is not None:
            elapsed = stamp - previous[0]
            if 0 <= elapsed < self.window and value * previous[1] < 0:
                return False
        self.last[code] = stamp, value
        return True


def filtered_events(data, correction, start_us=0):
    for sec, usec, kind, code, value in EVENT.iter_unpack(data):
        if kind == 0 and code == 3:
            raise ValueError("mouse events lost, stopping live mode")
        stamp = sec * 1000000 + usec
        if stamp < start_us:
            continue
        if kind != EV_REL or correction.accept(stamp, code, value):
            yield kind, code, value


def checked(result):
    if result < 0:
        raise OSError(-result, os.strerror(-result))


def live(fd, milliseconds):
    """Clone the verified physical mouse with libevdev and forward until stopped."""
    lib = ctypes.CDLL("libevdev.so.2")
    lib.libevdev_free.restype = None
    lib.libevdev_set_name.restype = None
    lib.libevdev_uinput_destroy.restype = None
    source = ctypes.c_void_p()
    output = ctypes.c_void_p()
    correction = WheelFilter(milliseconds)
    # Use monotonic kernel timestamps for the live filter.
    fcntl.ioctl(fd, 0x400445A0, struct.pack("i", time.CLOCK_MONOTONIC))
    with ExitStack() as stack:
        checked(lib.libevdev_new_from_fd(fd, ctypes.byref(source)))
        stack.callback(lib.libevdev_free, source)
        lib.libevdev_set_name(source, b"Afsun filtered mouse")
        checked(lib.libevdev_uinput_create_from_device(source, -2, ctypes.byref(output)))
        stack.callback(lib.libevdev_uinput_destroy, output)
        # Allow desktop discovery before taking exclusive access.
        time.sleep(1)
        fcntl.ioctl(fd, 0x40044590, 1)
        stack.callback(fcntl.ioctl, fd, 0x40044590, 0)
        # Skip queued events already delivered during virtual device discovery.
        start_us = time.monotonic_ns() // 1000
        if any(fcntl.ioctl(fd, 0x80604518, bytes(96))):
            raise ValueError("release all mouse buttons before starting live mode")
        print(f"Live wheel correction: {milliseconds} ms. Ctrl-C restores direct input.",
              file=sys.stderr)
        while True:
            data = os.read(fd, EVENT.size * 128)
            if not data:
                raise OSError("mouse disconnected")
            for kind, code, value in filtered_events(data, correction, start_us):
                checked(lib.libevdev_uinput_write_event(output, kind, code, value))


def phase(selector, fd, direction, raw_fd=None, milliseconds=10):
    correction = WheelFilter(milliseconds)
    up = direction == "+"
    name = "UP (away from you)" if up else "DOWN (toward you)"
    print(f"Scroll only {name}. Try slow steps then fast bursts. Stop and press Enter.",
          file=sys.stderr, flush=True)
    total = wrong = 0
    raw_values, evdev_values = [], []
    while True:
        for key, _ in selector.select():
            if key.fd == raw_fd:
                report = os.read(raw_fd, 64)
                if not report:
                    raise OSError("receiver disconnected")
                value = raw_wheel(report)
                if value:
                    raw_values.append(value)
                    print(f"phase={direction} raw_us={time.monotonic_ns() // 1000} "
                          f"value={value} opposite={int((value > 0) != up)}", flush=True)
            elif key.fd == fd:
                data = os.read(fd, EVENT.size * 128)
                if not data:
                    raise OSError("mouse disconnected")
                for stamp, code, value in wheel_events(data):
                    accepted = correction.accept(stamp, code, value)
                    opposite = (value > 0) != up
                    print(f"phase={direction} kernel_us={stamp} code={code} value={value} "
                          f"opposite={int(opposite)} accepted={int(accepted)}", flush=True)
                    if code == REL_WHEEL:
                        if raw_fd is not None:
                            evdev_values.append(value)
                        total += abs(value)
                        wrong += abs(value) if opposite else 0
                        print(f"{value:+d}" + (" <-- OPPOSITE" if opposite else "")
                              + ("" if accepted else " [filtered]"),
                              file=sys.stderr, flush=True)
            else:
                line = os.read(key.fd, 4096)
                if not line:
                    raise OSError("terminal closed")
                if line != b"\n" or not total:
                    print("Scroll the wheel, then press Enter on an empty line.", file=sys.stderr)
                    continue
                summary = f"Phase {direction}: opposite={wrong}/{total} ({wrong / total:.2%})"
                if raw_fd is not None:
                    errors = sum(abs(v) for v in raw_values if (v > 0) != up)
                    units = sum(map(abs, raw_values))
                    match = raw_values == evdev_values
                    summary += f" raw opposite={errors}/{units} identical sequences={match}"
                print(summary, flush=True)
                print(summary, file=sys.stderr, flush=True)
                return


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mouse", choices=MICE, default="hp")
    parser.add_argument("--compare-raw", action="store_true", help="compare MOSART HID and evdev wheel values")
    parser.add_argument("--reversal-ms", type=int, default=10,
                        help="ignore opposite wheel events inside this window (default 10 ms, 0 disables)")
    parser.add_argument("--live", action="store_true",
                        help="grab the selected mouse and forward filtered input via uinput")
    args = parser.parse_args()
    if args.reversal_ms < 0:
        parser.error("--reversal-ms must be nonnegative")
    if args.live and args.compare_raw:
        parser.error("--compare-raw is diagnostic only")
    model = args.mouse
    if args.compare_raw and model != "mosart":
        parser.error("--compare-raw requires --mouse mosart")
    if not sys.stdin.isatty():
        parser.error("run in an interactive terminal")
    path = discover(model)
    with ExitStack() as stack:
        mouse = stack.enter_context(path.open("rb", buffering=0))
        selector = stack.enter_context(selectors.DefaultSelector())
        configure(mouse.fileno(), model, wheel_only=not args.live)
        if args.live:
            live(mouse.fileno(), args.reversal_ms)
            return
        selector.register(mouse, selectors.EVENT_READ)
        raw_fd = None
        if args.compare_raw:
            hid = device_path(mouse.fileno()).parents[2]
            node = raw_node(hid)
            raw = stack.enter_context((Path("/dev") / node.name).open("rb", buffering=0))
            raw_fd = raw.fileno()
            if device_path(raw_fd) != node:
                raise ValueError("receiver changed during discovery")
            selector.register(raw_fd, selectors.EVENT_READ)
        selector.register(sys.stdin, selectors.EVENT_READ)
        print(f"{model} mouse {path}. Desktop scrolling remains active. Ctrl-C cancels.", file=sys.stderr)
        for direction in "+-":
            phase(selector, mouse.fileno(), direction, raw_fd, args.reversal_ms)


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        sys.exit(130)
    except (OSError, ValueError) as error:
        sys.exit(f"Wheel test stopped: {error}")
