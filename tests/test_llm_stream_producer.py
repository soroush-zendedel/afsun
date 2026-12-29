import importlib.util
import io
import json
from pathlib import Path
import signal
import subprocess
import sys
import threading
import unittest
from http.server import BaseHTTPRequestHandler, HTTPServer

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location('llm_producer', ROOT / 'examples/llm_stream_producer.py')
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)


class ProducerTests(unittest.TestCase):
    def test_loopback_endpoint_and_timeouts(self):
        self.assertEqual(m.endpoint('http://127.0.0.1:8089/v1/chat/completions')[1], 8089)
        self.assertEqual(m.endpoint('http://[::1]:8089/v1/chat/completions')[0], '::1')
        for url in ['https://example.com', 'http://example.com', 'http://user:pass@localhost', 'http://localhost:bad']:
            with self.assertRaises(Exception):
                m.endpoint(url)
        for value in ['0', 'nan', 'inf', '301']:
            with self.assertRaises(Exception):
                m.positive(value)

    def test_sse_comments_multiline_done_and_eof(self):
        response = io.BytesIO(b':heartbeat\r\ndata: {\r\ndata: "x":1}\r\n\r\ndata: [DONE]\n\n')
        self.assertEqual(list(m.events(response)), ['{\n"x":1}', '[DONE]'])
        self.assertEqual(list(m.events(io.BytesIO(b'data: partial'))), ['partial'])
        self.assertEqual(list(m.events(io.BytesIO(b''))), [])

    def test_bounded_events_and_encoding(self):
        for value in [b'data: ' + b'x' * m.LIMIT, b'data: ' + b'x' * 40000 + b'\ndata: ' + b'x' * 40000 + b'\n\n', b'data: \xff\n']:
            with self.assertRaises(ValueError):
                list(m.events(io.BytesIO(value)))

    def endpoint_server(self, status=200, payload=None):
        owner = self
        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass
            def do_POST(self):
                request = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
                owner.assertEqual(request['messages'][0]['content'], 'private prompt')
                owner.assertTrue(request['stream'])
                self.send_response(status)
                self.send_header('Content-Type', 'text/event-stream')
                self.end_headers()
                content = payload if payload is not None else (
                    b'data: {"choices":[{"delta":{"role":"assistant"}}]}\n\n'
                    b'data: {"choices":[{"delta":{"content":"Hello "}}]}\n\n'
                    b'data: {"choices":[{"delta":{"content":"world"}}]}\n\n'
                    b'data: [DONE]\n\n')
                # Fragment the response at arbitrary byte boundaries.
                try:
                    for byte in content:
                        self.wfile.write(bytes([byte]))
                    self.wfile.flush()
                except (BrokenPipeError, ConnectionResetError):
                    pass
        server = HTTPServer(('127.0.0.1', 0), Handler)
        worker = threading.Thread(target=server.handle_request)
        worker.start()
        return server, worker

    def test_actual_http_stream_and_no_text_logging(self):
        server, worker = self.endpoint_server()
        try:
            result = subprocess.run([sys.executable, '-B', str(ROOT / 'examples/llm_stream_producer.py'),
                                     '--endpoint', f'http://127.0.0.1:{server.server_port}/v1/chat/completions',
                                     '--prompt', 'private prompt'], capture_output=True, timeout=3)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stdout, b'Hello world')
            self.assertEqual(result.stderr, b'')
        finally:
            worker.join(2)
            server.server_close()

    def test_http_and_content_errors(self):
        for status, payload in [(403, b''), (200, b'data: {"error":"private details"}\n\n'),
                                (200, b'data: []\n\n'), (200, b'data: {"choices":[{"delta":{"content":42}}]}\n\n')]:
            server, worker = self.endpoint_server(status, payload)
            try:
                with self.assertRaises(ValueError):
                    list(m.generate(('127.0.0.1', server.server_port, '/'), 'private prompt', 'local', 1))
            finally:
                worker.join(2)
                server.server_close()

    def test_manual_gate_defers_connection_and_cancellation(self):
        for sig in [signal.SIGINT, signal.SIGTERM]:
            process = subprocess.Popen([sys.executable, '-B', str(ROOT / 'examples/llm_stream_producer.py'),
                                        '--prompt', 'private prompt', '--wait-for-start'],
                                       stdout=subprocess.PIPE, stderr=subprocess.PIPE)
            line = process.stderr.readline()
            self.assertIn(b'waiting for SIGUSR1', line)
            process.send_signal(sig)
            stdout, stderr = process.communicate(timeout=2)
            self.assertEqual(stdout, b'')
            self.assertNotEqual(process.returncode, 0)
            self.assertNotIn(b'private prompt', stderr)

    def test_broken_downstream(self):
        server, worker = self.endpoint_server()
        try:
            process = subprocess.Popen([sys.executable, '-B', str(ROOT / 'examples/llm_stream_producer.py'),
                                        '--endpoint', f'http://127.0.0.1:{server.server_port}/', '--prompt', 'private prompt'],
                                       stdout=subprocess.PIPE, stderr=subprocess.PIPE)
            process.stdout.close()
            self.assertNotEqual(process.wait(timeout=3), 0)
            self.assertIn(b'downstream closed', process.stderr.read())
            process.stderr.close()
        finally:
            worker.join(2)
            server.server_close()

    def test_manual_start_signal_releases_generation(self):
        server, worker = self.endpoint_server()
        process = subprocess.Popen([sys.executable, '-B', str(ROOT / 'examples/llm_stream_producer.py'),
                                    '--endpoint', f'http://127.0.0.1:{server.server_port}/',
                                    '--prompt', 'private prompt', '--wait-for-start', '--start-delay', '.01'],
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        try:
            self.assertIn(b'waiting for SIGUSR1', process.stderr.readline())
            self.assertTrue(worker.is_alive())
            process.send_signal(signal.SIGUSR1)
            stdout, stderr = process.communicate(timeout=3)
            self.assertEqual(stdout, b'Hello world')
            self.assertEqual(process.returncode, 0, stderr)
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()
            worker.join(2)
            server.server_close()

    def test_network_timeout_is_bounded(self):
        import socket
        listener = socket.socket()
        listener.bind(('127.0.0.1', 0))
        listener.listen()
        try:
            # Accept no requests. The connected TCP socket has no HTTP response.
            with self.assertRaises(TimeoutError):
                list(m.generate(('127.0.0.1', listener.getsockname()[1], '/'), 'private prompt', 'local', .05))
        finally:
            listener.close()
