//! Human and tab-separated views of the semantic model inventory.
use std::io::{self, Write};
use std::process::{Command, Stdio};

use ripbi_app::ScanError;
use ripbi_app::inventory::{self, Inventory, Metadata};

use crate::{
    Streams,
    cli::InventoryArgs,
    progress::{self, Progress},
    render::{GROUPS, format_elapsed},
    scan::{CliObserver, report_name, write_skip_notices},
    style::Palette,
};

/// Inventory is informational, even when a selection is empty.
pub fn run(args: &InventoryArgs, streams: &mut Streams<'_>) -> i32 {
    let palette = Palette::detect(streams.stderr_is_tty, args.no_color);
    match inspect(args, streams, &palette) {
        Ok(()) => 0,
        Err(error) => {
            if !args.quiet {
                let _ = writeln!(streams.err, "{} {error}", palette.alert("error:"));
            }
            2
        }
    }
}

fn inspect(
    args: &InventoryArgs,
    streams: &mut Streams<'_>,
    palette: &Palette,
) -> Result<(), ScanError> {
    let timed = Progress::wanted(streams, palette, args.quiet, args.json || args.plain);
    let progress = Progress::start(timed, *palette, progress::INVENTORY);
    let mut err = progress.writer(streams.err);
    let streams = &mut Streams {
        out: &mut *streams.out,
        err: &mut err,
        input: &mut *streams.input,
        stdin_is_tty: streams.stdin_is_tty,
        stdout_is_tty: streams.stdout_is_tty,
        stderr_is_tty: streams.stderr_is_tty,
    };
    let result = inventory::run(
        &std::env::current_dir()?,
        args.model.as_deref().or(args.path.as_deref()),
        args.table.as_deref(),
        &args.types,
        args.no_input || args.quiet,
        &mut CliObserver {
            streams,
            palette,
            progress: Some(&progress),
            quiet: args.quiet,
            verbose: None,
        },
    )?;
    let elapsed = progress.elapsed();
    progress.finish(streams.err)?;
    if args.quiet {
        return Ok(());
    }
    let path = result.model.as_path();
    let item = path
        .parent()
        .filter(|_| path.ends_with("definition"))
        .unwrap_or(path);
    writeln!(streams.err, "{}", palette.bold(&report_name(item)))?;
    if args.json {
        inventory::write_json(streams.out, &result)?;
        return Ok(());
    }
    write_skip_notices(streams.err, &result.skips)?;
    if args.plain {
        return Ok(plain(streams.out, &result)?);
    }
    writeln!(streams.err)?;
    let ink = Palette::detect(streams.stdout_is_tty, args.no_color);
    let mut text = Vec::new();
    human(&mut text, &result, args.summary, &ink)?;
    if let Some(duration) = elapsed {
        write!(text, "  {}", ink.dim(&format_elapsed(duration)))?;
    }
    writeln!(text)?;
    if args.summary && streams.stdout_is_tty && !result.objects.is_empty() {
        writeln!(
            text,
            "{}",
            ink.dim("Replace --summary with --type partition,relationship to inspect settings.")
        )?;
    }
    if streams.stdin_is_tty
        && streams.stdout_is_tty
        && !args.no_input
        && text.iter().filter(|&&b| b == b'\n').count() > 24
        && page(&text)?
    {
        return Ok(());
    }
    streams.out.write_all(&text)?;
    Ok(())
}

// Keep pagination out of pipes and machine formats. Fall back to stdout
// when less is unavailable, including on a stock Windows installation.
fn page(text: &[u8]) -> io::Result<bool> {
    let mut command = match std::env::var("PAGER") {
        Ok(pager) if pager.is_empty() || pager == "cat" => return Ok(false),
        Ok(pager) => Command::new(pager),
        Err(_) => Command::new("less"),
    };
    if command.get_program() == "less" {
        command.arg("-FIRX");
    }
    let Ok(mut child) = command.stdin(Stdio::piped()).spawn() else {
        return Ok(false);
    };
    let result = child.stdin.take().map(|mut input| input.write_all(text));
    let status = child.wait()?;
    if let Some(Err(e)) = result
        && e.kind() != io::ErrorKind::BrokenPipe
    {
        return Err(e);
    }
    Ok(status.success())
}

