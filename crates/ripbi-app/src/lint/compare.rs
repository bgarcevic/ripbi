//! Compare the same checks on two checkouts. Source coordinates locate a
//! violation but never identify it, so moving a declaration is harmless.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::{Coverage, CoverageStatus, Finding, LintOutcome, LintRequest, load_inputs, policy};
use crate::{Observer, ScanError, Verdict, scan};

/// Relationship of a finding to the other checkout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BaselineState {
    /// Confirmed on the current checkout only.
    New,
    /// Detected in both checkouts.
    Existing,
    /// Confirmed on the baseline only.
    Fixed,
    /// Missing inputs or incomplete checks prevent an absence claim.
    Unverified,
}

impl BaselineState {
    /// Lowercase name for human and plain output.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Existing => "existing",
            Self::Fixed => "fixed",
            Self::Unverified => "unverified",
        }
    }
}

/// Comparison metadata. Current findings stay in the outcome with a state.
#[derive(Debug, Clone, Serialize)]
pub struct Comparison {
    /// Baseline directory as supplied by the caller.
    pub root: PathBuf,
    /// Friendly name, for example the base branch.
    pub label: Option<String>,
    /// Active new violations.
    pub new: usize,
    /// Active violations seen before.
    pub existing: usize,
    /// Active current violations with no reliable baseline.
    pub unverified: usize,
    /// Previously active violations no longer detected.
    pub fixed: Vec<Finding>,
    /// Baseline violations that cannot be confirmed fixed.
    pub unverified_before: Vec<Finding>,
    /// Missing artifacts and incomplete checks on either side.
    pub gaps: Vec<String>,
    /// Rules excluded from both evaluations by the current policy.
    pub disabled_rules: Vec<String>,
}

type Check = (PathBuf, String);
type Key = (Check, String);

// Absolute inputs can be shared across checkouts. Prefer the selected
// checkout and then strip the current root for those shared paths.
type Roots<'a> = [&'a Path; 2];

fn check(root: Roots<'_>, path: &Path, rule: &str) -> Check {
    let path = root
        .iter()
        .find_map(|dir| path.strip_prefix(dir).ok())
        .unwrap_or(path);
    (path.to_owned(), rule.to_ascii_uppercase())
}

fn key(root: Roots<'_>, f: &Finding) -> Key {
    (check(root, &f.artifact, &f.rule_id), f.owner.to_lowercase())
}

fn detected(root: Roots<'_>, out: &LintOutcome) -> BTreeSet<Key> {
    out.findings
        .iter()
        .map(|f| key(root, f))
        .chain(
            out.hidden
                .iter()
                .map(|(path, rule, owner)| (check(root, path, rule), owner.to_lowercase())),
        )
        .collect()
}

fn coverage<'a>(root: Roots<'_>, rows: &'a [Coverage]) -> BTreeMap<Check, &'a Coverage> {
    rows.iter()
        .filter(|row| row.status != CoverageStatus::Inapplicable)
        .map(|row| (check(root, &row.artifact, &row.rule_id), row))
        .collect()
}

fn gaps(
    current: &BTreeMap<Check, &Coverage>,
    before: &BTreeMap<Check, &Coverage>,
) -> BTreeMap<Check, String> {
    let mut gaps = BTreeMap::new();
    for (side, rows, other) in [("current", current, before), ("baseline", before, current)] {
        for (id, row) in rows {
            let (path, rule) = id;
            if row.status == CoverageStatus::Incomplete {
                let reason = row.reason.as_deref().unwrap_or("incomplete coverage");
                gaps.insert(
                    id.clone(),
                    format!("{rule} in {} ({side}) — {reason}", path.display()),
                );
            } else if !other.contains_key(id) {
                gaps.entry(id.clone()).or_insert_with(|| format!("{rule} in {} was only checked in the {side} checkout. Check the input selection and rule applicability.",path.display()));
            }
        }
    }
    gaps
}

