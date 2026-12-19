//! Standalone scan review. Keep an allowlist of evidence suited to a shared
//! artifact rather than copying the JSON contract (which includes local paths,
//! diagnostics, DAX bodies and other private context).
use std::collections::{BTreeMap, BTreeSet};
use std::io;

use base64::Engine as _;
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::ScanOutcome;
use crate::output::{AutoDateTimeRow, BrokenArtifactOut, BrokenOut, Finding, format_bytes};

const TEMPLATE: &str = include_str!("html/report.html");
const STYLE: &str = include_str!("html/report.css");
const SCRIPT: &str = include_str!("html/report.js");

#[derive(Serialize)]
struct Row<'a> {
    id: &'a str,
    kind: &'a str,
    category: &'static str,
    state: &'static str,
    table: Option<&'a str>,
    size: Option<String>,
    explanation: String,
    references: Vec<(&'a str, &'a str, bool)>,
}

fn leaf(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
}

fn unused<'a>(f: &'a Finding, state: &'static str) -> Row<'a> {
    let size = f.storage.and_then(|s| {
        let bytes = format_bytes(s.bytes?);
        Some(match s.basis {
            ripbi_core::SizeBasis::Files => format!("{bytes} on disk"),
            ripbi_core::SizeBasis::LowerBound => format!("≥ {bytes} on disk"),
            ripbi_core::SizeBasis::Engine => format!("{bytes} in memory"),
        })
    });
    let mut explanation = if f.used_by.is_empty() {
        "No references were found in the scanned inputs.".to_owned()
    } else {
        "No scanned consumer reaches this object through the references below.".to_owned()
    };
    if !f.named_in_power_query.is_empty() {
        explanation.push_str(" Power Query also names this column during data preparation.");
    }
    Row {
        id: &f.id,
        kind: f.kind,
        category: "Unused",
        state,
        table: f.table.as_ref().map(|name| name.as_str()),
        size,
        explanation,
        references: f
            .used_by
            .iter()
            .map(|r| (r.id.as_str(), r.provenance.as_str(), r.also_unused))
            .collect(),
    }
}

fn rows<'a>(
    state: &'static str,
    findings: &'a [Finding],
    dates: &'a [AutoDateTimeRow],
    broken: &'a [BrokenOut],
    artifacts: &'a [BrokenArtifactOut],
) -> Vec<Row<'a>> {
    let mut rows: Vec<_> = findings.iter().map(|f| unused(f, state)).collect();
    for date in dates.iter().filter(|d| d.verdict != "in_use") {
        let mut row = Row {
            id: &date.id,
            kind: "auto_date_time",
            category: "Auto date/time",
            state,
            table: None,
            size: None,
            explanation: if date.verdict == "dead" {
                "This generated date table has no reachable consumer."
            } else {
                "The model retains this generated table, but no scanned report uses it."
            }
            .to_owned(),
            references: Vec::new(),
        };
        if let Some(f) = &date.finding {
            let evidence = unused(f, state);
            row.size = evidence.size;
            row.table = evidence.table;
            row.references = evidence.references;
        }
        rows.push(row);
    }
    for binding in broken {
        let reason = binding.reason.replace('_', " ");
        rows.push(Row {
            id: &binding.target,
            kind: "broken_visual",
            category: "Broken binding",
            state,
            table: None,
            size: None,
            explanation: format!(
                "{} · {} — {reason}.",
                leaf(&binding.report),
                binding.provenance
            ),
            references: Vec::new(),
        });
    }
    for artifact in artifacts {
        let mut reasons = Vec::new();
        if let Some(report) = &artifact.report {
            reasons.push(leaf(report).to_owned());
        }
        for reference in &artifact.unresolved_references {
            reasons.push(format!("Could not resolve {reference}."));
        }
        for arg in &artifact.invalid_arguments {
            reasons.push(format!(
                "Check argument {} of {}.",
                arg.position, arg.function
            ));
        }
        for name in &artifact.visual_only_functions {
            reasons.push(format!("{name} requires a visual calculation."));
        }
        rows.push(Row {
            id: &artifact.id,
            kind: artifact.kind,
            category: "Broken expression",
            state,
            table: None,
            size: None,
            explanation: reasons.join(" "),
            references: Vec::new(),
        });
    }
    rows
}

