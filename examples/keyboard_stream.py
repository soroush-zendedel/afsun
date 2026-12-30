"""Stream UTF-8 stdin as US-QWERTY keyboard actions into an empty editor.

Global output follows focus, layout and modifier state. Unicode is unsupported.
Newline and tab are rejected unless explicitly enabled. Input is never code.
Diagnostics go to stderr. Dry-run prints action JSON to stdout without a socket.
"""

import argparse
import codecs
import json
import math
import os
from pathlib import Path
import select
import signal
import socket
import sys
import time


class Cancelled(RuntimeError):
    """The operator requested cancellation."""


class Cancellation:
    """Signal-safe wakeup pipe; signal handlers never touch the API socket."""

    def __init__(self):
        self.read_fd, self.write_fd = os.pipe()
        os.set_blocking(self.read_fd, False)
        os.set_blocking(self.write_fd, False)
        self.cancelled = False

    def request(self, _signum=None, _frame=None):
        if self.cancelled:
            return
        self.cancelled = True
        try:
            os.write(self.write_fd, b'!')
        except (BlockingIOError, OSError):
            pass

    def check(self):
        if self.cancelled:
            raise Cancelled('cancelled')

    def close(self):
        os.close(self.read_fd)
        os.close(self.write_fd)


def action(char, newline=False, tab=False):
    if 'a' <= char <= 'z':
        return 'tap', char.upper()
    if 'A' <= char <= 'Z':
        return 'shortcut', 'Shift+' + char
    plain = dict(zip("1234567890-=[]\\;',./` ",
                     ['1', '2', '3', '4', '5', '6', '7', '8', '9', '0',
                      'MINUS', 'EQUAL', 'LEFTBRACE', 'RIGHTBRACE', 'BACKSLASH',
                      'SEMICOLON', 'APOSTROPHE', 'COMMA', 'DOT', 'SLASH', 'GRAVE', 'SPACE']))
    shifted = dict(zip('!@#$%^&*()_+{}|:"<>?~',
                       ['1', '2', '3', '4', '5', '6', '7', '8', '9', '0',
                        'MINUS', 'EQUAL', 'LEFTBRACE', 'RIGHTBRACE', 'BACKSLASH',
                        'SEMICOLON', 'APOSTROPHE', 'COMMA', 'DOT', 'SLASH', 'GRAVE']))
    if char in plain:
        return 'tap', plain[char]
    if char in shifted:
        return 'shortcut', 'Shift+' + shifted[char]
    if char == '\n' and newline:
        return 'tap', 'ENTER'
    if char == '\t' and tab:
        return 'tap', 'TAB'
    raise ValueError(f'unsupported character U+{ord(char):04X}')


