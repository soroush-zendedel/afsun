# Observation: Button-driven scrolling and repurposing a mouse

**Date:** 2026-12-24
**Project:** Afsun / Stage 8 — Interactive Binding Wizard
**Evidence:** Owner-reported physical experimentation
**Status:** Wheel-to-mouse-button fix physically confirmed by the owner; hold-to-repeat is the next shared binding feature
**Suggested repository location:** `docs/observations/mouse-button-scrolling-profile.md`

## 1. Discovery

While testing the interactive binding wizard, the project owner experimented with a PixArt HP USB Optical Mouse (USB ID `03f0:094a`) whose physical scroll wheel was faulty.

Instead of treating the mouse as unusable, the owner reassigned its controls. This produced a new way to navigate content: pointer movement stays natural, while the primary buttons control scrolling. The user can position the pointer anywhere and scroll the desired region by pressing a button, without relying on the wheel's mechanical direction.

The owner found this interaction substantially more convenient than the original mouse layout. This is a subjective usability observation, not a measured improvement or a universal recommendation.

## 2. Experimental mapping

| Physical control | Intended action | Physical observation |
|---|---|---|
| Left button (`BTN_LEFT`) | Scroll up | Works |
| Right button (`BTN_RIGHT`) | Scroll down | Works |
| Wheel press (`BTN_MIDDLE`) | Right mouse click | Works as reported |
| Wheel up (`WHEEL_UP`) | Left mouse click | Works after the Afsun fix, owner-reported |
| Wheel down (`WHEEL_DOWN`) | Left mouse click | Works after the Afsun fix, owner-reported |
| Relative X/Y movement | Normal pointer movement | Preserved as reported |

The owner later confirmed that the wheel-to-click fix works on this HP mouse. This is owner-reported physical validation; no raw reports, output trace, timing measurement or repeated trial count was supplied. The owner also confirmed that assigning a keyboard key to wheel rotation produces the corresponding typed character.

No exact raw input trace, output event trace, timing benchmark, or repeated trial count has been collected for this observation.

## 3. Product opportunity: Scroll-First Mouse profile

**Proposed name:** Scroll-First Mouse

Offer this layout as an optional reusable profile or preset after the full interaction has been physically validated.

Potential benefits:

- Convenient scrolling controlled by the primary mouse buttons.
- Less reliance on a worn or unreliable scroll encoder.
- Freedom to target a specific window or scrollable region with the pointer.
- Repurposing aging hardware rather than replacing it.
- A different interaction model that users can adapt to their preferences.

The preset should use the existing shared profile and per-device override architecture, not a new mouse-specific remapping subsystem. It must remain opt-in and should be previewable before application. It must never overwrite an existing profile or silently remap every managed mouse.

### Conceptual mapping (current action names; no preset provided)

```text
BTN_LEFT    -> scroll up
BTN_RIGHT   -> scroll down
BTN_MIDDLE  -> right click
WHEEL_UP    -> left click
WHEEL_DOWN  -> left click
REL_X/REL_Y -> native pointer passthrough
```

A complete preset should also define how users retain or recover middle-click functionality, held left-click and dragging. A discrete wheel movement cannot inherently provide the same hold/release interaction as a physical button. Such behavior needs a deliberate design and testing rather than an implicit promise.

Continuous scrolling while holding a button motivated the general-purpose Hold-to-Repeat feature. The owner has since reported that Hold-to-Repeat works beautifully on this HP mouse: holding the physical left or right button produces continuous scrolling, and releasing the button stops the held interaction. This is owner-reported physical validation of the HP mouse only. No timing accuracy, performance measurement, or validation of other device types is claimed. Automated scheduler and output tests are separate evidence. Repeat scheduling has no acceleration and is cancelled by normal session cleanup.

The owner also completed Stage 8 physical validation on this HP mouse: the
interactive binding wizard, wheel-to-click remapping, and configuring
Hold-to-Repeat through the wizard all worked correctly. This is owner-reported
physical evidence, separate from automated tests, and does not establish
wizard validation on other device types.

## 4. Wheel-to-mouse-button defect (resolved)

