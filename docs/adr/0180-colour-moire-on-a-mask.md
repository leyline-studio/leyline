# ADR 0180 — Colour moiré on a mask

**Status:** Accepted — 2026-12

## Context

[ADR 0165](0165-colour-moire.md) built the global colour-moiré stage and left
one thing for later: "a `moire` value on a local adjustment is a later slice,
with this operator." [ADR 0108](0108-local-texture-clarity-sharpness-noise.md)
had refused moiré on a mask only because no stage existed yet.

Moiré is local by nature: a shirt's weave, a building's façade, a fence in the
distance. The global slider removes it there, and also softens every
low-contrast colour edge in the frame (ADR 0165, *Consequences*). On a mask,
that compromise goes away. `PHOCUS-PARITY.md` #1 lists the mask as the open
half of the moiré gap.

## Decision

1. **One value on `LocalAdjustmentValues`.** `moire`, in [0, 100], has the
   same unit and meaning as the global slider and calls the same operator,
   `moire::v1`. The operator is called, not copied. Its window radius is that
   version's own constant, scaled by the render scale, and is never read from
   the revision's global `moire` (ADR 0108 §3). Zero does nothing, as the
   global slider's zero leaves its stage out of the plan.
2. **It runs first.** Inside a local adjustment, operators run in the order of
   their own stages' ranks (ADR 0108 §4). The moiré stage is at rank 7, ahead
   of defringe (22) and of every other value a mask can carry.
3. **What it is not, written down rather than discovered.** It runs at rank
   160, on a buffer the tone curve has already shaped. The guided filter reads
   chroma against luma, so the same number on the two sliders does not remove
   exactly the same moiré. It also reads neighbours the mask excludes. Both
   are the properties ADR 0116 §3 recorded for defringe, and both are
   acceptable for the same reasons.
4. **`local_adjustments::v6`**, the seventh application of the capability rule
   (`docs/pipeline.md` §4): a revision pinned below v6 refuses `moire` by name.
   An adjustment that does not set it renders exactly as v5 renders it, and the
   golden manifest records that identity: every v5 entry gets a v6 twin with
   the same hash, plus one new case that sets the value.
5. **Clients.** The Studio's local-adjustment panel gains a *Moiré* slider
   beside the defringe pair. The CLI's `local-adjustment` payload
   accepts `moire` in [0, 100].

## Consequences

- A façade's moiré is removed where it is, and the rest of the frame keeps
  its colour edges.
- New revisions pin `local_adjustments: 6`; old ones keep their version and
  their pixels.
- One stage version, one golden case, no migration.

## Rejected

- **Reading the global slider's radius.** It would make a local slider whose
  meaning moves when a global one does, which ADR 0108 §3 refused.
- **Running the local moiré at rank 7**, before the tone curve, so the two
  sliders would agree. Local adjustments run as one stage at rank 160 (ADR
  0029). Splitting one entry across two ranks would make a second, earlier
  local stage, and the ordering of entries that composite on top of each other
  would no longer hold.
