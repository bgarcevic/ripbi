//! The clap argument definitions — the interface users type and scripts pin,
//! per `docs/cli-ux-guidelines.md`. Parsing only; behavior lives in
//! [`crate::scan`], [`crate::deps`], and [`crate::report`].

mod lint;
pub use lint::{IgnoreArgs, LintAction, LintArgs};

use std::collections::HashSet;
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

/// Static analysis, linting, and tree-shaking for Power BI semantic models and DAX.
#[derive(Parser)]
#[command(name = "ripbi", version, styles = crate::style::help_styles())]
pub struct Cli {
    /// The subcommand to run.
    #[command(subcommand)]
    pub command: Command,
}

/// The subcommands.
#[derive(Subcommand)]
pub enum Command {
    /// Serve read-only scan, deps, report_inventory and lint tools over MCP stdio.
    #[command(after_help = "Example: ripbi mcp --root /path/to/project")]
    Mcp {
        /// Project directory for tool inputs. Use only a trusted checkout.
        #[arg(long, default_value = ".", value_name = "DIR")]
        root: PathBuf,
    },

    /// Report the objects no report reaches: the dead measures, columns, and tables.
    #[command(after_help = EXAMPLES)]
    Scan(ScanArgs),

    /// Preview selected TMDL removals and export a reviewed project copy or patch.
    #[command(
        after_help = "Examples:\n  ripbi cleanup Mini.pbip --remove \"'Sales'[Legacy Total]\" --strict --plan review.json\n  ripbi cleanup Mini.pbip --export review.json --copy cleaned"
    )]
    Cleanup(CleanupArgs),

    /// Lint a Power BI project using curated or custom best-practice rules.
    #[command(
        after_help = "Examples:\n  ripbi lint Sales.pbip\n  ripbi lint Sales.pbip --compare-root ../base --compare-label main\n  ripbi lint --pack quality/team.yaml --json\n  ripbi lint validate --pack quality/team.yaml\n  ripbi lint rules\n  ripbi lint ignore TEAM_RULE --model Sales.SemanticModel"
    )]
    Lint(LintArgs),

    /// List model objects, partition storage modes and relationship settings.
    #[command(
        before_help = INVENTORY_EXAMPLES,
        after_help = "Run ripbi inventory --help for object types and exit codes.",
        after_long_help = INVENTORY_HELP
    )]
    Inventory(InventoryArgs),

    /// Compare distinct DAX measure expressions across two or more local models.
    #[command(
        arg_required_else_help = true,
        before_help = SIMILARITY_EXAMPLES,
        after_long_help = SIMILARITY_HELP
    )]
    Similarity(SimilarityArgs),

    /// Print what ripbi sees in a report: pages → visuals → fields.
    #[command(after_help = REPORT_EXAMPLES)]
    Report(ReportArgs),

    /// Show what an object depends on, and what would be affected if it changed.
    #[command(after_help = DEPS_EXAMPLES)]
    Deps(DepsArgs),

    /// Trace filter paths between two tables or browse a model's longest routes.
    #[command(
        override_usage = "ripbi filter-paths (--from <TABLE> --to <TABLE> | --long) [OPTIONS]",
        after_help = "Examples:\n  ripbi filter-paths --from Date --to Sales\n  ripbi filter-paths --long --model Sales.SemanticModel\n  ripbi filter-paths --long --limit 10 --offset 10 --include-inactive --json"
    )]
    FilterPaths(FilterPathsArgs),

    /// Find text in every DAX and Power Query expression of a model and its reports.
    #[command(after_help = SEARCH_EXAMPLES)]
    Search(SearchArgs),

    /// Download a semantic model and every report built on it from a Power BI tenant.
    #[command(after_help = FETCH_EXAMPLES)]
    Fetch(FetchArgs),

    /// Write an empty report bound to a model-only project so Desktop can open and save it.
    #[command(after_help = STUB_REPORT_EXAMPLES)]
    StubReport(StubReportArgs),

    /// Update ripbi to the latest GitHub release.
    #[command(after_help = UPDATE_EXAMPLES)]
    Update(UpdateArgs),

    /// Internal: refresh the cached update state. Not for direct use.
    #[command(name = "__update-check", hide = true)]
    __UpdateCheck(UpdateCheckArgs),
}

const SIMILARITY_EXAMPLES: &str = "\
Examples:
  ripbi similarity Current.bim Archive.bim
  ripbi similarity Sales.pbip Archive.SemanticModel --verbose";

const SIMILARITY_HELP: &str = "\
Each pair shows how many distinct measure formulas the models share.
Start with high scores, then check measures with the same name and different DAX.

Returns 0 on success or 2 for invalid arguments or unreadable inputs.
See https://bgarcevic.github.io/ripbi/similarity.html";

