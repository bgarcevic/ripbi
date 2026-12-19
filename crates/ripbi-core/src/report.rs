//! Format-agnostic report AST: the normalized shape every report source format
//! (PBIR `definition/` folders, PBIR-Legacy `report.json` Layout) is parsed into.
//!
//! The types here are plain data with no parsing or I/O behaviour. Their only logic
//! is the enumeration at the bottom of this module ([`ReportModel::bindings`] and
//! [`ReportModel::dax_expressions`]), which is the single place that knows where
//! report-side reachability roots and report-owned DAX live. The graph layer
//! consumes those two functions instead of walking the AST itself, so a new
//! binding-bearing field cannot be silently omitted from reachability analysis.
//!
//! Bindings hold references *as written* — structured entity trees in PBIR,
//! written names in legacy Layout — never resolved model objects. Resolution
//! against the semantic model is the graph layer's job, via
//! [`ModelIndex`](crate::ModelIndex); keeping the written form is what lets both
//! source formats populate the same structures.

use std::fmt;

use crate::identity::{FieldRef, NameKey, Quoted};
use crate::model::{DaxExpressionKind, DaxExpressionRef, ExpressionOwner};

pub mod paginated;

/// Which consumer the reader normalized into this report. Only canvas sources
/// carry report page counts, and PBIR also carries complete page role metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReportKind {
    /// An AST constructed without source metadata.
    #[default]
    Unknown,
    /// Enhanced report definition.
    Pbir,
    /// Legacy report Layout.
    Legacy,
    /// Paginated report.
    Paginated,
    /// Excel workbook.
    Workbook,
    /// Code-first Fabric application.
    FabricApp,
    /// A Fabric Data Agent definition.
    DataAgent,
}

/// Normalized report definition, regardless of source format (PBIR, PBIR-Legacy
/// Layout). One instance per report: an analysis runs one
/// [`TabularDatabase`](crate::TabularDatabase) against the reports that share it,
/// and each report's `name` completes its bindings' provenance.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReportModel {
    /// One or more desktop page declarations could not be enumerated.
    pub incomplete_pages: bool,
    /// Public custom visual types declared by a canvas report, when readable.
    pub public_custom_visuals: Option<Vec<String>>,
    /// Consumer kind, including the underlying report layout for archives.
    pub kind: ReportKind,
    /// Report-local declarations and expression references in a paginated report.
    pub paginated: Option<paginated::PaginatedReport>,
    /// Report identity for provenance: the `.platform` display name, or the report
    /// folder's name when the source records none.
    pub name: Option<String>,
    /// The semantic model this report connects to (PBIR `datasetReference`).
    pub dataset: DatasetReference,
    /// Report-level filters (PBIR `report.json` filterConfig).
    pub filters: Vec<Filter>,
    /// Pages in source order.
    pub pages: Vec<Page>,
    /// Pages of the phone layout (PBIR `definition.mobile/`), in source order.
    ///
    /// The phone layout mirrors the desktop tree and binds the same model: a
    /// field referenced only there still renders — on phones — so its bindings
    /// are reachability roots like any other (issue #49). Report-level state
    /// (`report.json`, report measures, bookmarks) is desktop-only and is not
    /// read from the mobile tree.
    pub mobile_pages: Vec<Page>,
    /// Bookmarks in source order.
    pub bookmarks: Vec<Bookmark>,
    /// Report-level measures (PBIR `reportExtensions.json`): DAX that lives in the
    /// report, not the model.
    pub measures: Vec<ReportMeasure>,
    /// Entity and measure indices in the authored PBIR reportExtensions.json.
    pub measure_positions: std::collections::BTreeMap<NameKey, (usize, usize)>,
    /// JS/TS source literals and imported raw DAX queries in a Fabric app.
    /// The graph resolves matching names as roots and checks anchored DAX for breakage.
    pub code: Vec<CodeLiteral>,
    /// Typed fields traced through downloaded semantic model and workspace definitions.
    pub external_fields: Vec<crate::consumer::Field>,
    /// Queries a consumer sends the model as written — an Excel workbook's
    /// DAX query tables (an OLAP connection whose command is a query, not a
    /// cube name). Empty for PBIR and Layout reports. The graph resolves each
    /// with the query-log resolver: what it names stays alive, and a name it
    /// cannot resolve is a query-local definition, never a broken binding.
    pub queries: Vec<ReportQuery>,
    /// A ripbi-generated stub (issue #130): `report.json` carries the
    /// [`STUB_ANNOTATION`](crate::stub::STUB_ANNOTATION) annotation. A stub
    /// binds nothing; callers use the flag to name it instead of counting it
    /// as a real consumer.
    pub stub: bool,
}

/// How a report reaches its semantic model (PBIR `datasetReference`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DatasetReference {
    /// Relative path to a sibling semantic-model folder (`byPath`). Forward
    /// slashes are the Power BI-written form; hand-edited files may carry
    /// backslashes, so the CLI accepts both when resolving.
    ByPath {
        /// Path as written, e.g. `../Sales.SemanticModel`.
        path: String,
    },
    /// Live connection to a remote semantic model (`byConnection`).
    ByConnection {
        /// Connection string as written.
        connection_string: String,
    },
    /// Absent, unrecognized, or not yet parsed.
    Unresolved,
}

impl Default for DatasetReference {
    /// An unparsed reference is `Unresolved`, never a path or a connection,
    /// mirroring [`PartitionSource::Other`](crate::PartitionSource): schema drift
    /// must never fabricate a report↔model pairing.
    fn default() -> Self {
        Self::Unresolved
    }
}

/// One page of a report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// Page settings and source evidence for diagnostics.
    pub metadata: PageMetadata,
    /// Page object name, e.g. `ReportSectionacd41c847407a998c130`. PBIR keys its
    /// folders and files by it, and bookmarks reference pages by it.
    pub name: NameKey,
    /// Author-facing name, e.g. `Overview`.
    pub display_name: Option<String>,
    /// Hidden pages still bind fields — their visuals render on demand — so this
    /// flag is display-only, never liveness.
    pub is_hidden: bool,
    /// Filters applied to the whole page.
    pub filters: Vec<Filter>,
    /// The page's drillthrough/tooltip role, if it has one.
    pub binding: Option<PageBinding>,
    /// Visuals on the page, in source order.
    pub visuals: Vec<Visual>,
}

/// Page settings and evidence retained for lint diagnostics. A missing optional PBIR
/// property has its schema default. An unreadable value is unknown.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PageMetadata {
    /// This page polls the model-designated change detection measure.
    pub change_detection: bool,
    /// Canvas height in authored pixels.
    pub height: Option<u64>,
    pub(crate) incomplete_visuals: bool,
    /// Authored visual properties indexed by visual ID.
    pub visual_facts: std::collections::BTreeMap<NameKey, VisualFacts>,
    pub(crate) alternate_folder: Option<String>,
    pub(crate) top_level_role: Option<PageBindingKind>,
    pub(crate) unknown_name: bool,
    pub(crate) unknown_role: bool,
    pub(crate) unknown_visibility: bool,
}

/// One directly projected column aggregation, retained for lint only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImplicitAggregation {
    /// Aggregation name, decoded from the semantic query function code.
    pub function: &'static str,
    /// Resolved source table.
    pub table: NameKey,
    /// Source column.
    pub column: NameKey,
    /// Authored field well, when available.
    pub role: Option<String>,
    /// Pointer relative to the visual container.
    pub pointer: String,
}

/// Location of a visual relative to its page's canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// All of the visual is on the page.
    Inside,
    /// Part of the visual overlaps the page.
    Clipped,
    /// No positive-area intersection with the page.
    Outside,
}

/// A finite page-relative visual rectangle and its canvas, in authored pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanvasBounds {
    rect: [f64; 4],
    canvas: [f64; 2],
}

// The only constructor rejects NaN, so equality is reflexive.
impl Eq for CanvasBounds {}

