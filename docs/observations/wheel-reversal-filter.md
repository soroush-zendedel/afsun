# Implementation Observation: Wheel Reversal Filter

**Status:** Implemented behavior and recorded evidence. This note explains the
reason for the default and its limits; it is not a claim that every faulty
wheel is repaired.

## Observed behavior

During fast wheel rotation, some devices produced a report in the opposite
direction shortly after a report in the intended direction. The issue had also
been noticed on more than one operating system, suggesting that at least one
mouse may generate the anomalous sequence itself. Afsun cannot establish the
physical cause from input reports alone.

In the MOSART `062a:4101` comparison, all 176 raw wheel values matched standard
evdev values in order. Across two runs, six reversals followed the preceding
event by 7.948–8.019 ms. Some correct steps were also about 8 ms apart. This
means a timing rule cannot distinguish every bad report from a legitimate fast
reversal.

The HP `03f0:094a` sample showed frequent opposite reports, but it was small
and did not prove that timing filtering would correct the mouse. The owner also
observed poor HP wheel behavior on an Android device. The device may have a
hardware or encoder issue that software filtering cannot reliably fix.

## Why the default is 10 ms

Afsun uses a 10 ms reversal window as a short, conservative rejection window
for supported mouse wheel streams. Ten milliseconds sits just above the
approximately 8 ms MOSART opposite reports seen in the captures. The intent is
to reject an immediate sign flip while preserving same-direction steps and
reversals that arrive after the window.

The filter is based on timing and direction only. It is not a calibrated
mechanical-debounce model and does not infer a user's intended direction. A
legitimate opposite turn inside the window can be discarded. A faulty report
after the window will pass. Increasing the window can hide more quick false
reversals, but can also make deliberate rapid direction changes feel delayed
or disappear.

## Implemented behavior

The configured `wheel_reversal_ms` defaults to `10` for new configurations and
is also present in the shipped example configuration. For each vertical wheel
stream, Afsun compares an event with the last **accepted** event:

- Same-direction reports pass immediately and become the new accepted
  baseline.
- An opposite-direction report is rejected only when its gap from that
  baseline is strictly less than the configured window.
- A rejected report does not move the baseline.
- An opposite report at exactly 10 ms, or later, passes and becomes the new
  baseline.
- A value of `0` disables time-window rejection.

The normal and high-resolution vertical wheel event codes (8 and 11) use
separate filter state in the live wheel proxy. `afsun check hp` and
`afsun check mosart` currently preview the standard vertical stream (code 8)
without grabbing the mouse or changing desktop input. The separate `afsun
wheel` live proxy grabs the selected mouse and forwards its input through a
virtual mouse while applying the filter. It requires the device access and
uinput permissions described in the operator guide.

The saved setting is shared by the supported mouse wheel modes; it is not an
independent per-mouse value yet. A one-run proxy override is available with
`afsun wheel MODEL MILLISECONDS`; `afsun wheel-ms MILLISECONDS` updates the
running daemon's saved setting for the next mouse launch. New configuration
files start at 10 ms. See [the operator guide](../usage.md#direction-correction)
for current commands and [the hardware notes](../hardware/control-discovery.md#experimental-mouse-wheel-correction)
for captures and comparison limits.

## How the filter was chosen and checked

1. Capture the selected mouse's signed wheel events and compare raw HID and
   evdev ordering where the device exposes a verified raw format.
2. Record opposite-sign gaps and check that same-direction reports also occur
   at similar intervals.
3. Replay or preview candidate windows, counting retained intended reports
   and rejected opposites rather than judging by a single sample.
4. Use 10 ms as the initial compromise: it covered the observed MOSART
   approximately 8 ms flips while limiting the interval in which valid quick
   reversals can be discarded.
5. Keep the setting configurable so users can try a longer window or disable
   it for their specific wheel.

The filter does not permanently alter the mouse or its firmware. It applies
only when the Afsun wheel proxy is active; a preview displays decisions but
leaves desktop scrolling untouched. Other mouse wheel use outside that proxy
is not filtered by Afsun.

## Follow-up observations to collect

For each additional mouse, record device identity, transport, selected event
stream, raw-versus-evdev comparison if available, number and timing of sign
flips, and whether the same behavior occurs on another host. Include deliberate
fast reversals in user trials so valid reversals are not mislabeled as noise.
Keep hardware observations separate from what the filter accepts in replay or
live mode.
