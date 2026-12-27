//! Render model comparisons without changing the scan verdict.
mod summary;

use std::io::{self, Write};

use ripbi_app::similarity::{Comparison, compare};

use crate::{
    Streams, cli::SimilarityArgs, render::plural, scan::write_skip_notices, style::Palette,
};

/// Compare all readable pairs and report any input errors.
pub fn run(args: &SimilarityArgs, streams: &mut Streams<'_>) -> i32 {
    match inspect(args, streams) {
        Ok(false) => 0,
        Ok(true) => 2,
        Err(error) => {
            if !args.quiet {
                let _ = writeln!(streams.err, "error: {error}");
            }
            2
        }
    }
}

fn inspect(args: &SimilarityArgs, streams: &mut Streams<'_>) -> Result<bool, ripbi_app::ScanError> {
    let result = compare(&std::env::current_dir()?, &args.paths);
    let failed = result.models.iter().any(|m| m.error.is_some());
    if args.quiet {
        return Ok(failed);
    }
    if args.json {
        serde_json::to_writer_pretty(&mut *streams.out, &result).map_err(io::Error::from)?;
        writeln!(streams.out)?;
        return Ok(failed);
    }
    for model in &result.models {
        if let Some(error) = &model.error {
            writeln!(streams.err, "error: {} — {error}", model.path.display())?;
        }
        write_skip_notices(streams.err, &model.skips)?;
        if !model.excluded.is_empty() {
            writeln!(
                streams.err,
                "{} — skipped empty or incomplete measures: {}",
                model.path.display(),
                model.excluded.join(", ")
            )?;
        }
    }

    if args.plain {
        detail(streams.out, &result, true)?;
    } else {
        let ink = Palette::detect(streams.stdout_is_tty, args.no_color);
        crate::pager::write(streams, args.no_input, |out| {
            if args.verbose {
                detail(out, &result, false)
            } else {
                summary::write(out, &result, &ink)
            }
        })?;
    }
    Ok(failed)
}

// Keep the full expression inventory and pair evidence in input order for
// --verbose and the tab-separated records, regardless of summary ranking.
fn detail(out: &mut dyn Write, result: &Comparison, plain: bool) -> io::Result<()> {
    for (id, model) in result.models.iter().enumerate() {
        if model.error.is_some() {
            continue;
        }
        let path = model.path.display();
        let size = model.groups.len();
        if plain {
            writeln!(
                out,
                "model\t{id}\t{path}\t{}\t{}\t{size}",
                model.tables, model.measures
            )?;
        } else {
            writeln!(
                out,
                "[{id}] {path} — {} {}, {} {}, {size} distinct {}",
                model.tables,
                plural(model.tables, "table"),
                model.measures,
                plural(model.measures, "measure"),
                plural(size, "expression")
            )?;
        }
        for (index, members) in &model.groups {
            if plain {
                for member in members {
                    writeln!(out, "measure\t{id}\t{index}\t{member}")?;
                }
            } else {
                writeln!(out, "  E{index}  {}", members.join(", "))?;
            }
        }
    }
    for pair in &result.pairs {
        let count = pair.matched.len();
        if plain {
            writeln!(
                out,
                "pair\t{}\t{}\t{count}\t{}",
                pair.left, pair.right, pair.union
            )?;
        } else {
            let score = pair.score.map_or_else(
                || "no expressions".into(),
                |score| format!("{:.1}%", score * 100.0),
            );
            writeln!(
                out,
                "\n[{}] ↔ [{}]  {score}  ({count}/{} shared)",
                pair.left, pair.right, pair.union
            )?;
            for id in &pair.matched {
                writeln!(
                    out,
                    "  E{id}  {} ↔ {}",
                    result.models[pair.left].groups[id].join(", "),
                    result.models[pair.right].groups[id].join(", ")
                )?;
            }
            for (here, other) in [(pair.left, pair.right), (pair.right, pair.left)] {
                let mut unique = result.models[here]
                    .groups
                    .keys()
                    .filter(|id| !result.models[other].groups.contains_key(*id));
                if let Some(first) = unique.next() {
                    write!(out, "  Only [{here}]  E{first}")?;
                    for id in unique {
                        write!(out, ", E{id}")?;
                    }
                    writeln!(out)?;
                }
            }
        }
    }
    if !plain {
        writeln!(
            out,
            "\nMatching DAX alone cannot establish equivalence or justify removal."
        )?;
    }
    Ok(())
}
