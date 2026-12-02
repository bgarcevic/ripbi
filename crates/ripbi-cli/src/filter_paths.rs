//! Terminal rendering of the model's directed relationship paths.

use std::{io, time::Instant};

use ripbi_app::ScanError;
use ripbi_app::filter_paths::{self, PathQuery};
use ripbi_core::NameKey;

use crate::Streams;
use crate::cli::FilterPathsArgs;
use crate::progress::{self, Progress};
use crate::render::format_elapsed;
use crate::scan::{CliObserver, report_name, write_skip_notices};
use crate::style::Palette;

/// Runs the model-only filter-path query. Empty results are successful.
pub fn run(args: &FilterPathsArgs, streams: &mut Streams<'_>) -> i32 {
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
    args: &FilterPathsArgs,
    streams: &mut Streams<'_>,
    palette: &Palette,
) -> Result<(), ScanError> {
    let machine = args.json || args.plain;
    let timed = Progress::wanted(streams, palette, args.quiet, machine);
    let started = timed.then(Instant::now);
    let progress = Progress::start(timed, *palette, progress::FILTER_PATHS);
    let mut err = progress.writer(streams.err);
    let streams = &mut Streams {
        out: &mut *streams.out,
        err: &mut err,
        input: &mut *streams.input,
        stdin_is_tty: streams.stdin_is_tty,
        stdout_is_tty: streams.stdout_is_tty,
        stderr_is_tty: streams.stderr_is_tty,
    };
    let loaded = filter_paths::load(
        &std::env::current_dir()?,
        args.model.as_deref(),
        args.quiet || args.no_input,
        &mut CliObserver {
            streams,
            palette,
            progress: Some(&progress),
            quiet: args.quiet,
            verbose: None,
        },
    )?;
    // Paths stream to stdout. Stop drawing on the terminal before the first row.
    progress.finish(streams.err)?;
    if !args.quiet {
        let model = loaded.model.as_path();
        let item = model
            .parent()
            .filter(|_| model.ends_with("definition"))
            .unwrap_or(model);
        writeln!(streams.err, "{}", palette.bold(&report_name(item)))?;
        write_skip_notices(streams.err, &loaded.skips)?;
    }
    let query = loaded
        .graph
        .query(&args.from, &args.to, args.include_inactive)
        .map_err(|err| ScanError::new(err.to_string()))?;
    if args.quiet {
        return Ok(());
    }
    if args.json {
        filter_paths::write_json(streams.out, &query)?;
    } else if args.plain {
        plain(streams.out, &query)?;
    } else {
        writeln!(streams.err)?;
        let palette_out = Palette::detect(streams.stdout_is_tty, args.no_color);
        human(streams.out, &query, &palette_out, started)?;
    }
    Ok(())
}

fn human(
    out: &mut dyn io::Write,
    query: &PathQuery<'_>,
    palette: &Palette,
    started: Option<Instant>,
) -> io::Result<()> {
    let source = NameKey::new(query.source);
    let target = NameKey::new(query.target);
    let subject = format!("{} → {}", source.quoted(), target.quoted());
    writeln!(
        out,
        "{}  {}\n",
        palette.bold(&subject),
        palette.dim("filter paths")
    )?;

    let mut total = 0;
    let mut active = 0;
    for path in query.paths() {
        total += 1;
        active += usize::from(path.iter().all(|step| step.active));
        let number = total.to_string();
        for (index, step) in path.iter().enumerate() {
            if index == 0 {
                write!(out, "  {}  ", palette.bold(&number))?;
            } else {
                write!(out, "  {:width$}  ", "", width = number.len())?;
            }
            let state = if step.active {
                palette.dim("active")
            } else {
                palette.accent("inactive")
            };
            writeln!(
                out,
                "{} {} → {} {}  {} · {state}",
                step.source,
                palette.dim(&format!("({})", step.source.cardinality.symbol())),
                step.target,
                palette.dim(&format!("({})", step.target.cardinality.symbol())),
                palette.dim(step.cross_filter.label())
            )?;
        }
    }
    let noun = if total == 1 { "path" } else { "paths" };
    let summary = if total == 0 && query.include_inactive {
        "No filter path in this direction.".to_owned()
    } else if total == 0 {
        "No active filter path in this direction.".to_owned()
    } else if active == total {
        format!("{total} active {noun}")
    } else {
        let inactive = total - active;
        let verb = if inactive == 1 { "requires" } else { "require" };
        format!("{total} {noun} · {active} active · {inactive} {verb} activation")
    };
    if total > 0 {
        writeln!(out)?;
    }
    write!(out, "{}", palette.bold(&summary))?;
    if let Some(started) = started {
        write!(out, "  {}", palette.dim(&format_elapsed(started.elapsed())))?;
    }
    writeln!(out)
}

fn plain(out: &mut dyn io::Write, query: &PathQuery<'_>) -> io::Result<()> {
    for (i, path) in query.paths().enumerate() {
        for (j, step) in path.iter().enumerate() {
            writeln!(
                out,
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                i + 1,
                j + 1,
                step.source,
                step.source.cardinality.symbol(),
                step.target,
                step.target.cardinality.symbol(),
                step.cross_filter.label(),
                if step.active { "active" } else { "inactive" }
            )?;
        }
    }
    Ok(())
}
