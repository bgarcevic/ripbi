//! Format-agnostic tabular AST: the normalized shape every source format
//! (TMDL, TMSL `model.bim`, `.pbix` `DataModelSchema`) is parsed into.
//!
//! The types here are plain data with no parsing or I/O behaviour. Their only logic is
//! the expression enumeration at the bottom of this module
//! ([`TabularDatabase::dax_expressions`] and [`TabularDatabase::m_expressions`]), which
//! is the single place that knows where expressions live. The graph layer consumes those
//! two functions instead of walking the AST itself, so a new expression-bearing field
//! cannot be silently omitted from reachability analysis.
//!
//! Name-based lookup lives in the [`index`] submodule; the handle accessors on
//! [`TabularDatabase`] ([`table`](TabularDatabase::table),
//! [`column`](TabularDatabase::column), … and [`object_id`](TabularDatabase::object_id))
//! turn the handles it hands out back into borrowed AST nodes.
//!
//! String fields hold names with their original casing and compare case-sensitively.
//! Case-insensitive comparison is the job of [`crate::identity::NameKey`], which these
//! names are converted into when they become graph nodes.

mod bpa;
pub use bpa::BpaObject;
mod calendar;
pub use calendar::Calendar;
pub(crate) use calendar::WeeklyGrain;
pub mod index;
mod relationship;
pub(crate) use relationship::RelationshipColumns;
pub use relationship::{Cardinality, CrossFilter, RelationshipFiltering};

use std::collections::HashMap;

use crate::identity::{NameKey, ObjectId};
use crate::model::index::{
    ColumnHandle, ExpressionHandle, FunctionHandle, HierarchyHandle, MeasureHandle, Resolved,
    TableHandle,
};

/// The TOM annotation that marks an object as deliberately kept (issue #151):
/// `annotation ripbi_keep = Used by the Finance Excel pivot`. Its value is the
/// free-text reason; the object becomes a reachability root. Every ingest
/// format reads it into the object's `keep` field.
pub const KEEP_ANNOTATION: &str = "ripbi_keep";

/// Whether an annotation name is [`KEEP_ANNOTATION`]. Object names in a
/// tabular model compare case-insensitively, so this one does too.
pub(crate) fn is_keep_annotation(name: &str) -> bool {
    name.eq_ignore_ascii_case(KEEP_ANNOTATION)
}

/// Normalized semantic model, regardless of source format (TMDL, model.bim,
/// .pbix DataModelSchema or DataModel, .abf). Downstream code never branches on
/// source format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabularDatabase {
    /// Database compatibility level if the input supplies it.
    pub compatibility_level: Option<u32>,
    /// Authored metadata indexed by folded TOM kind, parent and name.
    /// Populated by [`crate::ingest::semantic_model_for_lint`].
    pub bpa_objects: std::collections::BTreeMap<(String, String, String), BpaObject>,
    /// Best Practice Analyzer rule IDs suppressed at this exact TOM owner.
    pub bpa_ignored_rules: Vec<String>,
    /// Model name, when the source format records one.
    pub name: Option<String>,
    /// Declared TOM defaultMode. Omission implies Import.
    pub default_mode: PartitionMode,
    /// Tables in source order.
    pub tables: Vec<Table>,
    /// Relationships between table columns.
    pub relationships: Vec<Relationship>,
    /// Row-level-security roles.
    pub roles: Vec<Role>,
    /// Model-level shared M expressions (TMDL expressions.tmdl / TMSL
    /// model.expressions): Power Query parameters and shared queries.
    pub expressions: Vec<SharedExpression>,
    /// User-defined DAX functions (TOM functions). Names are model-global.
    pub functions: Vec<Function>,
    /// On-disk bytes of every data file the storage catalog lists (dictionaries,
    /// segments, hierarchy and relationship indexes). Only `.abf`/PBIX
    /// `DataModel` inputs carry storage; every other format leaves `None`.
    pub storage_bytes: Option<u64>,
}

impl Default for TabularDatabase {
    fn default() -> Self {
        Self {
            // PBIX stores Import explicitly where TMDL omits the model default.
            default_mode: PartitionMode::Import,
            compatibility_level: None,
            bpa_objects: Default::default(),
            bpa_ignored_rules: Vec::new(),
            name: None,
            tables: Vec::new(),
            relationships: Vec::new(),
            roles: Vec::new(),
            expressions: Vec::new(),
            functions: Vec::new(),
            storage_bytes: None,
        }
    }
}

/// Stable identities used to follow renamed composite-model fields.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LineageTags {
    /// TOM lineageTag of this object.
    pub tag: Option<String>,
    /// TOM sourceLineageTag on a downstream projection.
    pub source: Option<String>,
}

/// A table and everything defined on it.
///
/// A calculation-group table carries its synthetic columns (the group's field column
/// and its ordinal column) in `columns` like any other table; nothing distinguishes
/// them structurally from data columns.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Table {
    /// Stable identity of this object and any upstream composite-model source.
    pub lineage: LineageTags,
    /// A visibility value was supplied but could not be decoded.
    pub unknown_visibility: bool,
    /// Best Practice Analyzer rule IDs suppressed at this exact TOM owner.
    pub bpa_ignored_rules: Vec<String>,
    /// Table name.
    pub name: String,
    /// Columns in source order.
    pub columns: Vec<Column>,
    /// Measures whose home table this is.
    pub measures: Vec<Measure>,
    /// Partitions supplying the table's rows.
    pub partitions: Vec<Partition>,
    /// The table's incremental refresh policy (TOM refreshPolicy), when configured.
    pub refresh_policy: Option<RefreshPolicy>,
    /// User-defined hierarchies.
    pub hierarchies: Vec<Hierarchy>,
    /// Calendars (TOM calendars) binding groups of the table's columns.
    pub calendars: Vec<Calendar>,
    /// In TOM a calculation group is a property of a table.
    pub calculation_group: Option<CalculationGroup>,
    /// DAX defaultDetailRowsDefinition (drillthrough detail rows).
    pub detail_rows_expression: Option<String>,
    /// Hidden from report authors; hidden objects are still live if referenced.
    pub is_hidden: bool,
    /// Engine-private (TOM isPrivate): reserved for the engine, never authored
    /// against. Display-only metadata — never liveness.
    pub is_private: bool,
    /// An engine-generated auto date/time table serving one date column
    /// (TOM annotation `__PBI_LocalDateTable`; name-prefix fallback). Hidden
    /// machinery a report cannot author against directly. Display-only
    /// metadata — never liveness; the graph layer reads it for the
    /// auto-date/time verdict
    /// ([`DependencyGraph::auto_date_time_tables`](crate::graph::DependencyGraph::auto_date_time_tables)).
    pub is_local_date_table: bool,
    /// The engine-generated date table template the `LocalDateTable_*` family
    /// is derived from (TOM annotation `__PBI_TemplateDateTable`; name-prefix
    /// fallback). Display-only metadata — never liveness; see
    /// [`Self::is_local_date_table`].
    pub is_template_date_table: bool,
    /// Storage statistics: every file of the table, its columns, and the
    /// relationships whose "from" side it is. Display-only; `None` for formats
    /// without a storage catalog.
    pub storage: Option<StorageStats>,
    /// The reason given by a `ripbi_keep` annotation: the author declared
    /// the object deliberately kept for a consumer ripbi cannot see (an
    /// Excel pivot, a thin report elsewhere). A reachability root — the
    /// object and everything it references stay live (issue #151). `Some`
    /// with an empty string when the annotation gives no reason.
    pub keep: Option<String>,
}

impl Table {
    /// Known table visibility, including the default for an omitted property.
    pub fn lint_hidden(&self) -> Option<bool> {
        (!self.unknown_visibility).then_some(self.is_hidden)
    }

    /// A calculated table is a table whose partition source is DAX.
    ///
    /// There is no flag for this in TOM, and none here: the partition decides.
    ///
    /// # Examples
    ///
    /// ```
    /// use ripbi_core::{Partition, PartitionSource, Table};
    ///
    /// let top_products = Table {
    ///     name: "Top Products".to_string(),
    ///     partitions: vec![Partition {
    ///         mode: Default::default(),
    ///         name: "Top Products".to_string(),
    ///         source: PartitionSource::Calculated {
    ///             expression: "TOPN(10, Products, Products[Sales])".to_string(),
    ///         },
    ///     }],
    ///     ..Default::default()
    /// };
    /// assert!(top_products.is_calculated());
    ///
    /// // An imported table is not, however it was loaded.
    /// let imported = Table {
    ///     name: "Products".to_string(),
    ///     partitions: vec![Partition {
    ///         mode: Default::default(),
    ///         name: "Products".to_string(),
    ///         source: PartitionSource::M { expression: "Sql.Database(...)".to_string() },
    ///     }],
    ///     ..Default::default()
    /// };
    /// assert!(!imported.is_calculated());
    /// ```
    pub fn is_calculated(&self) -> bool {
        self.partitions
            .iter()
            .any(|partition| matches!(partition.source, PartitionSource::Calculated { .. }))
    }
}

