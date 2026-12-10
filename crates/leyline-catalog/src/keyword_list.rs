//! Keyword lists in Lightroom's text format (ADR 0175): one keyword per line,
//! children indented by one tab per level, `[Name]` for a keyword Lightroom
//! does not export, `{Name}` for a synonym.
//!
//! Pure functions on strings. Reading the file and writing the catalog are
//! the engine's business; what is here can be tested without either.

use crate::KeywordNode;

/// A keyword list read from text, ready to be merged into a library.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeywordList {
    /// Every keyword to create, as its levels from the root
    /// (`["Places", "Italy", "Genoa"]`), parents before their children.
    pub paths: Vec<Vec<String>>,
    /// Synonym lines (`{…}`), which Leyline cannot hold (ADR 0175 §2).
    pub synonyms_skipped: usize,
    /// `[Name]` lines, read as ordinary keywords: they will now be exported.
    pub categories: usize,
    /// Lines skipped with their children, with the 1-based line number and
    /// the reason.
    pub skipped: Vec<(usize, String)>,
}

/// Why a text is not a keyword list at all (ADR 0175 §1): nothing of it is
/// imported.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeywordListError {
    /// A line deeper than the one above it by more than one level.
    #[error("line {line}: indented {found} levels where at most {allowed} can follow")]
    Indentation {
        /// 1-based line number.
        line: usize,
        /// Its depth, in tabs.
        found: usize,
        /// The deepest it could be.
        allowed: usize,
    },
}

/// Reads a keyword list.
///
/// A leading byte-order mark and CR line endings are accepted; blank lines
/// are ignored; names are trimmed. See ADR 0175 §1–§2 for what each kind of
/// line becomes.
pub fn parse_keyword_list(text: &str) -> Result<KeywordList, KeywordListError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut list = KeywordList::default();
    // The levels of the last keyword placed, and whether each level is
    // skipped (its children then have nowhere to go).
    let mut stack: Vec<Option<String>> = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line_number = index + 1;
        let line = raw.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        let depth = line.chars().take_while(|&c| c == '\t').count();
        if depth > stack.len() {
            return Err(KeywordListError::Indentation {
                line: line_number,
                found: depth,
                allowed: stack.len(),
            });
        }
        stack.truncate(depth);
        let entry = line[depth..].trim();

        if entry.len() >= 2 && entry.starts_with('{') && entry.ends_with('}') {
            // A synonym, one level under its keyword in Lightroom's export.
            // It opens no level, so a following child still indents under
            // that keyword.
            list.synonyms_skipped += 1;
            continue;
        }
        let name = match entry.strip_prefix('[').and_then(|e| e.strip_suffix(']')) {
            Some(inner) => {
                list.categories += 1;
                inner.trim()
            }
            None => entry,
        };
        let parent_skipped = stack.iter().any(Option::is_none);
        let placed = if parent_skipped {
            None
        } else if name.is_empty() {
            list.skipped
                .push((line_number, "an empty keyword name".to_owned()));
            None
        } else if name.contains('/') {
            list.skipped.push((
                line_number,
                format!("{name:?} contains '/', the path separator"),
            ));
            None
        } else {
            Some(name.to_owned())
        };
        if let Some(name) = &placed {
            let mut path: Vec<String> = stack.iter().flatten().cloned().collect();
            path.push(name.clone());
            if !list.paths.contains(&path) {
                list.paths.push(path);
            }
        }
        stack.push(placed);
    }
    Ok(list)
}

/// Writes a keyword tree in the format Lightroom reads (ADR 0175 §4): one tab
/// per level, LF endings, a final newline, no brackets or braces.
pub fn write_keyword_list(tree: &[KeywordNode]) -> String {
    fn walk(nodes: &[KeywordNode], depth: usize, out: &mut String) {
        for node in nodes {
            out.extend(std::iter::repeat_n('\t', depth));
            out.push_str(&node.name);
            out.push('\n');
            walk(&node.children, depth + 1, out);
        }
    }
    let mut out = String::new();
    walk(tree, 0, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use leyline_core::KeywordId;

    fn levels(path: &[&str]) -> Vec<String> {
        path.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn a_lightroom_export_reads_as_its_tree() {
        let text = "\u{feff}Places\r\n\tItaly\r\n\t\tGenoa\r\n\t\t\t{Genova}\r\n\t\tNaples\r\n[People]\r\n\tFamily\r\n\r\nBirds\n";
        let list = parse_keyword_list(text).unwrap_or_default();
        assert_eq!(
            list.paths,
            vec![
                levels(&["Places"]),
                levels(&["Places", "Italy"]),
                levels(&["Places", "Italy", "Genoa"]),
                levels(&["Places", "Italy", "Naples"]),
                levels(&["People"]),
                levels(&["People", "Family"]),
                levels(&["Birds"]),
            ]
        );
        assert_eq!(list.synonyms_skipped, 1);
        assert_eq!(list.categories, 1);
        assert!(list.skipped.is_empty());
    }

    #[test]
    fn a_child_after_a_synonym_still_belongs_to_the_keyword() {
        let list = parse_keyword_list("Birds\n\t{Avians}\n\tHeron\n").unwrap_or_default();
        assert_eq!(
            list.paths,
            vec![levels(&["Birds"]), levels(&["Birds", "Heron"])]
        );
    }

    #[test]
    fn a_name_with_a_slash_is_skipped_with_its_children() {
        let list = parse_keyword_list("A/B\n\tChild\nC\n").unwrap_or_default();
        assert_eq!(list.paths, vec![levels(&["C"])]);
        assert_eq!(list.skipped.len(), 1);
        assert_eq!(list.skipped[0].0, 1);
    }

    #[test]
    fn over_indentation_refuses_the_whole_file() {
        assert_eq!(
            parse_keyword_list("A\n\t\tToo deep\n"),
            Err(KeywordListError::Indentation {
                line: 2,
                found: 2,
                allowed: 1
            })
        );
        assert!(parse_keyword_list("\tStarts indented\n").is_err());
    }

    #[test]
    fn a_repeated_path_is_listed_once() {
        let list = parse_keyword_list("A\n\tB\nA\n\tB\n").unwrap_or_default();
        assert_eq!(list.paths, vec![levels(&["A"]), levels(&["A", "B"])]);
    }

    #[test]
    fn writing_then_reading_gives_the_same_paths() {
        let node = |id: i64, name: &str, path: &str, children| KeywordNode {
            keyword: KeywordId::new(id),
            name: name.to_owned(),
            path: path.to_owned(),
            children,
        };
        let tree = vec![
            node(
                1,
                "Nature",
                "Nature",
                vec![node(
                    2,
                    "Birds",
                    "Nature/Birds",
                    vec![node(3, "Heron", "Nature/Birds/Heron", vec![])],
                )],
            ),
            node(4, "Travel", "Travel", vec![]),
        ];
        let text = write_keyword_list(&tree);
        assert_eq!(text, "Nature\n\tBirds\n\t\tHeron\nTravel\n");
        let list = parse_keyword_list(&text).unwrap_or_default();
        assert_eq!(
            list.paths,
            vec![
                levels(&["Nature"]),
                levels(&["Nature", "Birds"]),
                levels(&["Nature", "Birds", "Heron"]),
                levels(&["Travel"]),
            ]
        );
    }
}
