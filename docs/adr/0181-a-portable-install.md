# ADR 0181 — A portable install

**Status:** Accepted — 2026-12

## Context

Leyline keeps a library's work inside the library's own folder ([ADR
0010](0010-relative-paths.md)). What it keeps *outside* any library is small
but real:
- the preferences;
- the recent-libraries list;
- the record of the last panic;
- the installed derive processors and mask detectors;
- the extracted user guide.

All of these go to the operating system's per-user folders (`~/.config`,
`%APPDATA%`, `~/Library`). A photographer who runs Leyline from a USB stick
between two machines, or on a computer where nothing may be installed per
user, takes the libraries along and leaves the rest behind on each machine.
`LIGHTCRAFT-IDEAS.md` lists *portable mode* among the small ergonomic ideas.

These locations are also resolved in seven places, each calling
`directories::ProjectDirs` on its own: any change to where Leyline keeps its
files is seven changes today.

## Decision

1. **One place decides.** `leyline_core::app_dirs` gives the configuration
   folder and the cache folder, and every caller goes through it. Nothing
   else in the code names a per-user folder.
2. **A file next to the program switches it.** If a file named
   `portable.txt` sits in the folder of the running executable, both
   folders move into `Leyline Data/` beside it (`Leyline Data/config`,
   `Leyline Data/cache`). On Linux, where Leyline ships as an AppImage whose
   executable runs from a read-only mount, the folder is the one holding the
   AppImage (`$APPIMAGE`). The file's content is ignored. Its presence is the
   whole switch, so it can be created by hand in any file manager.
3. **No fallback.** In portable mode, a `Leyline Data/` that cannot be written
   fails where saving fails today, with its path. Writing silently to the
   per-user folder instead would leave the same settings in two places, and
   the portable copy would quietly stop being the one in use.
4. **Libraries are not moved or changed.** They are folders the user chose,
   and already portable by ADR 0010. The recent-libraries list keeps absolute
   paths, so on a stick that changes drive letter it can name a path that is
   gone. Opening the library again fixes the entry, as it does today when a
   library moves.

## Consequences

- Leyline can run from a stick with its preferences, processors and detectors
  travelling with it.
- Seven resolutions become one, and the next change to these folders is one
  edit.
- A user who drops `portable.txt` next to an installed Leyline starts with
  fresh preferences. Nothing is copied over: copying would decide for the
  user which machine's settings win.

## Rejected

- **A command-line flag** (`--portable`). The program is started by a
  double-click, by a launcher or by a file manager, and none of these pass
  flags.
- **Detecting removable media.** It guesses, and it changes behaviour when a
  stick is used for an installed copy.
- **Copying the per-user settings into the portable folder on first run.**
  See *Consequences*.