/// Write a self-contained HTML file. Request tables and existing findings
/// when scanning so the reviewer can filter by table and comparison status.
///
/// # Errors
/// Returns an error if encoding the review or writing the destination fails.
pub fn write(out: &mut dyn io::Write, scan: &ScanOutcome, strict: bool) -> io::Result<()> {
    let r = &scan.output;
    let state = if r.compare.is_some() {
        "New"
    } else {
        "Reported"
    };
    let mut findings = rows(
        state,
        &r.findings,
        &r.auto_date_time,
        &r.broken,
        &r.broken_artifacts,
    );
    let comparison = r.compare.as_ref().map(|c| {
        let old = &scan.existing;
        findings.extend(rows(
            "Existing",
            &old.findings,
            &old.auto_date_time,
            &old.broken,
            &old.broken_artifacts,
        ));
        for (items, state, reason) in [
            (
                &c.unverified,
                "Unverified",
                "The baseline had no connected report to verify usage.",
            ),
            (
                &c.fixed,
                "Fixed",
                "Detected in the baseline only. Check coverage before relying on this change.",
            ),
        ] {
            findings.extend(items.iter().map(|entry| Row {
                id: &entry.id,
                kind: &entry.kind,
                category: "Comparison",
                state,
                table: None,
                size: None,
                explanation: reason.into(),
                references: Vec::new(),
            }));
        }
        json!({
            "label": leaf(&c.label), "coverage": c.coverage,
            "existing": c.existing, "fixed": c.fixed.len(), "unverified": c.unverified.len(),
            "uncertain": r.fixed_uncertain()
        })
    });
    let mut warnings = BTreeMap::<_, usize>::new();
    for notice in &r.skips {
        *warnings.entry(notice.kind).or_default() += 1;
    }
    let storage = r.unused_storage.map(|s| {
        format!(
            "{}{} {}",
            if s.lower_bound { "≥ " } else { "" },
            format_bytes(s.bytes),
            if s.in_memory { "in memory" } else { "on disk" }
        )
    });
    let selected = scan
        .selected
        .as_ref()
        .map(|s| s.iter().collect::<BTreeSet<_>>());
    let data = json!({
        "model": leaf(&r.target),
        "reports": r.reports.iter().map(|s| leaf(s)).collect::<Vec<_>>(),
        "selection": selected, "strict": strict, "verdict": scan.verdict(strict),
        "objects": r.objects, "reachable": r.reachable, "roots": r.roots,
        "reported": r.reported(), "unused": r.findings.len(),
        "broken": r.broken.len() + r.broken_artifacts.len(),
        "ignored": r.ignored, "kept": r.kept, "ignoreKeep": r.ignore_keep,
        "queried": r.queried, "queryLog": scan.query_logged, "possible": r.possibly_used.len(),
        "storage": storage, "warnings": warnings, "skips": r.skips.len(),
        "comparison": comparison, "rows": findings,
    });
    // The HTML tokenizer sees script end tags even inside JSON strings.
    // Escape before insertion and never interpret this text as markup.
    let json = serde_json::to_string(&data)?
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026");
    let script = SCRIPT.replace("\r\n", "\n");
    let style = STYLE.replace("\r\n", "\n");
    let hash = |source: &str| {
        base64::engine::general_purpose::STANDARD.encode(Sha256::digest(source.as_bytes()))
    };
    let page = TEMPLATE
        .replace("@script-hash@", &hash(&script))
        .replace("@style-hash@", &hash(&style))
        .replace("@style@", &style)
        .replace("@script@", &script)
        .replace("@data@", &json);
    out.write_all(page.as_bytes())
}
