//! Arguments for the linter and its configuration actions.
use std::path::PathBuf;

use clap::{Args, Subcommand};
use ripbi_app::lint::{Profile, RuleFilter, Severity};

/// Inputs, rule selection and render options for `ripbi lint`.
#[derive(Args, Debug, Default)]
pub struct LintArgs {
    /// Lint this project, semantic model, or report.
    #[arg(value_name = "PATH", conflicts_with = "model")]
    pub path: Option<PathBuf>,

    /// Use a specific semantic model.
    #[arg(long, value_name = "PATH")]
    pub model: Option<PathBuf>,

    /// Add a report or report search directory (repeatable).
    #[arg(long = "report", value_name = "PATH")]
    pub reports: Vec<PathBuf>,

    /// Compare with another checkout and gate only new findings.
    #[arg(long, value_name = "DIR")]
    pub compare_root: Option<PathBuf>,

    /// Label the baseline checkout in output.
    #[arg(long, value_name = "LABEL", requires = "compare_root")]
    pub compare_label: Option<String>,

    /// Attach storage sizes from an ABF, PBIX or VPAX. Use none to disable discovery.
    #[arg(long, value_name = "PATH")]
    pub stats_from: Option<PathBuf>,

    /// Enable a rule after applying profile and project settings (repeatable).
    #[arg(long = "enable-rule", global = true, value_name = "ID")]
    pub enable_rules: Vec<String>,

    /// Disable a rule after applying profile and project settings (repeatable).
    #[arg(long = "disable-rule", global = true, value_name = "ID")]
    pub disable_rules: Vec<String>,

    /// Add a local YAML/JSON pack or Tabular Editor BPARules.json (repeatable).
    #[arg(
        long = "pack",
        visible_alias = "bpa-rules",
        global = true,
        value_name = "PATH"
    )]
    pub packs: Vec<PathBuf>,

    /// Select bundled rules (minimal, essential, full). Defaults to essential unless configured.
    #[arg(long, visible_alias = "ruleset", global = true, value_name = "PROFILE")]
    pub profile: Option<Profile>,

    /// Ignore a rule for this invocation (repeatable).
    #[arg(long = "ignore-rule", value_name = "ID")]
    pub ignore_rules: Vec<String>,

    /// Bypass personal lint settings.
    #[arg(long, global = true)]
    pub no_user_config: bool,

    /// Include ignored findings and the source of each ignore.
    #[arg(long)]
    pub show_suppressed: bool,

    /// Exit 1 for findings at or above this severity (info, warning, error).
    #[arg(long, visible_alias = "min-severity", value_name = "LEVEL")]
    pub fail_on: Option<Severity>,

    /// Exit 2 if an applicable rule has incomplete coverage.
    #[arg(long)]
    pub strict: bool,

    /// Show rule IDs, source locations and the full DAX for duplicate measures.
    #[arg(short, long)]
    pub verbose: bool,

    /// Write versioned JSON.
    #[arg(long, global = true)]
    pub json: bool,

    /// Write a SARIF 2.1.0 log to stdout.
    #[arg(long, conflicts_with_all = ["json", "plain"])]
    pub sarif: bool,

    /// Print one tab-separated record per finding.
    #[arg(long, conflicts_with_all = ["json", "sarif"])]
    pub plain: bool,

    /// Suppress prompts and fail on ambiguous input.
    #[arg(long)]
    pub no_input: bool,

    /// Suppress output and return only the exit code.
    #[arg(short, long, global = true)]
    pub quiet: bool,

    /// Disable colored output.
    #[arg(long, global = true)]
    pub no_color: bool,

    /// Manage rule packs and ignores without starting a lint run.
    #[command(subcommand)]
    pub action: Option<LintAction>,
}

/// Lint configuration operations.
#[derive(Subcommand, Debug)]
pub enum LintAction {
    /// List rules, effective settings and sources for a project.
    Rules(RulesArgs),
    /// Validate the schema and predicates of each --pack without opening a model.
    Validate,
    /// Save a persistent suppression for this rule ID.
    Ignore(IgnoreArgs),
    /// Remove a persistent suppression for this rule ID.
    Unignore(IgnoreArgs),
}

/// Options for browsing the effective rule catalog.
#[derive(Args, Debug)]
pub struct RulesArgs {
    /// Select the project's configuration by its path.
    pub path: Option<PathBuf>,
    /// Search rule IDs, titles, scopes and sources.
    #[arg(long, value_name = "TEXT")]
    search: Option<String>,
    /// Show only rules with this severity (error, warning, info).
    #[arg(long, value_name = "LEVEL")]
    severity: Option<Severity>,
    /// Show only enabled rules.
    #[arg(long, conflicts_with = "disabled")]
    enabled: bool,
    /// Show only disabled rules.
    #[arg(long)]
    disabled: bool,
}

impl RulesArgs {
    pub fn filter(&self) -> RuleFilter {
        RuleFilter {
            search: self.search.clone().unwrap_or_default(),
            severity: self.severity,
            enabled: (self.enabled || self.disabled).then_some(self.enabled),
        }
    }
}

/// Exact scope for a persistent suppression.
#[derive(Args, Debug)]
#[command(group(clap::ArgGroup::new("destination").required(true).args(["user", "project", "model_scope"])))]
pub struct IgnoreArgs {
    /// Rule identifier from `ripbi lint rules`.
    pub id: String,
    /// Update your personal settings.
    #[arg(long)]
    pub user: bool,
    /// Update shared settings for this project.
    #[arg(long)]
    pub project: bool,
    /// Update shared settings only for this semantic model.
    #[arg(long = "model", value_name = "PATH")]
    pub model_scope: Option<PathBuf>,
}
