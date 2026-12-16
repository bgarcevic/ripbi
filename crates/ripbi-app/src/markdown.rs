//! `scan --markdown-file`: a GitHub-flavored Markdown summary of one scan,
//! shaped for a CI job summary or a pull request comment (issue #143) — the
//! counts, the findings, what the change fixed, and the worst tables. The
//! contract lives in `docs/scan/ci-formats.md` under "Markdown".

use std::io;
use std::path::Path;

use crate::compare::Coverage;
use crate::output::{self, GROUPS, ScanOutput};

/// Rows each findings list shows before it is cut short: a PR comment is
/// capped at 65,536 characters, and nobody reads past a few dozen rows there.
const MAX_ROWS: usize = 50;

/// Writes the Markdown summary for one scan.
///
/// # Errors
/// Propagates stream write failures.
pub fn write(out: &mut dyn io::Write, report: &ScanOutput) -> io::Result<()> {
    let name = Path::new(&report.target).file_name().map_or_else(
        || report.target.clone(),
        |name| name.to_string_lossy().into_owned(),
    );
    writeln!(out, "### ripbi scan: {}", code(&name))?;
    writeln!(out)?;
    headline(out, report)?;
    counts(out, report)?;
    findings(out, report)?;
    measure_impact(out, report)?;
    fixed(out, report)?;
    worst_tables(out, report)?;
    notes(out, report)
}

/// `**2 new findings** · 1 fixed · 56 already in `../base``, or the plain
/// count without a comparison.
fn headline(out: &mut dyn io::Write, report: &ScanOutput) -> io::Result<()> {
    let total = report.reported();
    let noun = if total == 1 { "finding" } else { "findings" };
    match &report.compare {
        Some(compare) => {
            writeln!(
                out,
                "**{total} new {noun}** · {} fixed · {} already in {}",
                compare.fixed.len(),
                compare.existing,
                code(&compare.label)
            )?;
            match compare.coverage {
                Coverage::Scanned => {}
                Coverage::Skipped => {
                    writeln!(out)?;
                    writeln!(
                        out,
                        "> **Baseline skipped:** the model had no connected reports in {}, so \
                         its usage there was never checked. {} unused objects that already \
                         existed there are unverified and do not gate; only objects this change \
                         adds are compared.",
                        code(&compare.label),
                        compare.unverified.len()
                    )?;
                }
                Coverage::Unavailable => {
                    writeln!(out)?;
                    writeln!(
                        out,
                        "> **No baseline:** the scan could not run in {}, so every finding counts \
                         as new.",
                        code(&compare.label)
                    )?;
                }
            }
        }
        None => writeln!(out, "**{total} {noun}**")?,
    }
    writeln!(out)
}

/// The per-type totals, one row per type with findings.
fn counts(out: &mut dyn io::Write, report: &ScanOutput) -> io::Result<()> {
    let mut rows: Vec<(String, usize)> = GROUPS
        .iter()
        .map(|(kind, label)| {
            let count = report
                .findings
                .iter()
                .filter(|finding| finding.kind == *kind)
                .count();
            (format!("Unused {}", label.to_lowercase()), count)
        })
        .collect();
    let auto_date_time = report
        .auto_date_time
        .iter()
        .filter(|row| row.verdict != "in_use")
        .count();
    rows.push(("Auto date/time tables".to_owned(), auto_date_time));
    rows.push(("Broken visual bindings".to_owned(), report.broken.len()));
    rows.push(("Broken artifacts".to_owned(), report.broken_artifacts.len()));
    rows.retain(|(_, count)| *count > 0);
    if rows.is_empty() {
        return Ok(());
    }
    writeln!(out, "| Finding | Count |")?;
    writeln!(out, "|---|--:|")?;
    for (label, count) in rows {
        writeln!(out, "| {label} | {count} |")?;
    }
    writeln!(out)
}