fn clean(s: &str) -> String {
    s.replace(['\n', '\r', '\t', '\x1b'], " ")
}

fn plain(out: &mut dyn Write, data: &Inventory) -> io::Result<()> {
    for row in &data.objects {
        write!(out, "{}\t{}", row.kind, clean(&row.id))?;
        match &row.metadata {
            Some(Metadata::Table { storage_modes }) => {
                write!(out, "\t{}", clean(&storage_modes.join(",")))?
            }
            Some(Metadata::Partition {
                source,
                mode,
                effective_mode,
            }) => write!(
                out,
                "\t{}\t{}\t{}",
                clean(source),
                clean(mode),
                clean(effective_mode)
            )?,
            Some(Metadata::Relationship {
                active,
                from_cardinality,
                to_cardinality,
                cross_filter,
                security_filter,
                rely_on_referential_integrity,
                ..
            }) => write!(
                out,
                "\t{active}\t{}\t{}\t{}\t{}\t{rely_on_referential_integrity}",
                from_cardinality.symbol(),
                to_cardinality.symbol(),
                cross_filter.label(),
                clean(security_filter)
            )?,
            None => {}
        }
        writeln!(out)?;
    }
    Ok(())
}

fn human(out: &mut dyn Write, data: &Inventory, summary: bool, ink: &Palette) -> io::Result<()> {
    writeln!(
        out,
        "{}  {}\n",
        ink.bold("Model inventory"),
        ink.dim(&format!("default mode {}", clean(&data.default_mode)))
    )?;
    for group in data.objects.chunk_by(|a, b| a.kind == b.kind) {
        let kind = group[0].kind;
        let label = match kind {
            "role" => "Roles",
            _ => GROUPS
                .iter()
                .find(|(k, _)| *k == kind)
                .map_or(kind, |(_, label)| *label),
        };
        if summary {
            writeln!(out, "  {label:<20} {:>5}", group.len())?;
            continue;
        }
        writeln!(out, "{}", ink.bold(&format!("{label} ({})", group.len())))?;
        for entry in group {
            write!(out, "  {}", clean(&entry.id))?;
            match &entry.metadata {
                Some(Metadata::Table { storage_modes }) if !storage_modes.is_empty() => {
                    write!(out, "  {}", ink.accent(&clean(&storage_modes.join(", "))))?
                }
                Some(Metadata::Partition {
                    source,
                    mode,
                    effective_mode,
                }) => {
                    let modes = if mode == effective_mode {
                        clean(mode)
                    } else {
                        format!("{} → {}", clean(mode), clean(effective_mode))
                    };
                    write!(out, "  {} · {}", ink.accent(&modes), clean(source))?;
                }
                Some(Metadata::Relationship {
                    active,
                    from_cardinality,
                    to_cardinality,
                    cross_filter,
                    security_filter,
                    rely_on_referential_integrity,
                    ..
                }) => {
                    let state = if *active {
                        "active".to_string()
                    } else {
                        ink.warn("inactive")
                    };
                    let integrity = if *rely_on_referential_integrity {
                        "assumed"
                    } else {
                        "not assumed"
                    };
                    write!(
                        out,
                        "  {state}\n    {}:{} · cross-filter {} · RLS {} · referential integrity {integrity}",
                        from_cardinality.symbol(),
                        to_cardinality.symbol(),
                        cross_filter.label(),
                        clean(security_filter)
                    )?;
                }
                _ => {}
            }
            writeln!(out)?;
        }
        writeln!(out)?;
    }
    if data.objects.is_empty() {
        writeln!(out, "No matching model objects.")?;
    }
    if summary {
        writeln!(out)?;
    }
    let n = data.objects.len();
    write!(out, "{n} object{}", if n == 1 { "" } else { "s" })
}