/// Local inputs for pairwise DAX comparison.
#[derive(Args)]
pub struct SimilarityArgs {
    /// Local semantic models or PBIP projects.
    #[arg(value_name = "PATH", num_args = 2.., required = true)]
    pub paths: Vec<PathBuf>,
    /// Show every measure, formula ID and pairwise match.
    #[arg(short, long)]
    pub verbose: bool,
    /// Write versioned JSON with the expression evidence.
    #[arg(long, conflicts_with = "plain")]
    pub json: bool,
    /// Write tab-separated model, measure and pair records.
    #[arg(long)]
    pub plain: bool,
    /// Print nothing. The exit code indicates success or error.
    #[arg(short, long)]
    pub quiet: bool,
    /// Never color output (also honors NO_COLOR, TERM=dumb).
    #[arg(long)]
    pub no_color: bool,
    /// Never open a pager for long comparisons.
    #[arg(long)]
    pub no_input: bool,
}

/// Trailing examples for both `-h` and `--help` (clap falls back).
const EXAMPLES: &str = "\
Examples:
  ripbi scan \"samples/AdventureWorks Sales.pbip\"
  ripbi scan models/Sales.SemanticModel --report reports/Sales.Report
  ripbi scan --model models/Sales.SemanticModel --report reports/
  ripbi scan                       # discover a project in the current directory
  ripbi scan --json > findings.json
  ripbi scan --sarif > ripbi.sarif # GitHub code scanning / Azure DevOps annotations
  ripbi scan --azure-devops        # warnings/errors on an Azure Pipelines run
  ripbi scan --sarif-file ripbi.sarif --markdown-file summary.md  # CI: one scan, many outputs
  ripbi scan --emit tx-rm | tx rm --from - ./Model.SemanticModel  # preview removing them all
  ripbi scan --summary             # counts only, when the list would flood the terminal
  ripbi scan --type measure --type column  # only these unused object types
  ripbi scan -q                            # exit code only: 0 clean, 1 unused found, 2 error

Selection flags union; with none of them, everything is reported.";

/// Trailing examples for both `-h` and `--help` (clap falls back).
const UPDATE_EXAMPLES: &str = "\
Examples:
  ripbi update             # update a script install or show the package manager command
  ripbi update --check     # report only: exit 1 when a newer release exists
  ripbi update --check -q  # exit code only: 1 = update available, 0 = current
  RIPBI_NO_UPDATE_CHECK=1 ripbi scan …  # silence the daily update notice";

/// Trailing examples for both `-h` and `--help` (clap falls back).
const REPORT_EXAMPLES: &str = "\
Examples:
  ripbi report \"samples/AdventureWorks Sales.pbip\"
  ripbi report reports/Sales.Report  # any report item pairs with its model
  ripbi report --model models/Sales.SemanticModel  # explicit inputs; --report adds reports
  ripbi report                       # discover a project here
  ripbi report --json > inventory.json
  ripbi report --plain | cut -f1     # record types: report page visual …
  ripbi report --visuals             # one roll-up row per visual
  ripbi report --used                # every model object the report keeps alive
  ripbi report --fields --match \"'Sales'[Total]\"
  ripbi report -q                    # exit code only: 0 read, 2 error";

/// Trailing examples for both `-h` and `--help` (clap falls back).
const DEPS_EXAMPLES: &str = "\
Examples:
  ripbi deps \"'Sales'[Total Sales]\"  # both directions; discovers a project in the current directory
  ripbi deps --model models/Sales.SemanticModel  # explicit inputs; --report adds bindings
  ripbi deps                         # no object: compact overview — counts, never the whole graph
  ripbi deps \"'Sales'[Total Sales]\" --dependencies  # what the measure relies on
  ripbi deps \"'Sales'[Total Sales]\" --impact  # what could be affected by a change
  ripbi deps \"'Sales'[Total Sales]\" --impact --depth 1  # direct impact only
  ripbi deps --table Sales           # explore a whole table
  ripbi deps \"'Sales'[Total Sales]\" --impact --in-report Executive  # impact in one report
  ripbi deps \"'Sales'[Total Sales]\" --plain
  ripbi deps \"'Sales'[Total Sales]\" --json";

/// `ripbi deps` arguments.
#[derive(Args, Debug, Default)]
pub struct DepsArgs {
    /// The object to explore, such as `'Table'[Name]`, or a local RDL for a report overview.
    pub object: Option<String>,

    /// Explore one named semantic model; disables discovery.
    #[arg(long, value_name = "PATH")]
    pub model: Option<PathBuf>,

    /// Extra report binding source; repeatable; replaces ripbi.toml
    /// `reports`.
    #[arg(long = "report", value_name = "PATH")]
    pub reports: Vec<PathBuf>,

    /// Workspace-monitoring query log (CSV/JSON export); queried objects show under Impact.
    #[arg(long, value_name = "PATH")]
    pub queries_from: Option<PathBuf>,

    /// The model's name or item id in the query log; defaults to the model's folder or file name.
    #[arg(long, value_name = "NAME")]
    pub queries_item: Option<String>,

    /// Ignore ripbi_keep annotations when showing impact.
    #[arg(long)]
    pub ignore_keep: bool,

    /// Show what the object relies on, upstream.
    #[arg(long)]
    pub dependencies: bool,

    /// Show what relies on the object, downstream.
    #[arg(long)]
    pub impact: bool,

    /// Traverse at most N edges from the object; unset or 'all' traverses to
    /// the leaves.
    #[arg(long, value_name = "N|all")]
    pub depth: Option<String>,

    /// Explore every member of one table, instead of a single object.
    #[arg(long, value_name = "NAME", conflicts_with = "object")]
    pub table: Option<String>,

