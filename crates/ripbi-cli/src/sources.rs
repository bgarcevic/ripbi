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
