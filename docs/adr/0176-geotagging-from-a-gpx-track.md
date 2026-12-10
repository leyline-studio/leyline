# ADR 0176 — Geotagging from a GPX track

**Status:** Accepted — 2026-12. Delivered so far: the parser, the matcher, `asset_positions`, `Library::geotag` and `clear_positions`, the map and exports. The CLI and Studio surfaces of §6 are still to come.

## Context

Most cameras have no GPS, but a phone or a watch in the pocket recorded where
the photographer walked. The map ([ADR 0040](0040-gps-map-view.md)) shows only
photographs whose EXIF has a position, so a whole trip shot on a camera
without GPS is absent from it. `LIGHTCRAFT-IDEAS.md` #2 lists this as the map's
main gap. Lightroom's Map module does it from a GPX file.

GPX 1.0 and 1.1 are the formats every tracker exports: `<trkpt lat lon>` with an
optional `<ele>` and a `<time>` in UTC (ISO 8601).

The difficulty is time. The track is in UTC. A photograph's `capture_date`
holds the true UTC instant only when its offset is known; otherwise it is the
camera's wall clock read as UTC (`docs/catalog.md` §9), and most RAW files are
in that case.

## Decision

1. **Reading the track.** Every `trkpt` with a `time`, from every `trk` and
   `trkseg`, also `rtept` and `wpt` points that carry a time. GPX 1.0 or 1.1, any
   namespace. Points are sorted by time. A file with no timed point is *not a
   track* and is refused. Times without a zone are read as UTC, as the format
   requires.
2. **The photo's instant.** When the photograph's offset is known,
   `capture_date` is the UTC instant. When it is not, the photographer gives
   the camera's offset from UTC (`+02:00`); without it, the wall clock is taken
   as UTC, and the report says how many photographs were matched that way. The
   offset is a parameter, not a guess from the computer's time zone, which is
   where the photographer is now, not where the camera was.
3. **The position.**
   - Between two points at most **5 minutes** apart, the position is
     interpolated linearly in time (latitude, longitude, and altitude when both
     points have one).
   - In a wider gap, or before the first or after the last point, the nearest
     point is used if it is within **1 minute**.
   - Otherwise the photograph is not placed. A signal lost in a tunnel or a
     tracker switched off says nothing about where the camera was.
4. **Where it is written: not in `metadata`.** `metadata` is what the file
   said, and every re-read replaces the whole row (`docs/catalog.md`, [ADR
   0099](0099-authored-descriptions.md)). A position placed from a track
   written there would last until the next re-read, then vanish without a
   word. Migration 16 adds `asset_positions`, keyed by asset: latitude,
   longitude, optional altitude, the source (`gpx`) and when it was placed.
   Nothing that reads a file writes it. **A placed position wins over the
   EXIF one, and both stay**, the same rule as authored descriptions. The map
   and exports read the placed position first. `metadata.gps_*` keeps
   saying what the camera recorded.

   A photograph that already has a position, EXIF or placed, is skipped
   unless the caller asks to replace. Replacing never erases the EXIF
   position, which comes back if the placed one is cleared. Clearing removes
   only placed positions. Nothing else is touched: no file, no sidecar, no
   setting.
5. **A dry run comes first.** The operation reports, per photograph, where it
   would go and why it is skipped (already placed, undated, outside the track),
   and writes only when asked.
6. **Surfaces.**
   - A pure GPX parser and matcher in `leyline-engine::gpx`.
   - `Library::geotag(assets, &track, &options)` returns the report and writes
     only when `options.write`.
   - CLI: `leyline geotag <library> <track.gpx> [--offset ±HH:MM]
     [--collection <id>] [--replace] [--write]`. Without `--write` it is a dry
     run. `leyline geotag-clear <library> [--collection <id>]` removes placed
     positions.
   - Studio: *Photo ▸ Geotag from GPX Track…* on the selection (or the whole
     grid when nothing is selected), with the offset asked in a dialog and the
     report in the status line.

## Consequences

- A trip shot without GPS appears on the map after one command.
- What the tracker measured and what the camera measured stay apart: a
  re-read of the file changes the second, never the first.
- Undo in the Studio's Library history ([ADR 0129](0129-library-undo.md)) does not
  cover geotagging. `--clear` (and *Clear GPX Positions* in the Studio)
  removes placed positions, which is the way back. An EXIF position is never
  lost.

## Rejected

- **Guessing the offset from the computer's time zone.** It is right at
  home and wrong on every trip, which is exactly when a track exists.
- **Guessing the offset from the track itself** (trying offsets until most
  photos fall inside it). Clever, and silent when wrong. A later ADR may
  propose an offset, never apply one.
- **Placing every photo on the nearest point whatever the distance in time.**
  It pins a whole morning without a signal on the last known café.
- **Writing into `metadata.gps_*`.** It is the simplest path, and the
  next re-read would erase it silently.
- **Writing the position into XMP sidecars.** Leyline reads sidecars and does not write
  them ([ADR 0047](0047-xmp-sidecar-read.md)); exports carry the position.
