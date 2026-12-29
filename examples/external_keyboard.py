"""Exercise Afsun's experimental keyboard socket with an empty editor focused."""

import argparse
import json
import os
from pathlib import Path
import socket
import time


def run():
    runtime = Path(os.environ.get("XDG_RUNTIME_DIR", Path.home() / ".cache"))
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("device", help="enrolled authorization device ID")
    parser.add_argument("--socket", default=str(runtime / "afsun/external.sock"))
    parser.add_argument("--wait-for-revocation", action="store_true")
    args = parser.parse_args()
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(70)
        sock.connect(args.socket)
        with sock.makefile("rb") as reader:
            def receive():
                line = reader.readline(2049)
                if not line:
                    raise RuntimeError("session closed by daemon")
                reply = json.loads(line)
                if not reply["ok"]:
                    raise RuntimeError(reply["error"])
                return reply

            def request(op, **fields):
                data = json.dumps(dict(v=1, op=op, **fields))
                sock.sendall(data.encode() + b"\n")
                return receive()

            pending = request("open", capability="keyboard", device=args.device)
            print("Compare this code in Afsun before approving:", pending["pending"],
                  flush=True)
            session = receive()["session"]
            granted = request("capabilities", session=session)["capabilities"]
            print("Granted", granted)
            if granted != ["keyboard"]:
                raise RuntimeError("unexpected capabilities")
            print("Focus an empty text editor now. Sending A, B and Shift+C in 8 seconds.",
                  flush=True)
            time.sleep(8)
            # Check the grant after the focus delay, before submitting any keys.
            request("capabilities", session=session)
            request("tap", session=session, key="A")
            request("press", session=session, key="B")
            request("release", session=session, key="B")
            request("shortcut", session=session, keys="Shift+C")
            request("release_all", session=session)
            if args.wait_for_revocation:
                print("Disconnect the authorization device within 60 seconds.",
                      flush=True)
                receive()  # Afsun sends authorization_revoked and closes the stream.
            else:
                request("close")
                print("Session closed")


if __name__ == "__main__":
    try:
        run()
    except (OSError, RuntimeError) as error:
        raise SystemExit(f"Afsun external input: {error}") from None
