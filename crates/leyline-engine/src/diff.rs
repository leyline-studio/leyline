//! What changed between two develop states (ADR 0142).
//!
//! The history panel had nothing to show but timestamps, while every
//! revision carries its complete settings (`docs/pipeline.md` §3.2). This
//! module answers the question those two facts make obvious: *which settings
//! does this revision hold differently from the one before it?*
//!
//! The answer is a list of **keys of the stored document**, not words: the
//! engine names things in the vocabulary of the format it writes, and the
//! clients — which have translations — turn a key into a label.

use leyline_core::Settings;

/// The `settings_json` keys that differ between two develop states, **sorted
/// by key**.
///
/// Sorted because that is what the serialized form gives (`serde_json`'s
/// object is a `BTreeMap` here) and because the answer has to be
/// deterministic; a client that wants the order of its own panel sorts the
/// labels it turns these into, in the language it shows them.
///
/// Compared through the serialized form rather than field by field, for the
/// reason `docs/pipeline.md` §3.2 makes the format a contract: a field added
/// to `Settings` appears here the day it is added, without a second list to
/// keep in step. A neutral field serializes to nothing on both sides and is
/// therefore not a change.
///
/// `schema` is never reported: it is the document's own version, not a
/// setting anybody moved.
#[must_use]
pub fn changed_settings(before: &Settings, after: &Settings) -> Vec<String> {
    setting_changes(before, after)
        .into_iter()
        .map(|change| change.key)
        .collect()
}

/// One setting two develop states hold differently, with both values
/// (ADR 0183 §1).
#[derive(Debug, Clone, PartialEq)]
pub struct SettingChange {
    /// The `settings_json` key.
    pub key: String,
    /// The stored value on the first side; `None` when that document does not
    /// carry the key, as it does not for a neutral curve or an empty list.
    pub before: Option<serde_json::Value>,
    /// The stored value on the second side, with the same convention.
    pub after: Option<serde_json::Value>,
}

/// The settings that differ between two develop states and what each side
/// holds, sorted by key. Compared exactly as [`changed_settings`] says, which
/// is this list without its values.
#[must_use]
pub fn setting_changes(before: &Settings, after: &Settings) -> Vec<SettingChange> {
    let (Ok(before), Ok(after)) = (serde_json::to_value(before), serde_json::to_value(after))
    else {
        return Vec::new();
    };
    let (Some(before), Some(after)) = (before.as_object(), after.as_object()) else {
        return Vec::new();
    };
    // The union of both documents' keys: a setting that went back to neutral
    // is gone from `after` and is just as much a change as one that appeared.
    let keys: std::collections::BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    keys.into_iter()
        .filter(|key| key.as_str() != "schema" && before.get(*key) != after.get(*key))
        .map(|key| SettingChange {
            key: key.clone(),
            before: before.get(key).cloned(),
            after: after.get(key).cloned(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_state_compared_with_itself_changed_nothing() {
        let settings = Settings::default();
        assert!(changed_settings(&settings, &settings).is_empty());
    }

    #[test]
    fn a_moved_slider_is_named_by_its_key() {
        let before = Settings::default();
        let mut after = before.clone();
        after.exposure = 0.35;
        assert_eq!(changed_settings(&before, &after), vec!["exposure"]);
    }

    #[test]
    fn a_setting_back_at_neutral_is_a_change_too() {
        let before = Settings {
            contrast: 20,
            ..Settings::default()
        };
        let after = Settings::default();
        assert_eq!(changed_settings(&before, &after), vec!["contrast"]);
    }

    #[test]
    fn the_document_version_is_not_a_setting() {
        let before = Settings::default();
        let mut after = before.clone();
        after.schema += 1;
        assert!(changed_settings(&before, &after).is_empty());
    }

    /// A reprocess moves no slider: what it changes is the rendering axis,
    /// and the history has to be able to say so (ADR 0142 §2).
    #[test]
    fn a_reprocess_shows_up_as_the_stage_map() {
        let before = Settings::default();
        let mut after = before.clone();
        after.stages.insert("gains".to_owned(), 2);
        assert_eq!(changed_settings(&before, &after), vec!["stages"]);
    }

    #[test]
    fn several_settings_are_reported_sorted_by_key() {
        let before = Settings::default();
        let mut after = before.clone();
        after.exposure = 1.0;
        after.contrast = 10;
        after.rotation = 90.0;
        assert_eq!(
            changed_settings(&before, &after),
            vec!["contrast", "exposure", "rotation"]
        );
    }

    /// ADR 0183 §1: both sides' values, and a neutral side is an absence.
    #[test]
    fn a_change_carries_both_values() {
        let before = Settings::default();
        let mut after = before.clone();
        after.stages.insert("gains".to_owned(), 2);
        let changes = setting_changes(&before, &after);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].key, "stages");
        assert_eq!(changes[0].before, None);
        assert_eq!(changes[0].after, Some(serde_json::json!({"gains": 2})));
        // Read the other way round, the sides swap and nothing else.
        let back = setting_changes(&after, &before);
        assert_eq!(back[0].before, changes[0].after);
        assert_eq!(back[0].after, None);
    }
}