/// Run lint against two checkouts using the current rule catalog, severity
/// overrides, packs and external exceptions for both.
///
/// # Errors
/// Returns an error when the baseline directory, inputs or policy cannot be read.
pub fn compare(
    request: &LintRequest,
    root: &Path,
    label: Option<String>,
    observer: &mut dyn Observer,
) -> Result<LintOutcome, ScanError> {
    let cwd = request.absolute(root);
    if !cwd.is_dir() {
        return Err(ScanError::new(format!(
            "lint baseline is not a directory: {}",
            cwd.display()
        ))
        .with_hint("pass --compare-root pointing to another checkout"));
    }
    let previous = LintRequest {
        cwd,
        no_input: true,
        ..request.clone()
    };
    let policy = policy::Policy::read(request)?;
    let session = load_inputs(request, observer)?;
    observer.stage(scan::Stage::Findings);
    let mut out = session.with_policy(request, &policy, None)?;
    let before = load_inputs(&previous, &mut ())
        .and_then(|base| base.with_policy(&previous, &policy, out.model.as_deref()))
        .map_err(|error| {
            ScanError::new(format!("cannot lint baseline {}: {error}", root.display()))
                .with_hint("check that the same relative inputs exist in both checkouts")
        })?;
    let current_root = [request.cwd.as_path(), request.cwd.as_path()];
    let previous_root = [previous.cwd.as_path(), request.cwd.as_path()];
    let gaps = gaps(
        &coverage(current_root, &out.coverage),
        &coverage(previous_root, &before.coverage),
    );
    // A project-wide duplicate group may lose a member in a different artifact.
    let cross_artifact: BTreeSet<_> = policy
        .rules
        .iter()
        .filter(|(r, _)| {
            r.checks_duplicate_measures()
                && gaps.keys().any(|(_, id)| id.eq_ignore_ascii_case(&r.id))
        })
        .map(|(r, _)| r.id.to_ascii_uppercase())
        .collect();
    let incomplete = |id: &Check| gaps.contains_key(id) || cross_artifact.contains(&id.1);
    let now = detected(current_root, &out);
    let then = detected(previous_root, &before);
    let mut comparison = Comparison {
        root: root.into(),
        label,
        new: 0,
        existing: 0,
        unverified: 0,
        fixed: Vec::new(),
        unverified_before: Vec::new(),
        gaps: Vec::new(),
        disabled_rules: out
            .rules
            .iter()
            .filter(|rule| !rule.enabled)
            .map(|rule| rule.id.clone())
            .collect(),
    };
    for finding in &mut out.findings {
        let id = key(current_root, finding);
        let active = usize::from(finding.suppressions.is_empty());
        finding.baseline_state = Some(if then.contains(&id) {
            comparison.existing += active;
            BaselineState::Existing
        } else if incomplete(&id.0) {
            comparison.unverified += active;
            BaselineState::Unverified
        } else {
            comparison.new += active;
            BaselineState::New
        });
    }
    for mut finding in before.findings {
        let id = key(previous_root, &finding);
        if !finding.suppressions.is_empty() || now.contains(&id) {
            continue;
        }
        // A baseline group index has no meaning in the current inventory.
        finding.duplicate_group = None;
        if incomplete(&id.0) {
            finding.baseline_state = Some(BaselineState::Unverified);
            comparison.unverified_before.push(finding);
        } else {
            finding.baseline_state = Some(BaselineState::Fixed);
            comparison.fixed.push(finding);
        }
    }
    comparison.gaps = gaps.into_values().collect();
    out.verdict = if out.strict && !comparison.gaps.is_empty() {
        Verdict::Incomplete
    } else if out.findings.iter().any(|f| {
        f.baseline_state == Some(BaselineState::New)
            && f.suppressions.is_empty()
            && f.severity >= out.fail_on
    }) {
        Verdict::Findings
    } else {
        Verdict::Clean
    };
    out.compare = Some(comparison);
    Ok(out)
}
