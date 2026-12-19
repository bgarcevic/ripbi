//! CLI entry points for the shared offline linter.
mod render;

use std::io::{self, Write};
use std::path::Path;

use ripbi_app::lint::{self, CoverageStatus, IgnoreScope, LintRequest, RuleInfo};
use serde::Serialize;

use crate::cli::{LintAction, LintArgs};
use crate::error::ScanError;
use crate::scan::{self, CliObserver, Streams};
use crate::style::Palette;

/// Run lint or its configuration actions against the process working directory.
pub fn run(args: &LintArgs, streams: &mut Streams<'_>) -> i32 {
    let result = std::env::current_dir()
        .map_err(ScanError::from)
        .and_then(|cwd| execute(args, &cwd, streams));
    match result {
        Ok(code) => code,
        Err(error) => {
            if !args.quiet {
                let _ = writeln!(streams.err, "error: {error}");
            }
            2
        }
    }
}

pub(crate) fn execute(
    args: &LintArgs,
    cwd: &Path,
    streams: &mut Streams<'_>,
) -> Result<i32, ScanError> {
    let mut request = LintRequest {
        cwd: cwd.to_owned(),
        model: args.model.clone(),
        stats_from: args.stats_from.clone(),
        enable_rules: args.enable_rules.clone(),
        disable_rules: args.disable_rules.clone(),
        path: args.path.clone(),
        reports: args.reports.clone(),
        packs: args.packs.clone(),
        no_user_config: args.no_user_config,
        ignore_rules: args.ignore_rules.clone(),
        fail_on: args.fail_on,
        profile: args.profile,
        show_suppressed: args.show_suppressed,
        strict: args.strict,
        no_input: args.no_input || args.quiet,
    };
    if let Some(action) = &args.action {
        if args.compare_root.is_some() {
            return Err(ScanError::new("--compare-root applies only to lint runs"));
        }
        return configure(args, action, &mut request, streams.out);
    }
    let palette = Palette::detect(streams.stderr_is_tty, args.no_color);
    let mut observer = CliObserver {
        streams,
        palette: &palette,
        progress: None,
        quiet: args.quiet,
        verbose: None,
    };
    let outcome = if let Some(root) = &args.compare_root {
        lint::compare(&request, root, args.compare_label.clone(), &mut observer)?
    } else {
        lint::run(&request, &mut observer)?
    };
    if args.quiet {
        return Ok(outcome.exit_code());
    }
    scan::write_skip_notices(streams.err, &outcome.notices)?;
    if let Some(comparison) = &outcome.compare {
        for gap in &comparison.gaps {
            writeln!(streams.err, "Incomplete comparison — {gap}")?;
        }
    } else {
        for item in &outcome.coverage {
            if item.status == CoverageStatus::Incomplete {
                writeln!(
                    streams.err,
                    "Incomplete coverage for {} in {} ({}). {}",
                    item.rule_id,
                    item.artifact.display(),
                    item.artifact_kind,
                    item.reason
                        .as_deref()
                        .unwrap_or("Some required facts were unavailable.")
                )?;
            }
        }
    }
    if args.json {
        outcome.write_json(&mut *streams.out)?;
    } else if args.sarif {
        outcome.write_sarif(&mut *streams.out)?;
    } else if args.plain {
        render::plain(streams.out, &outcome)?;
    } else {
        let palette = Palette::detect(streams.stdout_is_tty, args.no_color);
        render::human(streams.out, &outcome, &palette, cwd, args.verbose)?;
    }
    Ok(outcome.exit_code())
}

