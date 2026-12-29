import importlib.util
import json
import os
from pathlib import Path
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
                ready = threading.Event()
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
                                    ready.set()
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
                    self.assertTrue(ready.wait(2))
                    process.send_signal(__import__('signal').SIGINT if mode == 'interrupt' else __import__('signal').SIGTERM)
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
        with patch.object(k.select, 'select', return_value=([9], [], [])) as select_call:
            api.wait(3600, 9)
        self.assertIsNone(select_call.call_args.args[3])

    def test_non_object_reply_fails_cleanly(self):
        api = object.__new__(k.API)
        api.buffer = b'[]\n'
        api.reply_timeout = .1
        with self.assertRaises(RuntimeError):
            api.receive()
