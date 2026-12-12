# ADR 0183 — What differs between two versions

**Status:** Accepted — 2026-12

## Context

[ADR 0094](0094-versions-in-the-clients.md) lets a photograph carry several
develop versions, and [ADR 0142](0142-a-history-that-says-what-changed.md)
made the history say what each revision changed. Between two *versions*
nothing says anything: the panel lists names, and a photographer back on a
shoot after a month switches from one to the other and looks for the
difference by eye. The history does not help, because it compares a revision
with its parent and the two versions have none in common but the import.

Every revision stores its complete state (`docs/pipeline.md` §3.2), so the
answer is the same comparison of two documents, with another choice of which
two.

## Decision

1. **The engine returns the values too.** `setting_changes(before, after)`
   gives, for each key that differs, what each side stores. A key one
   document does not carry is reported as absent on that side, not as an
   invented zero. `changed_settings` becomes this list without its values: one
   comparison, so the two cannot disagree.
2. **`leyline diff <library> [<state>] <state>`** prints them, one key per
   line. A state is a version id, or `r<id>` for a revision as `history`
   prints it. One state alone is compared with the photograph as imported:
   "what did I do to this one" is the question asked most.
3. **The Versions panel** says under each version how it differs from the one
   shown, in the history's words: « Contrast, Exposure + 3 ». The version
   shown carries no line. A version whose state cannot be read carries none
   either: the line is a hint and never a reason to fail opening a photograph.

## Consequences

- Nothing is stored and no migration is needed.
- Opening a photograph reads one revision more per additional version.
- ADR 0142 refused values in the history's rows because a row is the end of a
  gesture. That stands: the panel still names settings only. The values are in
  the CLI, where both sides are complete states.

## Rejected

- **A line per mask or per curve point.** The list would be longer than the
  panels it describes; a local adjustment that changed is one setting that
  changed, as in ADR 0142.
- **A side-by-side table in Studio.** Two versions are compared by looking at
  them. The line says where to look.
- **Comparing versions of two photographs** in the panel. The CLI accepts it,
  since a state is a state; the panel is about one photograph.