    /// Explore a whole type (e.g. measure, column) instead of one object;
    /// repeatable or comma-separated.
    #[arg(
        long = "type",
        value_name = "TYPE",
        value_delimiter = ',',
        conflicts_with = "object"
    )]
    pub types: Vec<String>,

    /// Only show downstream usages by this kind of consumer; 'visual' means
    /// report bindings.
    #[arg(long, value_name = "TYPE")]
    pub consumer: Option<String>,

    /// Only show report bindings belonging to this report.
    #[arg(long, value_name = "NAME")]
    pub in_report: Option<String>,

    /// Only show report bindings on this page.
    #[arg(long, value_name = "NAME")]
    pub on_page: Option<String>,

    /// Follow static Power Query column steps through model fields to visuals.
    #[arg(long, visible_alias="column-lineage", conflicts_with_all=["plain","graph"])]
    pub lineage: bool,

    /// Trace a source column by exact name, including dropped fields.
    #[arg(long, value_name="NAME", conflicts_with_all=["plain","graph"])]
    pub source_column: Option<String>,

    /// Trace a visual by exact ID or title back to its input columns.
    #[arg(long, value_name="ID_OR_TITLE", conflicts_with_all=["plain","graph"])]
    pub visual: Option<String>,

    /// Include observed physical sources of the selected model tables.
    #[arg(long, conflicts_with_all = ["plain", "graph"])]
    pub sources: bool,

    /// Draw the slice as a topology diagram instead of a tree.
    #[arg(long, conflicts_with_all = ["plain", "json"])]
    pub graph: bool,

    /// Machine-readable JSON (schema: docs/deps.md).
    #[arg(long, conflicts_with = "plain")]
    pub json: bool,

    /// One typed record per line, for grep/awk.
    #[arg(long)]
    pub plain: bool,

    /// Print nothing; the exit code is the only output.
    #[arg(short = 'q', long)]
    pub quiet: bool,

    /// List every pairing note and skipped item on stderr.
    #[arg(short = 'v', long)]
    pub verbose: bool,

    /// Never color output (also honors NO_COLOR, TERM=dumb).
    #[arg(long)]
    pub no_color: bool,

    /// Never prompt; fail where a picker would appear.
    #[arg(long)]
    pub no_input: bool,
}

/// Trailing examples for both `-h` and `--help` (clap falls back).
const SEARCH_EXAMPLES: &str = "\
Examples:
  ripbi search CALCULATE             # discover a project; case-insensitive substring
  ripbi search \"Sales[Amount]\" --model models/Sales.SemanticModel
  ripbi search TODO --type measure   # only in measures
  ripbi search Sql.Database --m      # only in Power Query
  ripbi search --regex \"SUMX?\\(\"     # a regular expression
  ripbi search USERELATIONSHIP --plain | cut -f2 | sort -u  # the objects, once each
  ripbi search DIVIDE --json";

const INVENTORY_EXAMPLES: &str = "Examples:
  ripbi inventory Sales.pbip
  ripbi inventory --type partition,relationship
  ripbi inventory --table Sales --json";

const INVENTORY_HELP: &str = "Object types:
  table, column, measure, hierarchy, partition, relationship, role,
  calculation_item, expression, function

Without a path, use the configured target or discover a project here.
Exit codes: 0 success, 2 invalid input or read error.
Docs: https://bgarcevic.github.io/ripbi/inventory.html
Issues: https://github.com/bgarcevic/ripbi/issues";

/// Select model declarations without requiring a report.
#[derive(Args, Debug)]
pub struct InventoryArgs {
    /// Project folder, .pbip, .SemanticModel, .bim, .pbix, .pbit or .abf
    #[arg(value_name = "PATH")]
    pub path: Option<PathBuf>,
    /// Explicit model or project instead of PATH or discovery
    #[arg(long, value_name = "PATH", conflicts_with = "path")]
    pub model: Option<PathBuf>,
    /// Only this table and its objects, including relationships from it
    #[arg(long, value_name = "NAME")]
    pub table: Option<String>,
    /// Select object types, repeatable or comma-separated
    #[arg(
        long = "type",
        value_name = "TYPE",
        value_delimiter = ',',
        hide_possible_values = true,
        value_parser = clap::builder::PossibleValuesParser::new(ripbi_app::inventory::KINDS.iter().copied())
    )]
    pub types: Vec<String>,
    /// Show counts by type
    #[arg(short = 's', long, conflicts_with_all = ["plain", "json"])]
    pub summary: bool,
    /// Print structured JSON
    #[arg(long, conflicts_with = "plain")]
    pub json: bool,
    /// Print one tab-separated record per object
    #[arg(long)]
    pub plain: bool,
    /// Print nothing. The exit code indicates success or error
    #[arg(short = 'q', long)]
    pub quiet: bool,
    /// Disable colored output
    #[arg(long)]
    pub no_color: bool,
    /// Never prompt for project selection
    #[arg(long)]
    pub no_input: bool,
}

