# ADR 0179 — Place names from a position, offline

**Status:** Accepted — 2026-12

## Context

A photograph can carry a position: from the camera's GPS, or placed from a
track ([ADR 0176](0176-geotagging-from-a-gpx-track.md)). The authored
description has *city*, *state* and *country* fields
([ADR 0099](0099-authored-descriptions.md)), which search reads and exports
write. Filling them is typing a trip's towns again, photograph by photograph,
when the position already says where it was. `LIGHTCRAFT-IDEAS.md` #3 lists
reverse geocoding as a gap. Lightroom does it by asking Google, and Leyline
asks nobody ([`vision.md`](../vision.md): local first, no cloud).

## Decision

1. **A gazetteer in the binary.** GeoNames' *cities1000* (every populated
   place of at least 1,000 people, and every seat of an administrative
   division: about 170,000 places) is reduced to latitude and longitude to four
   decimals (about 11 m), the place's name, the name of its first-level
   division and the English name of its country. Gzipped, it is about 2.5 MB,
   embedded in `leyline-engine` and read once, on first use. Licence CC BY 4.0:
   the attribution is in `THIRD-PARTY-NOTICES.md`, and the script that rebuilds
   the file from GeoNames' dump sits beside it.
2. **The nearest place, within 25 km.** A position takes the nearest place by
   great-circle distance. Beyond 25 km nothing is proposed: at sea, in a desert
   or on a glacier, the nearest town is a wrong answer, not a rough one.
3. **Which position.** The placed position if there is one, otherwise the one
   in the file's EXIF, the same order as the map's (ADR 0176 §4). A photograph
   with neither is skipped.
4. **Written into the authored description, empty fields only.** City, state
   and country are written where they are empty; a field already filled stays
   as the photographer wrote it, unless the caller asks to replace. Nothing is
   written to the file or a sidecar. The names are GeoNames' own (the place's
   usual name, the country in English); translating them is not attempted.
5. **A dry run comes first**, as for geotagging (ADR 0176 §5): the report gives
   each photograph's proposed place and distance, and writes only when asked.
6. **Surfaces.**
   - `Library::fill_places(assets, &options)` returns the report and writes
     only when `options.write`.
   - CLI: `leyline places <library> [--collection <id>] [--replace]
     [--write]`.
   - Studio: *Photo ▸ Fill Places from Position…* on the selection, with
     *Preview* and *Fill*; the report is its result line.

## Consequences

- A geotagged trip gets searchable town names in one command, offline.
- The binary grows by about 2.5 MB, and the gazetteer ages: a new release
  rebuilds it with the script.
- Places are towns, not addresses. A photograph taken between two villages
  names the nearer one.

## Rejected

- **An online geocoder** (Google, Nominatim). It is a cloud dependency, and it
  sends every position of every photograph to a third party.
- **Country and region polygons for the state and country.** Exact at
  borders, but tens of megabytes of shapes. The nearest town's country is
  right everywhere but within a few kilometres of a border.
- **cities15000 or cities5000.** Smaller, but rural photographs would be
  named after a town 20 km away. The difference is about 1.3 MB.
- **Filling on import, automatically.** Automatic tools are a choice, never a
  default; a photograph's description is the photographer's.
- **Localised names.** GeoNames' alternate names multiply the size by ten.
  A later ADR can add a language if the need appears.