/// Every reported finding as `(type, object, detail)`, in the human output's
/// section order: unused objects, auto date/time, broken artifacts, broken
/// bindings.
fn rows(report: &ScanOutput) -> Vec<(String, String, String)> {
    let mut rows = Vec::new();
    for (kind, _) in GROUPS {
        for finding in report
            .findings
            .iter()
            .filter(|finding| finding.kind == *kind)
        {
            let detail = finding
                .storage
                .and_then(|stats| stats.bytes)
                .map(output::format_bytes)
                .unwrap_or_default();
            rows.push((kind.replace('_', " "), code(&finding.id), detail));
        }
    }
    for row in report
        .auto_date_time
        .iter()
        .filter(|row| row.verdict != "in_use")
    {
        rows.push((
            "auto date/time table".to_owned(),
            code(&row.id),
            row.verdict.replace('_', " "),
        ));
    }
    for artifact in &report.broken_artifacts {
        let references: Vec<String> = artifact
            .unresolved_references
            .iter()
            .map(|reference| code(reference))
            .collect();
        let mut details = Vec::new();
        if !references.is_empty() {
            details.push(format!("unresolved: {}", references.join(", ")));
        }
        details.extend(
            artifact
                .visual_only_functions
                .iter()
                .map(|name| format!("{name} requires a visual calculation.")),
        );
        details.extend(
            artifact
                .invalid_arguments
                .iter()
                .map(|error| cell(&error.to_string())),
        );
        rows.push((
            format!("broken {}", artifact.kind.replace('_', " ")),
            code(&artifact.id),
            details.join(" "),
        ));
    }
    for binding in &report.broken {
        rows.push((
            "broken visual binding".to_owned(),
            code(&binding.target),
            format!(
                "{} — {}",
                cell(&output::reason_phrase(binding)),
                cell(&binding.location)
            ),
        ));
    }
    rows
}

fn findings(out: &mut dyn io::Write, report: &ScanOutput) -> io::Result<()> {
    let rows = rows(report);
    if rows.is_empty() {
        let line = if report.compare.is_some() {
            "No new findings."
        } else {
            "No findings."
        };
        writeln!(out, "{line}")?;
        return writeln!(out);
    }
    let heading = if report.compare.is_some() {
        "New findings"
    } else {
        "Findings"
    };
    writeln!(out, "#### {heading} ({})", rows.len())?;
    writeln!(out)?;
    // The Detail column only when some row has one: sizes need a storage
    // catalog, and a TMDL scan of unused objects alone has none.
    if rows.iter().any(|(_, _, detail)| !detail.is_empty()) {
        writeln!(out, "| Type | Object | Detail |")?;
        writeln!(out, "|---|---|---|")?;
        for (kind, id, detail) in rows.iter().take(MAX_ROWS) {
            writeln!(out, "| {kind} | {id} | {detail} |")?;
        }
    } else {
        writeln!(out, "| Type | Object |")?;
        writeln!(out, "|---|---|")?;
        for (kind, id, _) in rows.iter().take(MAX_ROWS) {
            writeln!(out, "| {kind} | {id} |")?;
        }
    }
    more(out, rows.len())?;
    if report.show_keep_hint() {
        writeln!(out)?;
        writeln!(out, "> {}", output::KEEP_HINT)?;
    }
    writeln!(out)
}

fn measure_impact(out: &mut dyn io::Write, report: &ScanOutput) -> io::Result<()> {
    let Some(impact) = report.compare.as_ref().and_then(|c| c.impact.as_ref()) else {
        return Ok(());
    };
    writeln!(out, "#### Measure impact\n")?;
    let count = |n, noun: &str| format!("{n} {noun}{}", if n == 1 { "" } else { "s" });
    writeln!(
        out,
        "**{}** · {} · {} · {}\n",
        count(impact.changed.len(), "changed measure"),
        count(impact.deleted.len(), "deleted measure"),
        count(impact.visuals.len(), "visual"),
        count(impact.binding_count, "binding")
    )?;
    for (label, measures) in [
        ("Changed", &impact.changed),
        ("Deleted (base checkout)", &impact.deleted),
    ] {
        if !measures.is_empty() {
            let names = measures
                .iter()
                .take(MAX_ROWS)
                .map(|name| code(name))
                .collect::<Vec<_>>();
            writeln!(out, "**{label}** {}\n", names.join(", "))?;
        }
    }
    for gap in impact.coverage_gaps.iter().take(MAX_ROWS) {
        writeln!(out, "> **Coverage gap** {}\n", code(gap))?;
    }
    if !impact.visuals.is_empty() {
        writeln!(out, "| Report | Page | Visual | Measure path | Uses |")?;
        writeln!(out, "|---|---|---|---|---|")?;
    }
    let mut rows = 0;
    for site in &impact.visuals {
        let mut uses = std::collections::BTreeMap::new();
        for binding in &site.bindings {
            let mut label = binding
                .role
                .as_deref()
                .map_or_else(|| binding.kind.replace('_', " "), str::to_owned);
            if binding.mobile {
                label.push_str(" (mobile)");
            }
            if let Some(bookmark) = &binding.bookmark {
                label.push_str(&format!(" (bookmark {bookmark})"));
            }
            for path in &binding.paths {
                uses.entry(path).or_insert_with(Vec::new).push(code(&label));
            }
        }
        for (path, labels) in uses {
            rows += 1;
            if rows > MAX_ROWS {
                break;
            }
            writeln!(
                out,
                "| {} | {} | {} | {} | {} |",
                code(&site.report),
                labelled(&site.page, site.page_display_name.as_deref()),
                labelled(&site.visual, site.visual_label.as_deref()),
                path.iter()
                    .map(|id| code(id))
                    .collect::<Vec<_>>()
                    .join(" → "),
                labels.join(", ")
            )?;
        }
        if rows > MAX_ROWS {
            break;
        }
    }
    if rows > 0 {
        writeln!(out)?;
    }
    if rows > MAX_ROWS
        || [
            impact.changed.len(),
            impact.deleted.len(),
            impact.coverage_gaps.len(),
        ]
        .into_iter()
        .any(|n| n > MAX_ROWS)
    {
        writeln!(
            out,
            "Lists show up to {MAX_ROWS} rows. See `compare.impact` in the scan JSON for the full list.\n"
        )?;
    }
    Ok(())
}