impl CanvasBounds {
    /// Build bounds from [x, y, width, height] and [page width, page height].
    /// Invalid or empty dimensions cannot establish whether a visual is visible.
    #[must_use]
    pub fn new(rect: [f64; 4], canvas: [f64; 2]) -> Option<Self> {
        let [x, y, w, h] = rect;
        (rect.iter().chain(&canvas).all(|n| n.is_finite())
            && w > 0.0
            && h > 0.0
            && canvas.iter().all(|n| *n > 0.0)
            && (x + w).is_finite()
            && (y + h).is_finite())
        .then_some(Self { rect, canvas })
    }

    /// Check for overlap without rounding fractional coordinates.
    #[must_use]
    pub fn placement(self) -> Placement {
        let [x, y, w, h] = self.rect;
        let [width, height] = self.canvas;
        if x >= width || y >= height || x + w <= 0.0 || y + h <= 0.0 {
            Placement::Outside
        } else if x < 0.0 || y < 0.0 || x + w > width || y + h > height {
            Placement::Clipped
        } else {
            Placement::Inside
        }
    }
}

impl fmt::Display for CanvasBounds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [x, y, w, h] = self.rect;
        let [width, height] = self.canvas;
        write!(f, "({x}, {y}), {w} × {h} on a {width} × {height} canvas")
    }
}

#[cfg(test)]
mod canvas_tests {
    use super::{CanvasBounds, Placement};

    #[test]
    fn fractional_clipping_and_invalid_bounds_remain_distinct() {
        let on_page = |rect| CanvasBounds::new(rect, [100., 80.]).map(CanvasBounds::placement);
        assert_eq!(on_page([-0.25, 0., 1., 1.]), Some(Placement::Clipped));
        assert_eq!(on_page([0., 0., 100., 80.]), Some(Placement::Inside));
        assert_eq!(on_page([0., -1., 1., 1.]), Some(Placement::Outside));
        assert_eq!(on_page([0., 0., 0., 1.]), None);
        assert_eq!(on_page([f64::NAN, 0., 1., 1.]), None);
    }
}

/// Facts retained from the authored visual container for canvas rules.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VisualFacts {
    /// Page-relative position after applying group translations.
    pub bounds: Option<CanvasBounds>,
    /// A legacy group container rather than a child visual.
    pub is_group: bool,
    /// Distinct implicit aggregations in field wells.
    pub aggregations: Vec<ImplicitAggregation>,
    /// Some projection evidence could not be classified.
    pub incomplete_aggregations: bool,
    /// Actual folder when it differs from the authored visual ID.
    pub alternate_folder: Option<String>,
    /// Visibility setting on the visual container.
    pub hidden: Option<bool>,
    /// Whether a nonempty literal or a field supplies alternative text.
    pub has_alt_text: Option<bool>,
    /// Count of authored query projections before expression normalization.
    pub projection_count: Option<u64>,
    /// Presence of a Top N filter on this visual.
    pub top_n: Option<bool>,
    /// Presence of an advanced filter on this visual.
    pub advanced: Option<bool>,
    /// Whether the Category role requests items without data.
    pub show_all_categories: Option<bool>,
    /// Whether the authored container contains a literal hex color.
    pub hex_colour: bool,
}

impl Page {
    /// The authored page identifier, if its definition supplied one.
    pub fn lint_name(&self) -> Option<&str> {
        (!self.metadata.unknown_name).then_some(self.name.as_str())
    }

    /// Actual folder containing page.json; Power BI normally names it after the page.
    pub fn source_folder(&self) -> &str {
        self.metadata
            .alternate_folder
            .as_deref()
            .unwrap_or_else(|| self.name.as_str())
    }

    /// The PBIR folder containing this visual, including nonstandard folder names.
    pub fn visual_source_folder<'a>(&'a self, visual: &'a NameKey) -> &'a str {
        self.metadata
            .visual_facts
            .get(visual)
            .and_then(|facts| facts.alternate_folder.as_deref())
            .unwrap_or_else(|| visual.as_str())
    }

    /// The authored role, including PBIR's default for an ordinary page.
    pub fn lint_role(&self) -> Option<PageBindingKind> {
        (!self.metadata.unknown_role).then(|| {
            self.metadata
                .top_level_role
                .or_else(|| self.binding.as_ref().map(|b| b.kind))
                .unwrap_or(PageBindingKind::Default)
        })
    }

    /// Whether this page is hidden when visibility can be determined.
    pub fn lint_hidden(&self) -> Option<bool> {
        (!self.metadata.unknown_visibility).then_some(self.is_hidden)
    }

    /// JSON pointer to the recognized special role in an enhanced report page.
    pub fn role_pointer(&self) -> Option<&'static str> {
        match self.lint_role()? {
            PageBindingKind::Default => None,
            _ if self.metadata.top_level_role.is_some() => Some("/type"),
            _ => Some("/pageBinding/type"),
        }
    }
}

/// The role a page plays in drillthrough and tooltips (PBIR `pageBinding.type`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PageBindingKind {
    /// An ordinary page. The default.
    #[default]
    Default,
    /// Reached via drillthrough; its parameters bind fields.
    Drillthrough,
    /// Rendered as a tooltip for other visuals.
    Tooltip,
}

/// A page's drillthrough/tooltip configuration (PBIR `pageBinding`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PageBinding {
    /// What kind of page binding this is.
    pub kind: PageBindingKind,
    /// Fields a drillthrough caller must supply, in source order.
    pub parameters: Vec<DrillthroughParameter>,
}

/// One drillthrough field (PBIR `pageBinding.parameters[]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrillthroughParameter {
    /// Parameter name as written, e.g. `Param_Filter5`.
    pub name: Option<NameKey>,
    /// The bound field (PBIR `fieldExpr`).
    pub target: FieldTarget,
}

/// One visual on a page.
///
/// Slicers are not a separate kind: a slicer is a visual with `visual_type`
/// `"slicer"`, and its field wells carry the binding. Saved slicer *selections*
/// are literal values, not references, and are not modeled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Visual {
    /// Visual object name — the PBIR folder name and bookmarks' key.
    pub name: NameKey,
    /// Visual type as written, e.g. `"donutChart"`, `"slicer"`, `"card"`.
    pub visual_type: String,
    /// The title the author typed, when it is a literal (PBIR
    /// `visualContainerObjects.title[].properties.text`). Display only: it
    /// tells a user which visual a finding means, since `name` is a generated
    /// ID nobody sees in Power BI Desktop. `None` for auto-generated titles.
    pub title: Option<String>,
    /// Native DAX evaluated over the visual matrix.
    pub calculations: VisualCalculations,
    /// Field wells (PBIR `query.queryState`): role → projections.
    pub wells: Vec<FieldWell>,
    /// Filters applied to this visual only.
    pub filters: Vec<Filter>,
    /// Sort-by fields (PBIR `sortDefinition`), in sort order.
    pub sorts: Vec<FieldTarget>,
    /// Fields driving conditional-formatting rules.
    pub conditional_formatting: Vec<FieldTarget>,
    /// Fields referenced by the visual's accessibility alt text
    /// (`visualContainerObjects.general.altText`): a screen reader reads it,
    /// so dropping the field breaks the visual.
    pub alt_text: Vec<FieldTarget>,
    /// Page used as this visual's tooltip, by page object name. A report-internal
    /// reference: it keeps the page reachable, not a model object.
    pub tooltip_page: Option<NameKey>,
}

/// The field namespace of a single visual, including hidden projections.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VisualCalculations {
    /// Author-facing calculation name and its DAX expression.
    pub expressions: Vec<(String, String)>,
    /// The role each projected name plays in the visual matrix.
    pub fields: std::collections::BTreeMap<NameKey, VisualFieldRole>,
    /// Every projection has a known visual name and the shape is static.
    pub complete: bool,
}

/// What the report establishes about a projected field in a visual calculation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VisualFieldRole {
    /// A grouping level on the rows or columns axis.
    Grouping,
    /// A projected value such as a measure.
    Value,
    /// The visual does not identify this role, or assigns it conflicting roles.
    Unknown,
}

/// One field well of a visual: everything projected into a single role.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FieldWell {
    /// Role name as written, e.g. `"Category"`, `"Y"`, `"Tooltips"`, `"Values"`.
    pub role: String,
    /// Projections in the well, in source order.
    pub projections: Vec<Projection>,
}