/// A column of a table.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Column {
    /// Stable identity of this object and any upstream composite-model source.
    pub lineage: LineageTags,
    /// Column name.
    pub name: String,
    /// Field exposed by the partition query before any model-level rename.
    pub source_column: Option<String>,
    /// How the column's values are produced.
    pub kind: ColumnKind,
    /// Hidden from report authors; hidden objects are still live if referenced.
    pub is_hidden: bool,
    /// The table designates this column as its model key.
    pub is_key: bool,
    /// The table designates this column as its default row label.
    pub is_default_label: bool,
    /// Name of another column in the same table (TOM sortByColumn).
    /// Liveness edge: a used column keeps its sort-by column alive.
    pub sort_by_column: Option<String>,
    /// Names of other columns in the same table (TOM groupByColumns).
    /// Liveness edge: a used column keeps its group-by columns alive.
    pub group_by_columns: Vec<String>,
    /// Column variations (TOM variations): bindings of this column to
    /// hierarchies on other tables — for auto date/time, the engine's hidden
    /// `LocalDateTable_*` machinery.
    pub variations: Vec<Variation>,
    /// Storage statistics: dictionary, segments, and attribute hierarchy.
    /// Display-only; `None` for formats without a storage catalog.
    pub storage: Option<StorageStats>,
    /// The reason given by a `ripbi_keep` annotation: the author declared
    /// the object deliberately kept for a consumer ripbi cannot see (an
    /// Excel pivot, a thin report elsewhere). A reachability root — the
    /// object and everything it references stay live (issue #151). `Some`
    /// with an empty string when the annotation gives no reason.
    pub keep: Option<String>,
}

/// What a model object costs in storage, read from the engine's storage
/// catalog (`.abf`/PBIX `DataModel` only). Metadata only: no VertiPaq data is
/// decoded. Never liveness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StorageStats {
    /// On-disk bytes attributed to the object, when any are known.
    pub bytes: Option<u64>,
    /// How `bytes` was measured.
    pub basis: SizeBasis,
    /// Row count (columns and tables).
    pub rows: Option<u64>,
    /// Distinct values (columns only).
    pub cardinality: Option<u64>,
}

/// How [`StorageStats::bytes`] was measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SizeBasis {
    /// The exact sum of every file the storage catalog attributes to the object.
    #[default]
    Files,
    /// Some attributed files are missing from the backup log: a column counts
    /// only its dictionary, a table or relationship only the files found.
    LowerBound,
    /// The engine's in-memory size from a VertiPaq Analyzer `.vpax` export
    /// (issue #108), not file sizes: the same model measures differently here
    /// than in an `.abf`.
    Engine,
}

/// A column variation (TOM variation): the model's declaration that the owning
/// column is served by a hierarchy on another table — for auto date/time, a
/// hidden relationship to an engine-generated `LocalDateTable_*`.
///
/// Report bindings written against the varied column resolve through this
/// declaration: the graph joins the referenced relationship or hierarchy
/// instead of guessing which of a column's relationships is the variation.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Variation {
    /// Variation name (the TMDL descriptor name, e.g. `Variation`).
    pub name: String,
    /// Whether this is the column's default variation (TOM isDefault; TMDL
    /// writes the key only when true).
    pub is_default: bool,
    /// Name of the TOM relationship realizing this variation — for auto
    /// date/time, the hidden relationship from the owning column to the date
    /// table's key column. TMDL relationship names are GUIDs.
    pub relationship: Option<String>,
    /// The table-qualified default hierarchy (TOM defaultHierarchy), e.g.
    /// `LocalDateTable_x.'Date Hierarchy'` — where report bindings on the
    /// varied column land.
    pub default_hierarchy: Option<HierarchyRef>,
}

/// A table-qualified reference to a hierarchy defined on another table.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HierarchyRef {
    /// Name of the table owning the hierarchy.
    pub table: String,
    /// Hierarchy name in that table.
    pub hierarchy: String,
}

/// How a column's values are produced.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ColumnKind {
    /// Sourced from the partition query (TOM dataColumn). The default.
    #[default]
    Data,
    /// DAX-defined column (TOM calculatedColumn).
    Calculated {
        /// DAX expression evaluated per row.
        expression: String,
    },
    /// Column of a calculated table (TOM calculatedTableColumn);
    /// materialized by the table's DAX partition, no own expression.
    CalculatedTableColumn,
}

/// A DAX measure.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Measure {
    /// Stable identity of this object and any upstream composite-model source.
    pub lineage: LineageTags,
    /// Designated polling measure for pages using automatic change detection.
    pub is_change_detection_measure: bool,
    /// The reader recovered only part of the authored expression.
    pub incomplete_expression: bool,
    /// A visibility value was supplied but could not be decoded.
    pub unknown_visibility: bool,
    /// Best Practice Analyzer rule IDs suppressed at this exact TOM owner.
    pub bpa_ignored_rules: Vec<String>,
    /// Measure name; unique across the whole model, not just its home table.
    pub name: String,
    /// The measure's DAX expression.
    pub expression: String,
    /// Hidden from report authors; hidden objects are still live if referenced.
    pub is_hidden: bool,
    /// Dynamic format string (DAX).
    pub format_string_expression: Option<String>,
    /// DAX detailRowsDefinition (drillthrough detail rows).
    pub detail_rows_expression: Option<String>,
    /// KPI attached to this measure.
    pub kpi: Option<Kpi>,
    /// The reason given by a `ripbi_keep` annotation: the author declared
    /// the object deliberately kept for a consumer ripbi cannot see (an
    /// Excel pivot, a thin report elsewhere). A reachability root — the
    /// object and everything it references stay live (issue #151). `Some`
    /// with an empty string when the annotation gives no reason.
    pub keep: Option<String>,
}

impl Measure {
    /// Authored DAX, when the parser could read an expression.
    pub fn lint_expression(&self) -> Option<&str> {
        (!self.incomplete_expression && !self.expression.trim().is_empty())
            .then_some(self.expression.as_str())
    }

    /// Effective visibility also accounts for a hidden home table.
    pub fn lint_hidden(&self, table: &Table) -> Option<bool> {
        let local = (!self.unknown_visibility).then_some(self.is_hidden);
        match (table.lint_hidden(), local) {
            (Some(true), _) | (_, Some(true)) => Some(true),
            (Some(false), Some(false)) => Some(false),
            _ => None,
        }
    }
}

/// KPI expressions are DAX and can be the sole reference keeping an object alive.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Kpi {
    /// DAX expression for the KPI target value.
    pub target_expression: Option<String>,
    /// DAX expression for the KPI status.
    pub status_expression: Option<String>,
    /// DAX expression for the KPI trend.
    pub trend_expression: Option<String>,
}

/// Declared storage mode, independent of the partition's source language.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum PartitionMode {
    /// Inherit the model's default mode.
    #[default]
    Default,
    /// Load data into the model.
    Import,
    /// Query the source at run time.
    DirectQuery,
    /// Push data into the model.
    Push,
    /// Use Import or DirectQuery depending on the query.
    Dual,
    /// Read data from the lake.
    DirectLake,
    /// Unrecognized name or catalog code.
    Other(String),
}

impl Partition {
    /// Resolve an omitted or inherited mode without losing the declaration.
    pub fn effective_mode<'a>(&'a self, model: &'a TabularDatabase) -> &'a PartitionMode {
        match self.mode {
            PartitionMode::Default => &model.default_mode,
            _ => &self.mode,
        }
    }
}

/// A partition supplying a table's rows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Partition {
    /// Partition name.
    pub name: String,
    /// Declared storage mode. See [Self::effective_mode] for inheritance.
    pub mode: PartitionMode,
    /// The partition's source query and its language.
    pub source: PartitionSource,
}

/// A partition's source query, discriminated by query language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PartitionSource {
    /// Power Query (TOM m).
    M {
        /// M expression text.
        expression: String,
    },
    /// DAX — this is what makes a table a calculated table (TOM calculated).
    Calculated {
        /// DAX expression producing the table.
        expression: String,
    },
    /// Legacy native query partition (TOM query).
    Query {
        /// Native query text, in the data source's own dialect.
        query: String,
    },
    /// An entity partition backed by a shared model expression.
    Entity {
        /// Shared expression named by the source's `expressionSource`.
        expression_source: String,
    },
    /// Other entity sources, inferred and future kinds — schema drift never panics;
    /// the raw kind string is kept for diagnostics.
    Other {
        /// The source kind as written in the model, when one was present.
        kind: Option<String>,
    },
}

impl Default for PartitionSource {
    /// An unparsed source is `Other`, never a query language, so an unrecognized
    /// partition can never be mistaken for DAX or M by the expression enumeration.
    fn default() -> Self {
        PartitionSource::Other { kind: None }
    }
}

/// A table's incremental refresh policy (TMDL refreshPolicy / TOM refreshPolicy).
///
/// Only the expressions are modeled. The policy's ranges, periods, and offsets
/// cannot consume a model object, so they are skipped as Tier-1 metadata — but
/// both expression properties are evaluated at refresh time, where deleting
/// what they reference breaks refresh (see [`crate::m`] and
/// [`DaxExpressionKind::ChangeDetection`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RefreshPolicy {
    /// Policy type as written (TOM policyType, e.g. `basicRefreshPolicy`).
    /// Diagnostics only.
    pub policy_type: Option<String>,
    /// The policy's source expression (TOM sourceExpression): the M query new
    /// policy-range partitions are created from, filtered by the
    /// RangeStart/RangeEnd parameters.
    pub source_expression: Option<String>,
    /// The change-detection expression (TOM pollingExpression): evaluated per
    /// partition at refresh time to decide whether the partition has new data.
    pub change_detection: Option<String>,
}

/// How a relationship propagates row-level security filters.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SecurityFilter {
    /// Propagate from the to table to the from table.
    #[default]
    Single,
    /// Propagate in both directions.
    Both,
    /// Block propagation.
    None,
    /// Unrecognized name or catalog code.
    Other(String),
}

