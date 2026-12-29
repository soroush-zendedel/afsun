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

    def __init__(self, path):
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.settimeout(70)
        self.buffer = b''
        self.reply_timeout = 70
        self.session = None
        self.next_operation = 0
        try:
            self.sock.connect(path)
        except BaseException:
            self.sock.close()
            raise

    def receive(self):
        deadline = time.monotonic() + self.reply_timeout
        while b'\n' not in self.buffer:
            left = deadline - time.monotonic()
            if left <= 0 or not select.select([self.sock], [], [], max(0, left))[0]:
                raise TimeoutError('API reply timeout')
            chunk = self.sock.recv(2049 - len(self.buffer))
            if not chunk:
                raise RuntimeError('external session disconnected')
            self.buffer += chunk
            if len(self.buffer) > 2048:
                raise RuntimeError('oversized API reply')
        line, self.buffer = self.buffer.split(b'\n', 1)
        reply = json.loads(line)
        if not isinstance(reply, dict):
            raise RuntimeError('invalid API reply')
        if reply.get('v') != 1 or reply.get('ok') is not True:
            raise RuntimeError(reply.get('error', 'invalid API reply'))
        return reply

    def wait(self, seconds=0, input_fd=None):
        deadline = time.monotonic() + seconds
        while True:
            ready = select.select([self.sock] + ([] if input_fd is None else [input_fd]),
                                  [], [], None if input_fd is not None else max(0, deadline - time.monotonic()))[0]
            if self.buffer or self.sock in ready:
                self.receive()  # unsolicited revocation or EOF must stop the stream
                raise RuntimeError('unexpected API message')
            if input_fd in ready:
                return
            if time.monotonic() >= deadline:
                return

    def request(self, op, **fields):
        # 20 operations/s leaves margin below the daemon's 32/s window.
        self.wait(max(0, self.next_operation - time.monotonic()))
        self.sock.sendall(json.dumps(dict(v=1, op=op, **fields)).encode() + b'\n')
        self.next_operation = time.monotonic() + .05
        return self.receive()

    def establish(self, device):
        pending = self.request('open', device=device, capability='keyboard')
        print('Compare and manually approve this code in Afsun:', pending['pending'],
              file=sys.stderr, flush=True)
        grant = self.receive()
        if grant.get('capabilities') != ['keyboard'] or not grant.get('session'):
            raise RuntimeError('invalid keyboard grant')
        self.session = grant['session']
        if self.request('capabilities', session=self.session).get('capabilities') != ['keyboard']:
            raise RuntimeError('keyboard capability missing')

    def close(self):
        try:
            self.reply_timeout = .5
            self.sock.settimeout(.5)
            if self.session:
                self.request('release_all', session=self.session)
            self.request('close')
        except (OSError, ValueError, RuntimeError):
            pass
        finally:
            self.sock.close()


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
    try:
        if args.dry_run:
            def wait(seconds=0, input_fd=None):
                if input_fd is not None:
                    select.select([input_fd], [], [])
            def emit(op, **fields):
                print(json.dumps(dict(op=op, **fields)), flush=True)
        else:
            api = API(args.socket)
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
        sys.stdin.close()


def terminate(_signum, _frame):
    raise KeyboardInterrupt


if __name__ == '__main__':
    signal.signal(signal.SIGTERM, terminate)
    sys.exit(main())
