# ADR 0182 — A missing photograph, seen and found

**Status:** Accepted — 2026-12

## Context

[ADR 0177](0177-synchronising-a-folder.md) made `assets.is_missing` true when
a folder's synchronisation finds a file gone. After that, the only surfaces
that know are the folder counts, which leave missing photos out, and the
synchronisation's own report. In the grid a missing photograph looks exactly
like any other until developing it fails. In a library of thousands, the
photos the report named cannot be found again.

[ADR 0085](0085-named-roots.md) solved the same problem for the other
accident, an offline root, with a badge on the cell. Lightroom shows a missing
photo with a badge and lists them under *Library ▸ Find All Missing Photos*.

## Decision

1. **A badge.** A grid cell whose photograph is marked missing shows
   *missing*, where the *offline* badge goes and in the same colour. An
   offline root's photos are never marked missing (ADR 0085 §5), so the two
   badges never compete. If a mark from before a disk was unplugged meets an
   offline root, *offline* is shown: it is the accident the user can do
   something about first.
2. **A filter.** `GridQuery` gains `missing_only`. The Studio's *Library ▸
   Show Missing Photos* narrows the grid to them, combined with the folder,
   collection and filters already chosen, and the same entry turns it off. The
   empty grid then says *No photo matches*, its existing wording. The CLI's
   `ls` takes `--missing`.
3. **Nothing else changes.** A missing photograph keeps its thumbnail (the
   preview cache is the library's), its rating, keywords and collections, and
   it can be selected, labelled and searched. Developing or exporting it
   fails, as before, because its pixels are gone; the badge is there so this
   is not a surprise.

## Consequences

- After a synchronisation, the photos it named are one menu entry away.
- `GridItem` carries one more boolean; the grid query reads a column it
  already joins.

## Rejected

- **Hiding missing photographs from the grid.** That is how work gets lost:
  out of sight, then forgotten, then removed while tidying up.
- **A smart collection rule** instead of a filter. Collections are the
  photographer's groupings. A missing file is a state of the library, which
  is what the filter bar and the badges already show.
- **Synchronising from the badge** (a click that looks for the file). Looking
  is ADR 0177's explicit gesture on a folder, which says which folder to
  search.