/// A relationship between a column of one table and a column of another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relationship {
    /// TMDL relationship names are GUIDs; kept for diagnostics only.
    pub name: Option<String>,
    /// Table on the "from" (typically many) side.
    pub from_table: String,
    /// Key column in `from_table`.
    pub from_column: String,
    /// Table on the "to" (typically one) side.
    pub to_table: String,
    /// Key column in `to_table`.
    pub to_column: String,
    /// Active relationships keep both key columns alive while either endpoint
    /// table is reachable; inactive ones are live only when a live DAX
    /// reference (`USERELATIONSHIP`) activates them — otherwise the
    /// relationship and its key columns are all findings.
    pub is_active: bool,
    /// Cardinality at each endpoint and cross-filter direction.
    pub filtering: RelationshipFiltering,
    /// Row-level security propagation, independent of ordinary cross-filtering.
    pub security_filter: SecurityFilter,
    /// Whether the engine may assume matching keys across this relationship.
    pub rely_on_referential_integrity: bool,
    /// Storage statistics: the relationship's index. Display-only; `None` for
    /// formats without a storage catalog.
    pub storage: Option<StorageStats>,
    /// The reason given by a `ripbi_keep` annotation: the author declared
    /// the object deliberately kept for a consumer ripbi cannot see (an
    /// Excel pivot, a thin report elsewhere). A reachability root — the
    /// object and everything it references stay live (issue #151). `Some`
    /// with an empty string when the annotation gives no reason.
    pub keep: Option<String>,
}

impl Default for Relationship {
    /// `is_active` defaults to `true`, matching TOM: the flag is omitted from the
    /// source for active relationships. A derived `Default` would make every
    /// relationship built field-by-field silently inactive.
    fn default() -> Self {
        Self {
            name: None,
            from_table: String::new(),
            from_column: String::new(),
            to_table: String::new(),
            to_column: String::new(),
            is_active: true,
            filtering: Default::default(),
            security_filter: SecurityFilter::Single,
            rely_on_referential_integrity: false,
            storage: None,
            keep: None,
        }
    }
}

/// A user-defined hierarchy on a table.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Hierarchy {
    /// Hierarchy name.
    pub name: String,
    /// Levels from coarsest to finest, in source order.
    pub levels: Vec<HierarchyLevel>,
    /// Hidden from report authors; hidden objects are still live if referenced.
    pub is_hidden: bool,
    /// The reason given by a `ripbi_keep` annotation: the author declared
    /// the object deliberately kept for a consumer ripbi cannot see (an
    /// Excel pivot, a thin report elsewhere). A reachability root — the
    /// object and everything it references stay live (issue #151). `Some`
    /// with an empty string when the annotation gives no reason.
    pub keep: Option<String>,
}

/// One level of a hierarchy.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HierarchyLevel {
    /// Level name; may differ from the underlying column name.
    pub name: String,
    /// Column name in the owning table.
    pub column: String,
}

/// A security role holding row-level and object-level permissions.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Role {
    /// Role name.
    pub name: String,
    /// Per-table permissions granted by this role.
    pub table_permissions: Vec<TablePermission>,
    /// Per-column object-level permissions granted by this role.
    pub column_permissions: Vec<ColumnPermission>,
}

/// A role's permission on one table.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TablePermission {
    /// Target table name.
    pub table: String,
    /// DAX row filter; None = metadata-only permission.
    pub filter_expression: Option<String>,
}

/// A role's object-level-security permission on one column.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ColumnPermission {
    /// Owning table name.
    pub table: String,
    /// Target column name.
    pub column: String,
    /// Explicit metadata permission; None = engine default.
    pub metadata_permission: Option<MetadataPermission>,
}

/// The metadata visibility a role holds on a secured object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetadataPermission {
    /// The object is hidden from the role (TOM `none`).
    Denied,
    /// The object is visible to the role (TOM `read`).
    Granted,
}

/// The calculation group defined on a table.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CalculationGroup {
    /// The calculation item collection was malformed in the source.
    pub incomplete_items: bool,
    /// Calculation items in source order.
    pub items: Vec<CalculationItem>,
    /// DAX evaluated when no calculation item is selected (TOM noSelectionExpression).
    pub no_selection_expression: Option<String>,
    /// Dynamic format string (DAX) for the no-selection case.
    pub no_selection_format_string_expression: Option<String>,
    /// DAX evaluated when multiple items are selected or the selection is empty
    /// (TOM multipleOrEmptySelectionExpression).
    pub multiple_or_empty_selection_expression: Option<String>,
    /// Dynamic format string (DAX) for the multiple-or-empty-selection case.
    pub multiple_or_empty_selection_format_string_expression: Option<String>,
}

impl CalculationGroup {
    /// Item count when the reader could enumerate the collection.
    pub fn lint_item_count(&self) -> Option<u64> {
        (!self.incomplete_items).then_some(self.items.len() as u64)
    }
}

/// One item of a calculation group.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CalculationItem {
    /// Item name.
    pub name: String,
    /// The item's DAX expression, typically wrapping SELECTEDMEASURE().
    pub expression: String,
    /// Dynamic format string (DAX) applied when this item is selected.
    pub format_string_expression: Option<String>,
    /// The reason given by a `ripbi_keep` annotation: the author declared
    /// the object deliberately kept for a consumer ripbi cannot see (an
    /// Excel pivot, a thin report elsewhere). A reachability root — the
    /// object and everything it references stay live (issue #151). `Some`
    /// with an empty string when the annotation gives no reason.
    pub keep: Option<String>,
}

/// A model-level shared M expression: a Power Query parameter or shared query.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SharedExpression {
    /// Expression name, as referenced from other M queries.
    pub name: String,
    /// M expression text.
    pub expression: String,
    /// The column this parameter's view-time values are bound from — TMDL
    /// `parameterValuesColumn: Table.Column` on a dynamic M query parameter.
    /// The binding keeps the column alive (the graph links the expression to
    /// it structurally). The column side carries only an anonymous marker
    /// extended property, so this property is the binding's authoritative
    /// half; `None` for parameters and shared queries without a binding.
    pub parameter_values_column: Option<ParameterValuesColumn>,
    /// The reason given by a `ripbi_keep` annotation: the author declared
    /// the object deliberately kept for a consumer ripbi cannot see (an
    /// Excel pivot, a thin report elsewhere). A reachability root — the
    /// object and everything it references stay live (issue #151). `Some`
    /// with an empty string when the annotation gives no reason.
    pub keep: Option<String>,
}

/// The `Table.Column` a dynamic M query parameter binds its view-time values
/// from — the parameter-to-column binding of a dynamic M parameter.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParameterValuesColumn {
    /// Name of the table owning the bound column.
    pub table: String,
    /// Name of the bound column.
    pub column: String,
}

/// A user-defined DAX function (TOM function). Referenced from DAX by name;
/// its body can be the sole reference keeping another object alive — and the
/// function itself can be dead.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Function {
    /// Function name; model-global, as referenced from DAX.
    pub name: String,
    /// The function's DAX body.
    pub expression: String,
    /// Hidden from report authors; hidden objects are still live if referenced.
    pub is_hidden: bool,
    /// The reason given by a `ripbi_keep` annotation: the author declared
    /// the object deliberately kept for a consumer ripbi cannot see (an
    /// Excel pivot, a thin report elsewhere). A reachability root — the
    /// object and everything it references stay live (issue #151). `Some`
    /// with an empty string when the annotation gives no reason.
    pub keep: Option<String>,
}

/// Kept-object lookup by graph identity.
impl TabularDatabase {
    /// Every object carrying a [`KEEP_ANNOTATION`], with its reason, keyed by
    /// the [`ObjectId`] the graph knows it under — in source order: tables
    /// with their members, then relationships, shared expressions, functions
    /// (issue #151).
    ///
    /// # Examples
    ///
    /// ```
    /// use ripbi_core::{Measure, NameKey, ObjectId, Table, TabularDatabase};
    ///
    /// let model = TabularDatabase {
    ///     tables: vec![Table {
    ///         name: "Sales".to_string(),
    ///         measures: vec![Measure {
    ///             name: "Excel Margin %".to_string(),
    ///             keep: Some("Finance Excel pivot".to_string()),
    ///             ..Default::default()
    ///         }],
    ///         ..Default::default()
    ///     }],
    ///     ..Default::default()
    /// };
    /// let kept = model.kept_objects();
    /// assert_eq!(kept.len(), 1);
    /// assert_eq!(
    ///     kept[0].0,
    ///     ObjectId::Measure {
    ///         table: NameKey::new("Sales"),
    ///         measure: NameKey::new("Excel Margin %"),
    ///     }
    /// );
    /// assert_eq!(kept[0].1, "Finance Excel pivot");
    /// ```
    #[must_use]
    pub fn kept_objects(&self) -> Vec<(ObjectId, &str)> {
        let mut out = Vec::new();
        for table in &self.tables {
            let key = NameKey::new(&table.name);
            if let Some(reason) = &table.keep {
                out.push((ObjectId::Table { table: key.clone() }, reason.as_str()));
            }
            for column in &table.columns {
                if let Some(reason) = &column.keep {
                    let column = NameKey::new(&column.name);
                    let table = key.clone();
                    out.push((ObjectId::Column { table, column }, reason.as_str()));
                }
            }
            for measure in &table.measures {
                if let Some(reason) = &measure.keep {
                    let measure = NameKey::new(&measure.name);
                    let table = key.clone();
                    out.push((ObjectId::Measure { table, measure }, reason.as_str()));
                }
            }
            for hierarchy in &table.hierarchies {
                if let Some(reason) = &hierarchy.keep {
                    let hierarchy = NameKey::new(&hierarchy.name);
                    let table = key.clone();
                    out.push((ObjectId::Hierarchy { table, hierarchy }, reason.as_str()));
                }
            }
            for item in table.calculation_group.iter().flat_map(|g| &g.items) {
                if let Some(reason) = &item.keep {
                    let item = NameKey::new(&item.name);
                    let table = key.clone();
                    out.push((ObjectId::CalculationItem { table, item }, reason.as_str()));
                }
            }
        }
        for relationship in &self.relationships {
            if let Some(reason) = &relationship.keep {
                let id = ObjectId::Relationship {
                    from_table: NameKey::new(&relationship.from_table),
                    from_column: NameKey::new(&relationship.from_column),
                    to_table: NameKey::new(&relationship.to_table),
                    to_column: NameKey::new(&relationship.to_column),
                };
                out.push((id, reason.as_str()));
            }
        }
        for expression in &self.expressions {
            if let Some(reason) = &expression.keep {
                let name = NameKey::new(&expression.name);
                out.push((ObjectId::Expression { name }, reason.as_str()));
            }
        }
        for function in &self.functions {
            if let Some(reason) = &function.keep {
                let name = NameKey::new(&function.name);
                out.push((ObjectId::Function { name }, reason.as_str()));
            }
        }
        out
    }
}

