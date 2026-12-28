# Proposal: explicit device identity migration

## Status

Future proposal only. No identity migration is implemented by v0.1.0-alpha.1.

## Motivation

Bluetooth identity evidence can change after a device is removed and paired
again, and identity evidence may vary across adapters or operating-system
versions. Today Afsun keeps a saved enrollment tied to its recorded identity
and refuses to silently substitute a newly discovered candidate. This is the
safe behavior, but recovering an enrollment after a legitimate re-pair may
require a user-managed re-enrollment.

## Proposed direction

If pursued, a future migration workflow should:

- Show old and newly discovered transport-specific identity evidence,
  interface requirements, and profile association before any update.
- Require explicit user confirmation and reject ambiguous candidates.
- Preserve mappings, profile/group selections, driver mode, filter values,
  and binding overrides unless the user separately edits them.
- Keep USB and Bluetooth entries separate unless the user explicitly
  associates them; matching vendor/product IDs alone are insufficient.
- Preview the exact configuration change and use validated atomic
  persistence. Never enroll, enable, grab, or alter permissions as a side
  effect of identity migration.
- Preserve the old entry or provide a recoverable backup if validation or
  persistence fails.

This proposal does not claim that a Bluetooth address is permanent hardware
identity, nor does it prescribe a cross-transport merge. It requires separate
design review, compatibility tests, and owner approval before implementation.
