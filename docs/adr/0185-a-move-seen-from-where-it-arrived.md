# ADR 0185 — A move seen from where it arrived

**Status:** Accepted — 2026-12. Widens
[ADR 0177](0177-synchronising-a-folder.md) §3 on one point: which photographs
a synchronised folder is searched for.

## Context

ADR 0177 relinks a moved file when its old and its new place are both under the
folder being synchronised. A photograph moved from one shoot to another, with
each folder synchronised in turn, met neither condition. The first pass marked
it missing. The second counted its file among the new ones. Importing that file
is refused, because its bytes are already in the catalog. The photograph stayed
missing with its file in front of it, unless the user thought of the parent
folder.

## Decision

1. **The photographs of the same root already marked missing are candidates
   too**, wherever the catalog says they were. An unreferenced file of the
   synchronised folder relinks one under ADR 0177's own conditions: same size,
   same BLAKE3, exactly one such file.
2. **Nothing else about them is touched or reported.** A missing photograph of
   another folder with no match here is not *still missing* in this report, and
   no photograph outside the folder is ever *marked* missing by it. One whose
   file is back at its old place is left to that folder's synchronisation.

## Consequences

- The order in which two folders are synchronised no longer decides the
  outcome, as long as the folder the file left is done first. The other way
  round, the file is *new* on the first pass and is relinked by running the
  second folder again once the first has marked the photograph.
- The whole root's photographs are read from the catalog at each run. No more
  files are read from the disk than before, apart from those whose size matches
  a missing photograph.

## Rejected

- **Candidates that are not marked missing.** Finding out would mean checking
  every file of the root, which is the sweep ADR 0177 §1 refuses.
- **Other roots.** Relinking keeps a photograph in its root (ADR 0085); moving
  it to another one changes which disk it needs, and deserves its own gesture.