/// Storage lookup by graph identity.
impl TabularDatabase {
    /// Every table, column, and relationship carrying [`StorageStats`], keyed by
    /// the [`ObjectId`] the graph reports it under. Empty for formats without a
    /// storage catalog.
    pub fn storage_by_object(&self) -> HashMap<ObjectId, StorageStats> {
        let mut result = HashMap::new();
        for table in &self.tables {
            let key = NameKey::new(&table.name);
            if let Some(stats) = table.storage {
                result.insert(ObjectId::Table { table: key.clone() }, stats);
            }
            for column in &table.columns {
                if let Some(stats) = column.storage {
                    result.insert(
                        ObjectId::Column {
                            table: key.clone(),
                            column: NameKey::new(&column.name),
                        },
                        stats,
                    );
                }
            }
        }
        for relationship in &self.relationships {
            if let Some(stats) = relationship.storage {
                result.insert(
                    ObjectId::Relationship {
                        from_table: NameKey::new(&relationship.from_table),
                        from_column: NameKey::new(&relationship.from_column),
                        to_table: NameKey::new(&relationship.to_table),
                        to_column: NameKey::new(&relationship.to_column),
                    },
                    stats,
                );
            }
        }
        result
    }

    /// Copies `source`'s storage statistics onto this model's matching tables,
    /// columns, and relationships (issue #129), for a model whose own format
    /// has no storage catalog — a TMDL folder read beside its `.pbi/cache.abf`,
    /// or any model paired with an `.abf`/PBIX export of itself.
    ///
    /// Matching is by exact identity ([`ObjectId`], so case-insensitive), the
    /// same keys as [`storage_by_object`](Self::storage_by_object). An object
    /// the source does not name keeps its current `storage`; nothing is
    /// guessed across renames. [`storage_bytes`](Self::storage_bytes) becomes
    /// the source's — every data file it lists, including those of objects this
    /// model no longer has. Display-only: nothing here touches liveness.
    ///
    /// # Examples
    ///
    /// ```
    /// use ripbi_core::{Column, StorageStats, Table, TabularDatabase};
    ///
    /// let table = |column: &str, bytes: Option<u64>| Table {
    ///     name: "Sales".to_string(),
    ///     columns: vec![Column {
    ///         name: column.to_string(),
    ///         storage: bytes.map(|bytes| StorageStats {
    ///             bytes: Some(bytes),
    ///             ..Default::default()
    ///         }),
    ///         ..Default::default()
    ///     }],
    ///     ..Default::default()
    /// };
    /// let source = TabularDatabase {
    ///     tables: vec![table("AMOUNT", Some(512))],
    ///     storage_bytes: Some(4096),
    ///     ..Default::default()
    /// };
    /// let mut model = TabularDatabase {
    ///     tables: vec![table("Amount", None)],
    ///     ..Default::default()
    /// };
    ///
    /// let coverage = model.attach_storage(&source);
    /// assert_eq!(model.tables[0].columns[0].storage.unwrap().bytes, Some(512));
    /// assert_eq!((coverage.matched, coverage.total), (1, 2)); // the table had no stats
    /// assert_eq!(model.storage_bytes, Some(4096));
    /// ```
    pub fn attach_storage(&mut self, source: &TabularDatabase) -> StorageCoverage {
        let stats = source.storage_by_object();
        let mut coverage = StorageCoverage::default();
        let mut attach = |slot: &mut Option<StorageStats>, id: ObjectId, counted: bool| {
            let found = stats.get(&id).copied();
            if counted {
                coverage.total += 1;
                coverage.matched += usize::from(found.is_some());
            }
            if found.is_some() {
                *slot = found;
            }
        };
        for table in &mut self.tables {
            let key = NameKey::new(&table.name);
            attach(
                &mut table.storage,
                ObjectId::Table { table: key.clone() },
                true,
            );
            for column in &mut table.columns {
                let id = ObjectId::Column {
                    table: key.clone(),
                    column: NameKey::new(&column.name),
                };
                attach(&mut column.storage, id, true);
            }
        }
        for relationship in &mut self.relationships {
            let id = ObjectId::Relationship {
                from_table: NameKey::new(&relationship.from_table),
                from_column: NameKey::new(&relationship.from_column),
                to_table: NameKey::new(&relationship.to_table),
                to_column: NameKey::new(&relationship.to_column),
            };
            attach(&mut relationship.storage, id, false);
        }
        self.storage_bytes = source.storage_bytes;
        coverage
    }
}

/// How much of a model [`TabularDatabase::attach_storage`] found statistics
/// for: its tables and columns (relationships are attached but not counted).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StorageCoverage {
    /// Tables and columns the storage source had statistics for.
    pub matched: usize,
    /// Tables and columns in the model.
    pub total: usize,
}

/// Handle dereferencing: turning a positional handle from
/// [`ModelIndex`](index::ModelIndex) back into the object it points at.
///
/// Every accessor goes through `.get()` and returns [`Option`]. A handle is only
/// meaningful against the database its index was built from, and a handle from a
/// different or since-mutated database is a normal miss, never a panic.
impl TabularDatabase {
    /// The table a handle points at, or `None` if the handle is stale.
    pub fn table(&self, h: TableHandle) -> Option<&Table> {
        self.tables.get(h.0)
    }

    /// The column a handle points at, or `None` if either index is out of range.
    pub fn column(&self, h: ColumnHandle) -> Option<&Column> {
        self.tables.get(h.table)?.columns.get(h.column)
    }

    /// The measure a handle points at, or `None` if either index is out of range.
    pub fn measure(&self, h: MeasureHandle) -> Option<&Measure> {
        self.tables.get(h.table)?.measures.get(h.measure)
    }

    /// The hierarchy a handle points at, or `None` if either index is out of range.
    pub fn hierarchy(&self, h: HierarchyHandle) -> Option<&Hierarchy> {
        self.tables.get(h.table)?.hierarchies.get(h.hierarchy)
    }

    /// The shared M expression a handle points at, or `None` if the handle is stale.
    pub fn shared_expression(&self, h: ExpressionHandle) -> Option<&SharedExpression> {
        self.expressions.get(h.0)
    }

    /// The user-defined function a handle points at, or `None` if the handle is stale.
    pub fn function(&self, h: FunctionHandle) -> Option<&Function> {
        self.functions.get(h.0)
    }

    /// The stable graph-node identity of a resolved reference.
    ///
    /// Names come from the objects themselves, so the id carries the model's own
    /// casing for display; [`ObjectId`] still compares case-insensitively.
    pub fn object_id(&self, r: Resolved) -> Option<ObjectId> {
        match r {
            Resolved::Column(h) => {
                let table = self.tables.get(h.table)?;
                let column = table.columns.get(h.column)?;
                Some(ObjectId::Column {
                    table: NameKey::new(table.name.as_str()),
                    column: NameKey::new(column.name.as_str()),
                })
            }
            Resolved::Measure(h) => {
                let table = self.tables.get(h.table)?;
                let measure = table.measures.get(h.measure)?;
                Some(ObjectId::Measure {
                    table: NameKey::new(table.name.as_str()),
                    measure: NameKey::new(measure.name.as_str()),
                })
            }
        }
    }
}

/// Which property of its owner a DAX expression came from — model-side or
/// report-side.
///
/// The graph layer matches on this to decide what kind of edge a discovered
/// reference produces; the two enumerations ([`TabularDatabase::dax_expressions`]
/// and [`crate::report::ReportModel::dax_expressions`]) guarantee every variant
/// has exactly one production site.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DaxExpressionKind {
    /// A measure's own expression.
    Measure,
    /// A measure's dynamic format string.
    MeasureFormatString,
    /// A measure's detail-rows (drillthrough) expression.
    MeasureDetailRows,
    /// A KPI's target expression.
    KpiTarget,
    /// A KPI's status expression.
    KpiStatus,
    /// A KPI's trend expression.
    KpiTrend,
    /// A calculated column's expression.
    CalculatedColumn,
    /// The DAX partition expression that materializes a calculated table.
    CalculatedTable,
    /// An incremental refresh policy's change-detection expression (TOM
    /// pollingExpression): evaluated per partition at refresh time, so deleting
    /// what it references breaks refresh.
    ChangeDetection,
    /// A table's default detail-rows (drillthrough) expression.
    TableDetailRows,
    /// A role's row-level-security filter on one table.
    RlsFilter,
    /// A calculation item's expression.
    CalculationItem,
    /// A calculation item's dynamic format string.
    CalculationItemFormatString,
    /// A calculation group's no-selection expression.
    CalculationGroupNoSelection,
    /// A calculation group's no-selection dynamic format string.
    CalculationGroupNoSelectionFormatString,
    /// A calculation group's multiple-or-empty-selection expression.
    CalculationGroupMultipleOrEmptySelection,
    /// A calculation group's multiple-or-empty-selection dynamic format string.
    CalculationGroupMultipleOrEmptySelectionFormatString,
    /// A user-defined function's body.
    Function,
    /// A report-level measure's own expression (reportExtensions.json).
    ReportMeasure,
    /// A report-level measure's dynamic format string.
    ReportMeasureFormatString,
}