/// One field projected into a well.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Projection {
    /// The projected field.
    pub target: FieldTarget,
    /// Written display form as it appears in the file (PBIR `queryRef`), e.g.
    /// `Sales.Customers % of Total`. Diagnostics only — `target` is authoritative.
    pub query_ref: Option<String>,
    /// Whether the projection is active. Inactive projections still bind: they are
    /// one toggle away from live, and dropping them would under-count roots.
    pub active: bool,
}

/// A filter at report, page, visual, or bookmark level.
///
/// The filtered *values* (the condition tree's literals) are data, not references,
/// and are not modeled — only the fields a filter touches can keep objects alive.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Filter {
    /// Filter name within its scope, e.g. `Filter5`. Drillthrough parameters bind
    /// to filters by this name (PBIR `boundFilter`).
    pub name: Option<NameKey>,
    /// Author-facing name (PBIR `displayName`). Display only.
    pub display_name: Option<String>,
    /// Filter kind as written (PBIR `type`), e.g. `"Categorical"` or `"advanced"`.
    /// Display only — every filter binds through its fields regardless of kind.
    pub filter_type: Option<String>,
    /// The filtered field itself (PBIR `filterConfig.filters[].field`).
    pub target: Option<FieldTarget>,
    /// Further fields referenced by the filter's condition tree, with query aliases
    /// (`SourceRef.Source`) already resolved to entities by the parser.
    pub references: Vec<FieldTarget>,
}

/// A saved exploration state, restorable by a reader.
///
/// Report-level and live-section bindings are enumerated like any other:
/// applying a bookmark re-applies their saved filters and projections. Fields
/// in stale sections are retained only to explain unused findings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmark {
    /// Bookmark object name — the PBIR file name, and the provenance key.
    pub name: NameKey,
    /// Author-facing name.
    pub display_name: Option<String>,
    /// Filters saved at report level (`explorationState.filters`).
    pub filters: Vec<Filter>,
    /// Captured state, per page it spans (usually one).
    pub sections: Vec<BookmarkSection>,
    /// Sections saved for pages the report no longer defines. Their fields are
    /// retained for unused chains, but never enumerate as report bindings.
    pub stale_sections: Vec<BookmarkSection>,
}

impl Bookmark {
    /// Whether none of this bookmark's saved state can still be applied.
    /// A bookmark with no sections is page-independent, not stale.
    #[must_use]
    pub fn is_fully_stale(&self) -> bool {
        !self.stale_sections.is_empty() && self.sections.is_empty() && self.filters.is_empty()
    }

    /// References saved on deleted pages, for dead-chain explanations only.
    /// These must never be added to [`ReportModel::bindings`].
    #[must_use]
    pub fn stale_bindings(&self) -> Vec<BindingRef<'_>> {
        let mut out = Vec::new();
        extend_with_bookmark_sections(&mut out, &self.name, &self.stale_sections);
        out
    }
}

/// The slice of a bookmark's state belonging to one page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookmarkSection {
    /// The captured page, by object name.
    pub page: NameKey,
    /// Saved filters (`byName` and `byExpr`).
    pub filters: Vec<Filter>,
    /// Saved per-visual state, in source order.
    pub visuals: Vec<BookmarkVisual>,
}

/// A bookmark's saved state for one visual.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookmarkVisual {
    /// The visual, by object name.
    pub visual: NameKey,
    /// Fields active when the bookmark was captured, as wells by role.
    pub wells: Vec<FieldWell>,
    /// Filters saved for this visual (`visualContainers.<id>.filters`).
    pub filters: Vec<Filter>,
}

/// A DAX measure defined in the report (PBIR `reportExtensions.json`), not the
/// model.
///
/// A report measure bridges usage in both directions: its body references model
/// objects (so it is an expression source the graph must consume), and visuals
/// reference it by name (so it is a reachability root of its own). Name lookup
/// should try report measures before model measures — within its report, a report
/// measure shadows a model measure of the same name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportMeasure {
    /// Measure name, unique within its report.
    pub name: NameKey,
    /// The measure's DAX expression.
    pub expression: String,
    /// Dynamic format string (DAX).
    pub format_string: Option<String>,
}

/// A source literal or imported DAX query from a code-first consumer, with its location.
///
/// An app builds its DAX from pieces — `'${table}'[${column}]` over a config
/// object naming `'P&L Rows'` and `'Year'` — so no single literal need be a
/// query. Each literal is kept as text and resolved by the graph two ways: as
/// DAX (`'Sales'[Amount]`, `[Total Sales]` inside a query string) and, when
/// the literal is [`whole`](Self::whole), as a bare object name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CodeLiteral {
    /// A unique local metadata match without a confirmed connector.
    pub inferred: bool,
    /// An exposed table schema, including the fields available to a consumer.
    pub schema_table: bool,
    /// The query's connector or composition could not be established.
    pub uncertain: bool,
    /// Semantic-model connector that receives this DAX argument, when traced.
    pub connector: Option<String>,
    /// The source file, relative to the app folder, with `/` separators.
    pub file: String,
    /// 1-based line the literal starts on.
    pub line: usize,
    /// The literal's decoded text; for a template literal, one text run
    /// between `${…}` interpolations.
    pub text: String,
    /// The text is the entire literal — not a run of an interpolated
    /// template — so it can be a name on its own.
    pub whole: bool,
}

/// A report-scoped measure written inline into a binding (PBIR
/// `NativeMeasure`): a DAX expression the visual evaluates in place of a model
/// field. It has no name in the model or the report's extensions — the
/// `ProposedName` is the column header the author typed — so it is a binding,
/// not an artifact: the model objects its DAX names are the reachability
/// roots, and a name among them the model lacks breaks the visual.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NativeMeasure {
    /// The expression language as written (`Language`); only DAX is parsed,
    /// so ingestion only produces this for `dax`.
    pub language: String,
    /// The DAX expression as written (`Expression`).
    pub expression: String,
    /// The engine's result data type code (`DataType`), carried as written.
    pub data_type: Option<i64>,
    /// The display name the author proposed (`ProposedName`).
    pub proposed_name: Option<String>,
}

/// One query a consumer sends the model, by the connection that sends it
/// (an Excel workbook connection whose command is DAX or MDX).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ReportQuery {
    /// A complete DAX statement whose output schema is known from the
    /// projection. Other consumers can also read implicit table columns.
    pub explicit_projection: bool,
    /// Paginated dataset issuing this query, if present.
    pub dataset: Option<String>,
    /// The connection's name as the consumer shows it.
    pub connection: String,
    /// The query text as written.
    pub text: String,
}