/// Arguments for the model's directed filter-path query.
#[derive(Args, Debug)]
#[command(group(clap::ArgGroup::new("filter_mode").required(true).args(["from", "long"])))]
pub struct FilterPathsArgs {
    /// Model or .pbip project to inspect. Defaults to project discovery.
    #[arg(long, value_name = "PATH")]
    pub model: Option<PathBuf>,
    /// Table supplying the filter.
    #[arg(long, value_name = "TABLE", requires = "to")]
    pub from: Option<String>,
    /// Table receiving the filter.
    #[arg(long, value_name = "TABLE", requires = "from")]
    pub to: Option<String>,
    /// List paths of three or more hops across the model, longest first.
    #[arg(long, conflicts_with_all = ["from", "to"])]
    pub long: bool,
    /// Paths per page with --long (default 10).
    #[arg(long, value_name = "COUNT", requires = "long", conflicts_with_all = ["from", "to"])]
    pub limit: Option<std::num::NonZeroUsize>,
    /// Skip this many ranked paths with --long (default 0).
    #[arg(long, value_name = "COUNT", requires = "long", conflicts_with_all = ["from", "to"])]
    pub offset: Option<usize>,
    /// Include potential paths through inactive relationships.
    #[arg(long)]
    pub include_inactive: bool,
    /// Print structured JSON.
    #[arg(long, conflicts_with = "plain")]
    pub json: bool,
    /// Print one tab-separated record per path step.
    #[arg(long)]
    pub plain: bool,
    /// Print nothing. The exit code indicates success or error.
    #[arg(short = 'q', long)]
    pub quiet: bool,
    /// Disable colored output.
    #[arg(long)]
    pub no_color: bool,
    /// Never prompt for project selection.
    #[arg(long)]
    pub no_input: bool,
}

/// `ripbi search` arguments.
#[derive(Args, Debug, Default)]
pub struct SearchArgs {
    /// The text to find; a regular expression with --regex.
    pub pattern: String,

    /// Search one named semantic model; disables discovery.
    #[arg(long, value_name = "PATH")]
    pub model: Option<PathBuf>,

    /// Report whose report-level measures are searched too; repeatable.
    #[arg(long = "report", value_name = "PATH")]
    pub reports: Vec<PathBuf>,

    /// Read PATTERN as a regular expression.
    #[arg(long)]
    pub regex: bool,

    /// Match case exactly; the default ignores case, as DAX does.
    #[arg(long)]
    pub case_sensitive: bool,

    /// Search DAX expressions only.
    #[arg(long)]
    pub dax: bool,

    /// Search Power Query (M) expressions only.
    #[arg(long, conflicts_with = "dax")]
    pub m: bool,

    /// Only search objects of this type (e.g. measure, column); repeatable or comma-separated.
    #[arg(long = "type", value_name = "TYPE", value_delimiter = ',')]
    pub types: Vec<String>,

    /// Machine-readable JSON (schema: docs/search.md).
    #[arg(long, conflicts_with = "plain")]
    pub json: bool,

    /// One tab-separated record per matching line, for grep/awk.
    #[arg(long)]
    pub plain: bool,

    /// Print nothing; the exit code is the only output.
    #[arg(short = 'q', long)]
    pub quiet: bool,

    /// List every pairing note and skipped item on stderr.
    #[arg(short = 'v', long)]
    pub verbose: bool,

    /// Never color output (also honors NO_COLOR, TERM=dumb).
    #[arg(long)]
    pub no_color: bool,

    /// Never prompt; fail where a picker would appear.
    #[arg(long)]
    pub no_input: bool,
}

/// Arguments for a disposable cleanup trial or an export of an earlier trial.
#[derive(Args, Debug, Default)]
#[command(group(clap::ArgGroup::new("destination").args(["copy","patch"])))]
pub struct CleanupArgs {
    /// Local TMDL project, model folder or .pbip.
    #[arg(value_name = "PATH")]
    pub path: Option<PathBuf>,
    /// Explicit semantic model for the same discovery as scan --model.
    #[arg(long, conflicts_with = "path")]
    pub model: Option<PathBuf>,
    /// Use the same report inputs in the original and the copy (repeatable).
    #[arg(long = "report", value_name = "PATH")]
    pub reports: Vec<PathBuf>,
    /// Scan with a workspace query log.
    #[arg(long)]
    pub queries_from: Option<PathBuf>,
    /// Select a name or ID within the query log.
    #[arg(long)]
    pub queries_item: Option<String>,
    /// Attach storage measurements from a backup or VPAX.
    #[arg(long)]
    pub stats_from: Option<PathBuf>,
    /// Exact unused object ID to remove (repeatable).
    #[arg(long, value_name = "ID")]
    pub remove: Vec<String>,
    /// Keep a measure and its dependencies (repeatable).
    #[arg(long, value_name = "MEASURE=REASON")]
    pub keep: Vec<String>,
    /// JSON file with remove IDs and a map of keep reasons.
    #[arg(long, value_name = "FILE")]
    pub selection: Option<PathBuf>,
    /// Refuse a preview or export if either scan has coverage gaps.
    #[arg(long)]
    pub strict: bool,
    /// Save a new JSON review, including the proposed TMDL patch.
    #[arg(long, value_name = "FILE")]
    pub plan: Option<PathBuf>,
    /// Recheck a saved review before exporting to a new destination.
    #[arg(long,value_name="FILE",requires="destination",conflicts_with_all=["remove","keep","selection","plan","json"])]
    pub export: Option<PathBuf>,
    /// Export a cleaned project in a new directory.
    #[arg(long, requires = "export", value_name = "DIR")]
    pub copy: Option<PathBuf>,
    /// Export a unified diff as a new file.
    #[arg(long, requires = "export", value_name = "FILE")]
    pub patch: Option<PathBuf>,
    /// Approve exactly the additional changes shown in the reviewed plan.
    #[arg(long, requires = "export")]
    pub accept_cascade: bool,
    /// Print the review as JSON.
    #[arg(long)]
    pub json: bool,
    /// Suppress output.
    #[arg(short, long)]
    pub quiet: bool,
}

