//! Selected cleanup with tomix. The source project is never an edit target.
//! Preview and export independently run the same disposable local experiment.
mod project;
mod tomix;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use ripbi_core::{DependencyGraph, ObjectId, SizeBasis};
use serde::{Deserialize, Serialize};

use crate::{
    ScanError,
    output::ScanOutput,
    scan::{self, Scan, ScanOutcome, ScanRequest, Verdict},
};
use project::{Scratch, Source};

/// Display IDs as printed by the scan. A reason takes priority over removal.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    /// Unused objects proposed for removal.
    #[serde(default)]
    pub remove: Vec<String>,
    /// Unused measures to annotate with ripbi_keep.
    #[serde(default)]
    pub keep: BTreeMap<String, String>,
}

/// Storage attributed to a selected object by a real storage catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Measurement {
    /// The object whose storage was measured.
    pub id: String,
    /// The observed byte count.
    pub bytes: u64,
    /// Files, lower bound, or engine memory.
    pub basis: String,
}

/// A review artifact. An export recomputes every field and rejects drift.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    /// Cleanup artifact version.
    pub schema_version: u32,
    /// SHA-256 over the model and effective scan inputs.
    pub fingerprint: String,
    /// Whether both scans must have complete coverage.
    pub strict: bool,
    /// Explicit choices used to build this preview.
    pub selection: Selection,
    /// Selected objects proven absent after rescan.
    pub removed: Vec<String>,
    /// Previously unused objects protected by the new annotations.
    pub retained: Vec<String>,
    /// References to proposed removals, as reported by the original scan.
    pub dependents: Vec<String>,
    /// Additional removals, settings or relationships affected by the batch.
    pub cascades: Vec<String>,
    /// Additional affected objects require their own export approval.
    pub requires_cascade: bool,
    /// Reasons export is unavailable.
    pub blocked: Vec<String>,
    /// Measured object storage only, never an estimate for measures.
    pub storage: Vec<Measurement>,
    /// Unresolved bindings and DAX owners newly observed in the copy.
    pub new_broken: Vec<String>,
    /// Unverified areas of the original scan.
    pub gaps_before: Vec<String>,
    /// Unverified areas of the edited scan.
    pub gaps_after: Vec<String>,
    /// Number of original report inputs used for both scans.
    pub reports: usize,
    /// Unified diff against the model's parent directory.
    pub patch: String,
}

/// Only explicit exports can persist changes. Neither target can already exist.
pub enum Destination<'a> {
    /// A patch, applicable from the original model's parent directory.
    Patch(&'a Path),
    /// A fresh project directory.
    Copy(&'a Path),
}

impl Plan {
    /// Save a review JSON file without replacing an earlier plan.
    ///
    /// # Errors
    /// Invalid destination or a file write failure.
    pub fn write(&self, request: &ScanRequest, path: &Path) -> Result<(), ScanError> {
        let (_, source) = original(request, self.strict)?;
        source.check_destination(path)?;
        if source.fingerprint()? != self.fingerprint {
            return Err(stale());
        }
        let mut bytes =
            serde_json::to_vec_pretty(self).map_err(|e| ScanError::new(e.to_string()))?;
        bytes.push(b'\n');
        project::write_new(path, &bytes)
    }

    /// Check the review and the independent cascade decision.
    ///
    /// # Errors
    /// Incomplete review, unapproved cascades or a failed rescan.
    pub fn check(&self, accept_cascade: bool) -> Result<(), ScanError> {
        if !self.blocked.is_empty() {
            return Err(ScanError::new(format!(
                "cleanup blocked: {}",
                self.blocked.join(", ")
            )));
        }
        if self.requires_cascade && !accept_cascade {
            return Err(
                ScanError::new("dependent changes require separate approval")
                    .with_hint("review the cascades and diff before using --accept-cascade"),
            );
        }
        if self.patch.is_empty() {
            return Err(ScanError::new("no changes to export"));
        }
        Ok(())
    }
}

fn stale() -> ScanError {
    ScanError::new("the cleanup plan is stale").with_hint(
        "rerun the preview with the same model, reports and evidence, then review the new diff",
    )
}

fn complete(result: Scan, strict: bool) -> Result<Box<ScanOutcome>, ScanError> {
    let Scan::Done(outcome) = result else {
        return Err(ScanError::new("cleanup needs a report-backed scan"));
    };
    if outcome.verdict(strict) == Verdict::Incomplete {
        return Err(ScanError::new(format!(
            "strict cleanup refused {} coverage gap(s)",
            outcome.output.skips.len()
        ))
        .with_hint(
            "inspect ripbi scan --strict --json, resolve the gaps and refresh the preview",
        ));
    }
    Ok(outcome)
}

fn original(request: &ScanRequest, strict: bool) -> Result<(Box<ScanOutcome>, Source), ScanError> {
    if request.ignore_keep
        || request.compare.is_some()
        || !request.types.is_empty()
        || request.broken
    {
        return Err(ScanError::new(
            "cleanup requires an unfiltered current scan with keep annotations enabled",
        ));
    }
    let before = complete(scan::run(request, &mut ())?, strict)?;
    let source = Source::from_scan(request, &before)?;
    Ok((before, source))
}

fn candidate<'a>(outcome: &'a ScanOutcome, name: &str) -> Result<&'a ObjectId, ScanError> {
    let mut matched = outcome.removable.iter().filter(|id| id.to_string() == name);
    let Some(id) = matched.next() else {
        return Err(
            ScanError::new(format!("{name} is not an unused cleanup candidate"))
                .with_hint("use the current scan's exact object ID"),
        );
    };
    if matched.next().is_some()
        || !matches!(
            id,
            ObjectId::Measure { .. } | ObjectId::Column { .. } | ObjectId::Table { .. }
        )
        || !outcome
            .output
            .findings
            .iter()
            .any(|f| f.id == name && f.kind == crate::output::kind_of(id))
    {
        return Err(ScanError::new(format!(
            "unsupported or ambiguous cleanup target {name}"
        )));
    }
    Ok(id)
}

