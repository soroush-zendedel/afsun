# Implementation Observation: Shortcut Remote Dial Reversals

**Status:** Implemented mitigation with unresolved hardware behavior. The
observations show where opposite reports enter the input stream, but they do
not identify whether the encoder, remote firmware, or another part of the
remote produces them.

## What was observed

The shortcut remote sometimes reported a direction opposite to the direction
being turned, especially during fast repeated rotation. In a recorded fast
negative phase, an unexpected positive dial event appeared about 4 ms after a
negative event. Other raw HID captures also contained opposite signs. Because
the unexpected sign was present in the remote's raw HID reports before Afsun
translated the dial into actions, it was not created by the desktop interpreting
Afsun's synthetic shortcut. The available capture cannot say whether the
remote's encoder or firmware caused it.

Slow isolated turns behaved correctly. Fast turning exposed short reports and
opposite signs. The capture showed that a neutral state cannot reliably divide
rotation into one trustworthy direction per step: sustained negative motion
included cycles containing only positive reports. It also showed complete
slow Ctrl/keypad press-release cycles around 9.7–10.1 ms, while one faulty
negative report lasted about 0.9 ms before the positive state replaced it.

The physical center behavior remains unresolved in the shared driver. The
owner has now confirmed the Bluetooth sequence: one neutral report
(`06 00 00 00 00 00 00 00`) on press, no report while held, and a second
identical report on release. The preserved `owner-labeled center capture` trace
contains two pairs matching this sequence. USB has not been independently
confirmed. Neutral reports also occur as ordinary release states, so a
stateful pairing rule still needs evidence for overlap with keys/dial and
missed reports before it can safely produce `DIAL_PRESS`. The older
`earlier unlabeled Bluetooth capture` capture contains three and twelve consecutive neutral
frames following dial reports, not labeled as center activity; duplicate
neutral counts alone cannot identify center clicks.

The newer correlated `correlated Bluetooth center capture` trace shows center-neutral
reports with no nearby EV_KEY activity surrounding K1 and K5 press/release
events. The K1/K5 release neutrals and dial-release neutrals have nearby
EV_KEY activity in this sample. An offline candidate toggle recognizes the
two labeled center clicks at correlation windows from 1 through 100 ms, but
the previous raw-only H4xx2l capture yields seven candidate pairs from
unlabeled neutral bursts. This is a false-positive risk for the heuristic,
not evidence that the old capture contained center presses. Asynchronous
buffering, center/dial overlap, and missing reports remain unresolved, so the
candidate detector is not connected to the live engine.
See the controlled comparison procedure in
[`control-discovery.md`](../hardware/control-discovery.md#dial-center-evidence-and-controlled-comparison).
No decoder behavior has yet been added for center presses.

## Owner-confirmed Vendor Mode center evidence

Later owner-controlled diagnostics independently observed USB and Bluetooth
Vendor Mode. Both expose the same verified control-state structure. The owner
confirmed K11 press, continued hold, and release independently, while also
holding K11 and rotating the dial. Vendor Mode maps K11 to `DIAL_PRESS`; this
does not revise the historical Standard HID ambiguity above. See
[`stage6-transports.md`](../hardware/stage6-transports.md#owner-confirmed-ack05-vendor-mode-evidence).
The owner also confirmed rapid opposite dial-direction reports on both
transports. The existing per-session configurable filter remains in use.

## The default 10 ms mitigation

Each remote profile has a `dial_reversal_ms` setting. New configurations use
10 ms. With the simple filter, Afsun remembers the last accepted direction and
time. Same-direction events pass. An opposite event is rejected when it
arrives strictly less than the configured interval after the last accepted
event. Rejected events do not reset that baseline. An opposite event at the
10 ms boundary or later passes and becomes the new baseline. Setting
`dial_reversal_ms` to zero disables this time-window rejection.

The intent is to suppress very short opposite glitches while keeping ordinary
steps responsive. This is a timing heuristic, not a way to know the user's
physical direction. It can discard an intentional quick reversal, and a false
opposite signal that arrives after the window can still pass. The 10 ms setting
therefore reduces the observed failure in some sequences; it cannot guarantee
that the remote wheel is corrected in every fast rotation.

The user preview showed the filter decisions directly: short opposite turns
around 1–9 ms were marked `FILTERED` and produced no output; same-direction
turns passed even when close together; and opposite events after the window
were `ACCEPTED`. This made it possible to see which remote reports Afsun
suppressed before enabling or evaluating output behavior.

## Owner preference by transport

The owner reports that 200 ms worked very well for the native Bluetooth
Shortcut Remote during physical use, while the USB remote remains at 10 ms.
Mouse wheel filtering remains 10 ms on that setup. These are owner-selected
device values, not universal defaults: the application and profile default
remain 10 ms. The two remote transport enrollments can share the same profile
while the Bluetooth device has its own `reversal_ms = 200` override. Bluetooth
Vendor Mode captures a monotonic host timestamp when each GATT notification is
received and preserves it through the session queue, so draining a batch does
not collapse the spacing between reports. This remains a host receipt time,
not an encoder or radio hardware timestamp; BlueZ scheduling can still affect
it. Direct-read paths continue to use dispatch-time timestamps.

## More cautious direction confirmation

Afsun also has an optional dial confirmation mode, controlled by
`dial_confirmations`. Source inspection confirms that it is enabled only when
the count is nonzero and the dial window is nonzero. While the elapsed time
since the most recent accepted or pending opposite report is less than the
window, an opposite direction is held until the configured number of opposite
reports arrives; then the direction switches. A same-direction report resets
the pending count. An opposite report after a gap at least as large as the
window passes immediately and switches direction. There is no separate idle
timer or explicit unlock state.

The recorded replay trial of a 100 ms window and five confirmations removed
many false opposites, but it also delayed a genuine reversal until the fifth
opposite report and can accept a wrong first direction after a long gap. This
mode is experimental and is not the ordinary 10 ms filter behavior. Use
`afsun dial-ms` and `afsun dial-confirmations` only when checking the active
profile settings and understanding that tradeoff.

## How we investigated and handled it

1. Captured the remote's raw HID reports alongside evdev key transitions while
   turning only one direction at a time.
2. Repeated slow isolated turns and fast bursts to compare behavior.
3. Confirmed that some unexpected opposite signs already existed in the raw
   HID stream, before Afsun's remapping output.
4. Kept raw reports and evdev events visible in the diagnostic so the
   filtering decision could be inspected instead of guessing at physical
   detents.
5. Added a configurable short reversal window, defaulting to 10 ms for new
   profiles, and an optional consecutive-confirmation experiment for users who
   need stronger filtering.
6. Kept center-button detection separate. No neutral-only heuristic was
   accepted as a center press because it could mistake release reports for a
   button action.

These steps are a software mitigation and a more observable test path. They
do not repair the remote's firmware or prove the electrical/mechanical cause.

## Follow-up evidence needed

Record device identity and firmware if available; raw reports during labeled
fast turns and deliberate rapid reversals; and the same remote's behavior on a
separate host. Keep each direction phase clearly labeled. For center-button
work, compare pressing and releasing the center without rotating against idle
and rotation reports, and accept a center mapping only after an independent,
repeatable signal is identified.

See the [hardware capture and replay notes](../hardware/control-discovery.md#dial-reversal-test)
and the [operator guide](../usage.md#direction-correction) for current
commands and settings.