fn labelled(id: &str, label: Option<&str>) -> String {
    match label {
        Some(label) if label != id => format!("{} ({})", code(label), code(id)),
        _ => code(id),
    }
}

/// The `Fixed since` list: findings of the other checkout this scan no longer
/// detects.
fn fixed(out: &mut dyn io::Write, report: &ScanOutput) -> io::Result<()> {
    let Some(compare) = report.compare.as_ref().filter(|c| !c.fixed.is_empty()) else {
        return Ok(());
    };
    writeln!(
        out,
        "#### Fixed since {} ({})",
        code(&compare.label),
        compare.fixed.len()
    )?;
    writeln!(out)?;
    writeln!(out, "| Type | Object |")?;
    writeln!(out, "|---|---|")?;
    for entry in compare.fixed.iter().take(MAX_ROWS) {
        writeln!(
            out,
            "| {} | {} |",
            entry.kind.replace('_', " "),
            code(&entry.id)
        )?;
    }
    more(out, compare.fixed.len())?;
    if report.fixed_uncertain() {
        writeln!(out)?;
        writeln!(
            out,
            "> This scan skipped model objects it could not parse, so some of these may be \
             parse damage rather than removals. The scan log lists the skips."
        )?;
    }
    writeln!(out)
}

/// The tables carrying the most unused findings, as `--summary` ranks them.
fn worst_tables(out: &mut dyn io::Write, report: &ScanOutput) -> io::Result<()> {
    let worst = output::worst_tables(&report.findings);
    if worst.rows.is_empty() {
        return Ok(());
    }
    writeln!(out, "#### Worst tables")?;
    writeln!(out)?;
    writeln!(out, "| Table | Unused |")?;
    writeln!(out, "|---|--:|")?;
    for (table, count) in &worst.rows {
        writeln!(out, "| {} | {count} |", code(table))?;
    }
    if worst.more > 0 {
        writeln!(out)?;
        writeln!(out, "…and {} more tables with findings.", worst.more)?;
    }
    writeln!(out)
}

/// What the lists leave out: `[scan].ignore` suppressions and parser skips.
fn notes(out: &mut dyn io::Write, report: &ScanOutput) -> io::Result<()> {
    let mut notes = Vec::new();
    if report.ignored > 0 {
        notes.push(format!(
            "{} findings suppressed by `[scan].ignore`.",
            report.ignored
        ));
    }
    if !report.skips.is_empty() {
        notes.push(format!(
            "{} source objects skipped by the parser; the scan log lists them.",
            report.skips.len()
        ));
    }
    for note in notes {
        writeln!(out, "<sub>{note}</sub>")?;
        writeln!(out)?;
    }
    Ok(())
}

fn more(out: &mut dyn io::Write, total: usize) -> io::Result<()> {
    if total > MAX_ROWS {
        writeln!(out)?;
        writeln!(
            out,
            "…and {} more. Run `rib scan` for the full list.",
            total - MAX_ROWS
        )?;
    }
    Ok(())
}

/// `text` as an inline code span that is safe inside a table cell: the fence
/// is one backtick longer than any run inside, `|` is escaped (GFM splits
/// cells on it even inside code), and line breaks become spaces.
fn code(text: &str) -> String {
    let text = text.replace(['\r', '\n'], " ").replace('|', "\\|");
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest + 1);
    let pad = if text.starts_with('`') || text.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{fence}{pad}{text}{pad}{fence}")
}

/// Plain text that is safe inside a table cell.
fn cell(text: &str) -> String {
    text.replace(['\r', '\n'], " ").replace('|', "\\|")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_spans_survive_backticks_and_pipes() {
        assert_eq!(code("'Sales'[Amount]"), "`'Sales'[Amount]`");
        assert_eq!(code("a|b"), "`a\\|b`");
        assert_eq!(code("x`y"), "``x`y``");
        assert_eq!(code("`edge"), "`` `edge ``");
        assert_eq!(code("two\nlines"), "`two lines`");
    }
}