**Initial observation:** Mapping a wheel direction to a keyboard key worked, but mapping wheel rotation to a left or right mouse click did not produce the expected click.

**Expected:** A discrete accepted wheel action mapped to a mouse button should emit one complete synthetic click (press and release), subject to the existing wheel normalization and filtering rules.

**Confirmed root cause (source and offline output-path investigation):** The wizard and CLI both use the existing device binding operation. `Mouse.LeftClick` parses to the same canonical `BTN_LEFT` key action as the `BTN_LEFT` spelling, and effective device binding resolution preserves that action. Wheel input normalization, high-resolution accumulation, duplicate suppression, and reversal filtering were already reaching the shared remapping engine. The engine generated a button press and release for each accepted wheel step, but placed both edges in the same pointer synchronization frame. The uinput output backend batches pointer events through `SYN_REPORT`; consumers could therefore observe only the final released button state rather than a click. This was an Afsun engine/output framing defect, not an action-selection, persistence, capability, or established operating-system limitation.

**Implementation finding:** For a wheel action that generates a pointer button, the engine now ends the pointer frame after the press and before the release. The output path consequently emits distinct synchronized button-down and button-up frames. Keyboard actions from wheel directions remain unchanged. The shared output ownership layer continues to suppress an overlapping click while another managed device owns the same button; it will not release that device's held button. An attempted click during that hold is not delivered as a separate click.

**Validation boundary:** Offline tests exercise normalized wheel input, generated click edges, output dispatch frames, companion-report suppression, multiple steps, reversal filtering, and shared ownership. The owner separately reports successful physical wheel-to-click behavior. Hold-to-repeat remains an implementation feature awaiting its own physical test.

### Investigation procedure

1. Keep an independent recovery mouse available and select only the HP mouse in Afsun.
2. Set `WHEEL_UP` and `WHEEL_DOWN` to `Mouse.LeftClick` using the wizard, then verify each produces one desktop-observed click.
3. Repeat using `afsun devices bind <device-id> WHEEL_UP Mouse.LeftClick` and the corresponding `WHEEL_DOWN` command; both paths should behave identically.
4. Verify that a configured reversal window still suppresses rapid opposite-direction reports and that conventional/high-resolution companion events do not duplicate clicks.
5. Confirm pointer movement, native scrolling for unmapped directions, and other devices remain unaffected.

### Acceptance criteria

- An accepted wheel step mapped to left or right click produces exactly one complete click.
- No stuck mouse buttons or duplicate clicks.
- Keyboard mappings from wheel directions still work.
- Unmapped pointer movement and other controls remain normal.
- Existing button-to-scroll mappings continue to work.
- Conventional and high-resolution companion reports do not trigger duplicate actions.
- The configured reversal filter is respected.
- Other managed devices and held-output ownership remain unaffected.
- Wizard and CLI mappings have equivalent behavior.
- Confirmed mappings persist across a daemon restart.
- Deterministic regression tests verify actual generated output; physical validation is recorded separately.

## 5. Recovery and usability

This experimental profile repurposes the normal left and right buttons, so an independent mouse or keyboard must remain available during testing. The user should be able to disable management or restore inherited bindings through the existing device-targeted CLI, even if mouse-based navigation becomes inconvenient.

Before packaging the preset, provide a clear restore-defaults mechanism and verify common desktop workflows, including selecting text, opening context menus and dragging. The exact scrolling granularity and ergonomics should be evaluated by the owner.

## 6. Next decision

The wheel-to-mouse-button issue has been corrected in the shared engine and the owner reports that the fix works on the HP mouse. Hold-to-Repeat is now available as a shared binding activation policy and is integrated into the interactive binding wizard. The owner separately reports successful HP mouse use; the wizard configuration flow still needs physical validation. Consider a reusable Scroll-First Mouse profile only after its complete interactions are reviewed and validated.

This observation demonstrates the broader purpose of Afsun: not merely assigning shortcuts, but allowing users to redesign how existing physical input devices behave. The profile proposal and defect investigation are separate follow-up work; neither is claimed to be complete.