class API:
    """One connection, bounded replies, no retry or administrative operations."""

    def __init__(self, path, cancellation):
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.settimeout(70)
        self.buffer = b''
        self.reply_timeout = 70
        self.cancellation = cancellation
        self.session = None
        self.awaiting_grant = False
        self.pending_reply = False
        self.pending_operation = None
        self.protocol_usable = True
        self.revoked = False
        self.next_operation = 0
        try:
            self.sock.connect(path)
        except BaseException:
            self.sock.close()
            raise

    def receive(self, ignore_cancel=False):
        deadline = time.monotonic() + self.reply_timeout
        while b'\n' not in self.buffer:
            left = deadline - time.monotonic()
            if left <= 0:
                self.protocol_usable = False
                raise TimeoutError('API reply timeout')
            readers = [self.sock]
            if not ignore_cancel:
                readers.append(self.cancellation.read_fd)
            ready = select.select(readers, [], [], max(0, left))[0]
            if not ignore_cancel and self.cancellation.read_fd in ready:
                raise Cancelled('cancelled')
            if self.sock not in ready:
                continue
            chunk = self.sock.recv(2049 - len(self.buffer))
            if not chunk:
                self.protocol_usable = False
                raise RuntimeError('external session disconnected')
            self.buffer += chunk
            if len(self.buffer) > 2048:
                self.protocol_usable = False
                raise RuntimeError('oversized API reply')
        line, self.buffer = self.buffer.split(b'\n', 1)
        self.pending_reply = False
        try:
            reply = json.loads(line)
        except (UnicodeDecodeError, json.JSONDecodeError) as error:
            self.protocol_usable = False
            raise RuntimeError('invalid API reply') from error
        if not isinstance(reply, dict):
            self.protocol_usable = False
            raise RuntimeError('invalid API reply')
        if reply.get('v') != 1 or not isinstance(reply.get('ok'), bool):
            self.protocol_usable = False
            raise RuntimeError('invalid API reply')
        if reply.get('ok') is False:
            error = reply.get('error')
            if not isinstance(error, str):
                self.protocol_usable = False
                raise RuntimeError('invalid API reply')
            if error == 'authorization_revoked':
                self.revoked = True
            raise RuntimeError(error)
        return reply

    def wait(self, seconds=0, input_fd=None, ignore_cancel=False):
        deadline = time.monotonic() + seconds
        while True:
            readers = [self.sock] + ([] if input_fd is None else [input_fd])
            if not ignore_cancel:
                readers.append(self.cancellation.read_fd)
            ready = select.select(readers,
                                  [], [], None if input_fd is not None else max(0, deadline - time.monotonic()))[0]
            if not ignore_cancel and self.cancellation.read_fd in ready:
                raise Cancelled('cancelled')
            if self.buffer or self.sock in ready:
                self.receive(ignore_cancel=ignore_cancel)
                raise RuntimeError('unexpected API message')
            if input_fd in ready:
                return
            if time.monotonic() >= deadline:
                return

    def request(self, op, ignore_cancel=False, **fields):
        # 20 operations/s leaves margin below the daemon's 32/s window.
        if not ignore_cancel:
            self.cancellation.check()
        self.wait(max(0, self.next_operation - time.monotonic()), ignore_cancel=ignore_cancel)
        mask = {signal.SIGINT, signal.SIGTERM}
        previous = signal.pthread_sigmask(signal.SIG_BLOCK, mask)
        try:
            if not ignore_cancel:
                self.cancellation.check()
            self.pending_reply = True
            self.pending_operation = op
            try:
                self.sock.sendall(json.dumps(dict(v=1, op=op, **fields)).encode() + b'\n')
            except OSError:
                self.protocol_usable = False
                raise
        finally:
            signal.pthread_sigmask(signal.SIG_SETMASK, previous)
        self.next_operation = time.monotonic() + .05
        reply = self.receive(ignore_cancel=ignore_cancel)
        self.pending_operation = None
        if op == 'open' and 'pending' in reply:
            self.awaiting_grant = True
        if not ignore_cancel:
            self.cancellation.check()
        return reply

    def establish(self, device):
        pending = self.request('open', device=device, capability='keyboard')
        print('Compare and manually approve this code in Afsun:', pending['pending'],
              file=sys.stderr, flush=True)
        grant = self.receive()
        self.awaiting_grant = False
        if grant.get('capabilities') != ['keyboard'] or not grant.get('session'):
            self.protocol_usable = False
            raise RuntimeError('invalid keyboard grant')
        self.session = grant['session']
        print('External keyboard session authorized.', file=sys.stderr, flush=True)
        if self.request('capabilities', session=self.session).get('capabilities') != ['keyboard']:
            self.protocol_usable = False
            raise RuntimeError('keyboard capability missing')

    def close(self):
        healthy = self.protocol_usable and not self.revoked
        try:
            self.reply_timeout = .5
            self.sock.settimeout(.5)
            if healthy and self.pending_reply:
                try:
                    pending_operation = self.pending_operation
                    reply = self.receive(ignore_cancel=True)
                    self.pending_operation = None
                    if pending_operation == 'open' and 'pending' in reply:
                        self.awaiting_grant = True
                except RuntimeError:
                    healthy = self.protocol_usable and not self.revoked
                except (OSError, ValueError, TimeoutError):
                    healthy = False
            if healthy and self.awaiting_grant:
                try:
                    self.cancel_pending()
                except (OSError, ValueError, RuntimeError, TimeoutError):
                    healthy = False
                healthy = False
            if healthy and self.session:
                try:
                    self.request('release_all', ignore_cancel=True, session=self.session)
                except (OSError, ValueError, RuntimeError, TimeoutError):
                    healthy = False
            if healthy:
                try:
                    self.request('close', ignore_cancel=True)
                except (OSError, ValueError, RuntimeError, TimeoutError):
                    pass
        finally:
            self.sock.close()

    def cancel_pending(self):
        """Cancel an unapproved request, accounting for a concurrent grant."""
        self.pending_reply = True
        self.pending_operation = 'cancel'
        self.sock.sendall(b'{"v":1,"op":"cancel"}\n')
        reply = self.receive(ignore_cancel=True)
        self.pending_operation = None
        if reply.get('closed') is True:
            self.awaiting_grant = False
            return
        if reply.get('capabilities') != ['keyboard'] or not reply.get('session'):
            self.protocol_usable = False
            raise RuntimeError('invalid pending cancellation reply')
        # A grant raced with cancellation. The next ordered reply is the
        # daemon's cancellation acknowledgement; no input was submitted.
        reply = self.receive(ignore_cancel=True)
        if reply.get('closed') is not True:
            self.protocol_usable = False
            raise RuntimeError('pending session cancellation failed')
        self.awaiting_grant = False


