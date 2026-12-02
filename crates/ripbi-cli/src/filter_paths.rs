//! Terminal rendering of the model's directed relationship paths.

use std::{io, time::Instant};

use ripbi_app::ScanError;
use ripbi_app::filter_paths::{self, FilterStep, LONG_PATH_PAGE_SIZE, LongPathPage, PathQuery};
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
    if !args.quiet {
        let model = loaded.model.as_path();
        let item = model
            .parent()
            .filter(|_| model.ends_with("definition"))
            .unwrap_or(model);
        writeln!(streams.err, "{}", palette.bold(&report_name(item)))?;
        write_skip_notices(streams.err, &loaded.skips)?;
    }
    if args.long {
        if args.quiet {
            return Ok(());
        }
        progress.detail("ranking paths");
        let page = filter_paths::long_path_page(
            &loaded.graph,
            args.include_inactive,
            args.offset.unwrap_or_default(),
            args.limit.map_or(LONG_PATH_PAGE_SIZE, |limit| limit.get()),
        );
        progress.finish(streams.err)?;
        if args.json {
            filter_paths::write_long_paths_json(streams.out, &page)?;
        } else if args.plain {
            for (index, path) in page.paths.iter().enumerate() {
                plain_path(streams.out, page.offset + index + 1, path)?;
            }
        } else {
            writeln!(streams.err)?;
            let palette_out = Palette::detect(streams.stdout_is_tty, args.no_color);
            ranked_human(streams.out, &page, &palette_out, started)?;
        }
        return Ok(());
    }

    progress.finish(streams.err)?;
    let (Some(from), Some(to)) = (&args.from, &args.to) else {
        return Err(ScanError::new("Specify --from and --to, or use --long."));
    };
    let query = loaded
        .graph
        .query(from, to, args.include_inactive)
        .map_err(|err| ScanError::new(err.to_string()))?;
    if args.quiet {
        return Ok(());
    }
    if args.json {
        filter_paths::write_json(streams.out, &query)?;
    } else if args.plain {
        for (index, path) in query.paths().enumerate() {
            plain_path(streams.out, index + 1, &path)?;
        }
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

fn ranked_human(
    out: &mut dyn io::Write,
    page: &LongPathPage<'_>,
    palette: &Palette,
    started: Option<Instant>,
) -> io::Result<()> {
    writeln!(
        out,
        "{}  {}\n",
        palette.bold("Long filter paths"),
        palette.dim("3+ hops · longest first")
    )?;
    for (i, path) in page.paths.iter().enumerate() {
        let Some(first) = path.first() else { continue };
        let rank = page.offset + i + 1;
        write!(
            out,
            "  {}  {} hops  {}",
            palette.bold(&rank.to_string()),
            path.len(),
            NameKey::new(&first.source.table).quoted(),
        )?;
        for step in path {
            write!(out, " → {}", NameKey::new(&step.target.table).quoted())?;
        }
        for step in path.iter().filter(|step| !step.active) {
            write!(
                out,
                "  {} {} → {}",
                palette.accent("inactive"),
                step.source,
                step.target
            )?;
        }
        writeln!(out)?;
    }
    if page.paths.is_empty() {
        if page.offset == 0 {
            write!(out, "No filter paths of three or more hops.")?;
        } else {
            write!(out, "No more paths after offset {}.", page.offset)?;
        }
    } else {
        let last = page.offset + page.paths.len();
        if page.paths.len() == 1 {
            write!(out, "\nShowing path {last}.")?;
        } else {
            write!(out, "\nShowing paths {}–{last}.", page.offset + 1)?;
        }
        if page.has_more {
            write!(out, " Continue with --offset {last}.")?;
        }
    }
    if let Some(started) = started {
        write!(out, "  {}", palette.dim(&format_elapsed(started.elapsed())))?;
    }
    writeln!(out)
}

fn plain_path(out: &mut dyn io::Write, rank: usize, path: &[&FilterStep]) -> io::Result<()> {
    for (j, step) in path.iter().enumerate() {
        writeln!(
            out,
            "{rank}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            j + 1,
            step.source,
            step.source.cardinality.symbol(),
            step.target,
            step.target.cardinality.symbol(),
            step.cross_filter.label(),
            if step.active { "active" } else { "inactive" }
        )?;
    }
    Ok(())
}