fn configure(
    args: &LintArgs,
    action: &LintAction,
    request: &mut LintRequest,
    out: &mut dyn Write,
) -> Result<i32, ScanError> {
    if args.sarif || args.plain {
        return Err(ScanError::new("--sarif and --plain apply to lint findings"));
    }
    match action {
        LintAction::Rules(list) => {
            if let Some(path) = &list.path {
                request.path = Some(path.clone());
            }
            let (profile, mut rules) = lint::rule_catalog(request)?;
            if args.quiet {
                return Ok(0);
            }
            let total = rules.len();
            let enabled = rules.iter().filter(|rule| rule.enabled).count();
            let filter = list.filter();
            rules.retain(|rule| filter.matches(rule));
            if args.json {
                write_json(
                    out,
                    &serde_json::json!({"schema_version":1,"profile":profile,"rules":rules}),
                )?;
            } else {
                writeln!(out, "{profile} · {enabled} of {total} rules enabled")?;
                if rules.is_empty() && total > 0 {
                    writeln!(out, "No rules match these filters.")?;
                } else if rules.len() < total {
                    writeln!(out, "Showing {} of {total} rules.", rules.len())?;
                }
                for rule in &rules {
                    write_rule(out, rule)?;
                }
            }
        }
        LintAction::Validate => {
            let (rule_count, skipped) = validate_packs(request)?;
            if args.quiet {
                return Ok(0);
            }
            if args.json {
                write_json(
                    out,
                    &serde_json::json!({"schema_version":1,"packs":args.packs,"rule_count":rule_count,"skipped_rules":skipped}),
                )?;
            } else {
                writeln!(
                    out,
                    "Validated {rule_count} rule(s) across {} pack(s).",
                    args.packs.len()
                )?;
                if !skipped.is_empty() {
                    writeln!(
                        out,
                        "{} runnable, {} skipped.",
                        rule_count - skipped.len(),
                        skipped.len()
                    )?;
                }
                for (id, reason) in skipped {
                    writeln!(out, "Skipped {id}: {reason}")?;
                }
            }
        }
        LintAction::Ignore(change) | LintAction::Unignore(change) => {
            let ignored = matches!(action, LintAction::Ignore(_));
            let scope = if let Some(model) = &change.model_scope {
                request.model = Some(model.clone());
                IgnoreScope::Model(model.clone())
            } else if change.user {
                IgnoreScope::User
            } else {
                IgnoreScope::Project
            };
            let path = lint::set_ignore(request, &change.id, &scope, ignored)?;
            if args.quiet {
                return Ok(0);
            }
            if args.json {
                write_json(
                    out,
                    &serde_json::json!({"schema_version":1,"rule_id":change.id,"ignored":ignored,"scope":scope,"path":path}),
                )?;
            } else {
                let action = if ignored {
                    "Ignored"
                } else {
                    "Removed ignore for"
                };
                writeln!(out, "{action} {} in {}", change.id, path.display())?;
            }
        }
    }
    Ok(0)
}

fn validate_packs(
    request: &LintRequest,
) -> Result<(usize, std::collections::BTreeMap<String, String>), ScanError> {
    let mut skipped = std::collections::BTreeMap::new();
    if request.packs.is_empty() {
        return Err(ScanError::new("pass a YAML or JSON file with --pack PATH"));
    }
    let mut ids = std::collections::BTreeSet::new();
    for path in &request.packs {
        let pack = lint::validate_pack(&request.cwd.join(path))?;
        for rule in &pack.rules {
            if let Some(reason) = rule.skipped_reason() {
                skipped.insert(rule.id.clone(), reason.to_owned());
            }
            if !ids.insert(rule.id.to_ascii_uppercase()) {
                return Err(ScanError::new(format!(
                    "{}: duplicate rule ID {}",
                    path.display(),
                    rule.id
                )));
            }
        }
    }
    Ok((ids.len(), skipped))
}

fn write_json(out: &mut dyn Write, value: &impl Serialize) -> io::Result<()> {
    serde_json::to_writer_pretty(&mut *out, value)?;
    writeln!(out)
}

fn write_rule(out: &mut dyn Write, rule: &RuleInfo) -> io::Result<()> {
    writeln!(
        out,
        "{}  {}  {}  {}  {}",
        rule.id,
        rule.severity,
        rule.bpa_scope.as_ref().unwrap_or(&rule.scope),
        if rule.enabled { "on" } else { "off" },
        rule.title
    )?;
    if let Some(reason) = &rule.skipped_reason {
        writeln!(out, "  Skipped: {reason}")?;
    }
    if let Some(p) = rule.profile {
        writeln!(out, "  Included in {p} · {}", rule.source)?;
    } else {
        writeln!(out, "  {}", rule.source)?;
    }
    if let Some(max) = rule.max_visuals {
        writeln!(out, "  max_visuals = {max}")?;
    }
    if let Some(limit) = rule.max_pages {
        writeln!(out, "  max_pages = {limit}")?;
    }
    Ok(())
}