/// The model or report object an enumerated expression belongs to.
///
/// Names are borrowed from the AST, so enumerating a model's expressions
/// allocates nothing. Call [`to_object_id`](ExpressionOwner::to_object_id) to
/// materialize a graph node key — once per node the graph actually creates, rather
/// than once per expression.
///
/// The variants are exactly the objects that can own an expression, which is why
/// there is no hierarchy here: hierarchies reference columns but define no DAX.
/// The one report-side variant is the report-level measure, whose DAX body is an
/// expression source the model knows nothing about (see
/// [`crate::report::ReportModel::dax_expressions`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExpressionOwner<'a> {
    /// A table, owning its detail-rows expression.
    Table {
        /// Table name.
        table: &'a str,
    },
    /// A calculated column.
    Column {
        /// Owning table.
        table: &'a str,
        /// Column name.
        column: &'a str,
    },
    /// A measure, owning its expression, format string, detail rows, and KPI.
    Measure {
        /// Home table.
        table: &'a str,
        /// Measure name.
        measure: &'a str,
    },
    /// A partition, owning its M or DAX source query.
    Partition {
        /// Owning table.
        table: &'a str,
        /// Partition name.
        partition: &'a str,
    },
    /// A security role, owning its row-level-security filters.
    Role {
        /// Role name.
        role: &'a str,
    },
    /// A calculation item.
    CalculationItem {
        /// Calculation group table.
        table: &'a str,
        /// Calculation item name.
        item: &'a str,
    },
    /// A model-level shared M expression.
    Expression {
        /// Expression name.
        name: &'a str,
    },
    /// A user-defined DAX function.
    Function {
        /// Function name.
        name: &'a str,
    },
    /// A report-level measure (reportExtensions.json), owning its expression and
    /// dynamic format string. Lives in the report, not the model.
    ReportMeasure {
        /// Measure name, report-scoped.
        measure: &'a str,
    },
}

impl ExpressionOwner<'_> {
    /// The owner's stable graph-node identity, allocating the owned name keys.
    #[must_use]
    pub fn to_object_id(&self) -> ObjectId {
        match *self {
            ExpressionOwner::Table { table } => ObjectId::Table {
                table: NameKey::new(table),
            },
            ExpressionOwner::Column { table, column } => ObjectId::Column {
                table: NameKey::new(table),
                column: NameKey::new(column),
            },
            ExpressionOwner::Measure { table, measure } => ObjectId::Measure {
                table: NameKey::new(table),
                measure: NameKey::new(measure),
            },
            ExpressionOwner::Partition { table, partition } => ObjectId::Partition {
                table: NameKey::new(table),
                partition: NameKey::new(partition),
            },
            ExpressionOwner::Role { role } => ObjectId::Role {
                role: NameKey::new(role),
            },
            ExpressionOwner::CalculationItem { table, item } => ObjectId::CalculationItem {
                table: NameKey::new(table),
                item: NameKey::new(item),
            },
            ExpressionOwner::Expression { name } => ObjectId::Expression {
                name: NameKey::new(name),
            },
            ExpressionOwner::Function { name } => ObjectId::Function {
                name: NameKey::new(name),
            },
            ExpressionOwner::ReportMeasure { measure } => ObjectId::ReportMeasure {
                measure: NameKey::new(measure),
            },
        }
    }
}

/// Borrowed view of one DAX expression owned by a model object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DaxExpressionRef<'a> {
    /// The object the expression belongs to — the source node of any edge derived
    /// from references found in `text`.
    pub owner: ExpressionOwner<'a>,
    /// Which property of `owner` this expression is.
    pub kind: DaxExpressionKind,
    /// Associated model table. [`crate::dax::bind_expression`] derives the column scope for each reference.
    pub home_table: Option<&'a str>,
    /// The expression text, borrowed from the model.
    pub text: &'a str,
}

/// Borrowed view of one M expression owned by a model object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MExpressionRef<'a> {
    /// The object the expression belongs to: a partition or a shared expression.
    pub owner: ExpressionOwner<'a>,
    /// The expression text, borrowed from the model.
    pub text: &'a str,
}

impl TabularDatabase {
    /// Every DAX expression in the model, with its owner and home-table context.
    ///
    /// Order follows model order (tables, then each table's measures, columns,
    /// partitions, refresh-policy change detection, table-level expressions,
    /// calculation items and their group's selection expressions, then roles,
    /// then functions), so the result is deterministic for a given model and
    /// diffable across runs.
    ///
    /// Owners borrow their names, so this allocates only the returned `Vec`.
    #[must_use]
    pub fn dax_expressions(&self) -> Vec<DaxExpressionRef<'_>> {
        let mut out = Vec::new();

        for table in &self.tables {
            let home = Some(table.name.as_str());

            for measure in &table.measures {
                let owner = ExpressionOwner::Measure {
                    table: &table.name,
                    measure: &measure.name,
                };
                let kpi = measure.kpi.as_ref();
                let sources = [
                    (DaxExpressionKind::Measure, Some(&measure.expression)),
                    (
                        DaxExpressionKind::MeasureFormatString,
                        measure.format_string_expression.as_ref(),
                    ),
                    (
                        DaxExpressionKind::MeasureDetailRows,
                        measure.detail_rows_expression.as_ref(),
                    ),
                    (
                        DaxExpressionKind::KpiTarget,
                        kpi.and_then(|kpi| kpi.target_expression.as_ref()),
                    ),
                    (
                        DaxExpressionKind::KpiStatus,
                        kpi.and_then(|kpi| kpi.status_expression.as_ref()),
                    ),
                    (
                        DaxExpressionKind::KpiTrend,
                        kpi.and_then(|kpi| kpi.trend_expression.as_ref()),
                    ),
                ];
                for (kind, text) in sources {
                    if let Some(text) = text {
                        out.push(DaxExpressionRef {
                            owner,
                            kind,
                            home_table: home,
                            text,
                        });
                    }
                }
            }

            for column in &table.columns {
                if let ColumnKind::Calculated { expression } = &column.kind {
                    out.push(DaxExpressionRef {
                        owner: ExpressionOwner::Column {
                            table: &table.name,
                            column: &column.name,
                        },
                        kind: DaxExpressionKind::CalculatedColumn,
                        home_table: home,
                        text: expression,
                    });
                }
            }

            for partition in &table.partitions {
                if let PartitionSource::Calculated { expression } = &partition.source {
                    // The home table is the calculated table itself. Unqualified columns
                    // in a calculated-table expression usually belong to the source
                    // table, so this is conservative: it can only add candidate edges.
                    out.push(DaxExpressionRef {
                        owner: ExpressionOwner::Partition {
                            table: &table.name,
                            partition: &partition.name,
                        },
                        kind: DaxExpressionKind::CalculatedTable,
                        home_table: home,
                        text: expression,
                    });
                }
            }

            // A change-detection expression is evaluated per partition at refresh
            // time, so the policy references what deleting would break. The owner is
            // each partition the policy refreshes, which keeps the ordinary rule
            // intact: a dead table's policy keeps nothing alive.
            if let Some(text) = table
                .refresh_policy
                .as_ref()
                .and_then(|policy| policy.change_detection.as_ref())
            {
                for partition in &table.partitions {
                    out.push(DaxExpressionRef {
                        owner: ExpressionOwner::Partition {
                            table: &table.name,
                            partition: &partition.name,
                        },
                        kind: DaxExpressionKind::ChangeDetection,
                        home_table: home,
                        text,
                    });
                }
            }

            if let Some(text) = &table.detail_rows_expression {
                out.push(DaxExpressionRef {
                    owner: ExpressionOwner::Table { table: &table.name },
                    kind: DaxExpressionKind::TableDetailRows,
                    home_table: home,
                    text,
                });
            }

            if let Some(group) = &table.calculation_group {
                for item in &group.items {
                    let owner = ExpressionOwner::CalculationItem {
                        table: &table.name,
                        item: &item.name,
                    };
                    out.push(DaxExpressionRef {
                        owner,
                        kind: DaxExpressionKind::CalculationItem,
                        home_table: home,
                        text: item.expression.as_str(),
                    });
                    if let Some(text) = &item.format_string_expression {
                        out.push(DaxExpressionRef {
                            owner,
                            kind: DaxExpressionKind::CalculationItemFormatString,
                            home_table: home,
                            text,
                        });
                    }
                }

                // Group-level selection expressions. The calc group is a property of
                // its table in TOM, so — like detail rows — the table is the owner and
                // the kind is what discriminates.
                let group_owner = ExpressionOwner::Table { table: &table.name };
                let sources = [
                    (
                        DaxExpressionKind::CalculationGroupNoSelection,
                        group.no_selection_expression.as_ref(),
                    ),
                    (
                        DaxExpressionKind::CalculationGroupNoSelectionFormatString,
                        group.no_selection_format_string_expression.as_ref(),
                    ),
                    (
                        DaxExpressionKind::CalculationGroupMultipleOrEmptySelection,
                        group.multiple_or_empty_selection_expression.as_ref(),
                    ),
                    (
                        DaxExpressionKind::CalculationGroupMultipleOrEmptySelectionFormatString,
                        group
                            .multiple_or_empty_selection_format_string_expression
                            .as_ref(),
                    ),
                ];
                for (kind, text) in sources {
                    if let Some(text) = text {
                        out.push(DaxExpressionRef {
                            owner: group_owner,
                            kind,
                            home_table: home,
                            text,
                        });
                    }
                }
            }
        }

