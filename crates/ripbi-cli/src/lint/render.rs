use std::collections::{BTreeSet, HashMap};
use std::io::{self, Write};
use std::path::Path;

use ripbi_app::lint::{CoverageStatus, DuplicateGroup, Finding, LintOutcome, Location, Severity};

use crate::{render::plural, style::Palette};

pub(super) fn plain(out: &mut dyn Write, result: &LintOutcome) -> io::Result<()> {
    for f in &result.findings {
        let mut location = f.location.path.display().to_string();
        if let Some(member) = &f.location.member {
            location.push('!');
            location.push_str(member);
        }
        if let Some(line) = f.location.line {
            location.push(':');
            location.push_str(&line.to_string());
        }
        if let Some(pointer) = &f.location.pointer {
            location.push('#');
            location.push_str(pointer);
        }
        let severity = f.severity.to_string();
        let suppressed = f.suppressions.join(", ");
        let cells = [
            &f.rule_id,
            &severity,
            &f.owner,
            &location,
            &f.message,
            &suppressed,
        ];
        let row = cells.map(|s| s.replace(['\n', '\r', '\t'], " ")).join("\t");
        writeln!(out, "{row}")?;
    }
    Ok(())
}

pub(super) fn human(
    out: &mut dyn Write,
    result: &LintOutcome,
    palette: &Palette,
    cwd: &Path,
    verbose: bool,
) -> io::Result<()> {
    let rules: HashMap<_, _> = result.rules.iter().map(|r| (r.id.as_str(), r)).collect();
    let duplicate_rows: HashMap<_, _> = result
        .findings
        .iter()
        .filter(|f| f.duplicate_group.is_some())
        .map(|f| ((f.artifact.as_path(), f.owner.as_str()), f))
        .collect();
    for (_, f) in result.display_findings() {
        let rule = rules.get(f.rule_id.as_str());
        let title = rule.map_or(f.rule_id.as_str(), |r| r.title.as_str());
        let severity = match f.severity {
            Severity::Info => palette.bold("Info"),
            Severity::Warning => palette.warn("Warning"),
            Severity::Error => palette.alert("Error"),
        };
        writeln!(out, "{severity}  {}", palette.bold(title))?;
        let group = f
            .duplicate_group
            .and_then(|i| result.duplicate_groups.get(i));
        if group.is_none() {
            write_owner(out, f, rule.map_or("", |r| r.scope.as_str()))?;
        }
        writeln!(out, "  {}", f.message)?;
        if let Some(size) = f.reclaimable {
            writeln!(out, "  Potential saving if removed: {size}")?;
        }
        if verbose {
            writeln!(out, "  Rule    {}", f.rule_id)?;
        }
        if let Some(group) = group {
            write_duplicate_group(out, group, &duplicate_rows, cwd, verbose)?;
        } else {
            if verbose {
                write_source(out, &f.location, cwd)?;
            }
            if !f.suppressions.is_empty() {
                writeln!(out, "  Ignored by {}", f.suppressions.join(", "))?;
            }
        }
        writeln!(out)?;
    }
    write_summary(out, result, palette)?;
    if !verbose && !result.findings.is_empty() {
        writeln!(
            out,
            "{}",
            palette.muted("Use --verbose for rule IDs and source locations.")
        )?;
    }
    Ok(())
}

fn write_duplicate_group(
    out: &mut dyn Write,
    group: &DuplicateGroup,
    rows: &HashMap<(&Path, &str), &Finding>,
    cwd: &Path,
    verbose: bool,
) -> io::Result<()> {
    for member in &group.members {
        let artifact = &member.artifact;
        let name = artifact.file_name().unwrap_or(artifact.as_os_str());
        write!(out, "  {} in {}", member.owner, name.to_string_lossy())?;
        // A suppressed measure can still explain another measure's active finding.
        let Some(row) = rows.get(&(artifact.as_path(), member.owner.as_str())) else {
            writeln!(out, " (suppressed)")?;
            continue;
        };
        writeln!(out)?;
        if verbose {
            write_source(out, &row.location, cwd)?;
        }
        if !row.suppressions.is_empty() {
            writeln!(out, "    Ignored by {}", row.suppressions.join(", "))?;
        }
    }
    let mut lines = group.expression.trim().lines();
    if verbose {
        writeln!(out, "  Shared DAX")?;
        for line in lines {
            writeln!(out, "    {line}")?;
        }
    } else {
        let mut chars = lines.next().unwrap_or_default().chars();
        let preview: String = chars.by_ref().take(100).collect();
        let more = if chars.next().is_some() || lines.next().is_some() {
            "…"
        } else {
            ""
        };
        writeln!(out, "  Shared DAX  {preview}{more}")?;
    }
    Ok(())
}

fn write_owner(out: &mut dyn Write, f: &Finding, scope: &str) -> io::Result<()> {
    let artifact = f
        .artifact
        .file_name()
        .unwrap_or(f.artifact.as_os_str())
        .to_string_lossy();
    match scope {
        "report.page" => writeln!(out, "  Page “{}” in {artifact}", f.label),
        "report" if f.label == "report" || f.label == artifact => writeln!(out, "  {artifact}"),
        _ => writeln!(out, "  {} in {artifact}", f.label),
    }
}

fn write_source(out: &mut dyn Write, location: &Location, cwd: &Path) -> io::Result<()> {
    let path = location.path.strip_prefix(cwd).unwrap_or(&location.path);
    write!(out, "  Source  {}", path.display())?;
    if let Some(line) = location.line {
        write!(out, ":{line}")?;
    }
    writeln!(out)?;
    if let Some(member) = &location.member {
        writeln!(out, "  Member  {member}")?;
    }
    if let Some(pointer) = &location.pointer {
        writeln!(out, "  Field   {pointer}")?;
    }
    Ok(())
}

fn write_summary(out: &mut dyn Write, result: &LintOutcome, palette: &Palette) -> io::Result<()> {
    let active = result
        .findings
        .iter()
        .filter(|f| f.suppressions.is_empty())
        .count();
    let rules = result
        .coverage
        .iter()
        .filter(|c| c.status != CoverageStatus::Inapplicable)
        .map(|c| &c.rule_id)
        .collect::<BTreeSet<_>>()
        .len();
    let headline = match active {
        0 if result.suppressed > 0 => "No active findings".to_owned(),
        0 => "No findings".to_owned(),
        n => format!("{n} {}", plural(n, "finding")),
    };
    write!(
        out,
        "{} · {rules} {} run",
        palette.bold(&headline),
        plural(rules, "rule")
    )?;
    if result.suppressed > 0 {
        write!(out, " · {} suppressed", result.suppressed)?;
    }
    if result
        .coverage
        .iter()
        .any(|c| c.status == CoverageStatus::Incomplete)
    {
        write!(out, " · {}", palette.warn("incomplete coverage"))?;
    }
    if active > 0 && result.verdict == ripbi_app::Verdict::Clean {
        write!(out, " · below failure threshold ({})", result.fail_on)?;
    }
    writeln!(out)
}
