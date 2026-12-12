# ADR 0184 — The clock a date is shown on

**Status:** Accepted — 2026-12. Narrows
[ADR 0100](0100-file-renaming.md) §1 on one point: which clock `{date}` and
`{time}` read.

## Context

`docs/catalog.md` §13 stores a capture time in one of two ways. A file that
states its offset has the true UTC instant plus that offset, and "display
applies the offset to recover local time". A file that does not has its wall
clock stored as if it were UTC.

The export metadata, the search and the RAW+JPEG pairing apply the offset.
Studio's photo panel and the renaming template did not: a JPEG shot at 14:00
in a French summer read 12:00, next to its own RAW reading 14:00. Renamed by
`{date}`, a photograph taken at half past midnight was filed under the day
before.

The second clock is the library's own. A revision's and an export's times are
true instants, and Studio printed them in UTC: an export just made was dated
one or two hours ago.

## Decision

1. **A capture time is shown, and written into a name, on the camera's
   clock.** `AssetDetails::capture_wall_clock` applies the offset when there is
   one. ADR 0100 refused local time because a name must not depend on the
   machine that writes it. That holds: the offset used is the photograph's,
   never the machine's, so two machines still agree.
2. **A moment of the library is shown on this machine's clock**, with the
   offset in force at that moment: revisions in the history, exports in the
   photo panel and in the verification dialog.
3. **Nothing stored changes**, and neither do the interfaces made for
   programs: `leyline exports` and the MCP tools keep UTC milliseconds.

## Consequences

- A template renaming files whose camera records its offset gives a different
  name than before. Names already given are not touched.
- Studio depends directly on `chrono`, which Slint already brought in.

## Rejected

- **Showing the offset beside the time.** The panel answers "when did I take
  this"; the number on the wall is the answer.
- **Sorting by wall clock.** The order of two photographs is the order of two
  instants, and that is what `capture_date` is for.