/// A model-object reference as written in a report binding, before resolution.
///
/// PBIR bindings are structured JSON entity trees (`Column`, `Measure`,
/// `HierarchyLevel`, `Aggregation`); legacy Layout binds written names. Both
/// normalize here, so downstream code never branches on source format.
///
/// The column/measure discrimination is kept rather than collapsed into
/// [`FieldRef`], because the binding states it outright and resolution would
/// otherwise be guessing.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FieldTarget {
    /// Implicit reference to the model-designated polling measure.
    ChangeDetectionMeasure,
    /// A column, by its table (`SourceRef.Entity`) and name (`Property`).
    Column {
        /// Owning table as written.
        table: NameKey,
        /// Column name as written.
        column: NameKey,
    },
    /// A measure, by name. Measures are model-global; the entity PBIR writes
    /// alongside them is the home table as displayed, carried for provenance only.
    Measure {
        /// Home table as written, if any.
        home_table: Option<NameKey>,
        /// Measure name as written.
        measure: NameKey,
    },
    /// A hierarchy level: the level a visual drills to, which keeps the whole
    /// hierarchy (and its level columns) alive.
    HierarchyLevel {
        /// Owning table as written. For a hierarchy reached over a column
        /// variation this is the *varied* (base) table; the hierarchy itself
        /// lives on the variation's target table.
        table: NameKey,
        /// Hierarchy name as written.
        hierarchy: NameKey,
        /// Level name as written.
        level: NameKey,
        /// The varied column (PBIR `PropertyVariationSource.Property`), when
        /// the hierarchy is reached over a column variation — the key that
        /// joins this binding to the model-side
        /// [`crate::model::Column::variations`] declaration.
        via_column: Option<NameKey>,
        /// The variation's name (PBIR `PropertyVariationSource.Name`), which
        /// picks between a column's variations when there are several.
        via_variation: Option<NameKey>,
    },
    /// An aggregation over an inner reference, e.g. Sum of `'Sales'[Units]`.
    /// The inner target is what stays alive; the function is diagnostics.
    Aggregation {
        /// Aggregation function as written, e.g. `"Sum"`.
        function: Option<String>,
        /// The aggregated field.
        inner: Box<FieldTarget>,
    },
    /// A written name the parser could not structure — legacy Layout strings,
    /// unresolved query aliases. Kept anyway: a binding we cannot read is still a
    /// binding, and dropping it would under-count roots.
    Written(FieldRef),
    /// An MDX unique name as an OLAP client wrote it — an Excel PivotTable
    /// field, slicer, or timeline, or a name scanned out of a CUBE formula or
    /// a pivot's calculated member. `[Measures].[Total Sales]` names a
    /// measure; any other dimension is a table, whose next segment is a
    /// column (its attribute hierarchy) or a user hierarchy, and whose third
    /// segment is a level. Member keys (`&[West]`) are values and are dropped
    /// by the parser. MDX does not say which kind of hierarchy a name is, so
    /// the graph decides against the model.
    Mdx {
        /// The dimension: `Measures`, or a table.
        dimension: NameKey,
        /// The measure, or the table's column or user hierarchy.
        hierarchy: Option<NameKey>,
        /// A user hierarchy's level — or, in scanned MDX, a member name.
        level: Option<NameKey>,
        /// The name is a whole unique name the client stored for a field (a
        /// pivot field, a slicer level). A name scanned out of MDX text may
        /// continue with a member (`[Product].[Category].[Bikes]`, or the
        /// `[Customer].[Bikes]` shorthand), so a segment there that the
        /// model lacks is never claimed broken.
        exact: bool,
    },
    /// An inline report-scoped DAX measure (PBIR `NativeMeasure`). Boxed: the
    /// expression text would otherwise widen every target.
    NativeMeasure(Box<NativeMeasure>),
}

impl fmt::Display for FieldTarget {
    /// Human-readable form for diagnostics, quoting names the way [`FieldRef`]
    /// does. The hierarchy-level and aggregation forms are illustrative, not valid
    /// DAX — level references have no DAX syntax.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FieldTarget::ChangeDetectionMeasure => f.write_str("change detection measure"),
            FieldTarget::Column { table, column } => {
                write!(f, "{}[{}]", Quoted(table.as_str()), column.as_str())
            }
            FieldTarget::Measure {
                home_table,
                measure,
            } => match home_table {
                Some(table) => write!(f, "{}[{}]", Quoted(table.as_str()), measure.as_str()),
                None => write!(f, "[{}]", measure.as_str()),
            },
            FieldTarget::HierarchyLevel {
                table,
                hierarchy,
                level,
                ..
            } => write!(
                f,
                "hierarchy {}[{}] level {}",
                Quoted(table.as_str()),
                hierarchy.as_str(),
                Quoted(level.as_str())
            ),
            FieldTarget::Aggregation { function, inner } => match function {
                Some(function) => write!(f, "{function}({inner})"),
                None => write!(f, "Aggregation({inner})"),
            },
            FieldTarget::Written(reference) => write!(f, "{reference}"),
            FieldTarget::Mdx {
                dimension,
                hierarchy,
                level,
                ..
            } => {
                let bracket = |name: &NameKey| format!("[{}]", name.as_str().replace(']', "]]"));
                f.write_str(&bracket(dimension))?;
                for segment in [hierarchy, level].into_iter().flatten() {
                    write!(f, ".{}", bracket(segment))?;
                }
                Ok(())
            }
            // The expression itself is report content, possibly long; the
            // author's proposed name is what a reader recognizes.
            FieldTarget::NativeMeasure(native) => match &native.proposed_name {
                Some(name) => write!(f, "native measure [{}]", name.replace(']', "]]")),
                None => f.write_str("native measure"),
            },
        }
    }
}

/// What kind of report-side usage a binding represents.
///
/// The kind powers "used by" explanations (`'Sales'[Amount]` ← filter on
/// *Overview* ← page 2) and groups bindings for reporting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BindingKind<'a> {
    /// A field projected into a visual's field well, with the well's role.
    FieldWell {
        /// Role name as written, e.g. `"Category"`, `"Y"`, `"Tooltips"`.
        role: &'a str,
    },
    /// A filter at report, page, visual, or bookmark level.
    Filter,
    /// A visual's sort-by field.
    Sort,
    /// An automatic page refresh driven by the model-designated polling measure.
    PageRefreshChangeDetection,
    /// A drillthrough parameter's bound field.
    Drillthrough,
    /// A field driving a conditional-formatting rule.
    ConditionalFormatting,
    /// A visual's accessibility alt text (`general.altText`).
    AltText,
}

/// Borrowed view of one report binding, with its provenance.
///
/// The page/visual/bookmark fields answer *where* the binding lives — the `None`s
/// narrow it: a report-level filter has neither page nor visual, a page filter has
/// no visual. Which *report* a binding came from is answered by the
/// [`ReportModel`] it was enumerated from, so the report name is not repeated here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BindingRef<'a> {
    /// Page the binding lives on; `None` for report-level bindings.
    pub page: Option<&'a NameKey>,
    /// Visual the binding lives in; `None` outside a visual.
    pub visual: Option<&'a NameKey>,
    /// Bookmark whose saved state carries the binding; `None` for live bindings.
    pub bookmark: Option<&'a NameKey>,
    /// Whether the binding lives in the phone layout (`definition.mobile/`)
    /// rather than the desktop tree. Pure provenance — both layouts bind
    /// identically — but it tells a user auditing a survivor which surface to
    /// look at (issue #49).
    pub mobile: bool,
    /// What kind of binding this is.
    pub kind: BindingKind<'a>,
    /// The model object referenced, as written.
    pub target: &'a FieldTarget,
}

impl ReportModel {
    /// Count of desktop pages when the entire page collection could be read.
    pub fn desktop_page_count(&self) -> Option<u64> {
        (!self.incomplete_pages).then_some(self.pages.len() as u64)
    }

    /// Every model-object reference the report makes, with its provenance — the
    /// reachability roots the graph's BFS starts from.
    ///
    /// Order follows report order (report filters, then per page: drillthrough
    /// parameters, page filters, and each visual's wells, filters, sorts, and
    /// conditional formatting; then per bookmark: report-level filters, and per
    /// section: section filters and each visual's wells and filters), so the
    /// result is deterministic for a given report and diffable across runs.
    /// Mobile-layout pages ([`ReportModel::mobile_pages`]) enumerate after the
    /// desktop pages, same shape, tagged [`BindingRef::mobile`].
    ///
    /// Everything borrows from the report, so this allocates only the returned
    /// `Vec`.
    ///
    /// # Examples
    ///
    /// ```
    /// use ripbi_core::report::{BindingKind, FieldTarget, Filter, ReportModel};
    /// use ripbi_core::NameKey;
    ///
    /// let report = ReportModel {
    ///     filters: vec![Filter {
    ///         target: Some(FieldTarget::Column {
    ///             table: NameKey::new("Product"),
    ///             column: NameKey::new("Category"),
    ///         }),
    ///         ..Default::default()
    ///     }],
    ///     ..Default::default()
    /// };
    ///
    /// let bindings = report.bindings();
    /// assert_eq!(bindings.len(), 1);
    /// assert_eq!(bindings[0].kind, BindingKind::Filter);
    /// // A report-level filter belongs to no page and no visual.
    /// assert_eq!(bindings[0].page, None);
    /// assert_eq!(bindings[0].visual, None);
    /// ```
    #[must_use]
    pub fn bindings(&self) -> Vec<BindingRef<'_>> {
        let mut out = Vec::new();