def stream(fd, emit, wait, speed, newline=False, tab=False):
    decoder = codecs.getincrementaldecoder('utf-8')('strict')
    due = 0
    while True:
        wait(3600, fd)  # wakes on stdin or revocation, with no idle polling
        data = os.read(fd, 256)
        text = decoder.decode(data, final=not data)
        for char in text:
            op, key = action(char, newline, tab)
            wait(max(0, due - time.monotonic()))
            emit(op, **({'keys': key} if op == 'shortcut' else {'key': key}))
            due = time.monotonic() + 1 / speed
        if not data:
            return


def positive(value):
    number = float(value)
    if not math.isfinite(number) or not 0 < number <= 20:
        raise argparse.ArgumentTypeError('must be finite and greater than 0, at most 20')
    return number


def delay(value):
    number = float(value)
    if not math.isfinite(number) or not 0 <= number <= 3600:
        raise argparse.ArgumentTypeError('must be finite, between 0 and 3600')
    return number


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('device', help='verified physical authorization device ID')
    runtime = Path(os.environ.get('XDG_RUNTIME_DIR', Path.home() / '.cache'))
    parser.add_argument('--socket', default=str(runtime / 'afsun/external.sock'),
                        help='external API endpoint only')
    parser.add_argument('--chars-per-second', type=positive, default=10,
                        help='maximum characters/s, 0 < N <= 20 (default 10)')
    parser.add_argument('--start-delay', type=delay, default=8,
                        help='focus delay after approval, seconds (default 8)')
    parser.add_argument('--allow-newline', action='store_true', help='type LF as Enter')
    parser.add_argument('--allow-tab', action='store_true', help='type tab as Tab')
    parser.add_argument('--dry-run', action='store_true', help='print actions, never connect')
    args = parser.parse_args()
    api = None
    cancellation = Cancellation()
    signal.signal(signal.SIGINT, cancellation.request)
    signal.signal(signal.SIGTERM, cancellation.request)
    try:
        if args.dry_run:
            def wait(seconds=0, input_fd=None):
                cancellation.check()
                readers = [cancellation.read_fd]
                if input_fd is not None:
                    readers.append(input_fd)
                timeout = None if input_fd is not None else max(0, seconds)
                ready = select.select(readers, [], [], timeout)[0]
                if cancellation.read_fd in ready:
                    cancellation.check()
            def emit(op, **fields):
                print(json.dumps(dict(op=op, **fields)), flush=True)
        else:
            api = API(args.socket, cancellation)
            api.establish(args.device)
            print('Focus an empty editor during the start delay.', file=sys.stderr, flush=True)
            api.wait(args.start_delay)
            wait = api.wait
            def emit(op, **fields):
                api.request(op, session=api.session, **fields)
        stream(sys.stdin.fileno(), emit, wait, args.chars_per_second,
               args.allow_newline, args.allow_tab)
        return 0
    except (OSError, ValueError, RuntimeError, KeyboardInterrupt) as error:
        print('Keyboard stream stopped:', str(error) or 'cancelled', file=sys.stderr)
        return 1
    finally:
        if api:
            api.close()
        cancellation.close()
        sys.stdin.close()


if __name__ == '__main__':
    sys.exit(main())
