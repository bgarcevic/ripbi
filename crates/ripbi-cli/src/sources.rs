//! Physical-source evidence shared by scan and dependency views.
use std::io::{self, Write};

use ripbi_core::m::sources::{Status, Usage};

pub(crate) fn human(out: &mut dyn Write, rows: &[Usage]) -> io::Result<()> {
    writeln!(out, "Physical sources ({})", rows.len())?;
    for row in rows {
        let path = row.source.path();
        let name = if path.is_empty() {
            "(unresolved)"
        } else {
            &path
        };
        let status = match row.status {
            Status::Reachable => "reachable".to_owned(),
            Status::Unused => "unused in this model scan".to_owned(),
            Status::Unknown => format!(
                "unknown ({})",
                row.reason
                    .unwrap_or("incomplete coverage")
                    .replace('_', " ")
            ),
        };
        writeln!(
            out,
            "  {} · {} · {status}",
            row.source.connector,
            name.escape_debug()
        )?;
        for consumer in &row.consumers {
            let partitions = consumer
                .partitions
                .iter()
                .map(|s| s.escape_debug().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(
                out,
                "    → {} ({partitions})",
                consumer.table.escape_debug()
            )?;
        }
    }
    writeln!(
        out,
        "  Scope is limited to this model and scanned inputs. Check other models, Excel and thin reports before changing a source.\n"
    )
}

pub(crate) fn lineage(
    out: &mut dyn Write,
    rows: &[ripbi_app::deps::ColumnLineage],
) -> io::Result<()> {
    writeln!(out, "Power Query column lineage ({})", rows.len())?;
    for row in rows {
        let trace = &row.trace;
        let target = trace
            .model_column
            .as_ref()
            .map_or_else(|| "dropped".to_owned(), ToString::to_string);
        let source = trace
            .source
            .as_ref()
            .map(|s| s.path())
            .or_else(|| trace.origin.clone())
            .unwrap_or_else(|| "Unresolved".to_owned());
        writeln!(
            out,
            "  {} [{}] → {} · partition {}",
            source.escape_debug(),
            trace.source_column.as_deref().unwrap_or("?").escape_debug(),
            target,
            trace.partition.escape_debug()
        )?;
        for hop in &trace.steps {
            writeln!(
                out,
                "    {} / {} · {} · {} → {}",
                hop.query.escape_debug(),
                hop.step.escape_debug(),
                hop.operation.escape_debug(),
                hop.input.as_deref().unwrap_or("?").escape_debug(),
                hop.output.as_deref().unwrap_or("dropped").escape_debug()
            )?;
        }
        if let Some(reason) = &trace.stopped {
            writeln!(out, "    Stopped at {}", reason.escape_debug())?;
        }
        for visual in &row.visuals {
            writeln!(out, "    {} → {}", visual.path.join(" → "), visual.site)?;
        }
    }
    writeln!(out, "  Preparation steps do not count as report usage.\n")
}