        for filter in &self.filters {
            extend_with_filter(&mut out, None, None, None, false, filter);
        }

        for page in &self.pages {
            extend_with_page(&mut out, page, false);
        }

        for page in &self.mobile_pages {
            extend_with_page(&mut out, page, true);
        }

        for bookmark in &self.bookmarks {
            let bookmark_id = Some(&bookmark.name);

            for filter in &bookmark.filters {
                extend_with_filter(&mut out, None, None, bookmark_id, false, filter);
            }

            extend_with_bookmark_sections(&mut out, &bookmark.name, &bookmark.sections);
        }

        out
    }

    /// Every DAX expression defined report-side — report-level measures — on top of
    /// [`TabularDatabase::dax_expressions`](crate::TabularDatabase::dax_expressions),
    /// which covers the model side.
    ///
    /// A report measure has no home table, so `home_table` is always `None`:
    /// unqualified `[Name]` references in its body can only be measures — of the
    /// report first, then the model.
    ///
    /// Owners borrow their names, so this allocates only the returned `Vec`.
    #[must_use]
    pub fn dax_expressions(&self) -> Vec<DaxExpressionRef<'_>> {
        let mut out = Vec::new();

        for measure in &self.measures {
            let owner = ExpressionOwner::ReportMeasure {
                measure: measure.name.as_str(),
            };
            out.push(DaxExpressionRef {
                owner,
                kind: DaxExpressionKind::ReportMeasure,
                home_table: None,
                text: &measure.expression,
            });
            if let Some(text) = &measure.format_string {
                out.push(DaxExpressionRef {
                    owner,
                    kind: DaxExpressionKind::ReportMeasureFormatString,
                    home_table: None,
                    text,
                });
            }
        }

        out
    }
}

/// Enumerates saved fields from the chosen sections. The caller determines
/// whether they are live roots or references on a stale bookmark.
fn extend_with_bookmark_sections<'a>(
    out: &mut Vec<BindingRef<'a>>,
    bookmark: &'a NameKey,
    sections: &'a [BookmarkSection],
) {
    let bookmark_id = Some(bookmark);
    for section in sections {
        let page_id = Some(&section.page);
        for filter in &section.filters {
            extend_with_filter(out, page_id, None, bookmark_id, false, filter);
        }
        for visual in &section.visuals {
            let visual_id = Some(&visual.visual);
            extend_with_wells(out, page_id, visual_id, bookmark_id, false, &visual.wells);
            for filter in &visual.filters {
                extend_with_filter(out, page_id, visual_id, bookmark_id, false, filter);
            }
        }
    }
}

/// Appends the bindings of one page — drillthrough parameters, page filters,
/// and each visual's wells, filters, sorts, conditional formatting, and alt
/// text — in report order. `mobile` tags every binding with the layout it came
/// from; the two layouts parse to the same shapes and bind identically.
fn extend_with_page<'a>(out: &mut Vec<BindingRef<'a>>, page: &'a Page, mobile: bool) {
    let page_id = Some(&page.name);
    if page.metadata.change_detection {
        out.push(BindingRef {
            page: page_id,
            visual: None,
            bookmark: None,
            mobile,
            kind: BindingKind::PageRefreshChangeDetection,
            target: &FieldTarget::ChangeDetectionMeasure,
        });
    }

    if let Some(binding) = &page.binding {
        for parameter in &binding.parameters {
            out.push(BindingRef {
                page: page_id,
                visual: None,
                bookmark: None,
                mobile,
                kind: BindingKind::Drillthrough,
                target: &parameter.target,
            });
        }
    }

    for filter in &page.filters {
        extend_with_filter(out, page_id, None, None, mobile, filter);
    }

    for visual in &page.visuals {
        let visual_id = Some(&visual.name);
        extend_with_wells(out, page_id, visual_id, None, mobile, &visual.wells);

        for filter in &visual.filters {
            extend_with_filter(out, page_id, visual_id, None, mobile, filter);
        }

        for target in &visual.sorts {
            out.push(BindingRef {
                page: page_id,
                visual: visual_id,
                bookmark: None,
                mobile,
                kind: BindingKind::Sort,
                target,
            });
        }

        for target in &visual.conditional_formatting {
            out.push(BindingRef {
                page: page_id,
                visual: visual_id,
                bookmark: None,
                mobile,
                kind: BindingKind::ConditionalFormatting,
                target,
            });
        }

        for target in &visual.alt_text {
            out.push(BindingRef {
                page: page_id,
                visual: visual_id,
                bookmark: None,
                mobile,
                kind: BindingKind::AltText,
                target,
            });
        }
    }
}

/// Appends one [`BindingRef`] per field a filter carries, all tagged
/// [`BindingKind::Filter`]: the declared `target` first, then the condition tree's
/// `references`, preserving file order for stable diffs.
fn extend_with_filter<'a>(
    out: &mut Vec<BindingRef<'a>>,
    page: Option<&'a NameKey>,
    visual: Option<&'a NameKey>,
    bookmark: Option<&'a NameKey>,
    mobile: bool,
    filter: &'a Filter,
) {
    for target in filter.target.iter().chain(&filter.references) {
        out.push(BindingRef {
            page,
            visual,
            bookmark,
            mobile,
            kind: BindingKind::Filter,
            target,
        });
    }
}