        for role in &self.roles {
            for permission in &role.table_permissions {
                if let Some(text) = &permission.filter_expression {
                    // The row context of an RLS filter is the table it is applied to,
                    // not anything owned by the role.
                    out.push(DaxExpressionRef {
                        owner: ExpressionOwner::Role { role: &role.name },
                        kind: DaxExpressionKind::RlsFilter,
                        home_table: Some(permission.table.as_str()),
                        text,
                    });
                }
            }
        }

        for function in &self.functions {
            // A function body has no row context of its own: unqualified `[Name]`
            // references inside it can only be measures.
            out.push(DaxExpressionRef {
                owner: ExpressionOwner::Function {
                    name: &function.name,
                },
                kind: DaxExpressionKind::Function,
                home_table: None,
                text: &function.expression,
            });
        }

        out
    }

    /// Every M expression: M partitions, a refresh policy's expressions, and
    /// shared model expressions.
    ///
    /// `Query` and `Other` partition sources are not M and are excluded. The
    /// policy's `sourceExpression` is M by definition; its change-detection
    /// expression is handed to both lexers — the M side resolves the tables and
    /// shared expressions it reads (polling by shared-query name is the
    /// documented custom pattern), while the DAX side ([`TabularDatabase::dax_expressions`])
    /// resolves its measure references.
    #[must_use]
    pub fn m_expressions(&self) -> Vec<MExpressionRef<'_>> {
        let mut out = Vec::new();

        for table in &self.tables {
            for partition in &table.partitions {
                if let PartitionSource::M { expression } = &partition.source {
                    out.push(MExpressionRef {
                        owner: ExpressionOwner::Partition {
                            table: &table.name,
                            partition: &partition.name,
                        },
                        text: expression,
                    });
                }
            }

            // Same per-partition ownership as the DAX side: the policy speaks
            // for the partitions it refreshes, and a partition that does not
            // exist cannot vouch for anything.
            if let Some(policy) = &table.refresh_policy {
                let texts = [
                    policy.source_expression.as_ref(),
                    policy.change_detection.as_ref(),
                ];
                for text in texts.into_iter().flatten() {
                    for partition in &table.partitions {
                        out.push(MExpressionRef {
                            owner: ExpressionOwner::Partition {
                                table: &table.name,
                                partition: &partition.name,
                            },
                            text,
                        });
                    }
                }
            }
        }

        for expression in &self.expressions {
            out.push(MExpressionRef {
                owner: ExpressionOwner::Expression {
                    name: &expression.name,
                },
                text: expression.expression.as_str(),
            });
        }

        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[test]
    fn attach_storage_matches_relationships_by_identity_and_skips_misses() {
        let sized = |bytes| {
            Some(StorageStats {
                bytes: Some(bytes),
                ..Default::default()
            })
        };
        let relationship = |to_column: &str, storage| Relationship {
            from_table: "Sales".to_string(),
            from_column: "DateKey".to_string(),
            to_table: "Date".to_string(),
            to_column: to_column.to_string(),
            storage,
            ..Default::default()
        };
        let source = TabularDatabase {
            relationships: vec![relationship("datekey", sized(64))],
            storage_bytes: Some(1024),
            ..Default::default()
        };
        let mut model = TabularDatabase {
            tables: vec![Table {
                name: "Sales".to_string(),
                ..Default::default()
            }],
            relationships: vec![relationship("DateKey", None), relationship("Key", None)],
            ..Default::default()
        };

        let coverage = model.attach_storage(&source);

        assert_eq!(model.relationships[0].storage, sized(64));
        assert_eq!(model.relationships[1].storage, None, "no guessing");
        assert_eq!(model.tables[0].storage, None);
        // Relationships attach but are not counted.
        assert_eq!(
            coverage,
            StorageCoverage {
                matched: 0,
                total: 1
            }
        );
    }

    fn table_id(table: &str) -> ObjectId {
        ObjectId::Table {
            table: NameKey::new(table),
        }
    }

    fn column_id(table: &str, column: &str) -> ObjectId {
        ObjectId::Column {
            table: NameKey::new(table),
            column: NameKey::new(column),
        }
    }

    fn measure_id(table: &str, measure: &str) -> ObjectId {
        ObjectId::Measure {
            table: NameKey::new(table),
            measure: NameKey::new(measure),
        }
    }

    fn partition_id(table: &str, partition: &str) -> ObjectId {
        ObjectId::Partition {
            table: NameKey::new(table),
            partition: NameKey::new(partition),
        }
    }

    fn calc_item_id(table: &str, item: &str) -> ObjectId {
        ObjectId::CalculationItem {
            table: NameKey::new(table),
            item: NameKey::new(item),
        }
    }

    fn expression_id(name: &str) -> ObjectId {
        ObjectId::Expression {
            name: NameKey::new(name),
        }
    }

    fn function_id(name: &str) -> ObjectId {
        ObjectId::Function {
            name: NameKey::new(name),
        }
    }

    fn role_id(role: &str) -> ObjectId {
        ObjectId::Role {
            role: NameKey::new(role),
        }
    }

    fn partition(name: &str, source: PartitionSource) -> Partition {
        Partition {
            mode: Default::default(),
            name: name.to_string(),
            source,
        }
    }

    /// `(kind, owner, home_table, text)` for every DAX expression, in order.
    fn dax_tuples(db: &TabularDatabase) -> Vec<(DaxExpressionKind, ObjectId, Option<&str>, &str)> {
        db.dax_expressions()
            .into_iter()
            .map(|e| (e.kind, e.owner.to_object_id(), e.home_table, e.text))
            .collect()
    }

    /// `(owner, text)` for every M expression, in order.
    fn m_tuples(db: &TabularDatabase) -> Vec<(ObjectId, &str)> {
        db.m_expressions()
            .into_iter()
            .map(|e| (e.owner.to_object_id(), e.text))
            .collect()
    }

    fn owners(db: &TabularDatabase) -> Vec<ObjectId> {
        dax_tuples(db)
            .into_iter()
            .map(|(_, owner, _, _)| owner)
            .collect()
    }

    /// Exercises every [`DaxExpressionKind`] exactly once, plus two objects that
    /// must contribute nothing on their own: a `Data` column and a metadata-only
    /// table permission. The M partition contributes no DAX of its own — its
    /// `ChangeDetection` entry is the refresh policy's, not the M query.
    fn every_kind_fixture() -> TabularDatabase {
        TabularDatabase {
            name: Some("Contoso".to_string()),
            tables: vec![
                Table {
                    name: "Sales".to_string(),
                    columns: vec![
                        Column {
                            name: "Amount".to_string(),
                            kind: ColumnKind::Data,
                            ..Default::default()
                        },
                        Column {
                            name: "Margin".to_string(),
                            kind: ColumnKind::Calculated {
                                expression: "'Sales'[Amount] * 0.2".to_string(),
                            },
                            ..Default::default()
                        },
                    ],
                    measures: vec![Measure {
                        lineage: Default::default(),
                        is_change_detection_measure: false,
                        incomplete_expression: false,
                        unknown_visibility: false,
                        bpa_ignored_rules: Vec::new(),
                        keep: None,
                        name: "Total Sales".to_string(),
                        expression: "SUM('Sales'[Amount])".to_string(),
                        is_hidden: false,
                        format_string_expression: Some("\"#,##0\"".to_string()),
                        detail_rows_expression: Some("SELECTCOLUMNS('Sales')".to_string()),
                        kpi: Some(Kpi {
                            target_expression: Some("[Budget]".to_string()),
                            status_expression: Some("IF([Total Sales] > 0, 1, -1)".to_string()),
                            trend_expression: Some("[Total Sales] - [Prior]".to_string()),
                        }),
                    }],
                    partitions: vec![partition(
                        "Sales-Part1",
                        PartitionSource::M {
                            expression: "let Source = Sql.Database() in Source".to_string(),
                        },
                    )],
                    refresh_policy: Some(RefreshPolicy {
                        policy_type: Some("basicRefreshPolicy".to_string()),
                        source_expression: Some(
                            "let Source = Sql.Database(Server, DB) in Source".to_string(),
                        ),
                        change_detection: Some(
                            "EVALUATE ROW(\"Bookmark\", [Total Sales])".to_string(),
                        ),
                    }),
                    detail_rows_expression: Some(
                        "SELECTCOLUMNS('Sales', \"A\", [Amount])".to_string(),
                    ),
                    ..Default::default()
                },
                Table {
                    name: "Top Products".to_string(),
                    partitions: vec![partition(
                        "Top Products",
                        PartitionSource::Calculated {
                            expression: "TOPN(10, 'Product', [Total Sales])".to_string(),
                        },
                    )],
                    ..Default::default()
                },
                Table {
                    name: "Time Intelligence".to_string(),
                    calculation_group: Some(CalculationGroup {
                        incomplete_items: false,
                        items: vec![CalculationItem {
                            keep: None,
                            name: "YTD".to_string(),
                            expression: "TOTALYTD(SELECTEDMEASURE(), 'Date'[Date])".to_string(),
                            format_string_expression: Some("\"#,##0;;\"".to_string()),
                        }],
                        no_selection_expression: Some("SELECTEDMEASURE()".to_string()),
                        no_selection_format_string_expression: Some(
                            "SELECTEDMEASUREFORMATSTRING()".to_string(),
                        ),
                        multiple_or_empty_selection_expression: Some(
                            "ERROR(\"Pick one item\")".to_string(),
                        ),
                        multiple_or_empty_selection_format_string_expression: Some(
                            "\"General\"".to_string(),
                        ),
                    }),
                    ..Default::default()
                },
            ],
            functions: vec![Function {
                keep: None,
                name: "Sales.NetPrice".to_string(),
                expression: "(price: SCALAR) => price * (1 - [Discount Pct])".to_string(),
                is_hidden: false,
            }],
            roles: vec![Role {
                name: "Reader".to_string(),
                table_permissions: vec![
                    TablePermission {
                        table: "Sales".to_string(),
                        filter_expression: Some("'Sales'[Amount] > 0".to_string()),
                    },
                    TablePermission {
                        table: "Top Products".to_string(),
                        filter_expression: None,
                    },
                ],
                column_permissions: vec![ColumnPermission {
                    table: "Sales".to_string(),
                    column: "Margin".to_string(),
                    metadata_permission: Some(MetadataPermission::Denied),
                }],
            }],
            ..Default::default()
        }
    }

    fn m_fixture() -> TabularDatabase {
        TabularDatabase {
            tables: vec![Table {
                name: "Sales".to_string(),
                partitions: vec![
                    partition(
                        "Sales-M",
                        PartitionSource::M {
                            expression: "let Source = Sql.Database(Server) in Source".to_string(),
                        },
                    ),
                    partition(
                        "Sales-Native",
                        PartitionSource::Query {
                            query: "SELECT * FROM dbo.Sales".to_string(),
                        },
                    ),
                    partition(
                        "Sales-Lake",
                        PartitionSource::Other {
                            kind: Some("entity".to_string()),
                        },
                    ),
                ],
                ..Default::default()
            }],
            expressions: vec![
                SharedExpression {
                    name: "Server".to_string(),
                    expression: "\"contoso.database.windows.net\"".to_string(),
                    ..Default::default()
                },
                SharedExpression {
                    name: "Database".to_string(),
                    expression: "\"AdventureWorks\"".to_string(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    mod expression_views {
        use super::*;

        /// Both expression views must stay `Copy`, which is only possible while every
        /// field borrows. It is the structural guarantee that enumerating a model's
        /// expressions allocates nothing but the returned `Vec` — adding an owned
        /// field (an `ObjectId`, a `String`) breaks this and reintroduces a
        /// per-expression allocation on the graph layer's hot path.
        #[test]
        fn are_copy_so_enumeration_borrows_everything() {
            fn assert_copy<T: Copy>() {}
            assert_copy::<DaxExpressionRef<'_>>();
            assert_copy::<MExpressionRef<'_>>();
            assert_copy::<ExpressionOwner<'_>>();
        }
    }

    /// A calculated table is one whose partition source is DAX. There is no flag in
    /// TOM and none here, so every other source kind — including ones this crate does
    /// not recognize — must read as not calculated.
    mod is_calculated {
        use super::*;

        fn table_with(source: Option<PartitionSource>) -> Table {
            Table {
                name: "Anything".to_string(),
                partitions: source.into_iter().map(|s| partition("P", s)).collect(),
                ..Default::default()
            }
        }

        #[rstest]
        #[case::dax_partition(
            Some(PartitionSource::Calculated { expression: "TOPN(10, 'Sales')".to_string() }),
            true
        )]
        #[case::m_partition(
            Some(PartitionSource::M { expression: "let Source = Sql.Database() in Source".to_string() }),
            false
        )]
        #[case::native_query(
            Some(PartitionSource::Query { query: "SELECT * FROM dbo.Sales".to_string() }),
            false
        )]
        #[case::direct_lake_entity(
            Some(PartitionSource::Other { kind: Some("entity".to_string()) }),
            false
        )]
        #[case::unknown_future_source(Some(PartitionSource::Other { kind: None }), false)]
        #[case::no_partitions(None, false)]
        fn follows_the_partition_source(
            #[case] source: Option<PartitionSource>,
            #[case] expected: bool,
        ) {
            assert_eq!(table_with(source).is_calculated(), expected);
        }

        #[test]
        fn is_true_when_only_one_of_several_partitions_is_dax() {
            let mixed = Table {
                name: "Sales".to_string(),
                partitions: vec![
                    partition(
                        "Sales-2023",
                        PartitionSource::Query {
                            query: "SELECT * FROM dbo.Sales".to_string(),
                        },
                    ),
                    partition(
                        "Sales-2024",
                        PartitionSource::Calculated {
                            expression: "FILTER('Raw', TRUE())".to_string(),
                        },
                    ),
                ],
                ..Default::default()
            };

            assert!(
                mixed.is_calculated(),
                "one DAX partition makes the table calculated"
            );
        }
    }

    mod defaults {
        use super::*;

        /// TMDL omits the flag for active relationships, so a relationship built
        /// field-by-field must come out active. A derived `Default` would silently
        /// make every one of them inactive.
        #[test]
        fn a_relationship_is_active() {
            assert!(Relationship::default().is_active);
        }

        #[test]
        fn a_relationship_has_no_other_content() {
            assert_eq!(
                Relationship::default(),
                Relationship {
                    keep: None,
                    name: None,
                    from_table: String::new(),
                    from_column: String::new(),
                    to_table: String::new(),
                    to_column: String::new(),
                    is_active: true,
                    filtering: Default::default(),
                    security_filter: SecurityFilter::Single,
                    rely_on_referential_integrity: false,
                    storage: None,
                }
            );
        }

        /// An unparsed source must never be mistaken for a query language, or schema
        /// drift would feed junk to the DAX lexer.
        #[test]
        fn a_partition_source_is_other_with_no_kind() {
            assert_eq!(
                PartitionSource::default(),
                PartitionSource::Other { kind: None }
            );
        }

        #[test]
        fn a_partition_carries_the_default_source() {
            assert_eq!(
                Partition::default().source,
                PartitionSource::Other { kind: None }
            );
        }

        #[test]
        fn a_column_kind_is_data() {
            assert_eq!(ColumnKind::default(), ColumnKind::Data);
        }

        #[test]
        fn a_column_carries_the_default_kind() {
            assert_eq!(Column::default().kind, ColumnKind::Data);
        }
    }

    mod dax_expressions {
        use super::*;

        #[test]
        fn enumerates_every_kind_with_exact_owner_home_and_text() {
            let db = every_kind_fixture();

            assert_eq!(
                dax_tuples(&db),
                vec![
                    (
                        DaxExpressionKind::Measure,
                        measure_id("Sales", "Total Sales"),
                        Some("Sales"),
                        "SUM('Sales'[Amount])",
                    ),
                    (
                        DaxExpressionKind::MeasureFormatString,
                        measure_id("Sales", "Total Sales"),
                        Some("Sales"),
                        "\"#,##0\"",
                    ),
                    (
                        DaxExpressionKind::MeasureDetailRows,
                        measure_id("Sales", "Total Sales"),
                        Some("Sales"),
                        "SELECTCOLUMNS('Sales')",
                    ),
                    (
                        DaxExpressionKind::KpiTarget,
                        measure_id("Sales", "Total Sales"),
                        Some("Sales"),
                        "[Budget]",
                    ),
                    (
                        DaxExpressionKind::KpiStatus,
                        measure_id("Sales", "Total Sales"),
                        Some("Sales"),
                        "IF([Total Sales] > 0, 1, -1)",
                    ),
                    (
                        DaxExpressionKind::KpiTrend,
                        measure_id("Sales", "Total Sales"),
                        Some("Sales"),
                        "[Total Sales] - [Prior]",
                    ),
                    (
                        DaxExpressionKind::CalculatedColumn,
                        column_id("Sales", "Margin"),
                        Some("Sales"),
                        "'Sales'[Amount] * 0.2",
                    ),
                    (
                        DaxExpressionKind::ChangeDetection,
                        partition_id("Sales", "Sales-Part1"),
                        Some("Sales"),
                        "EVALUATE ROW(\"Bookmark\", [Total Sales])",
                    ),
                    (
                        DaxExpressionKind::TableDetailRows,
                        table_id("Sales"),
                        Some("Sales"),
                        "SELECTCOLUMNS('Sales', \"A\", [Amount])",
                    ),
                    (
                        DaxExpressionKind::CalculatedTable,
                        partition_id("Top Products", "Top Products"),
                        Some("Top Products"),
                        "TOPN(10, 'Product', [Total Sales])",
                    ),
                    (
                        DaxExpressionKind::CalculationItem,
                        calc_item_id("Time Intelligence", "YTD"),
                        Some("Time Intelligence"),
                        "TOTALYTD(SELECTEDMEASURE(), 'Date'[Date])",
                    ),
                    (
                        DaxExpressionKind::CalculationItemFormatString,
                        calc_item_id("Time Intelligence", "YTD"),
                        Some("Time Intelligence"),
                        "\"#,##0;;\"",
                    ),
                    (
                        DaxExpressionKind::CalculationGroupNoSelection,
                        table_id("Time Intelligence"),
                        Some("Time Intelligence"),
                        "SELECTEDMEASURE()",
                    ),
                    (
                        DaxExpressionKind::CalculationGroupNoSelectionFormatString,
                        table_id("Time Intelligence"),
                        Some("Time Intelligence"),
                        "SELECTEDMEASUREFORMATSTRING()",
                    ),
                    (
                        DaxExpressionKind::CalculationGroupMultipleOrEmptySelection,
                        table_id("Time Intelligence"),
                        Some("Time Intelligence"),
                        "ERROR(\"Pick one item\")",
                    ),
                    (
                        DaxExpressionKind::CalculationGroupMultipleOrEmptySelectionFormatString,
                        table_id("Time Intelligence"),
                        Some("Time Intelligence"),
                        "\"General\"",
                    ),
                    (
                        DaxExpressionKind::RlsFilter,
                        role_id("Reader"),
                        Some("Sales"),
                        "'Sales'[Amount] > 0",
                    ),
                    (
                        DaxExpressionKind::Function,
                        function_id("Sales.NetPrice"),
                        None,
                        "(price: SCALAR) => price * (1 - [Discount Pct])",
                    ),
                ]
            );
        }

        #[test]
        fn enumerates_one_expression_per_populated_site() {
            assert_eq!(dax_tuples(&every_kind_fixture()).len(), 18);
        }

        /// `ObjectId` equality is case-insensitive, so the tuple assertion above
        /// cannot catch an owner built from a lowercased or rewritten name.
        #[test]
        fn owners_preserve_source_casing() {
            let db = every_kind_fixture();
            let displayed: Vec<String> = owners(&db).iter().map(ObjectId::to_string).collect();

            assert_eq!(
                displayed,
                vec![
                    "'Sales'[Total Sales]",
                    "'Sales'[Total Sales]",
                    "'Sales'[Total Sales]",
                    "'Sales'[Total Sales]",
                    "'Sales'[Total Sales]",
                    "'Sales'[Total Sales]",
                    "'Sales'[Margin]",
                    "partition 'Sales'[Sales-Part1]",
                    "table 'Sales'",
                    "partition 'Top Products'[Top Products]",
                    "calculation item 'Time Intelligence'[YTD]",
                    "calculation item 'Time Intelligence'[YTD]",
                    "table 'Time Intelligence'",
                    "table 'Time Intelligence'",
                    "table 'Time Intelligence'",
                    "table 'Time Intelligence'",
                    "role 'Reader'",
                    "function 'Sales.NetPrice'",
                ]
            );
        }

        #[rstest]
        #[case::a_data_column(column_id("Sales", "Amount"))]
        fn excludes(#[case] unwanted: ObjectId) {
            let db = every_kind_fixture();

            assert!(
                !owners(&db).contains(&unwanted),
                "{unwanted} owns no DAX and must not be enumerated"
            );
        }

        #[test]
        fn excludes_m_partition_text() {
            let db = every_kind_fixture();

            assert!(
                !dax_tuples(&db)
                    .iter()
                    .any(|(_, _, _, text)| text.starts_with("let Source")),
                "an M query must never be handed to the DAX lexer"
            );
        }

        /// The policy speaks for each partition it refreshes: the same text is
        /// enumerated once per partition, under that partition's owner.
        #[test]
        fn a_change_detection_expression_is_emitted_once_per_partition() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    partitions: vec![
                        partition(
                            "Sales-2023",
                            PartitionSource::M {
                                expression: "let Source = 1 in Source".to_string(),
                            },
                        ),
                        partition(
                            "Sales-2024",
                            PartitionSource::M {
                                expression: "let Source = 2 in Source".to_string(),
                            },
                        ),
                    ],
                    refresh_policy: Some(RefreshPolicy {
                        change_detection: Some("[Total Sales]".to_string()),
                        ..Default::default()
                    }),
                    ..Default::default()
                }],
                ..Default::default()
            };

            let found = dax_tuples(&db);
            assert_eq!(found.len(), 2);
            assert!(found.iter().all(|(kind, _, _, text)| *kind
                == DaxExpressionKind::ChangeDetection
                && *text == "[Total Sales]"));
            let owners: Vec<ObjectId> = found.into_iter().map(|(_, owner, _, _)| owner).collect();
            assert!(owners.contains(&partition_id("Sales", "Sales-2023")));
            assert!(owners.contains(&partition_id("Sales", "Sales-2024")));
        }

        /// A policy on a partition-less table has nothing to vouch for.
        #[test]
        fn a_change_detection_expression_without_partitions_is_not_emitted() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    refresh_policy: Some(RefreshPolicy {
                        change_detection: Some("[Total Sales]".to_string()),
                        ..Default::default()
                    }),
                    ..Default::default()
                }],
                ..Default::default()
            };

            assert_eq!(db.dax_expressions().len(), 0);
        }

        /// The fixture's role filters one table and holds metadata-only permission on
        /// another; only the filtered one is an expression.
        #[test]
        fn emits_one_filter_for_a_role_with_one_filtered_permission() {
            let db = every_kind_fixture();

            assert_eq!(
                dax_tuples(&db)
                    .iter()
                    .filter(|(kind, _, _, _)| *kind == DaxExpressionKind::RlsFilter)
                    .count(),
                1
            );
        }

        #[test]
        fn excludes_metadata_only_permissions() {
            let db = every_kind_fixture();

            assert!(
                !dax_tuples(&db).iter().any(|(kind, _, home, _)| {
                    *kind == DaxExpressionKind::RlsFilter && *home == Some("Top Products")
                }),
                "a permission with no filter expression contributes nothing"
            );
        }

        #[test]
        fn is_empty_for_a_model_with_no_dax() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    columns: vec![Column {
                        name: "Amount".to_string(),
                        ..Default::default()
                    }],
                    partitions: vec![partition(
                        "Sales",
                        PartitionSource::M {
                            expression: "let Source = 1 in Source".to_string(),
                        },
                    )],
                    ..Default::default()
                }],
                ..Default::default()
            };

            assert_eq!(db.dax_expressions().len(), 0);
        }

        /// Order is model order, so a run is deterministic and diffable.
        #[test]
        fn preserves_model_order_within_a_table() {
            let db = every_kind_fixture();
            let kinds: Vec<DaxExpressionKind> =
                db.dax_expressions().iter().map(|e| e.kind).collect();

            assert_eq!(
                kinds,
                vec![
                    DaxExpressionKind::Measure,
                    DaxExpressionKind::MeasureFormatString,
                    DaxExpressionKind::MeasureDetailRows,
                    DaxExpressionKind::KpiTarget,
                    DaxExpressionKind::KpiStatus,
                    DaxExpressionKind::KpiTrend,
                    DaxExpressionKind::CalculatedColumn,
                    DaxExpressionKind::ChangeDetection,
                    DaxExpressionKind::TableDetailRows,
                    DaxExpressionKind::CalculatedTable,
                    DaxExpressionKind::CalculationItem,
                    DaxExpressionKind::CalculationItemFormatString,
                    DaxExpressionKind::CalculationGroupNoSelection,
                    DaxExpressionKind::CalculationGroupNoSelectionFormatString,
                    DaxExpressionKind::CalculationGroupMultipleOrEmptySelection,
                    DaxExpressionKind::CalculationGroupMultipleOrEmptySelectionFormatString,
                    DaxExpressionKind::RlsFilter,
                    DaxExpressionKind::Function,
                ]
            );
        }

        #[test]
        fn follows_table_and_measure_declaration_order() {
            let measure = |name: &str, expression: &str| Measure {
                name: name.to_string(),
                expression: expression.to_string(),
                ..Default::default()
            };
            let db = TabularDatabase {
                tables: vec![
                    Table {
                        name: "Zebra".to_string(),
                        measures: vec![measure("M2", "2"), measure("M1", "1")],
                        ..Default::default()
                    },
                    Table {
                        name: "Apple".to_string(),
                        measures: vec![measure("M3", "3")],
                        ..Default::default()
                    },
                ],
                ..Default::default()
            };

            let found: Vec<(ObjectId, &str)> = db
                .dax_expressions()
                .into_iter()
                .map(|e| (e.owner.to_object_id(), e.text))
                .collect();

            assert_eq!(
                found,
                vec![
                    (measure_id("Zebra", "M2"), "2"),
                    (measure_id("Zebra", "M1"), "1"),
                    (measure_id("Apple", "M3"), "3"),
                ]
            );
        }
    }

    mod m_expressions {
        use super::*;

        #[test]
        fn covers_m_partitions_and_shared_expressions_with_exact_owner_and_text() {
            let db = m_fixture();

            assert_eq!(
                m_tuples(&db),
                vec![
                    (
                        partition_id("Sales", "Sales-M"),
                        "let Source = Sql.Database(Server) in Source",
                    ),
                    (expression_id("Server"), "\"contoso.database.windows.net\""),
                    (expression_id("Database"), "\"AdventureWorks\""),
                ]
            );
        }

        #[rstest]
        #[case::a_native_query_partition(partition_id("Sales", "Sales-Native"))]
        #[case::an_unrecognized_source_partition(partition_id("Sales", "Sales-Lake"))]
        fn excludes(#[case] unwanted: ObjectId) {
            let db = m_fixture();

            assert!(
                !m_tuples(&db)
                    .into_iter()
                    .any(|(owner, _)| owner == unwanted),
                "{unwanted} holds no M and must not be enumerated"
            );
        }

        /// A native query is neither M nor DAX, so it reaches no lexer at all.
        #[test]
        fn leaves_native_query_partitions_out_of_the_dax_enumeration_too() {
            assert_eq!(m_fixture().dax_expressions().len(), 0);
        }

        #[test]
        fn is_empty_for_a_model_with_no_m() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Top Products".to_string(),
                    partitions: vec![partition(
                        "Top Products",
                        PartitionSource::Calculated {
                            expression: "TOPN(10, 'Product')".to_string(),
                        },
                    )],
                    ..Default::default()
                }],
                ..Default::default()
            };

            assert_eq!(db.m_expressions().len(), 0);
        }

        /// The policy's expressions ride the M pipeline per partition: the
        /// source names the query pipeline it partitions, change detection may
        /// name the shared query it polls. Change detection is deliberately
        /// double-tracked — the DAX side resolves its measure references.
        #[test]
        fn refresh_policy_expressions_flow_through_the_m_enumeration() {
            let db = every_kind_fixture();

            assert_eq!(
                m_tuples(&db),
                vec![
                    (
                        partition_id("Sales", "Sales-Part1"),
                        "let Source = Sql.Database() in Source",
                    ),
                    (
                        partition_id("Sales", "Sales-Part1"),
                        "let Source = Sql.Database(Server, DB) in Source",
                    ),
                    (
                        partition_id("Sales", "Sales-Part1"),
                        "EVALUATE ROW(\"Bookmark\", [Total Sales])",
                    ),
                ]
            );
        }
    }
}
