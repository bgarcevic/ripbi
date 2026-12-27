//! Review a selected cleanup. All mutations and checks live in ripbi-app.
use std::io::{self, Write};
use std::path::Path;

use ripbi_app::{
    ScanError,
    cleanup::{self, Destination, Plan, Selection},
    scan::ScanRequest,
};

use crate::{Streams, cli::CleanupArgs, render::plural};

pub(super) fn run(args: &CleanupArgs, streams: &mut Streams<'_>) -> i32 {
    match execute(args, streams.out) {
        Ok(()) => 0,
        Err(e) => {
            if !args.quiet {
                let _ = writeln!(streams.err, "error: {e}");
            }
            2
        }
    }
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, ScanError> {
    serde_json::from_slice(&std::fs::read(path)?)
        .map_err(|e| ScanError::new(format!("cannot read {}: {e}", path.display())))
}

fn execute(args: &CleanupArgs, out: &mut dyn Write) -> Result<(), ScanError> {
    if args.export.is_none() && (args.patch.is_some() || args.copy.is_some() || args.accept_cascade)
    {
        return Err(ScanError::new(
            "an export destination or cascade approval requires --export FILE",
        ));
    }
    let request = ScanRequest {
        cwd: std::env::current_dir()?,
        model: args.model.clone(),
        path: args.path.clone(),
        reports: args.reports.clone(),
        queries_from: args.queries_from.clone(),
        queries_item: args.queries_item.clone(),
        stats_from: args.stats_from.clone(),
        no_input: true,
        ..ScanRequest::default()
    };
    if let Some(path) = &args.export {
        let plan: Plan = read(path)?;
        if args.strict && !plan.strict {
            return Err(ScanError::new(
                "rerun the preview with --strict before a strict export",
            ));
        }
        let (dest, path) = match (&args.copy, &args.patch) {
            (Some(p), None) => (Destination::Copy(p), p),
            (None, Some(p)) => (Destination::Patch(p), p),
            _ => return Err(ScanError::new("choose one of --copy DIR or --patch FILE")),
        };
        cleanup::export(&request, &plan, dest, args.accept_cascade)?;
        if !args.quiet {
            writeln!(out, "{}", path.display())?;
        }
        return Ok(());
    }
    let mut selection: Selection = if let Some(path) = &args.selection {
        read(path)?
    } else {
        Selection::default()
    };
    selection.remove.extend(args.remove.iter().cloned());
    for keep in &args.keep {
        let Some((id, reason)) = keep.split_once("]=") else {
            return Err(ScanError::new(
                "expected --keep \"'Table'[Measure]=reason\"",
            ));
        };
        let id = format!("{id}]");
        if selection
            .keep
            .insert(id.clone(), reason.to_owned())
            .is_some()
        {
            return Err(ScanError::new(format!(
                "more than one keep reason for {id}"
            )));
        }
    }
    let review = cleanup::preview(&request, selection, args.strict)?;
    if let Some(path) = &args.plan {
        review.write(&request, path)?;
    }
    if !args.quiet {
        if args.json {
            serde_json::to_writer_pretty(&mut *out, &review).map_err(io::Error::other)?;
            writeln!(out)?;
        } else {
            render(out, &review)?;
        }
    }
    if !review.blocked.is_empty() {
        return Err(ScanError::new("cleanup blocked").with_hint(review.blocked.join(", ")));
    }
    Ok(())
}

fn render(out: &mut dyn Write, plan: &Plan) -> io::Result<()> {
    writeln!(
        out,
        "Cleanup preview · {} {} · {} {}",
        plan.reports,
        plural(plan.reports, "report"),
        plan.removed.len(),
        plural(plan.removed.len(), "removal")
    )?;
    for (name, reason) in &plan.selection.keep {
        writeln!(out, "  Keep {name} · {reason}")?;
    }
    for (label, items) in [
        ("Remove", &plan.removed),
        ("Retained", &plan.retained),
        ("Dependent", &plan.dependents),
        ("Cascade", &plan.cascades),
        ("Blocked", &plan.blocked),
        ("New breakage", &plan.new_broken),
        ("Coverage before", &plan.gaps_before),
        ("Coverage after", &plan.gaps_after),
    ] {
        for item in items {
            writeln!(out, "  {label} · {item}")?;
        }
    }
    for size in &plan.storage {
        writeln!(out, "  {} · {} bytes ({})", size.id, size.bytes, size.basis)?;
    }
    writeln!(
        out,
        "Rescan · {} new broken {} · coverage gaps {} → {}",
        plan.new_broken.len(),
        plural(plan.new_broken.len(), "reference"),
        plan.gaps_before.len(),
        plan.gaps_after.len()
    )?;
    if plan.requires_cascade {
        writeln!(
            out,
            "Review dependent changes separately before exporting with --accept-cascade."
        )?;
    }
    write!(out, "{}", plan.patch)
}
