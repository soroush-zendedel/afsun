"""Emit original text in uneven chunks. No model or external dependencies."""
import sys
import time

try:
    for chunk, delay in [('A little ', .2), ('light', 1.1), (' moves ', .1),
                         ('across ', .8), ('the page.', 1.5)]:
        sys.stdout.write(chunk)
        sys.stdout.flush()
        time.sleep(delay)
except (BrokenPipeError, KeyboardInterrupt):
    sys.exit(1)
