# ADR 0175 — Keyword lists in Lightroom's text format

**Status:** Accepted — 2026-12

## Context

A photographer arriving from Lightroom Classic brings a keyword vocabulary
built over years: hundreds of keywords in a hierarchy (`Places > Italy >
Genoa`). Leyline has the same tree (the catalog's `keywords` table, paths joined
by `/`, in the interface since [ADR 0134](0134-keywords-in-the-interface.md)), but the only way in
is typing it again, one keyword at a time. The way out is the same.
`LIGHTCRAFT-IDEAS.md` #8 and `PROJECT-REVIEW` §6.3 (5) list this as the
cheapest interoperability gap.

Lightroom's *Metadata ▸ Export Keywords* and *Import Keywords* use a plain
text file:
- one keyword per line, children indented by one tab per level;
- `[Name]` marks a keyword Lightroom does not write into exported files;
- `{Name}` on the line under a keyword is a synonym of that keyword.

The same file is what keyword vocabularies are sold and shared as.

## Decision

1. **The format, read.** The file is UTF-8, with or without a byte-order
   mark, and with LF or CRLF line endings. Blank lines are ignored. The
   leading tabs give the depth. A line deeper than the line above it by more
   than one level makes the file *not a keyword list*: the import is refused
   before anything is written, with the line number. A name is trimmed of
   surrounding spaces.
2. **What Leyline cannot hold is said, not guessed.**
   - **Synonyms** (`{…}`): Leyline has no synonyms. They are skipped and
     counted.
   - **`[Name]`**: Leyline has no "never exported" flag: every keyword
     is written into exported files ([ADR 0157](0157-what-the-exported-file-says.md)). Such a line becomes an ordinary
     keyword `Name` and is counted, so the photographer knows those
     keywords will now be exported.
   - **A name Leyline refuses** (one containing `/`, the path separator):
     the line is skipped, and so is everything under it, which has nowhere
     to go. Each skip is reported with its line number.
3. **Import merges and never takes anything away.** Every path the file
   names and the library lacks is created. A keyword that already exists is
   left as it is. Nothing is renamed, deleted, moved, or put on or taken off
   a photograph. Importing the same file twice changes nothing the second
   time. The whole file is parsed and checked before the first keyword is
   created.
4. **The format, written.** The export writes the library's whole tree in
   the order `keyword_tree` gives (siblings by name): one tab per level, LF
   line endings, UTF-8 without a byte-order mark, and a final newline. That
   is what Lightroom reads. It writes no brackets and no braces, since
   Leyline holds neither. A name that itself begins with `[` or `{` would be
   read back by Lightroom, and by Leyline, as a category or a synonym. The
   format has no escaping, so this ambiguity is documented here rather than
   invented around.
5. **Surfaces.** The parser and the writer are pure functions in
   `leyline-catalog` (`keyword_list`), with no I/O, so they are tested on
   strings. `Library::import_keyword_list(text)` returns a report and
   `Library::export_keyword_list()` returns the text, both through the SDK.
   - The CLI gets `leyline keywords-export <library> [<file>]`, which writes
     to stdout without a file, and `leyline keywords-import <library>
     <file>`, which prints the report.
   - Studio gets *Library ▸ Import Keyword List…* and *Export Keyword
     List…*, with the report in the status line.
   - No MCP verb: a vocabulary is set up once, by a person.

## Rejected

- **Synonyms in the catalog**: a schema change and a search feature to make
  them mean anything. That is worth its own decision the day someone asks
  for them, not a side effect of an import.
- **A "never exported" flag**: it would change what ADR 0157 writes into
  every exported file. Counting the brackets keeps the photographer informed
  without it.
- **Applying keywords to photographs from the file**: the format carries no
  photographs. Keywords on photographs arrive through XMP ([ADR 0047](0047-xmp-sidecar-read.md)).
- **A CSV or JSON format of our own**: nobody else reads it, and the point is
  to meet the vocabularies that already exist.
- **Lenient indentation** (attaching an over-indented line to the nearest
  keyword): it guesses a hierarchy the file does not state, and a wrong guess
  is hard to undo since import never deletes.

## Consequences

- A Lightroom vocabulary comes in with one command or one menu item, and
  goes back out the same way.
- Round trip: exporting then importing into an empty library rebuilds the
  same tree, which a test pins.
- The only thing lost going from Lightroom to Leyline is synonyms, and the
  report says how many.