fn validate(selection: &Selection, before: &ScanOutcome) -> Result<(), ScanError> {
    if selection.remove.is_empty() && selection.keep.is_empty() {
        return Err(ScanError::new(
            "select at least one unused measure, column or table",
        ));
    }
    for id in &selection.remove {
        candidate(before, id)?;
    }
    for (id, reason) in &selection.keep {
        if !matches!(candidate(before, id)?, ObjectId::Measure { .. })
            || reason.trim().is_empty()
            || reason.contains(['\n', '\r', '\0'])
        {
            return Err(ScanError::new(format!(
                "give {id} a single-line reason for keeping the measure"
            )));
        }
    }
    Ok(())
}

fn gaps(output: &ScanOutput) -> Vec<String> {
    output
        .skips
        .iter()
        .map(|n| format!("{} · {} · {}", n.kind, n.path, n.detail))
        .collect()
}

fn broken(output: &ScanOutput) -> BTreeSet<String> {
    let bindings = output.broken.iter().map(|b| {
        format!(
            "{} · {} · {} · {}",
            b.report, b.target, b.reason, b.provenance
        )
    });
    let owners = output.broken_artifacts.iter().map(|b| {
        format!(
            "{} · {} · {} · {:?} · {:?}",
            b.report.as_deref().unwrap_or("model"),
            b.id,
            b.unresolved_references.join(", "),
            b.invalid_arguments,
            b.visual_only_functions
        )
    });
    bindings.chain(owners).collect()
}

fn measurement(f: &crate::output::Finding) -> Option<Measurement> {
    let size = f.storage?;
    let basis = match size.basis {
        SizeBasis::Files => "files",
        SizeBasis::LowerBound => "lower_bound",
        SizeBasis::Engine => "engine",
    };
    Some(Measurement {
        id: f.id.clone(),
        bytes: size.bytes?,
        basis: basis.into(),
    })
}

struct Experiment {
    source: Source,
    scratch: Scratch,
    plan: Plan,
    after: ScanOutput,
}

