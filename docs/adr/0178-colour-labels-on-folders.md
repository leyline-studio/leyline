# ADR 0178 — Colour labels on folders

**Status:** Accepted — 2026-12

## Context

A library of a few years holds hundreds of folders: shoots to cull, shoots
delivered, shoots waiting for a client, archives nobody needs to open. The
folder tree shows names and counts and nothing else, so the state of each shoot
lives in the photographer's head or in a renamed folder (`2026-06 Mariage
Dupont — LIVRÉ`). Renaming a folder is file management, which Leyline refuses
to do ([ADR 0055](0055-library-navigation.md) §2). `LIGHTCRAFT-IDEAS.md` #9
lists colour labels on folders, as Lightroom Classic has them.

Versions already carry one of five colour labels (`docs/catalog.md` §18), with
keys 6–9 and a filter.

## Decision

1. **The same five colours, or none.** A folder may carry one `ColorLabel`
   (red, yellow, green, blue, purple), stored in a new nullable column
   `folders.color_label` (migration 17). The same type, the same colours on
   screen, and no second palette to learn.
2. **A note about the folder, not about its photos.** The label is not
   inherited by the photos in the folder and filters nothing in the grid. It
   does not change a version's own label. A label on a parent says nothing about
   its subfolders.
3. **The catalog's, not the disk's.** Nothing is written into the folder: no
   marker, no extended attribute, no hidden file. `docs/catalog.md` §8 keeps
   saying that folders mirror the physical tree; the label is the one thing the
   catalog adds to a row, as a collection's name is its own.
4. **Surfaces.**
   - Catalog: `Catalog::set_folder_label(folder, Option<ColorLabel>)`; the
     folder listing carries the label.
   - CLI: `leyline folders <library>` lists every folder with its id, label and
     count. `leyline folder-label <library> <red|yellow|green|blue|purple|none>
     <folder-id>...` sets or clears labels.
   - Studio: a coloured dot before the folder's name in the sidebar, and a
     *Colour Label* submenu in the folder row's right-click menu.

## Consequences

- The state of a shoot can be seen in the tree without renaming anything on
  disk.
- A catalog of schema 17 cannot be opened by an older Leyline, as with every
  migration.

## Rejected

- **Inheriting the label down to the photos.** It would overwrite or hide the
  labels the photographer gave each photograph, which are a culling tool, not
  a filing one.
- **A separate palette or free colours for folders.** Two colour systems for
  one sidebar, and nothing gained for five states.
- **Storing the label on disk** (a dotfile, an extended attribute, a Finder
  tag). It writes into folders Leyline did not create, and only some file
  systems would keep it.
- **Filtering the folder tree by label.** Not needed with a few labelled
  folders in sight; a later ADR can add it if a tree grows past reading.