/// Trailing examples for both `-h` and `--help` (clap falls back).
const FETCH_EXAMPLES: &str = "\
Examples:
  ripbi fetch                       # pick a workspace, then a model
  ripbi fetch \"https://app.powerbi.com/groups/<ws>/datasets/<id>/details\"
  ripbi fetch \"https://app.powerbi.com/groups/<ws>/reports/<id>\"  # a report's model
  ripbi fetch --workspace Finance --model Sales -o ./sales
  ripbi fetch --model Sales --dry-run  # who can read what; download nothing
  ripbi fetch --model Sales --allow-incomplete  # CI: fetch what is readable
  ripbi fetch --model Sales --scan  # fetch, then scan the folder
  ripbi fetch --workspace Finance --all-models --dry-run  # list selected roots
  ripbi fetch --workspace Finance --all-models --scan --json

Signs in with the Azure CLI (az login) unless RIPBI_FABRIC_TOKEN, or
AZURE_TENANT_ID + AZURE_CLIENT_ID + AZURE_CLIENT_SECRET, are set.";

/// `ripbi fetch` arguments.
#[derive(Args, Debug, Default)]
#[command(group(clap::ArgGroup::new("workspace_action").args(["scan","dry_run"])))]
#[command(group(clap::ArgGroup::new("fetch_json_source").args(["scan","all_models"]).multiple(true)))]
pub struct FetchArgs {
    /// A Power BI or Fabric link to a semantic model or a report.
    pub link: Option<String>,

    /// The workspace, by name or id.
    #[arg(long, value_name = "NAME|ID", conflicts_with = "link")]
    pub workspace: Option<String>,

    /// The semantic model, by name or id; searches every workspace without --workspace.
    #[arg(long = "model", value_name = "NAME|ID", conflicts_with = "link")]
    pub model_name: Option<String>,

    /// Review every model in --workspace. Choose --dry-run or --scan.
    #[arg(long, requires_all=["workspace","workspace_action"], conflicts_with_all=["model_name","link"])]
    pub all_models: bool,

    /// Select a model ID or name glob for --all-models (repeatable).
    #[arg(
        long = "model-filter",
        requires = "all_models",
        value_name = "NAME|ID|GLOB"
    )]
    pub model_filters: Vec<String>,

    /// Write the project into DIR. With --all-models use DIR as the parent of the workspace folder.
    #[arg(short = 'o', long, value_name = "DIR")]
    pub out: Option<PathBuf>,

    /// Print who can read what, and download nothing.
    #[arg(long)]
    pub dry_run: bool,

    /// Download what is readable when some reports are not, instead of refusing (exit 2).
    #[arg(long)]
    pub allow_incomplete: bool,

    /// Cross-check the downstream list against every workspace's report listing.
    #[arg(long)]
    pub verify: bool,

    /// Inspect downstream models, notebooks, functions and dashboard links.
    #[arg(long)]
    pub include_downstream: bool,

    /// Also inventory the selected workspace independently of lineage.
    #[arg(long)]
    pub inventory: bool,

    /// Inventory an additional workspace by ID or name (repeatable).
    #[arg(long = "inventory-workspace", value_name = "NAME|ID")]
    pub inventory_workspaces: Vec<String>,

    /// Fail a scan when consumer coverage is incomplete.
    #[arg(long, requires = "scan")]
    pub strict: bool,

    /// Write only the scan JSON or combined workspace summary to stdout.
    #[arg(long, requires = "fetch_json_source")]
    pub json: bool,

    /// Scan the folder after fetching it.
    #[arg(long, conflicts_with = "dry_run")]
    pub scan: bool,

    /// Write into a non-empty DIR that is not an earlier fetch of this model.
    #[arg(short = 'f', long)]
    pub force: bool,

    /// How to sign in.
    #[arg(long, value_enum, value_name = "HOW", default_value_t)]
    pub auth: AuthMode,

    /// Print nothing; the exit code is the only output.
    #[arg(short = 'q', long)]
    pub quiet: bool,

    /// Never color output (also honors NO_COLOR, TERM=dumb).
    #[arg(long)]
    pub no_color: bool,

    /// Never prompt; fail where a picker or confirmation would appear.
    #[arg(long)]
    pub no_input: bool,
}

