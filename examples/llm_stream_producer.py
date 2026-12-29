"""Optional local OpenAI-compatible SSE producer. Generated text goes to stdout.

No model download or inference is performed. Pipe into keyboard_stream.py only
with an empty editor focused. --wait-for-start gates the HTTP request until
SIGUSR1, so a person can approve keyboard access before generation starts.
"""

import argparse
import http.client
import ipaddress
import json
import math
import os
import signal
import sys
import time
from urllib.parse import urlsplit

LIMIT = 65536


def endpoint(value):
    url = urlsplit(value)
    if url.scheme != 'http' or url.username or url.password or url.fragment:
        raise argparse.ArgumentTypeError('use an HTTP loopback endpoint without credentials')
    host = url.hostname
    try:
        local = host == 'localhost' or ipaddress.ip_address(host).is_loopback
        port = url.port or 80
    except (ValueError, TypeError):
        local = False
    if not local:
        raise argparse.ArgumentTypeError('endpoint must use localhost or a loopback IP')
    return host, port, (url.path or '/v1/chat/completions') + ('?' + url.query if url.query else '')


def positive(value):
    number = float(value)
    if not math.isfinite(number) or not 0 < number <= 300:
        raise argparse.ArgumentTypeError('timeout must be finite, greater than 0 and at most 300 seconds')
    return number


def events(response):
    """Bound each SSE line and accumulated event, including fragmented reads."""
    data = []
    size = 0
    while True:
        line = response.readline(LIMIT + 1)
        if len(line) > LIMIT:
            raise ValueError('SSE line too large')
        if not line:
            if data:
                yield '\n'.join(data)
            return
        line = line.decode('utf-8', errors='strict').rstrip('\r\n')
        if not line:
            if data:
                yield '\n'.join(data)
            data, size = [], 0
        elif line.startswith('data:'):
            value = line[5:].removeprefix(' ')
            size += len(value.encode('utf-8')) + 1
            if size > LIMIT:
                raise ValueError('SSE event too large')
            data.append(value)


def generate(destination, prompt, model, timeout):
    host, port, path = destination
    connection = http.client.HTTPConnection(host, port, timeout=timeout)
    try:
        body = json.dumps({'model': model, 'messages': [{'role': 'user', 'content': prompt}],
                           'stream': True, 'max_tokens': 256}).encode()
        connection.request('POST', path, body, {'Content-Type': 'application/json',
                                              'Accept': 'text/event-stream'})
        response = connection.getresponse()
        if response.status != 200:
            raise ValueError(f'HTTP status {response.status}')
        if response.getheader('Content-Type', '').split(';')[0].strip() != 'text/event-stream':
            raise ValueError('expected text/event-stream response')
        for event in events(response):
            if event == '[DONE]':
                return
            item = json.loads(event)
            if not isinstance(item, dict) or 'error' in item:
                raise ValueError('endpoint reported an invalid response or error')
            choices = item.get('choices', [])
            if not isinstance(choices, list):
                raise ValueError('invalid choices')
            if not choices:  # final usage event
                continue
            choice = choices[0]
            if not isinstance(choice, dict) or not isinstance(choice.get('delta', {}), dict):
                raise ValueError('invalid text delta')
            text = choice.get('delta', {}).get('content')
            if text is not None:
                if not isinstance(text, str):
                    raise ValueError('non-text content')
                yield text
    finally:
        connection.close()


def cancel(_signum, _frame):
    raise KeyboardInterrupt


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--endpoint', type=endpoint,
                        default=endpoint('http://127.0.0.1:8089/v1/chat/completions'))
    parser.add_argument('--prompt', required=True, help='prompt, never logged by this client')
    parser.add_argument('--model', default='local', help='model alias configured by your server')
    parser.add_argument('--timeout', type=positive, default=30, help='network inactivity timeout, default 30s')
    parser.add_argument('--wait-for-start', action='store_true', help='wait for SIGUSR1 before HTTP request')
    parser.add_argument('--start-delay', type=positive, default=10,
                        help='focus delay after start signal, default 10s (used with --wait-for-start)')
    args = parser.parse_args()
    if len(args.prompt.encode('utf-8')) > LIMIT:
        parser.error('prompt exceeds 65536 bytes')
    try:
        if args.wait_for_start:
            # Block before printing PID so an early signal remains pending.
            previous = signal.pthread_sigmask(signal.SIG_BLOCK, {signal.SIGUSR1})
            try:
                print(f'Producer PID {os.getpid()} waiting for SIGUSR1 after keyboard approval.',
                      file=sys.stderr, flush=True)
                while signal.sigtimedwait({signal.SIGUSR1}, .2) is None:
                    pass
            finally:
                signal.pthread_sigmask(signal.SIG_SETMASK, previous)
            print('Generation starts after focus delay.', file=sys.stderr, flush=True)
            time.sleep(args.start_delay)
        for text in generate(args.endpoint, args.prompt, args.model, args.timeout):
            sys.stdout.write(text)
            sys.stdout.flush()
        return 0
    except BrokenPipeError:
        # Avoid a second BrokenPipeError during interpreter stdout flushing.
        os.dup2(os.open(os.devnull, os.O_WRONLY), sys.stdout.fileno())
        print('LLM producer stopped: downstream closed', file=sys.stderr)
        return 1
    except (OSError, ValueError, http.client.HTTPException, KeyboardInterrupt):
        print('LLM producer stopped: cancelled, invalid response or endpoint unavailable', file=sys.stderr)
        return 1


if __name__ == '__main__':
    signal.signal(signal.SIGTERM, cancel)
    signal.signal(signal.SIGINT, cancel)
    sys.exit(main())
