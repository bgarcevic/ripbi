//! Workspace summary on stdout, with ordinary per-root forecasts on stderr.
use std::io::{self, Write};

use ripbi_app::fetch::workspace::Summary;
use ripbi_app::scan::Verdict;

pub(super) fn exit(verdict: Verdict) -> i32 {
    match verdict {
        Verdict::Clean => 0,
        Verdict::Findings => 1,
        Verdict::Incomplete => 2,
    }
}

pub(super) fn render(out: &mut dyn Write, summary: &Summary) -> io::Result<()> {
    let totals = &summary.totals;
    let mode = if summary.dry_run {
        "Workspace preview"
    } else {
        "Workspace review"
    };
    writeln!(
        out,
        "{mode} · {} ({}) · {} {}",
        summary.workspace.escape_debug(),
        summary.workspace_id,
        totals.selected,
        crate::render::plural(totals.selected, "model")
    )?;
    if summary.include_downstream {
        writeln!(out, "  Includes downstream models and code")?;
    }
    if !summary.inventory_workspaces.is_empty() {
        writeln!(
            out,
            "  Inventory · {}",
            summary.inventory_workspaces.join(", ").escape_debug()
        )?;
    }
    for model in &summary.models {
        write!(
            out,
            "  {} · {} ({})",
            model.status.label(),
            model.name.escape_debug(),
            model.id
        )?;
        if let (Some(unused), Some(broken)) = (model.unused, model.broken) {
            write!(out, " · {unused} unused · {broken} broken")?;
        }
        writeln!(out)?;
        if let Some(error) = &model.error {
            for line in error.lines() {
                writeln!(out, "    {}", line.escape_debug())?;
            }
        }
        for gap in &model.gaps {
            writeln!(out, "    coverage · {}", gap.escape_debug())?;
        }
        if let Some(path) = model.detail.as_ref().or(model.manifest.as_ref()) {
            writeln!(out, "    {}", summary.index.with_file_name(path).display())?;
        }
    }
    if summary.dry_run {
        writeln!(
            out,
            "No definitions downloaded. Run with --scan to write {}",
            summary.index.display()
        )
    } else {
        writeln!(
            out,
            "{} scanned · {} unused · {} broken · {} without reports · {} with gaps · {} failed",
            totals.scanned,
            totals.unused,
            totals.broken,
            totals.no_reports,
            totals.with_gaps,
            totals.failed
        )?;
        writeln!(out, "{}", summary.index.display())
    }
}
