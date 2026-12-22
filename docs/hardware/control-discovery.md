# Physical control discovery

## Available now: temporary capture script

Rust bootstrap is blocked by download speed on this host. The temporary Python
tool needs only the system Python standard library (tested on this x86_64 host):

```sh
python3 tools/capture-controls.py
sudo python3 tools/capture-controls.py --seconds 120 | tee /tmp/afsun-controls.log
```

Authenticate sudo in your own terminal. It affects only this diagnostic process.
The Python tool is investigation scaffolding, not an Afsun runtime requirement.
Its evdev decoder uses the native x86_64 input_event layout; other ABIs are
unverified. Raw reports are printed as hex and evdev records as numeric codes.

## Rust diagnostic source: awaiting build validation

Once Rust is installed, build as your ordinary user and run only the diagnostic
with elevation. These Rust commands have not been validated on this host:

```sh
cargo build
./target/debug/afsun discover
sudo ./target/debug/afsun monitor 120 | tee /tmp/afsun-controls.log
```

If Cargo is not in PATH after a rustup installation, run
`export PATH="$HOME/.cargo/bin:$PATH"` in this terminal first.
Generate and commit Cargo.lock after dependency resolution succeeds; subsequent
builds should use `cargo build --locked`.

## Capture behavior and sequence

The monitor opens only USB `28bd:0202` nodes, checks each opened descriptor's
identity, and reads all evdev and hidraw interfaces. It exits on permission
failures, disconnects, or after the duration (1–600 seconds). Ctrl-C stops early.
Discovery uses sysfs without input access. No grabbing, synthetic input, vendor
commands, permission changes, or persistent writes occur.

Existing remote shortcuts continue reaching applications. Use a disposable,
empty terminal or editor; close sensitive documents first. Keep the primary
keyboard and mouse available. Do not run Codex or Cargo under sudo.

When ready, capture the following sequence with two seconds between actions:

1. Leave the remote untouched for five seconds.
2. Press and release each button once, top-to-bottom, left-to-right as viewed
   with the dial at the top. Label their positions in a separate note.
3. Press and release the dial center, if present.
4. Turn the dial three detents clockwise, pause, then three counterclockwise.
5. Hold one button for two seconds and release it.
6. Press two neighboring buttons together, then release them separately.
7. Leave the remote idle until capture ends.

Record approximate elapsed times, physical labels, and unexpected application
effects. Share `/tmp/afsun-controls.log` and the physical notes for analysis.
No live input capture has yet been performed by the agent.

Do not treat an absent event as proof that a control is unsupported. Compare raw
reports, repeat the isolated action, and distinguish release reports from center
button activity. The first mapping should record observed report IDs and bytes,
evdev codes, press/release behavior, and confidence for each control.