/// Where `fetch` gets its tokens.
#[derive(ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AuthMode {
    /// RIPBI_FABRIC_TOKEN, else AZURE_CLIENT_SECRET & co, else the Azure CLI.
    #[default]
    Auto,
    /// The Azure CLI's signed-in account (az login).
    Az,
    /// RIPBI_FABRIC_TOKEN (and RIPBI_POWERBI_TOKEN, if set).
    Env,
    /// A service principal: AZURE_TENANT_ID, AZURE_CLIENT_ID, AZURE_CLIENT_SECRET.
    Sp,
}

/// Trailing examples for both `-h` and `--help` (clap falls back).
const STUB_REPORT_EXAMPLES: &str = "Examples:
  ripbi stub-report models/Central.SemanticModel  # stub in a temp folder, opened in Desktop
  ripbi stub-report                                # the one .SemanticModel in the current directory
  ripbi stub-report Central.SemanticModel --wait   # then wait for Desktop to save cache.abf
  ripbi stub-report Central.SemanticModel --out .  # write Central.Report + Central.pbip here
  ripbi stub-report Central.SemanticModel --no-open  # print the .pbip path only

Refresh and save in Power BI Desktop: Desktop writes .pbi/cache.abf into the
model, which `ripbi scan` reads storage sizes from. The stub binds nothing.";

/// `ripbi stub-report` arguments.
#[derive(Args, Debug, Default)]
pub struct StubReportArgs {
    /// The model-only .SemanticModel folder; defaults to the only one in the current directory.
    pub path: Option<PathBuf>,

    /// Write the stub into DIR instead of a fresh temp folder; must be on the model's drive.
    #[arg(long, value_name = "DIR")]
    pub out: Option<PathBuf>,

    /// File stem for the .Report folder and .pbip; defaults to the model's.
    #[arg(long, value_name = "NAME")]
    pub name: Option<String>,

    /// With --out: replace an existing ripbi stub and .pbip; a real report is never replaced.
    #[arg(short = 'f', long, requires = "out")]
    pub force: bool,

    /// Do not open the .pbip in Power BI Desktop.
    #[arg(long)]
    pub no_open: bool,

    /// Wait until Desktop saves the model's .pbi/cache.abf, then print the next step.
    #[arg(long)]
    pub wait: bool,

    /// Print nothing; the exit code is the only output. Never opens Desktop.
    #[arg(short = 'q', long)]
    pub quiet: bool,

    /// Never color output (also honors NO_COLOR, TERM=dumb).
    #[arg(long)]
    pub no_color: bool,
}

/// `ripbi update` arguments.
#[derive(Args, Debug, Default)]
pub struct UpdateArgs {
    /// Report only: exit 1 when a newer release exists.
    #[arg(long)]
    pub check: bool,

    /// Print nothing; the exit code is the only output.
    #[arg(short = 'q', long)]
    pub quiet: bool,

    /// Never color output (also honors NO_COLOR, TERM=dumb).
    #[arg(long)]
    pub no_color: bool,
}

/// `ripbi __update-check` arguments: none. The hidden child only refreshes the
/// cached update state for the ambient daily notification.
#[derive(Args, Debug, Default)]
pub struct UpdateCheckArgs {}

/// `ripbi report` arguments.
#[derive(Args, Debug, Default)]
pub struct ReportArgs {
    /// A .pbip, .pbix, .pbit, .abf, model.bim, project folder, .SemanticModel, or .Report.
    pub path: Option<PathBuf>,

    /// Inventory one named semantic model; disables discovery.
    #[arg(long, value_name = "PATH", conflicts_with = "path")]
    pub model: Option<PathBuf>,

    /// Extra report root; repeatable; replaces ripbi.toml `reports`.
    #[arg(long = "report", value_name = "PATH")]
    pub reports: Vec<PathBuf>,

    /// Machine-readable JSON (schema: docs/report.md).
    #[arg(long, conflicts_with = "plain")]
    pub json: bool,

    /// One typed record per line, for grep/awk.
    #[arg(long)]
    pub plain: bool,

    /// List pages (all pages, or those --page selects).
    #[arg(long, conflicts_with_all = ["json", "plain"])]
    pub pages: bool,

    /// List visuals: page, type, field and unresolved counts.
    #[arg(long, conflicts_with_all = ["json", "plain"])]
    pub visuals: bool,

    /// List every binding: one row per field reference.
    #[arg(long, conflicts_with_all = ["json", "plain"])]
    pub fields: bool,

    /// List every model object the report keeps alive.
    #[arg(long, conflicts_with_all = ["json", "plain"])]
    pub used: bool,

    /// Only pages matching a name or display-name glob.
    #[arg(long, value_name = "GLOB")]
    pub page: Vec<String>,

    /// Only visuals matching a name or type glob.
    #[arg(long, value_name = "GLOB")]
    pub visual: Vec<String>,

    /// Only rows matching a site glob, e.g. sort.
    #[arg(long, value_name = "GLOB")]
    pub site: Vec<String>,

    /// Only rows matching a kind glob, e.g. measure.
    #[arg(long, value_name = "GLOB")]
    pub kind: Vec<String>,

    /// Only references matching a target glob; repeatable.
    #[arg(long = "match", value_name = "GLOB")]
    pub matches: Vec<String>,

    /// Only broken visual bindings (unresolved references).
    #[arg(long)]
    pub broken: bool,

    /// Inventory reports even when no semantic model pairs with them.
    #[arg(long)]
    pub allow_no_model: bool,

