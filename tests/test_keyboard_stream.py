import importlib.util
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location('keyboard_stream', ROOT / 'examples/keyboard_stream.py')
k = importlib.util.module_from_spec(spec)
spec.loader.exec_module(k)


class StreamingTests(unittest.TestCase):
    @staticmethod
    def wait_for_stderr(process, marker, timeout=3):
        deadline = time.monotonic() + timeout
        lines = []
        pending = getattr(process, '_stderr_pending', b'')
        while time.monotonic() < deadline:
            while b'\n' in pending:
                line, pending = pending.split(b'\n', 1)
                line += b'\n'
                lines.append(line)
                if marker in line.decode(errors='replace'):
                    process._stderr_pending = pending
                    return lines
            ready = __import__('select').select([process.stderr.fileno()], [], [],
                                                 max(0, deadline - time.monotonic()))[0]
            if not ready:
                break
            chunk = os.read(process.stderr.fileno(), 4096)
            if not chunk:
                break
            pending += chunk
        process._stderr_pending = pending
        raise AssertionError(f'client did not report {marker!r}: {lines!r}')

    def test_all_printable_ascii(self):
        for code in range(32, 127):
            op, key = k.action(chr(code))
            self.assertIn(op, ['tap', 'shortcut'])
            self.assertTrue(key)
        self.assertEqual(k.action('A'), ('shortcut', 'Shift+A'))
        self.assertEqual(k.action('a'), ('tap', 'A'))
        self.assertEqual(k.action('!'), ('shortcut', 'Shift+1'))
        self.assertEqual(k.action('\\'), ('tap', 'BACKSLASH'))

    def test_controls_and_unicode(self):
        for char in ['\n', '\t', '\r', '\x03', 'ش', 'é']:
            with self.assertRaises(ValueError):
                k.action(char)
        self.assertEqual(k.action('\n', True), ('tap', 'ENTER'))
        self.assertEqual(k.action('\t', tab=True), ('tap', 'TAB'))
        self.assertEqual([k.action(c) for c in 'Ctrl+C'], [
            ('shortcut', 'Shift+C'), ('tap', 'T'), ('tap', 'R'),
            ('tap', 'L'), ('shortcut', 'Shift+EQUAL'), ('shortcut', 'Shift+C')])

    def test_fragmented_stream_before_eof_and_bounded_reads(self):
        output = []
        def emit(op, **fields):
            output.append((op, fields))
        def wait(*args):
            pass
        with patch.object(k.os, 'read', side_effect=[b'a', b'B', b'!', b'']) as read:
            k.stream(9, emit, wait, 10)
        self.assertEqual([x[1] for x in output], [{'key': 'A'}, {'keys': 'Shift+B'}, {'keys': 'Shift+1'}])
        self.assertTrue(all(call.args == (9, 256) for call in read.call_args_list))
        r, w = os.pipe()
        os.write(w, b'x')
        seen = threading.Event()
        worker = threading.Thread(target=lambda: k.stream(r, lambda *a, **kw: seen.set(),
                                  lambda seconds, fd=None: __import__('select').select([fd], [], []) if fd else None, 10))
        worker.start()
        self.assertTrue(seen.wait(1))
        os.close(w)
        worker.join(1)
        os.close(r)
        self.assertFalse(worker.is_alive())

    def test_incremental_decoding_and_invalid_utf8(self):
        for chunks, exception in [([b'\xc3', b'\xa9'], ValueError),
                                  ([b'\xff'], UnicodeDecodeError),
                                  ([b'\xc3', b''], UnicodeDecodeError)]:
            with patch.object(k.os, 'read', side_effect=chunks):
                with self.assertRaises(exception):
                    k.stream(9, lambda *a, **kw: self.fail(), lambda *a: None, 10)

    def test_pacing_and_speed_validation(self):
        waits = []
        with patch.object(k.os, 'read', side_effect=[b'ab', b'']), patch.object(k.time, 'monotonic', return_value=100):
            k.stream(9, lambda *a, **kw: None, lambda *args: waits.append(args), 10)
        self.assertAlmostEqual(waits[2][0], .1)
        for value in ['nan', 'inf', '0', '-1', '21']:
            with self.assertRaises(Exception):
                k.positive(value)

    def test_fake_endpoint_lifecycle(self):
        for mode in ['eof', 'delay-revoke', 'stream-revoke', 'reject', 'disconnect', 'interrupt', 'terminate']:
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as root:
                listener = socket.socket(socket.AF_UNIX)
                path = root + '/external.sock'
                listener.bind(path)
                listener.listen(1)
                operations = []
                cleanup = threading.Event()
                def server():
                    conn, _ = listener.accept()
                    with conn, conn.makefile('rb') as reader:
                        def send(**data):
                            conn.sendall(json.dumps(dict(v=1, **data)).encode() + b'\n')
                        try:
                            for line in reader:
                                request = json.loads(line)
                                operations.append(request['op'])
                                op = request['op']
                                if op == 'open':
                                    if mode == 'reject':
                                        send(ok=False, error='disabled')
                                        return
                                    send(ok=True, pending='approval')
                                    send(ok=True, session='session', capabilities=['keyboard'])
                                elif op == 'capabilities':
                                    send(ok=True, capabilities=['keyboard'])
                                    if mode in ['delay-revoke', 'disconnect']:
                                        time.sleep(.1)
                                        if mode == 'delay-revoke':
                                            send(ok=False, error='authorization_revoked')
                                        return
                                elif op in ['tap', 'shortcut'] and mode == 'stream-revoke':
                                    send(ok=False, error='authorization_revoked')
                                    return
                                else:
                                    send(ok=True)
                                    if op in ['release_all', 'close']:
                                        cleanup.set()
                                    if op == 'close':
                                        return
                        except (BrokenPipeError, ConnectionResetError):
                            pass
                thread = threading.Thread(target=server)
                thread.start()
                process = subprocess.Popen([sys.executable, '-B', str(ROOT / 'examples/keyboard_stream.py'),
                                            'device', '--socket', path, '--start-delay',
                                            '2' if mode == 'delay-revoke' else '0'],
                                           stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
                if mode in ['interrupt', 'terminate']:
                    self.wait_for_stderr(process, 'Focus an empty editor')
                    process.send_signal(__import__('signal').SIGINT if mode == 'interrupt' else __import__('signal').SIGTERM)
                    self.assertTrue(cleanup.wait(2))
                    out, err = process.communicate(timeout=3)
                else:
                    out, err = process.communicate(b'abc', timeout=4)
                thread.join(2)
                listener.close()
                self.assertFalse(thread.is_alive())
                self.assertEqual(out, b'')
                if mode == 'eof':
                    self.assertEqual(process.returncode, 0, err)
                    self.assertEqual(operations[-2:], ['release_all', 'close'])
                    self.assertEqual(operations.count('tap'), 3)
                else:
                    self.assertNotEqual(process.returncode, 0)
                    self.assertLessEqual(operations.count('tap'), 1)
                    if mode in ['interrupt', 'terminate']:
                        self.assertEqual(operations[-2:], ['release_all', 'close'])
                self.assertEqual(operations.count('open'), 1)

    def test_sigterm_cleanup_uses_protocol_barriers(self):
        scenarios = [
            'open-reply', 'before-approval', 'approval-race', 'after-grant',
            'capabilities-reply', 'broken-capabilities',
            'focus-delay', 'active-stream', 'session-cleanup',
        ]
        for scenario in scenarios:
            with self.subTest(scenario=scenario), tempfile.TemporaryDirectory() as root:
                listener = socket.socket(socket.AF_UNIX)
                path = root + '/external.sock'
                listener.bind(path)
                listener.listen(1)
                operations = []
                events = {name: threading.Event() for name in [
                    'open', 'allow_open', 'pending', 'grant', 'capabilities', 'allow_capabilities', 'tap',
                    'allow_tap', 'release_all', 'allow_cleanup', 'closed', 'disconnected']}

                def server():
                    conn, _ = listener.accept()
                    try:
                        with conn, conn.makefile('rb') as reader:
                            def send(**data):
                                conn.sendall(json.dumps(dict(v=1, **data)).encode() + b'\n')
                            for line in reader:
                                request = json.loads(line)
                                op = request['op']
                                operations.append(op)
                                if op == 'open':
                                    events['open'].set()
                                    if scenario == 'open-reply':
                                        events['allow_open'].wait(2)
                                    send(ok=True, pending='approval')
                                    events['pending'].set()
                                    if scenario not in ('before-approval', 'approval-race'):
                                        send(ok=True, session='session', capabilities=['keyboard'])
                                        events['grant'].set()
                                elif op == 'capabilities':
                                    events['capabilities'].set()
                                    if scenario in ('after-grant', 'capabilities-reply', 'broken-capabilities'):
                                        events['allow_capabilities'].wait(2)
                                    if scenario == 'broken-capabilities':
                                        return
                                    send(ok=True, capabilities=['keyboard'])
                                elif op in ('tap', 'shortcut'):
                                    events['tap'].set()
                                    if scenario == 'active-stream':
                                        events['allow_tap'].wait(2)
                                    send(ok=True)
                                elif op == 'release_all':
                                    events['release_all'].set()
                                    if scenario == 'session-cleanup':
                                        events['allow_cleanup'].wait(2)
                                    send(ok=True)
                                elif op == 'cancel':
                                    events['closed'].set()
                                    if scenario == 'approval-race':
                                        send(ok=True, session='session', capabilities=['keyboard'])
                                    send(ok=True, closed=True)
                                    return
                                elif op == 'close':
                                    events['closed'].set()
                                    send(ok=True, closed=True)
                                    return
                    except (BrokenPipeError, ConnectionResetError, OSError):
                        pass
                    finally:
                        events['disconnected'].set()

                thread = threading.Thread(target=server, daemon=True)
                thread.start()
                start_delay = '30' if scenario == 'focus-delay' else '0'
                process = subprocess.Popen(
                    [sys.executable, '-B', str(ROOT / 'examples/keyboard_stream.py'),
                     'device', '--socket', path, '--start-delay', start_delay],
                    stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)

                if scenario == 'open-reply':
                    self.assertTrue(events['open'].wait(2))
                elif scenario in ('before-approval', 'approval-race'):
                    self.assertTrue(events['pending'].wait(2))
                    self.wait_for_stderr(process, 'Compare and manually approve')
                elif scenario == 'after-grant':
                    self.assertTrue(events['grant'].wait(2))
                    self.wait_for_stderr(process, 'External keyboard session authorized')
                    # The diagnostic follows consumption of the grant. Wait
                    # for the next protocol barrier so SIGTERM is delivered
                    # with a well-defined capabilities request in flight.
                    self.assertTrue(events['capabilities'].wait(2), scenario)
                elif scenario in ('capabilities-reply', 'broken-capabilities'):
                    self.assertTrue(events['capabilities'].wait(2))
                else:
                    self.wait_for_stderr(process, 'Focus an empty editor')

                if scenario == 'active-stream':
                    process.stdin.write(b'abc')
                    process.stdin.flush()
                    self.assertTrue(events['tap'].wait(2))
                elif scenario == 'session-cleanup':
                    process.stdin.close()
                    process.stdin = None
                    self.assertTrue(events['release_all'].wait(2))

                process.send_signal(signal.SIGTERM)
                if scenario == 'open-reply':
                    events['allow_open'].set()
                if scenario in ('after-grant', 'capabilities-reply'):
                    events['allow_capabilities'].set()
                elif scenario == 'broken-capabilities':
                    events['allow_capabilities'].set()
                elif scenario == 'active-stream':
                    events['allow_tap'].set()
                elif scenario == 'session-cleanup':
                    events['allow_cleanup'].set()

                if scenario not in ('open-reply', 'before-approval', 'approval-race',
                                    'broken-capabilities', 'session-cleanup'):
                    if not events['release_all'].wait(2):
                        process.kill()
                        out, err = process.communicate(timeout=2)
                        self.fail(f'{scenario}: no release_all; operations={operations!r}; '
                                  f'stdout={out!r}; stderr={err!r}')
                out, err = process.communicate(timeout=3)
                thread.join(2)
                listener.close()
                self.assertFalse(thread.is_alive(), scenario)
                self.assertEqual(out, b'', scenario)
                if scenario != 'session-cleanup':
                    self.assertNotEqual(process.returncode, 0, err)
                self.assertTrue(events['disconnected'].is_set(), scenario)
                self.assertEqual(operations.count('tap'), int(scenario == 'active-stream'),
                                 f'{scenario}: {operations!r}')
                if scenario == 'broken-capabilities':
                    self.assertNotIn('release_all', operations)
                    self.assertNotIn('close', operations)
                elif scenario in ('open-reply', 'before-approval', 'approval-race'):
                    self.assertNotIn('tap', operations)
                    self.assertNotIn('release_all', operations)
                    self.assertEqual(operations[-1], 'cancel')
                else:
                    self.assertEqual(operations[-2:], ['release_all', 'close'],
                                     f'{scenario}: {operations!r}')

    def test_sigterm_while_waiting_for_stdin_releases_session(self):
        client, server = socket.socketpair()
        read_fd, write_fd = os.pipe()
        cancellation = k.Cancellation()
        api = object.__new__(k.API)
        api.sock = client
        api.buffer = b''
        api.reply_timeout = .5
        api.cancellation = cancellation
        api.session = 'session'
        api.awaiting_grant = False
        api.pending_reply = False
        api.pending_operation = None
        api.protocol_usable = True
        api.revoked = False
        api.next_operation = 0
        operations = []
        select_entered = threading.Event()
        previous_handler = signal.getsignal(signal.SIGTERM)
        original_select = k.select.select

        def daemon():
            with server, server.makefile('rb') as reader:
                for expected in ('release_all', 'close'):
                    request = json.loads(reader.readline())
                    operations.append(request['op'])
                    reply = {'v': 1, 'ok': True}
                    if expected == 'close':
                        reply['closed'] = True
                    server.sendall(json.dumps(reply).encode() + b'\n')

        def tracked_select(readers, *args):
            if read_fd in readers and cancellation.read_fd in readers:
                select_entered.set()
            return original_select(readers, *args)

        def send_signal():
            if select_entered.wait(2):
                os.kill(os.getpid(), signal.SIGTERM)

        server_thread = threading.Thread(target=daemon)
        signal_thread = threading.Thread(target=send_signal)
        try:
            server_thread.start()
            signal.signal(signal.SIGTERM, cancellation.request)
            signal_thread.start()
            with patch.object(k.select, 'select', side_effect=tracked_select):
                with self.assertRaises(k.Cancelled):
                    api.wait(3600, read_fd)
                api.close()
            signal_thread.join(2)
            server_thread.join(2)
            self.assertFalse(signal_thread.is_alive())
            self.assertFalse(server_thread.is_alive())
            self.assertEqual(operations, ['release_all', 'close'])
        finally:
            signal_thread.join(2)
            signal.signal(signal.SIGTERM, previous_handler)
            client.close()
            server.close()
            server_thread.join(2)
            cancellation.close()
            os.close(read_fd)
            os.close(write_fd)

    def test_prequeued_reply_is_resolved_before_session_cleanup(self):
        client, server = socket.socketpair()
        cancellation = k.Cancellation()
        api = object.__new__(k.API)
        api.sock = client
        api.buffer = b''
        api.reply_timeout = .5
        api.cancellation = cancellation
        api.session = 'session'
        api.awaiting_grant = False
        api.pending_reply = True
        api.pending_operation = 'capabilities'
        api.protocol_usable = True
        api.revoked = False
        api.next_operation = 0
        operations = []

        def daemon():
            with server, server.makefile('rb') as reader:
                for expected in ('release_all', 'close'):
                    request = json.loads(reader.readline())
                    operations.append(request['op'])
                    reply = {'v': 1, 'ok': True}
                    if expected == 'close':
                        reply['closed'] = True
                    server.sendall(json.dumps(reply).encode() + b'\n')

        thread = threading.Thread(target=daemon)
        thread.start()
        server.sendall(b'{"v":1,"ok":true,"capabilities":["keyboard"]}\n')
        cancellation.request(signal.SIGTERM, None)
        with self.assertRaises(k.Cancelled):
            api.receive()
        self.assertTrue(api.pending_reply)
        api.close()
        thread.join(2)
        cancellation.close()
        self.assertFalse(thread.is_alive())
        self.assertEqual(operations, ['release_all', 'close'])

    def test_dry_run_never_connects(self):
        result = subprocess.run([sys.executable, '-B', str(ROOT / 'examples/keyboard_stream.py'),
                                 'device', '--socket', '/missing', '--dry-run'],
                                input=b'Ab!', capture_output=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(result.stdout.splitlines()), 3)
        result = subprocess.run([sys.executable, '-B', str(ROOT / 'examples/keyboard_stream.py'),
                                 'device', '--dry-run'], input=b'', capture_output=True)
        self.assertEqual(result.stdout, b'')

    def test_idle_wait_has_no_input_deadline(self):
        api = object.__new__(k.API)
        api.sock = object()
        api.buffer = b''
        api.cancellation = type('CancellationStub', (), {'read_fd': 99, 'cancelled': False})()
        with patch.object(k.select, 'select', return_value=([9], [], [])) as select_call:
            api.wait(3600, 9)
        self.assertIsNone(select_call.call_args.args[3])

    def test_non_object_reply_fails_cleanly(self):
        api = object.__new__(k.API)
        api.buffer = b'[]\n'
        api.reply_timeout = .1
        api.protocol_usable = True
        with self.assertRaises(RuntimeError):
            api.receive()