/// Appends one [`BindingRef`] per projection in the wells, tagged with its well's
/// role. Inactive projections bind too: they are one toggle away from live.
fn extend_with_wells<'a>(
    out: &mut Vec<BindingRef<'a>>,
    page: Option<&'a NameKey>,
    visual: Option<&'a NameKey>,
    bookmark: Option<&'a NameKey>,
    mobile: bool,
    wells: &'a [FieldWell],
) {
    for well in wells {
        for projection in &well.projections {
            out.push(BindingRef {
                page,
                visual,
                bookmark,
                mobile,
                kind: BindingKind::FieldWell {
                    role: well.role.as_str(),
                },
                target: &projection.target,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    fn column_target(table: &str, column: &str) -> FieldTarget {
        FieldTarget::Column {
            table: NameKey::new(table),
            column: NameKey::new(column),
        }
    }

    fn measure_target(home_table: Option<&str>, measure: &str) -> FieldTarget {
        FieldTarget::Measure {
            home_table: home_table.map(NameKey::new),
            measure: NameKey::new(measure),
        }
    }

    fn filter_on(target: FieldTarget) -> Filter {
        Filter {
            target: Some(target),
            ..Default::default()
        }
    }

    fn page(name: &str) -> Page {
        Page {
            metadata: Default::default(),
            name: NameKey::new(name),
            display_name: None,
            is_hidden: false,
            filters: Vec::new(),
            binding: None,
            visuals: Vec::new(),
        }
    }

    fn visual(name: &str, visual_type: &str) -> Visual {
        Visual {
            calculations: Default::default(),
            name: NameKey::new(name),
            visual_type: visual_type.to_string(),
            title: None,
            wells: Vec::new(),
            filters: Vec::new(),
            sorts: Vec::new(),
            conditional_formatting: Vec::new(),
            alt_text: Vec::new(),
            tooltip_page: None,
        }
    }

    fn well(role: &str, targets: &[FieldTarget]) -> FieldWell {
        FieldWell {
            role: role.to_string(),
            projections: targets
                .iter()
                .cloned()
                .map(|target| Projection {
                    target,
                    query_ref: None,
                    active: true,
                })
                .collect(),
        }
    }

    mod field_target {
        use super::*;

        #[rstest]
        #[case::column(column_target("Product", "Category"), "'Product'[Category]")]
        #[case::measure_with_home_table(measure_target(Some("Sales"), "Cost"), "'Sales'[Cost]")]
        #[case::measure_without_home_table(measure_target(None, "Cost"), "[Cost]")]
        #[case::hierarchy_level(
            FieldTarget::HierarchyLevel {
                table: NameKey::new("Accounts"),
                hierarchy: NameKey::new("Street Hierarchy"),
                level: NameKey::new("State or Province"),
                via_column: None,
                via_variation: None,
            },
            "hierarchy 'Accounts'[Street Hierarchy] level 'State or Province'"
        )]
        #[case::aggregation(
            FieldTarget::Aggregation {
                function: Some("Sum".to_string()),
                inner: Box::new(column_target("Sales", "Units")),
            },
            "Sum('Sales'[Units])"
        )]
        #[case::aggregation_without_function(
            FieldTarget::Aggregation {
                function: None,
                inner: Box::new(column_target("Sales", "Units")),
            },
            "Aggregation('Sales'[Units])"
        )]
        #[case::written(
            FieldTarget::Written(FieldRef {
                table: Some(NameKey::new("Sales")),
                name: NameKey::new("Amount"),
            }),
            "'Sales'[Amount]"
        )]
        fn displays_for_diagnostics(#[case] target: FieldTarget, #[case] expected: &str) {
            assert_eq!(target.to_string(), expected);
        }

        #[test]
        fn compares_equal_ignoring_case() {
            assert_eq!(
                column_target("Product", "Category"),
                column_target("PRODUCT", "CATEGORY")
            );
            assert_eq!(
                measure_target(Some("Sales"), "Cost"),
                measure_target(Some("sales"), "COST")
            );
        }

        /// The binding states column-or-measure outright; losing it would make
        /// resolution guess where it currently knows.
        #[test]
        fn distinguishes_a_column_from_a_measure_with_the_same_names() {
            assert_ne!(
                column_target("Sales", "Cost"),
                measure_target(Some("Sales"), "Cost")
            );
        }
    }

    mod bindings {
        use super::*;

        /// The common report identity; each test adds the binding site it checks.
        fn sample() -> ReportModel {
            ReportModel {
                name: Some("Sales overview".to_string()),
                dataset: DatasetReference::ByPath {
                    path: "../Sales.SemanticModel".to_string(),
                },
                ..Default::default()
            }
        }

        fn sample_with_page(page: Page) -> ReportModel {
            ReportModel {
                pages: vec![page],
                ..sample()
            }
        }

        fn sample_with_mobile_page(page: Page) -> ReportModel {
            ReportModel {
                mobile_pages: vec![page],
                ..sample()
            }
        }

        /// One binding's full provenance: page, visual, bookmark, layout,
        /// kind, and the target as `Display` — what resolution consumes.
        type Provenance<'a> = (
            Option<&'a str>,
            Option<&'a str>,
            Option<&'a str>,
            bool,
            BindingKind<'a>,
            String,
        );

        /// `Provenance` per binding, in enumeration order — the full
        /// specification `bindings()` must satisfy.
        fn provenance(report: &ReportModel) -> Vec<Provenance<'_>> {
            report
                .bindings()
                .into_iter()
                .map(|binding| {
                    (
                        binding.page.map(NameKey::as_str),
                        binding.visual.map(NameKey::as_str),
                        binding.bookmark.map(NameKey::as_str),
                        binding.mobile,
                        binding.kind,
                        binding.target.to_string(),
                    )
                })
                .collect()
        }

        #[test]
        fn a_report_filter_has_no_page_visual_or_bookmark() {
            let report = ReportModel {
                filters: vec![filter_on(column_target("Product", "Category"))],
                ..sample()
            };
            let bindings = report.bindings();

            assert_eq!(bindings.len(), 1);
            assert_eq!(bindings[0].page, None);
            assert_eq!(bindings[0].visual, None);
            assert_eq!(bindings[0].bookmark, None);
            assert_eq!(bindings[0].kind, BindingKind::Filter);
        }

        #[test]
        fn a_drillthrough_parameter_is_tagged_on_its_page() {
            let report = sample_with_page(Page {
                binding: Some(PageBinding {
                    kind: PageBindingKind::Drillthrough,
                    parameters: vec![DrillthroughParameter {
                        name: Some(NameKey::new("Param_Filter5")),
                        target: column_target("Industries", "Industry"),
                    }],
                }),
                ..page("ReportSection1")
            });

            let bindings = report.bindings();
            assert_eq!(bindings.len(), 1);
            assert_eq!(bindings[0].page.unwrap().as_str(), "ReportSection1");
            assert_eq!(bindings[0].visual, None);
            assert_eq!(bindings[0].kind, BindingKind::Drillthrough);
        }

        #[test]
        fn a_page_filter_carries_its_page_but_no_visual() {
            let report = sample_with_page(Page {
                filters: vec![filter_on(column_target("Owners", "Sales owner"))],
                ..page("ReportSection1")
            });

            let bindings = report.bindings();
            assert_eq!(bindings.len(), 1);
            assert_eq!(bindings[0].page.unwrap().as_str(), "ReportSection1");
            assert_eq!(bindings[0].visual, None);
            assert_eq!(bindings[0].kind, BindingKind::Filter);
        }

        #[test]
        fn a_visual_well_carries_role_page_and_visual() {
            let report = sample_with_page(Page {
                visuals: vec![Visual {
                    wells: vec![well("Category", &[column_target("Product", "Category")])],
                    ..visual("visual1", "donutChart")
                }],
                ..page("ReportSection1")
            });

            let bindings = report.bindings();
            assert_eq!(bindings.len(), 1);
            assert_eq!(bindings[0].page.unwrap().as_str(), "ReportSection1");
            assert_eq!(bindings[0].visual.unwrap().as_str(), "visual1");
            assert_eq!(bindings[0].bookmark, None);
            assert_eq!(
                bindings[0].kind,
                BindingKind::FieldWell { role: "Category" }
            );
        }

        #[test]
        fn sorts_and_conditional_formatting_are_tagged_as_such() {
            let report = sample_with_page(Page {
                visuals: vec![Visual {
                    sorts: vec![column_target("Product", "Category")],
                    conditional_formatting: vec![measure_target(Some("Sales"), "Margin")],
                    ..visual("visual1", "tableEx")
                }],
                ..page("ReportSection1")
            });

            let bindings = report.bindings();
            assert_eq!(
                bindings.iter().map(|b| b.kind).collect::<Vec<_>>(),
                vec![BindingKind::Sort, BindingKind::ConditionalFormatting]
            );
            // Both bindings belong to their visual, at page level.
            for binding in &bindings {
                assert_eq!(binding.page.unwrap().as_str(), "ReportSection1");
                assert_eq!(binding.visual.unwrap().as_str(), "visual1");
            }
        }

        #[test]
        fn a_bookmark_filter_carries_bookmark_and_page() {
            let report = ReportModel {
                bookmarks: vec![Bookmark {
                    name: NameKey::new("Bookmark1"),
                    display_name: Some("FY24".to_string()),
                    filters: Vec::new(),
                    sections: vec![BookmarkSection {
                        page: NameKey::new("ReportSection1"),
                        filters: vec![filter_on(column_target("Products", "Product category"))],
                        visuals: Vec::new(),
                    }],
                    stale_sections: Vec::new(),
                }],
                ..sample()
            };

            let bindings = report.bindings();
            assert_eq!(bindings.len(), 1);
            assert_eq!(bindings[0].page.unwrap().as_str(), "ReportSection1");
            assert_eq!(bindings[0].visual, None);
            assert_eq!(bindings[0].bookmark.unwrap().as_str(), "Bookmark1");
            assert_eq!(bindings[0].kind, BindingKind::Filter);
        }

        #[test]
        fn bookmark_wells_carry_bookmark_page_and_visual() {
            let report = ReportModel {
                bookmarks: vec![Bookmark {
                    name: NameKey::new("Bookmark1"),
                    display_name: None,
                    filters: Vec::new(),
                    sections: vec![BookmarkSection {
                        page: NameKey::new("ReportSection1"),
                        filters: Vec::new(),
                        visuals: vec![BookmarkVisual {
                            visual: NameKey::new("visual1"),
                            wells: vec![well("Rows", &[column_target("Product", "Subcategory")])],
                            filters: Vec::new(),
                        }],
                    }],
                    stale_sections: Vec::new(),
                }],
                ..sample()
            };

            let bindings = report.bindings();
            assert_eq!(bindings.len(), 1);
            assert_eq!(bindings[0].page.unwrap().as_str(), "ReportSection1");
            assert_eq!(bindings[0].visual.unwrap().as_str(), "visual1");
            assert_eq!(bindings[0].bookmark.unwrap().as_str(), "Bookmark1");
            assert_eq!(bindings[0].kind, BindingKind::FieldWell { role: "Rows" });
        }

        /// Enumeration walks report order — report filters, page (parameters,
        /// filters, visuals: wells, filters, sorts, conditional formatting),
        /// mobile-layout pages, then bookmarks — so runs are diffable. Every
        /// binding's full provenance is pinned, not just its kind: a slipped
        /// page, visual, bookmark, or layout flag on any site must fail here.
        #[test]
        fn order_follows_report_structure() {
            let report = ReportModel {
                filters: vec![filter_on(column_target("Product", "Category"))],
                pages: vec![
                    Page {
                        binding: Some(PageBinding {
                            kind: PageBindingKind::Drillthrough,
                            parameters: vec![DrillthroughParameter {
                                name: None,
                                target: column_target("Industries", "Industry"),
                            }],
                        }),
                        filters: vec![filter_on(column_target("Owners", "Sales owner"))],
                        visuals: vec![Visual {
                            wells: vec![well("Category", &[column_target("Product", "Category")])],
                            filters: vec![filter_on(column_target("Region", "Country"))],
                            sorts: vec![measure_target(Some("Sales"), "Sales")],
                            conditional_formatting: vec![measure_target(Some("Sales"), "Margin")],
                            ..visual("visual1", "donutChart")
                        }],
                        ..page("ReportSection1")
                    },
                    Page {
                        visuals: vec![Visual {
                            wells: vec![well(
                                "Tooltips",
                                &[measure_target(Some("Sales"), "Customers %")],
                            )],
                            ..visual("visual2", "slicer")
                        }],
                        ..page("ReportSection2")
                    },
                ],
                // The phone layout mirrors page 1; its bindings enumerate after
                // every desktop page.
                mobile_pages: vec![Page {
                    visuals: vec![Visual {
                        wells: vec![well("Values", &[measure_target(Some("Sales"), "Total")])],
                        ..visual("visual1", "card")
                    }],
                    ..page("ReportSection1")
                }],
                bookmarks: vec![Bookmark {
                    name: NameKey::new("Bookmark1"),
                    display_name: None,
                    filters: vec![filter_on(measure_target(None, "Total Units"))],
                    sections: vec![BookmarkSection {
                        page: NameKey::new("ReportSection1"),
                        filters: vec![filter_on(column_target("Products", "Product category"))],
                        visuals: vec![BookmarkVisual {
                            visual: NameKey::new("visual1"),
                            wells: vec![well("Rows", &[column_target("Product", "Subcategory")])],
                            filters: vec![filter_on(column_target("Product", "Color"))],
                        }],
                    }],
                    stale_sections: Vec::new(),
                }],
                measures: Vec::new(),
                ..sample()
            };

            assert_eq!(
                provenance(&report),
                vec![
                    // Report filter.
                    (
                        None,
                        None,
                        None,
                        false,
                        BindingKind::Filter,
                        "'Product'[Category]".to_string(),
                    ),
                    // Page 1 drillthrough parameter.
                    (
                        Some("ReportSection1"),
                        None,
                        None,
                        false,
                        BindingKind::Drillthrough,
                        "'Industries'[Industry]".to_string(),
                    ),
                    // Page 1 filter.
                    (
                        Some("ReportSection1"),
                        None,
                        None,
                        false,
                        BindingKind::Filter,
                        "'Owners'[Sales owner]".to_string(),
                    ),
                    // Visual 1 well.
                    (
                        Some("ReportSection1"),
                        Some("visual1"),
                        None,
                        false,
                        BindingKind::FieldWell { role: "Category" },
                        "'Product'[Category]".to_string(),
                    ),
                    // Visual 1 filter.
                    (
                        Some("ReportSection1"),
                        Some("visual1"),
                        None,
                        false,
                        BindingKind::Filter,
                        "'Region'[Country]".to_string(),
                    ),
                    // Visual 1 sort.
                    (
                        Some("ReportSection1"),
                        Some("visual1"),
                        None,
                        false,
                        BindingKind::Sort,
                        "'Sales'[Sales]".to_string(),
                    ),
                    // Visual 1 conditional formatting.
                    (
                        Some("ReportSection1"),
                        Some("visual1"),
                        None,
                        false,
                        BindingKind::ConditionalFormatting,
                        "'Sales'[Margin]".to_string(),
                    ),
                    // Visual 2 well.
                    (
                        Some("ReportSection2"),
                        Some("visual2"),
                        None,
                        false,
                        BindingKind::FieldWell { role: "Tooltips" },
                        "'Sales'[Customers %]".to_string(),
                    ),
                    // Mobile-layout page (mirror of page 1) well.
                    (
                        Some("ReportSection1"),
                        Some("visual1"),
                        None,
                        true,
                        BindingKind::FieldWell { role: "Values" },
                        "'Sales'[Total]".to_string(),
                    ),
                    // Bookmark report-level filter: no page, no visual.
                    (
                        None,
                        None,
                        Some("Bookmark1"),
                        false,
                        BindingKind::Filter,
                        "[Total Units]".to_string(),
                    ),
                    // Bookmark section filter.
                    (
                        Some("ReportSection1"),
                        None,
                        Some("Bookmark1"),
                        false,
                        BindingKind::Filter,
                        "'Products'[Product category]".to_string(),
                    ),
                    // Bookmark well.
                    (
                        Some("ReportSection1"),
                        Some("visual1"),
                        Some("Bookmark1"),
                        false,
                        BindingKind::FieldWell { role: "Rows" },
                        "'Product'[Subcategory]".to_string(),
                    ),
                    // Bookmark visual filter.
                    (
                        Some("ReportSection1"),
                        Some("visual1"),
                        Some("Bookmark1"),
                        false,
                        BindingKind::Filter,
                        "'Product'[Color]".to_string(),
                    ),
                ]
            );
        }

        /// The declared target comes first, then the condition tree's references,
        /// in file order.
        #[test]
        fn a_filter_yields_target_then_references_in_order() {
            let report = sample_with_page(Page {
                visuals: vec![Visual {
                    filters: vec![Filter {
                        name: Some(NameKey::new("Filter5")),
                        target: Some(column_target("Product", "Category")),
                        references: vec![
                            column_target("Product", "Subcategory"),
                            measure_target(None, "Units"),
                        ],
                        ..Default::default()
                    }],
                    ..visual("visual1", "donutChart")
                }],
                ..page("ReportSection1")
            });

            let targets: Vec<&FieldTarget> =
                report.bindings().into_iter().map(|b| b.target).collect();
            assert_eq!(
                targets,
                vec![
                    &column_target("Product", "Category"),
                    &column_target("Product", "Subcategory"),
                    &measure_target(None, "Units"),
                ]
            );
        }

        /// A filter the parser could not give a structured target still binds:
        /// its references are roots even when `target` is `None`.
        #[test]
        fn a_filter_without_a_target_still_binds_its_references() {
            let report = sample_with_page(Page {
                visuals: vec![Visual {
                    filters: vec![Filter {
                        name: Some(NameKey::new("Filter5")),
                        target: None,
                        references: vec![
                            column_target("Product", "Subcategory"),
                            measure_target(None, "Units"),
                        ],
                        ..Default::default()
                    }],
                    ..visual("visual1", "donutChart")
                }],
                ..page("ReportSection1")
            });

            let targets: Vec<&FieldTarget> =
                report.bindings().into_iter().map(|b| b.target).collect();
            assert_eq!(
                targets,
                vec![
                    &column_target("Product", "Subcategory"),
                    &measure_target(None, "Units"),
                ]
            );
        }

        /// An inactive projection is one toggle away from live; dropping it would
        /// under-count roots and report live code as unused.
        #[test]
        fn an_inactive_projection_still_binds() {
            let report = sample_with_page(Page {
                visuals: vec![Visual {
                    wells: vec![FieldWell {
                        role: "Y".to_string(),
                        projections: vec![Projection {
                            target: column_target("Sales", "Units"),
                            query_ref: None,
                            active: false,
                        }],
                    }],
                    ..visual("visual1", "lineChart")
                }],
                ..page("ReportSection1")
            });

            assert_eq!(report.bindings().len(), 1);
        }

        /// Hidden is not dead: a hidden page's visuals render on demand, so their
        /// wells bind like any other page's. Skipping hidden pages would
        /// under-count roots and report live code as unused.
        #[test]
        fn a_hidden_pages_visuals_still_bind() {
            let report = sample_with_page(Page {
                is_hidden: true,
                visuals: vec![Visual {
                    wells: vec![well("Values", &[column_target("Sales", "Units")])],
                    ..visual("visual1", "card")
                }],
                ..page("ReportSection1")
            });

            let bindings = report.bindings();
            assert_eq!(bindings.len(), 1);
            assert_eq!(bindings[0].page.unwrap().as_str(), "ReportSection1");
            assert_eq!(bindings[0].kind, BindingKind::FieldWell { role: "Values" });
        }

        /// The phone layout binds exactly like the desktop tree — same shapes,
        /// same liveness — with only the provenance flag differing (issue #49).
        #[test]
        fn a_mobile_page_visual_binds_and_is_tagged_mobile() {
            let report = sample_with_mobile_page(Page {
                visuals: vec![Visual {
                    wells: vec![well("Values", &[column_target("Sales", "Units")])],
                    ..visual("visual1", "card")
                }],
                ..page("ReportSection1")
            });

            let bindings = report.bindings();
            assert_eq!(bindings.len(), 1);
            assert_eq!(bindings[0].page.unwrap().as_str(), "ReportSection1");
            assert_eq!(bindings[0].visual.unwrap().as_str(), "visual1");
            assert_eq!(bindings[0].bookmark, None);
            assert!(bindings[0].mobile);
            assert_eq!(bindings[0].kind, BindingKind::FieldWell { role: "Values" });
        }

        /// Visibility is display-only in both layouts: a hidden phone page still
        /// renders on demand, so skipping it would under-count roots.
        #[test]
        fn a_hidden_mobile_pages_visuals_still_bind() {
            let report = sample_with_mobile_page(Page {
                is_hidden: true,
                visuals: vec![Visual {
                    wells: vec![well("Values", &[column_target("Sales", "Units")])],
                    ..visual("visual1", "card")
                }],
                ..page("ReportSection1")
            });

            let bindings = report.bindings();
            assert_eq!(bindings.len(), 1);
            assert!(bindings[0].mobile);
        }

        /// A mobile page's non-well sites (filters, sorts) carry the flag too.
        #[test]
        fn a_mobile_page_filter_is_tagged_mobile() {
            let report = sample_with_mobile_page(Page {
                filters: vec![filter_on(column_target("Sales", "Units"))],
                ..page("ReportSection1")
            });

            let bindings = report.bindings();
            assert_eq!(bindings.len(), 1);
            assert!(bindings[0].mobile);
            assert_eq!(bindings[0].kind, BindingKind::Filter);
        }
    }

    /// The same field, bound through PBIR's structured entities and through legacy
    /// Layout's written names, must enumerate to the same provenance: this
    /// equivalence is the AST's whole reason to exist.
    mod format_agnostic {
        use super::*;

        fn report_with(well_target: FieldTarget) -> ReportModel {
            ReportModel {
                pages: vec![Page {
                    visuals: vec![Visual {
                        wells: vec![well("Y", &[well_target])],
                        ..visual("visual1", "clusteredColumnChart")
                    }],
                    ..page("ReportSection1")
                }],
                ..Default::default()
            }
        }

        #[test]
        fn structured_and_written_targets_bind_alike() {
            let pbir = report_with(FieldTarget::Measure {
                home_table: Some(NameKey::new("Sales")),
                measure: NameKey::new("Cost"),
            });
            let legacy = report_with(FieldTarget::Written(FieldRef {
                table: Some(NameKey::new("Sales")),
                name: NameKey::new("Cost"),
            }));

            let pbir_bindings = pbir.bindings();
            let legacy_bindings = legacy.bindings();
            assert_eq!(pbir_bindings.len(), 1);
            assert_eq!(legacy_bindings.len(), 1);

            // Provenance and kind are identical; only the target's variant differs.
            assert_eq!(pbir_bindings[0].page, legacy_bindings[0].page);
            assert_eq!(pbir_bindings[0].visual, legacy_bindings[0].visual);
            assert_eq!(pbir_bindings[0].bookmark, legacy_bindings[0].bookmark);
            assert_eq!(pbir_bindings[0].kind, legacy_bindings[0].kind);
        }
    }

    mod dax_expressions {
        use super::*;

        #[test]
        fn enumerates_a_report_measures_body_and_format_string() {
            let report = ReportModel {
                measures: vec![ReportMeasure {
                    name: NameKey::new("Growth %"),
                    expression: "DIVIDE([Sales] - [Prior Sales], [Prior Sales])".to_string(),
                    format_string: Some("0.0%;-0.0%;0.0%".to_string()),
                }],
                ..Default::default()
            };

            let expressions = report.dax_expressions();
            assert_eq!(expressions.len(), 2);

            assert_eq!(
                expressions[0],
                DaxExpressionRef {
                    owner: ExpressionOwner::ReportMeasure {
                        measure: "Growth %"
                    },
                    kind: DaxExpressionKind::ReportMeasure,
                    home_table: None,
                    text: "DIVIDE([Sales] - [Prior Sales], [Prior Sales])",
                }
            );
            assert_eq!(
                expressions[1],
                DaxExpressionRef {
                    owner: ExpressionOwner::ReportMeasure {
                        measure: "Growth %"
                    },
                    kind: DaxExpressionKind::ReportMeasureFormatString,
                    home_table: None,
                    text: "0.0%;-0.0%;0.0%",
                }
            );
        }

        /// Most report measures carry no dynamic format string; only the body is
        /// then an expression source.
        #[test]
        fn a_measure_without_a_format_string_enumerates_only_its_body() {
            let report = ReportModel {
                measures: vec![ReportMeasure {
                    name: NameKey::new("Total Units"),
                    expression: "SUM('Sales'[Units])".to_string(),
                    format_string: None,
                }],
                ..Default::default()
            };

            let expressions = report.dax_expressions();
            assert_eq!(expressions.len(), 1);
            assert_eq!(expressions[0].kind, DaxExpressionKind::ReportMeasure);
        }

        #[test]
        fn a_report_without_measures_has_none() {
            assert!(ReportModel::default().dax_expressions().is_empty());
        }

        /// The owner is the measure's reachability identity: visuals reference it,
        /// its body references model objects, and the graph node must match both.
        /// Compared through `Display`: `ObjectId` equality ignores case, so it
        /// could never catch a lowercased or rewritten name.
        #[test]
        fn owner_materializes_a_report_measure_object_id() {
            let owner = ExpressionOwner::ReportMeasure {
                measure: "Growth %",
            };
            assert_eq!(
                owner.to_object_id().to_string(),
                "report measure 'Growth %'"
            );
        }
    }

    mod expression_views {
        use super::*;

        /// Mirrors the model-side guarantee: bindings enumerate without allocating
        /// beyond the returned `Vec`, which holds only while every field borrows.
        #[test]
        fn are_copy_so_enumeration_borrows_everything() {
            fn assert_copy<T: Copy>() {}
            assert_copy::<BindingRef<'_>>();
            assert_copy::<BindingKind<'_>>();
        }
    }

    mod defaults {
        use super::*;

        /// An unparsed dataset reference must never masquerade as a path or a
        /// connection, or a wrong report↔model pairing would reach the graph.
        #[test]
        fn a_dataset_reference_is_unresolved() {
            assert_eq!(DatasetReference::default(), DatasetReference::Unresolved);
            assert_eq!(ReportModel::default().dataset, DatasetReference::Unresolved);
        }

        /// Most pages are plain pages; PBIR omits the binding for them entirely.
        #[test]
        fn a_page_binding_kind_is_default() {
            assert_eq!(PageBindingKind::default(), PageBindingKind::Default);
            assert_eq!(PageBinding::default().kind, PageBindingKind::Default);
        }
    }
}