    /// Print nothing; the exit code is the only output.
    #[arg(short = 'q', long)]
    pub quiet: bool,

    /// Never color output (also honors NO_COLOR, TERM=dumb).
    #[arg(long)]
    pub no_color: bool,

    /// Never prompt; fail where a picker would appear.
    #[arg(long)]
    pub no_input: bool,
}

/// `ripbi scan` arguments.
#[derive(Args, Debug, Default, Clone)]
pub struct ScanArgs {
    /// A .pbip, .pbix, .pbit, .abf, model.bim, project folder, .SemanticModel, or .Report.
    pub path: Option<PathBuf>,

    /// Analyze one named semantic model; disables discovery.
    #[arg(long, value_name = "PATH", conflicts_with = "path")]
    pub model: Option<PathBuf>,

    /// Extra report root; repeatable; replaces ripbi.toml `reports`.
    #[arg(long = "report", value_name = "PATH")]
    pub reports: Vec<PathBuf>,

    /// Machine-readable JSON (schema: docs/scan/json.md).
    #[arg(long, conflicts_with = "plain")]
    pub json: bool,

    /// One `<type>\t<id>` record per line, for grep/awk.
    #[arg(long)]
    pub plain: bool,

    /// SARIF 2.1.0 for code scanning and PR annotations (docs/scan/ci-formats.md).
    #[arg(long, conflicts_with_all = ["json", "plain"])]
    pub sarif: bool,

    /// `##vso[task.logissue]` lines for Azure Pipelines (docs/scan/ci-formats.md).
    #[arg(long, conflicts_with_all = ["json", "plain", "sarif"])]
    pub azure_devops: bool,

    /// Also write the SARIF log to PATH, whatever stdout shows.
    #[arg(long, value_name = "PATH")]
    pub sarif_file: Option<PathBuf>,

    /// Also write the --json output to PATH, whatever stdout shows.
    #[arg(long, value_name = "PATH")]
    pub json_file: Option<PathBuf>,

    /// Also write a Markdown summary to PATH (a CI job summary or PR comment).
    #[arg(long, value_name = "PATH")]
    pub markdown_file: Option<PathBuf>,

    /// Also write a standalone interactive HTML scan report to PATH.
    #[arg(long, value_name = "PATH")]
    pub html_file: Option<PathBuf>,

    /// Counts only, when the list would flood the terminal.
    #[arg(short = 's', long, conflicts_with_all = ["json", "plain", "sarif", "azure_devops"])]
    pub summary: bool,

    /// Print the findings for another tool instead: tx-rm (JSON Lines for `tx rm --from`).
    #[arg(
        long,
        value_enum,
        value_name = "FORMAT",
        conflicts_with_all = ["json", "plain", "sarif", "azure_devops", "summary"]
    )]
    pub emit: Option<EmitFormat>,

    /// Print nothing; the exit code is the only output.
    #[arg(short = 'q', long)]
    pub quiet: bool,

    /// Full pairing audit trail on stderr (default: capped lines).
    #[arg(short = 'v', long)]
    pub verbose: bool,

    /// Any parser skip notice becomes an error (exit 2).
    #[arg(long)]
    pub strict: bool,

    /// Skip a model with no connected reports instead of refusing (exit 2).
    #[arg(long)]
    pub allow_no_reports: bool,

    /// Never color output (also honors NO_COLOR, TERM=dumb).
    #[arg(long)]
    pub no_color: bool,

    /// Never prompt; fail where a picker would appear.
    #[arg(long)]
    pub no_input: bool,

    /// Only report these object types, e.g. measure, column; repeatable or
    /// comma-separated.
    #[arg(long = "type", value_name = "TYPE", value_delimiter = ',')]
    pub types: Vec<String>,

    /// Only broken artifacts and visual bindings; the only mode where they gate.
    #[arg(long)]
    pub broken: bool,

    /// Include physical source paths and model-scoped usage (informational).
    #[arg(long, conflicts_with_all = ["plain", "summary", "sarif", "azure_devops", "emit"])]
    pub sources: bool,

    /// Include object declaration files and one-based lines in --json or --json-file.
    #[arg(long)]
    pub declarations: bool,

    /// Also print the "Power Query also names it" annotations.
    #[arg(long)]
    pub power_query: bool,

    /// Order unused findings by name or by storage size, when sizes are known.
    #[arg(long, value_enum, value_name = "KEY", default_value_t)]
    pub sort: SortKey,

    /// Storage stats from an .abf, .pbix, or .vpax export; `none` skips .pbi/cache.abf.
    #[arg(long, value_name = "PATH")]
    pub stats_from: Option<PathBuf>,

    /// Workspace-monitoring query log (CSV/JSON export); objects it queries count as used.
    #[arg(long, value_name = "PATH")]
    pub queries_from: Option<PathBuf>,

    /// The model's name or item id in the query log; defaults to the model's folder or file name.
    #[arg(long, value_name = "NAME")]
    pub queries_item: Option<String>,

    /// Ignore ripbi_keep annotations when checking which objects are used.
    #[arg(long)]
    pub ignore_keep: bool,

    /// Rerun this scan in another checkout; report and gate only on findings new since it.
    #[arg(long, value_name = "DIR")]
    pub compare_root: Option<PathBuf>,

    /// Name the --compare-root checkout in the output, e.g. the branch it holds; defaults to DIR.
    #[arg(long, value_name = "NAME", requires = "compare_root")]
    pub compare_label: Option<String>,
}