fn experiment(
    request: &ScanRequest,
    selection: Selection,
    strict: bool,
    expected: Option<&str>,
) -> Result<Experiment, ScanError> {
    let (before, source) = original(request, strict)?;
    let fingerprint = source.fingerprint()?;
    if expected.is_some_and(|s| s != fingerprint) {
        return Err(stale());
    }
    validate(&selection, &before)?;
    let scratch = source.scratch()?;
    for (name, reason) in &selection.keep {
        scratch.keep(candidate(&before, name)?, reason)?;
    }
    let retained_scan = if selection.keep.is_empty() {
        None
    } else {
        Some(complete(
            scan::rescan_copy(request, &scratch.model)?,
            strict,
        )?)
    };
    let adjusted = retained_scan.as_deref().unwrap_or(&before);
    for (name, reason) in &selection.keep {
        let ObjectId::Measure { table, measure } = candidate(&before, name)? else {
            return Err(ScanError::new("only measures can be kept here"));
        };
        let verified = adjusted
            .model
            .tables
            .iter()
            .filter(|t| ripbi_core::NameKey::new(&t.name) == *table)
            .flat_map(|t| &t.measures)
            .any(|m| {
                ripbi_core::NameKey::new(&m.name) == *measure
                    && m.keep.as_deref() == Some(reason.trim())
            });
        if !verified || adjusted.removable.iter().any(|id| id.to_string() == *name) {
            return Err(ScanError::new(format!("tomix did not retain {name}")));
        }
    }
    let retained: Vec<_> = before
        .removable
        .iter()
        .filter(|id| !adjusted.removable.contains(id))
        .map(ToString::to_string)
        .collect();
    let selected: BTreeSet<_> = selection
        .remove
        .iter()
        .filter(|id| !retained.contains(id))
        .map(|name| candidate(adjusted, name))
        .collect::<Result<_, _>>()?;
    let mut dependents = Vec::new();
    let mut storage = Vec::new();
    for id in &selected {
        if let Some(f) = adjusted
            .output
            .findings
            .iter()
            .find(|f| f.id == id.to_string() && f.kind == crate::output::kind_of(id))
        {
            dependents.extend(
                f.used_by
                    .iter()
                    .map(|link| format!("{} → {id} · {}", link.id, link.provenance)),
            );
            let included_in_table = if let ObjectId::Column { table, .. } = id {
                selected.iter().any(
                    |other| matches!(other, ObjectId::Table { table: owner } if owner == table),
                )
            } else {
                false
            };
            if let Some(size) = measurement(f)
                && !included_in_table
            {
                storage.push(size);
            }
        }
    }
    let ids: Vec<_> = selected.into_iter().collect();
    let changes = scratch.remove(&adjusted.model, &ids)?;
    let after = complete(scan::rescan_copy(request, &scratch.model)?, strict)?;
    let mut blocked = changes.blocked;
    let mut cascades = changes.cascades;
    let mut requires_cascade = changes.requires_approval;
    let mut removed = Vec::new();
    if blocked.is_empty() {
        let old = DependencyGraph::build(&before.model, &[]);
        let new = DependencyGraph::build(&after.model, &[]);
        let remaining: BTreeSet<_> = new.object_ids().collect();
        for id in &ids {
            if remaining.contains(id) {
                blocked.push(format!("{id} was still present after the edit"));
            } else {
                removed.push(id.to_string());
            }
        }
        for id in old
            .object_ids()
            .filter(|id| !remaining.contains(id) && !ids.contains(id))
        {
            let protected_member = matches!(
                id,
                ObjectId::Measure { .. } | ObjectId::Column { .. } | ObjectId::Table { .. }
            ) && !adjusted.removable.contains(id);
            if protected_member
                || retained.contains(&id.to_string())
                || before.output.possibly_used.contains(id)
            {
                blocked.push(format!(
                    "Dependent change would remove protected object {id}"
                ));
            }
            cascades.push(format!("Also removed {id}"));
            requires_cascade = true;
        }
    }
    cascades.sort();
    cascades.dedup();
    let new_broken: Vec<_> = broken(&after.output)
        .difference(&broken(&before.output))
        .cloned()
        .collect();
    if !new_broken.is_empty()
        || after.output.broken_raw > before.output.broken_raw
        || after.output.broken_artifacts_raw > before.output.broken_artifacts_raw
    {
        blocked.push("the edited model introduces broken references".into());
    }
    if before.output.reports != after.output.reports
        || before.output.queried != after.output.queried
        || before.output.consumer_coverage != after.output.consumer_coverage
    {
        blocked.push("report or query evidence changed during rescan".into());
    }
    let patch = source.diff(&scratch.model)?;
    if source.fingerprint()? != fingerprint {
        return Err(stale());
    }
    let plan = Plan {
        schema_version: 1,
        fingerprint,
        selection,
        strict,
        removed,
        retained,
        dependents,
        storage,
        cascades,
        requires_cascade,
        blocked,
        new_broken,
        gaps_before: gaps(&before.output),
        gaps_after: gaps(&after.output),
        reports: before.output.reports.len(),
        patch,
    };
    Ok(Experiment {
        source,
        scratch,
        plan,
        after: after.output,
    })
}

/// Run the preview and discard the temporary project.
///
/// # Errors
/// Invalid inputs, insufficient coverage in strict mode, unreadable evidence,
/// or a failure to edit the isolated TMDL copy.
pub fn preview(
    request: &ScanRequest,
    selection: Selection,
    strict: bool,
) -> Result<Plan, ScanError> {
    Ok(experiment(request, selection, strict, None)?.plan)
}

/// Rebuild and compare the entire review before exporting to a new path.
///
/// # Errors
/// Stale inputs or changed preview, unapproved cascades, invalid changes or
/// a destination which already exists.
pub fn export(
    request: &ScanRequest,
    reviewed: &Plan,
    dest: Destination<'_>,
    accept_cascade: bool,
) -> Result<(), ScanError> {
    reviewed.check(accept_cascade)?;
    let experiment = experiment(
        request,
        reviewed.selection.clone(),
        reviewed.strict,
        Some(&reviewed.fingerprint),
    )?;
    if &experiment.plan != reviewed {
        return Err(stale());
    }
    let path = match dest {
        Destination::Patch(p) | Destination::Copy(p) => p,
    };
    experiment.source.check_destination(path)?;
    match dest {
        Destination::Patch(path) => project::write_new(path, experiment.plan.patch.as_bytes()),
        Destination::Copy(path) => {
            experiment
                .source
                .export_copy(&experiment.scratch, path, reviewed, &experiment.after)
        }
    }
}
