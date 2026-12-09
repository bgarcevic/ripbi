//! Read Tabular Editor's annotation on its owning model or object.

use std::path::Path;

use serde::Deserialize;

use super::{SkipKind, SkipNotice};

/// A canonical annotation takes precedence over the historical misspelling.
pub(super) fn priority(name: &str) -> Option<u8> {
    if name.eq_ignore_ascii_case("BestPracticeAnalyzer_IgnoreRules") {
        Some(2)
    } else if name.eq_ignore_ascii_case("BestPractizeAnalyzer_IgnoreRules") {
        Some(1)
    } else {
        None
    }
}

#[derive(Deserialize)]
struct IgnoreRules {
    #[serde(rename = "RuleIDs")]
    ids: Vec<String>,
}

/// A malformed payload suppresses nothing. Keep its file and owner in a notice.
pub(super) fn decode(
    value: &str,
    path: &Path,
    location: String,
    owner: &str,
    skips: &mut Vec<SkipNotice>,
) -> Vec<String> {
    match serde_json::from_str::<IgnoreRules>(value) {
        Ok(rules) => rules.ids,
        Err(error) => {
            skips.push(SkipNotice {
                path: path.to_path_buf(),
                location: Some(location),
                kind: SkipKind::MalformedValue,
                detail: format!("invalid BPA ignore annotation on {owner}: {error}"),
            });
            Vec::new()
        }
    }
}

/// Only retain annotation values consulted by the bundled catalogs.
pub(super) fn is_lint_annotation(name: &str) -> bool {
    matches!(
        name.trim_matches('\''),
        "Vertipaq_Cardinality"
            | "Vertipaq_RowCount"
            | "Vertipaq_RIViolationInvalidRows"
            | "LongLengthRowCount"
            | "DateTimeWithHourMinSec"
            | "__PBI_LocalDateTable"
            | "__PBI_TemplateDateTable"
    )
}
