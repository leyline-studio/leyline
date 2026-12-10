//! Keyword lists in Lightroom's text format, merged into and written from the
//! library (ADR 0175).

use std::collections::HashMap;

use leyline_catalog::{parse_keyword_list, write_keyword_list};

use super::*;

/// What [`Library::import_keyword_list`] did (ADR 0175 §2–§3).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeywordListImport {
    /// Keywords the library lacked, now created.
    pub created: usize,
    /// Keywords the file names that the library already had, left as they
    /// were.
    pub existing: usize,
    /// Synonym lines, which Leyline cannot hold.
    pub synonyms_skipped: usize,
    /// `[Name]` lines, imported as ordinary keywords: they will be written
    /// into exported files like every other keyword (ADR 0157).
    pub categories: usize,
    /// Lines skipped with everything under them: 1-based line number and
    /// reason.
    pub skipped: Vec<(usize, String)>,
}

impl Library {
    /// Merges a keyword list into the library (ADR 0175 §3): every path it
    /// names and the library lacks is created; nothing is renamed, deleted,
    /// moved, or put on a photograph. A text that is not a keyword list is
    /// refused before anything is written.
    pub fn import_keyword_list(&self, text: &str) -> Result<KeywordListImport> {
        let list = parse_keyword_list(text).map_err(|e| {
            LeylineError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("not a keyword list: {e}"),
            ))
        })?;
        let mut known: HashMap<String, KeywordId> = HashMap::new();
        fn index(nodes: &[KeywordNode], known: &mut HashMap<String, KeywordId>) {
            for node in nodes {
                known.insert(node.path.clone(), node.keyword);
                index(&node.children, known);
            }
        }
        index(&self.keyword_tree()?, &mut known);

        let mut report = KeywordListImport {
            synonyms_skipped: list.synonyms_skipped,
            categories: list.categories,
            skipped: list.skipped,
            ..KeywordListImport::default()
        };
        for levels in &list.paths {
            let path = levels.join("/");
            if known.contains_key(&path) {
                report.existing += 1;
                continue;
            }
            // Parents come before their children in the list, so the parent
            // is known by now, created or already there.
            let parent = match levels.split_last() {
                Some((_, parents)) if !parents.is_empty() => known.get(&parents.join("/")).copied(),
                _ => None,
            };
            let Some(name) = levels.last() else {
                continue;
            };
            let keyword = self.create_keyword(parent, name)?;
            known.insert(path, keyword);
            report.created += 1;
        }
        Ok(report)
    }

    /// The library's whole keyword tree as a keyword list Lightroom reads
    /// (ADR 0175 §4).
    pub fn export_keyword_list(&self) -> Result<String> {
        Ok(write_keyword_list(&self.keyword_tree()?))
    }
}
