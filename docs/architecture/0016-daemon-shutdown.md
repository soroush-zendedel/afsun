# Architecture decision 0016: bounded Bluetooth reads and shutdown ordering

## Context

An owner-reported daemon could hold the per-user lifecycle lock while the
control socket stopped answering. A short approved GDB attachment showed the
Bluetooth worker blocked in zbus `Proxy::get_property` while reading the
BlueZ `Connected` property. The configured connection method timeout did not
bound this wait: in the locked zbus implementation, lazy property-cache
initialization can issue an initial `GetAll` through a raw call path outside
that timeout.

Separately, managed session destruction can wait for a transport worker. If
the daemon waits for that destruction before sending output ownership
releases, a still-held synthetic key or button can remain active during the
wait.

## Decisions

1. BlueZ property proxies use `CacheProperties::No`. Property reads therefore
   use the configured timeout-bound request path rather than awaiting lazy
   cache initialization. This does not change pairing or radio state.
2. On shutdown the daemon stops dispatching input and repeat/cycle deadlines,
   releases legacy and Fleet-owned synthetic controls and sends synchronized
   output frames, then drops hardware sessions. The socket and lifecycle lock
   remain owned until session cleanup finishes. Startup does not bypass that
   lock.
3. Engine release cancels pending repeat and cycle state. Input arriving after
   shutdown begins cannot produce a new action or timer output.

## Evidence

Offline regression tests use simulated sessions, including a deliberately
slow session destructor. They verify that main and keypad Enter release
events are emitted before session destruction, late physical releases do not
re-press output, and repeat timers cannot fire after release begins. A unit
test pins the no-cache BlueZ proxy behavior and method timeout.

The owner subsequently reported successful physical shutdown and restart
cycles, with Enter and keypad Enter no longer stuck. Four reported stop
durations were 254 ms, 282 ms, 256 ms, and 256 ms. Those measurements are
owner-reported physical observations, not CI timing guarantees. CI does not
exercise a real BlueZ daemon or every disconnect/failure mode.

The repeated blank terminal lines observed before the fix were consistent
with a synthetic Enter held down and repeating. The original physical input
ordering was not traced, so that exact explanation remains an inference.

## Limitations

Each BlueZ method request is timeout-bound, while total teardown may include
multiple transport operations. Unavailable BlueZ can still make cleanup take
longer than a healthy local session. The daemon keeps the lifecycle lock
until cleanup ends; it does not permit a competing daemon to start against
live sessions. Bluetooth reconnection and adapter recovery remain the
operating system's responsibility.
