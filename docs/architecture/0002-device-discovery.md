# 0002. Read-only input inventory and driver boundary

Stage 1 adds a library API alongside the existing drivers. Keep discovery
independent of configuration, output and the UI. Read sysfs metadata only.
Return partial results with diagnostics when entries disappear or cannot
be read. A snapshot says nothing about permission to open an event stream.

Group event interfaces by the nearest USB device for USB input, otherwise
by HID parent or individual input directory. Grouping describes topology
within one scan. A receiver can represent several peripherals. Preserve
each interface and require driver verification before use.

Keep transient nodes separate from identity. Prefer a serial or unique ID
scoped by bus and model. Report physical location as weaker evidence that
can change on a port move. Treat missing evidence and collisions explicitly.
Never treat a snapshot as authorization to reconnect.

Drivers verify candidates and return sessions producing normalized control
events. The session owns hardware resources and releases them on drop.
The caller must release synthetic output on loss. Keep the existing engine
output events separate from these input events.

## Implementation and development

Use `hardware::inventory::scan()` for a local snapshot or `scan_sysfs(root)`
for a fixture containing `class/input/eventN/device` links. Failure to list
the class is an I/O error. Check `Inventory::issues` for individual paths
and error kinds before relying on a partial inventory. Rescan after changes.
Only event interfaces are inventoried. Raw HID verification remains with
the existing remote code.

A candidate requires bus, vendor, product and either a serial (USB serial
or input uniq) or location. USB location omits the interface suffix
`/inputN`. Duplicate candidates are all ambiguous, even when a duplicated
serial appears at different ports. Original interface attributes remain
available for inspection. No candidate guarantees uniqueness across scans.

Capabilities preserve Linux event, key, button and axis codes. Bitmap words
use the native word width. An unavailable bitmap differs from a zero bitmap.
Wheel discovery combines regular and high-resolution axes by direction.
Drivers must resolve overlapping reports and map device-specific controls.
Device type cannot be inferred reliably from a single advertised key.

Run `cargo test --frozen --test inventory` for synthetic topology tests.
The next stage is an adapter for the existing remote with descriptor
verification, report replay parity and disconnect cleanup tests.
