# ADR 0177 — Synchronising a folder

**Status:** Accepted — 2026-12

## Context

A photograph that is moved or deleted outside Leyline leaves the catalog naming
a file that is not there. Developing it then fails with a bare file-not-found,
and nothing tells the user which photographs are affected or where they went.
`assets.is_missing` has existed since the first schema, but **nothing ever sets
it**: it is written at insert and read only by the folder counts.
`LIGHTCRAFT-IDEAS.md` #5 (*Synchronise folder / Find missing files*) lists the
gap.

[ADR 0085](0085-named-roots.md) §5 settled the dangerous half of this in
advance. An unplugged disk is **offline, not missing**, and the first sweep
written must not mark twenty thousand photographs missing the first time a
drive is unplugged. This ADR writes that sweep.

New files that appeared on disk are already handled: the scan ([ADR
0065](0065-selective-import.md)) shows them and the import takes them.

## Decision

1. **A gesture on one folder, never automatic.** Synchronising runs on a folder
   on disk and every catalog folder under it, in the same root. It never runs at
   launch, on a timer, or for the whole library behind the user's back. The
   folder must sit in a root that is online, verified by its marker: otherwise
   the operation fails with `RootOffline` before reading anything. A whole
   offline volume is therefore never swept. The root is verified again just
   before writing: a disk unplugged during the walk makes every file look
   gone, and then nothing is written.
2. **Missing, and found again.**
   - A photograph whose file does not exist (the file system answers *not
     found*) is marked missing.
   - A photograph marked missing whose file exists again is cleared.
   - Any other error (permission refused, a disk that fails mid-read) changes
     nothing, and the report counts it as unreadable. Only an answer from the
     file system is evidence; a failure to ask is not.
3. **Moved, recognised by its bytes.** The folder is walked with the import's
   own enumeration: hidden entries and symlinked folders are skipped, and only
   extensions the import accepts are kept. A file no photograph of this root
   points at is *unreferenced*. A missing photograph is relinked to an
   unreferenced file when:
   - the sizes are equal;
   - the BLAKE3 checksums are equal (the checksum stored at import);
   - and exactly **one** such file exists.

   Only same-size files are hashed. Two identical copies make the match
   ambiguous: the photograph stays missing, and the report names it.
   Relinking changes the photograph's folder and filename in the catalog
   (folders are created as needed) and its searchable filename. Nothing on disk
   is touched.

   A file moved out of the synchronised folder is not looked for elsewhere. The
   user can synchronise a parent folder to widen the search. Mounted volumes are
   never scanned, the same refusal as ADR 0085 §2.
4. **New files are reported, not imported.** Unreferenced files that matched no
   missing photograph are counted and listed. Importing them stays the import's
   job, with its own options (copy or reference, presets, keywords), which a
   synchronisation has no business guessing.
5. **A dry run comes first.** The operation reports what it would do and writes
   only when asked, as geotagging does ([ADR 0176](0176-geotagging-from-a-gpx-track.md) §5).
   Nothing is ever deleted from the catalog. A missing photograph keeps its
   settings, revisions, ratings, keywords and collections, ready for the day
   its file is found.
6. **Surfaces.**
   - `Library::synchronise_folder(path, &options)` in `leyline-engine` returns
     a `SyncReport`: the photographs marked missing, those found again, those
     relinked with their new path, the ambiguous ones, the unreadable ones and
     the new files.
   - CLI: `leyline sync <library> <folder> [--write]`. Without `--write` it is
     a dry run.
   - Studio: *Library ▸ Synchronise Folder…* on the folder selected in the
     folder panel, with *Preview* and *Synchronise*; the report is its result
     line.

7. **Order of work.**
   1. ✅ Catalog, engine and CLI.
   2. ✅ The Studio's menu entry and dialog.

## Consequences

- A photograph deleted on disk shows as missing instead of failing later
  without explanation; the folder counts, which already exclude missing
  photographs, become true.
- A shoot reorganised in the file manager is found again in one gesture. Its
  edits are intact, because they were never in the file.
- An unplugged disk still marks nothing. The guarantee of ADR 0085 §5 now has
  code to protect it from, and a test.

## Rejected

- **Sweeping at launch or in the background.** It is the failure ADR 0085 §5
  warns about. A network share that answers *not found* while reconnecting
  would mark a folder missing between two clicks.
- **Relinking by filename.** Every camera counts `DSC_0001` again after
  `DSC_9999`. Two cards can hold the same names, so a name match links
  somebody's edits to the wrong photograph without a word.
- **Taking the first of two identical copies.** Either would be right about
  the pixels, but only one is where the user means to keep the photograph.
  Leyline does not guess which.
- **Removing missing photographs from the catalog.** It erases work to tidy a
  list; ADR 0085's "an unplugged disk is not an edit" applies to a deleted file
  too. Removing stays an explicit gesture on chosen photographs.
- **Importing new files during the synchronisation.** That would give an
  import without its options.