/// The formats `scan --emit` prints in place of its findings.
#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmitFormat {
    /// JSON Lines for `tx rm --from`: one object per line, removed together as one change.
    TxRm,
}

/// How `scan` orders its unused findings.
#[derive(ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortKey {
    /// By object identity (the default).
    #[default]
    Name,
    /// Largest storage first; objects without size data last.
    Size,
}

impl ScanArgs {
    /// The breakage kinds selected by `--broken`, or `None` when it is
    /// absent. `scan` unions this with validated `--type` selections.
    #[must_use]
    pub fn selected_kinds(&self) -> Option<HashSet<&'static str>> {
        self.broken
            .then(|| HashSet::from(["broken_visual", "broken_artifact"]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::{CommandFactory, Parser};

    /// Help is an interface, not an essay: every flag's help and every
    /// subcommand's about is one short line, scannable in a terminal column.
    /// The full contract lives in `docs/*.md` — this gate keeps an
    /// over-eager doc comment (human or LLM) from shipping a paragraph into
    /// `--help`. Raise the offender's detail in the docs instead.
    #[test]
    fn help_text_stays_one_scannable_line() {
        const MAX_HELP: usize = 100;

        fn check_line(
            offenders: &mut Vec<String>,
            label: &str,
            text: Option<&clap::builder::StyledStr>,
        ) {
            if let Some(text) = text {
                let text = text.to_string();
                if text.contains('\n') || text.chars().count() > MAX_HELP {
                    offenders.push(format!("{label}: {text:?}"));
                }
            }
        }

        let mut offenders: Vec<String> = Vec::new();
        let cli = Cli::command();
        for command in std::iter::once(cli.clone()).chain(cli.get_subcommands().cloned()) {
            let name = command.get_name().to_string();
            check_line(&mut offenders, &name, command.get_about());
            for arg in command.get_arguments() {
                let id = arg.get_id().to_string();
                for help in [arg.get_help(), arg.get_long_help()].into_iter().flatten() {
                    let help = help.to_string();
                    if help.contains('\n') || help.chars().count() > MAX_HELP {
                        offenders.push(format!("{name} --{id}: {help:?}"));
                    }
                }
            }
        }
        assert!(
            offenders.is_empty(),
            "help text over {MAX_HELP} chars or multi-line — move the detail to docs/:\n{}",
            offenders.join("\n")
        );
    }

    /// Commands that share scan's input ladder (`--model`, `--report`) lead
    /// their help with those flags: declaration order is help order, and the
    /// inputs are the first thing a new user needs to find.
    #[test]
    fn shared_input_flags_lead_the_help() {
        let cli = Cli::command();
        for command in cli.get_subcommands() {
            let takes_model = command.get_arguments().any(|arg| arg.get_id() == "model");
            if !takes_model {
                continue;
            }
            let name = command.get_name();
            let options: Vec<String> = command
                .get_arguments()
                .filter(|arg| !arg.is_positional() && arg.get_id() != "help")
                .map(|arg| arg.get_id().to_string())
                .collect();
            // The ids are the struct field names; `--report`'s field is
            // `reports` because the flag is repeatable.
            assert_eq!(
                options.first().map(String::as_str),
                Some("model"),
                "{name} must declare --model first — the inputs lead the help"
            );
            // Model-only commands have no report input.
            let second = match name {
                "filter-paths" => "from",
                "inventory" => "table",
                _ => "reports",
            };
            assert_eq!(
                options.get(1).map(String::as_str),
                Some(second),
                "{name} must put the next input after --model"
            );
        }
    }

    /// The update flags parse, and the hidden notifier child parses too.
    #[test]
    fn update_flags_parse() {
        let cli = Cli::try_parse_from(["ripbi", "update", "--check", "-q", "--no-color"])
            .expect("update flags parse");
        let Command::Update(args) = cli.command else {
            panic!("expected the update subcommand");
        };
        assert!(args.check && args.quiet && args.no_color);

        let cli = Cli::try_parse_from(["ripbi", "__update-check"]).expect("hidden child parses");
        assert!(matches!(cli.command, Command::__UpdateCheck(_)));
    }

    /// `--broken` is the only boolean selection; object kinds use `--type`.
    #[test]
    fn broken_selects_both_breakage_kinds() {
        assert_eq!(ScanArgs::default().selected_kinds(), None);
        assert_eq!(
            ScanArgs {
                broken: true,
                ..Default::default()
            }
            .selected_kinds(),
            Some(HashSet::from(["broken_visual", "broken_artifact"]))
        );
    }

    #[test]
    fn bookmark_uses_the_existing_type_flag() {
        let cli = Cli::try_parse_from(["ripbi", "scan", "--type", "bookmark"])
            .expect("bookmark type parses");
        let Command::Scan(args) = cli.command else {
            panic!("expected scan");
        };
        assert_eq!(args.types, ["bookmark"]);
    }
}
