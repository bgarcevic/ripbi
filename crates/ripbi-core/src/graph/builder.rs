//! The edge catalog: how the dependency graph is constructed from the model and
//! report ASTs.
//!
//! Everything flows through the sanctioned enumerations —
//! [`TabularDatabase::dax_expressions`], [`TabularDatabase::m_expressions`],
//! [`ReportModel::bindings`], [`ReportModel::dax_expressions`], and fully stale
//! bookmarks' saved bindings. Live bindings are roots; stale bookmark fields
//! are explanation-only edges.
//!
//! Resolution follows the conservatism rule: an unqualified `[Name]` keeps every
//! candidate alive (never [`UnqualifiedMatches::primary`]), and beyond the
//! binder's own answers a qualified `'Table'[Name]` also keeps a same-named
//! hierarchy and calculation item alive. A qualified reference that matches
//! nothing keeps its qualifying table alive — the nearest resolvable candidate
//! the written form asserts. All of these can only over-mark usage, which is
//! the safe direction.

use std::collections::{HashMap, HashSet};

use petgraph::graph::{DiGraph, NodeIndex};

use crate::dax::{self, RawRef, unescape_name};
use crate::identity::{BookmarkKey, NameKey, ObjectId, fold_name};
use crate::model::index::{ModelIndex, Resolved, UnqualifiedMatches};
use crate::model::{
    ColumnKind, DaxExpressionRef, Hierarchy, HierarchyRef, PartitionSource, Relationship,
    RelationshipColumns, Table, TabularDatabase, Variation,
};
use crate::report::{BindingKind, Bookmark, FieldTarget, Page, ReportKind, ReportModel};

use super::broken::{self, BrokenBinding, BrokenReason};
use super::provenance::{BindingEdge, BindingSite, Provenance, SiteLabels, StructuralEdge};
use super::{DependencyGraph, FilterFlow, KeptObject};

/// Assembles the graph for one model and every report sharing it. Never fails:
/// resolution misses are data (an edge that cannot be created is skipped), and
/// an empty report slice leaves every model object unused.
pub(in crate::graph) fn build(db: &TabularDatabase, reports: &[&ReportModel]) -> DependencyGraph {
    let index = ModelIndex::build(db);
    let mut builder = Builder {
        graph: DiGraph::new(),
        nodes: HashMap::new(),
        edges: HashSet::new(),
        roots: Vec::new(),
        root_index: HashMap::new(),
        visual_roots: HashMap::new(),
        m_named: HashMap::new(),
        broken: Vec::new(),
        broken_artifacts: broken::broken_artifacts(db, reports, &index),
        kept: db
            .kept_objects()
            .into_iter()
            .map(|(id, reason)| KeptObject {
                id,
                reason: reason.to_string(),
            })
            .collect(),
        change_detection_measures: Vec::new(),
        filter_flows: Vec::new(),
        unknown_rows: Vec::new(),
    };

    builder.add_model_objects(db, reports);
    builder.add_structural_edges(db, &index);
    builder.add_dax_edges(db, &index, reports);
    builder.add_m_edges(db, &index);
    for (report_index, report) in reports.iter().enumerate() {
        builder.add_paginated_objects(report);
        builder.add_roots(db, &index, report, report_index);
        builder.add_code_roots(db, &index, report, report_index);
        for field in &report.external_fields {
            let target = field.id();
            if !builder.nodes.contains_key(&target) {
                continue;
            }
            let provenance = Provenance::Binding(Box::new(BindingEdge {
                report: report.name.as_ref().map(NameKey::new),
                kind: BindingSite::Code {
                    file: field.evidence.clone(),
                    line: 1,
                    connector: None,
                    inferred: false,
                    possible: field.possible,
                },
                page: None,
                visual: None,
                bookmark: None,
                mobile: false,
                labels: SiteLabels::default(),
            }));
            builder.root(target.clone(), provenance.clone());
            builder.add_selection_edges(db, &target, provenance);
        }
        builder.add_query_roots(db, &index, report);
        builder.add_stale_bookmark_edges(db, &index, report, report_index);
    }

    builder.finish()
}

mod paginated;

/// One in-progress graph: the petgraph itself, the node-key index, the dedup
/// set, and the reachability roots.
struct Builder {
    graph: DiGraph<ObjectId, Provenance>,
    nodes: HashMap<ObjectId, NodeIndex>,
    edges: HashSet<(NodeIndex, NodeIndex, Provenance)>,
    roots: Vec<(ObjectId, Provenance)>,
    root_index: HashMap<(ObjectId, Provenance), usize>,
    visual_roots: HashMap<NodeIndex, Vec<(usize, usize)>>,
    /// Model measures carrying the marker referenced implicitly by a CDM page.
    change_detection_measures: Vec<ObjectId>,
    /// Columns named by M expressions — the supply chain, deliberately not
    /// edges. Key: the column. Value: the expressions that name it.
    m_named: HashMap<ObjectId, Vec<ObjectId>>,
    /// Report bindings whose written reference resolves to nothing, or lands
    /// on a broken artifact — the `broken_visual` findings (issue #60).
    broken: Vec<BrokenBinding>,
    /// Model and report artifacts with missing fields or invalid function arguments.
    broken_artifacts: HashMap<broken::ArtifactKey, broken::ArtifactErrors>,
    /// The objects a `ripbi_keep` annotation keeps: roots beside the report
    /// bindings (issue #151).
    kept: Vec<KeptObject>,
    /// The direction filters travel along each relationship, between table
    /// nodes — what bridge-table detection walks.
    filter_flows: Vec<FilterFlow>,
    unknown_rows: Vec<super::UnknownRowSource>,
}

impl Builder {
    /// The node for `id`, creating it on first use. Every model object is
    /// pre-created by [`Builder::add_model_objects`], so this only backfills
    /// edge endpoints that resolve late.
    fn node(&mut self, id: &ObjectId) -> NodeIndex {
        if let Some(&index) = self.nodes.get(id) {
            return index;
        }
        let index = self.graph.add_node(id.clone());
        self.nodes.insert(id.clone(), index);
        index
    }

    /// Adds `from → to` with its provenance. Identical triples are deduped —
    /// an expression referencing the same column twice is one edge — while
    /// distinct provenance for the same pair is kept as parallel edges.
    /// Self-references keep nothing alive and are dropped.
    fn edge(&mut self, from: &ObjectId, to: &ObjectId, provenance: Provenance) {
        if from == to {
            return;
        }
        let source = self.node(from);
        let target = self.node(to);
        if self.edges.insert((source, target, provenance.clone())) {
            self.graph.add_edge(source, target, provenance);
        }
    }

    /// Records a reachability root. Report sites (visuals, pages, bookmarks) are
    /// not model objects, so roots live beside the object-to-object edges with
    /// their binding provenance.
    fn root(&mut self, target: ObjectId, provenance: Provenance) -> usize {
        *self
            .root_index
            .entry((target.clone(), provenance.clone()))
            .or_insert_with(|| {
                let index = self.roots.len();
                self.roots.push((target, provenance));
                index
            })
    }

    fn finish(self) -> DependencyGraph {
        let mut broken = self.broken;
        broken.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
        broken.dedup_by(|a, b| a == b);
        let mut artifacts: Vec<broken::BrokenArtifact> = self
            .broken_artifacts
            .into_iter()
            .map(|(key, errors)| broken::BrokenArtifact {
                id: key.id,
                report_index: key.report_index,
                unresolved_references: errors.missing,
                invalid_arguments: errors.arguments,
                visual_only_functions: errors.visual_only_functions,
            })
            .collect();
        artifacts.sort_by(|a, b| {
            a.report_index
                .cmp(&b.report_index)
                .then_with(|| a.id.cmp(&b.id))
        });
        let mut graph = DependencyGraph::assemble(
            self.graph,
            self.nodes,
            self.roots,
            self.m_named,
            broken,
            artifacts,
            self.kept,
        );
        graph.visual_roots = self.visual_roots;
        graph.unknown_row_sources = self.unknown_rows;
        graph.unknown_row_sources.sort();
        graph.unknown_row_sources.dedup();
        graph.filter_flows = self.filter_flows;
        graph
    }

    /// Pre-creates a node for every model and report object, so isolated
    /// objects — a table nothing references, a function nobody calls — still
    /// exist in the graph and can be reported unused.
    fn add_model_objects(&mut self, db: &TabularDatabase, reports: &[&ReportModel]) {
        for table in &db.tables {
            let table_name = NameKey::new(&table.name);
            self.node(&ObjectId::Table {
                table: table_name.clone(),
            });
            for column in &table.columns {
                self.node(&ObjectId::Column {
                    table: table_name.clone(),
                    column: NameKey::new(&column.name),
                });
            }
            for measure in &table.measures {
                let id = ObjectId::Measure {
                    table: table_name.clone(),
                    measure: NameKey::new(&measure.name),
                };
                self.node(&id);
                if measure.is_change_detection_measure {
                    self.change_detection_measures.push(id);
                }
            }
            for partition in &table.partitions {
                self.node(&ObjectId::Partition {
                    table: table_name.clone(),
                    partition: NameKey::new(&partition.name),
                });
            }
            for hierarchy in &table.hierarchies {
                self.node(&ObjectId::Hierarchy {
                    table: table_name.clone(),
                    hierarchy: NameKey::new(&hierarchy.name),
                });
            }
            if let Some(group) = &table.calculation_group {
                for item in &group.items {
                    self.node(&ObjectId::CalculationItem {
                        table: table_name.clone(),
                        item: NameKey::new(&item.name),
                    });
                }
            }
        }
        for relationship in &db.relationships {
            self.node(&relationship_node_id(relationship));
        }
        for role in &db.roles {
            self.node(&ObjectId::Role {
                role: NameKey::new(&role.name),
            });
        }
        for expression in &db.expressions {
            self.node(&ObjectId::Expression {
                name: NameKey::new(&expression.name),
            });
        }
        for function in &db.functions {
            self.node(&ObjectId::Function {
                name: NameKey::new(&function.name),
            });
        }
        for (report_index, report) in reports.iter().enumerate() {
            for measure in &report.measures {
                self.node(&ObjectId::ReportMeasure {
                    measure: measure.name.clone(),
                });
            }
            for bookmark in &report.bookmarks {
                if bookmark.is_fully_stale() {
                    self.node(&bookmark_id(report_index, bookmark));
                }
            }
        }
    }

    /// The structural edges: containment and engine-managed liveness that flows
    /// with no written reference anywhere.
    fn add_structural_edges(&mut self, db: &TabularDatabase, index: &ModelIndex) {
        for table in &db.tables {
            let table_name = NameKey::new(&table.name);
            let table_id = ObjectId::Table {
                table: table_name.clone(),
            };

            for column in &table.columns {
                let column_id = ObjectId::Column {
                    table: table_name.clone(),
                    column: NameKey::new(&column.name),
                };
                // A used column keeps its table alive.
                self.edge(&column_id, &table_id, member());

                if column.is_key {
                    self.edge(
                        &table_id,
                        &column_id,
                        Provenance::Structural {
                            role: StructuralEdge::ModelKey,
                        },
                    );
                }
                if column.is_default_label {
                    self.edge(
                        &table_id,
                        &column_id,
                        Provenance::Structural {
                            role: StructuralEdge::DefaultRowLabel,
                        },
                    );
                }

                // Columns materialized by the table's own DAX cannot be dropped
                // independently of it.
                if column.kind == ColumnKind::CalculatedTableColumn {
                    self.edge(&table_id, &column_id, engine_managed());
                }
                // A used column keeps its sort-by and group-by columns alive.
                if let Some(target) = column
                    .sort_by_column
                    .as_deref()
                    .and_then(|sort| same_table_column(table, sort))
                {
                    self.edge(&column_id, &target, sort_by());
                }
                for group in &column.group_by_columns {
                    if let Some(target) = same_table_column(table, group) {
                        self.edge(&column_id, &target, group_by());
                    }
                }
            }

            // A calculation group's columns (its field and ordinal columns) are
            // engine-managed like calculated-table columns, and a used
            // calculation item keeps the group's table alive.
            if let Some(group) = &table.calculation_group {
                for column in &table.columns {
                    self.edge(
                        &table_id,
                        &ObjectId::Column {
                            table: table_name.clone(),
                            column: NameKey::new(&column.name),
                        },
                        engine_managed(),
                    );
                }
                for item in &group.items {
                    self.edge(
                        &ObjectId::CalculationItem {
                            table: table_name.clone(),
                            item: NameKey::new(&item.name),
                        },
                        &table_id,
                        member(),
                    );
                }
            }
            for calendar in &table.calendars {
                for name in &calendar.columns {
                    if let Some(target) = same_table_column(table, name) {
                        self.edge(&table_id, &target, engine_managed());
                    }
                }
            }

            for measure in &table.measures {
                self.edge(
                    &ObjectId::Measure {
                        table: table_name.clone(),
                        measure: NameKey::new(&measure.name),
                    },
                    &table_id,
                    member(),
                );
            }
            // A used table loads through its partitions.
            for partition in &table.partitions {
                let partition_id = ObjectId::Partition {
                    table: table_name.clone(),
                    partition: NameKey::new(&partition.name),
                };
                self.edge(&table_id, &partition_id, table_partition());
                if let PartitionSource::Entity { expression_source } = &partition.source {
                    let source = ObjectId::Expression {
                        name: NameKey::new(expression_source),
                    };
                    if self.nodes.contains_key(&source) {
                        self.edge(
                            &partition_id,
                            &source,
                            Provenance::Structural {
                                role: StructuralEdge::PartitionExpressionSource,
                            },
                        );
                    }
                }
            }
            for hierarchy in &table.hierarchies {
                let hierarchy_id = ObjectId::Hierarchy {
                    table: table_name.clone(),
                    hierarchy: NameKey::new(&hierarchy.name),
                };
                // A used hierarchy keeps its table alive…
                self.edge(&hierarchy_id, &table_id, member());
                // …and drills down through its levels' columns.
                for level in &hierarchy.levels {
                    if let Some(target) = same_table_column(table, &level.column) {
                        self.edge(&hierarchy_id, &target, hierarchy_level());
                    }
                }
            }
        }

        for rel in &db.relationships {
            let id = relationship_node_id(rel);
            let from = endpoint_column(db, index, &rel.from_table, &rel.from_column);
            let to = endpoint_column(db, index, &rel.to_table, &rel.to_column);
            if let (Some((from_table, _)), Some((to_table, _))) = (&from, &to) {
                // Filters run from the "to" (one) side to the "from" (many)
                // side, and back again when the relationship filters both ways.
                let relationship = self.node(&id);
                let (from_table, to_table) = (self.node(from_table), self.node(to_table));
                let flow = |filtering, filtered| FilterFlow {
                    relationship,
                    is_active: rel.is_active,
                    filtering,
                    filtered,
                };
                self.filter_flows.push(flow(to_table, from_table));
                // Liveness conservatively allows reverse flow for automatic or unknown settings.
                if rel.filtering.direction() != crate::model::CrossFilter::Single {
                    self.filter_flows.push(flow(from_table, to_table));
                }
            }
            if rel.is_active {
                // Either endpoint table keeps the relationship alive, and it
                // keeps both key columns alive — but, being a relationship
                // endpoint, without keeping their tables alive.
                for (table_id, _) in [&from, &to].into_iter().flatten() {
                    self.edge(table_id, &id, relationship());
                }
                for (_, column_id) in [&from, &to].into_iter().flatten() {
                    self.edge(&id, column_id, relationship_endpoint());
                }
            } else {
                // An inactive relationship is recorded on both sides without
                // any liveness: only a live `USERELATIONSHIP` call — an
                // activation edge from the DAX walk — can switch it on, so an
                // unactivated one is a finding, and its keys are findings
                // that point back at it.
                for (table_id, _) in [&from, &to].into_iter().flatten() {
                    self.edge(table_id, &id, inactive_relationship());
                }
                for (_, column_id) in [&from, &to].into_iter().flatten() {
                    self.edge(&id, column_id, inactive_relationship_endpoint());
                }
            }
        }

        for role in &db.roles {
            let role_id = ObjectId::Role {
                role: NameKey::new(&role.name),
            };
            for permission in &role.table_permissions {
                // A role grants access to the table; while the role exists, the
                // table is referenced.
                if let Some(table_id) = table_node(db, index, &permission.table) {
                    self.edge(&role_id, &table_id, role_permission());
                }
            }
            for permission in &role.column_permissions {
                // Object-level security works one level down: whether the
                // permission grants or revokes (`none`) access, dropping the
                // column would break the role, so the column is referenced.
                // In the strong pass the kept-alive column keeps its table
                // alive through containment — dropping that table would break
                // the permission too. A permission naming a column the model
                // no longer has keeps nothing alive (misses are data).
                if let Some((_, column_id)) =
                    endpoint_column(db, index, &permission.table, &permission.column)
                {
                    self.edge(&role_id, &column_id, role_permission());
                }
            }
        }

        // Dynamic M query parameters: a parameter names the column its
        // view-time values are bound from (`parameterValuesColumn`), so a
        // consumed parameter keeps its bound column alive. The parameter
        // itself goes live through the M references above it — the binding
        // only propagates that liveness down to the column. A binding naming
        // a column the model no longer has keeps nothing alive (misses are
        // data), and an unconsumed parameter is itself dead, leaving its
        // column a finding.
        for expression in &db.expressions {
            let Some(binding) = &expression.parameter_values_column else {
                continue;
            };
            if let Some((_, column_id)) =
                endpoint_column(db, index, &binding.table, &binding.column)
            {
                self.edge(
                    &ObjectId::Expression {
                        name: NameKey::new(&expression.name),
                    },
                    &column_id,
                    m_parameter_binding(),
                );
            }
        }
    }

    /// Edges from every DAX expression — model-side and report-side — to the
    /// objects its references resolve to.
    fn add_dax_edges(
        &mut self,
        db: &TabularDatabase,
        index: &ModelIndex,
        reports: &[&ReportModel],
    ) {
        for expression in db.dax_expressions() {
            self.add_expression_edges(db, index, &expression, None);
        }
        for (position, report) in reports.iter().enumerate() {
            for expression in report.dax_expressions() {
                self.add_expression_edges(db, index, &expression, Some((position, report)));
            }
        }
    }

    /// Edges for one expression's references. A report-measure body additionally
    /// keeps same-named report measures alive: they live in the report, not the
    /// model, so the binder cannot see them.
    fn add_expression_edges<'a>(
        &mut self,
        db: &'a TabularDatabase,
        index: &ModelIndex,
        expression: &DaxExpressionRef<'a>,
        report: Option<(usize, &ReportModel)>,
    ) {
        let owner = expression.owner.to_object_id();
        let site = DaxSite {
            owner: &owner,
            provenance: Provenance::Dax {
                kind: expression.kind,
            },
        };

        let bindings = dax::bind_expression(db, index, expression);
        for (position, binding) in bindings.iter().enumerate() {
            let raw = binding.raw();
            if let dax::Binding::UnknownRow {
                raw: RawRef::Field { name, .. },
                candidates,
            } = binding
            {
                self.unknown_rows.push(super::UnknownRowSource {
                    owner: owner.clone(),
                    report_index: report.map(|(i, _)| i),
                    field: format!("[{name}]"),
                    candidates: candidates.clone(),
                });
            }
            // `USERELATIONSHIP('A'[X], 'B'[Y])` is the only DAX that can
            // switch an inactive relationship on at query time — the
            // activation edge is what keeps the relationship alive. The two
            // arguments bind to their columns through the ordinary walk
            // below; the extraction emits the call and its qualified field
            // arguments adjacently.
            if let (Some((a, b)), RawRef::Function { name, .. }) = (
                bindings.get(position + 1).zip(bindings.get(position + 2)),
                raw,
            ) && fold_name(name) == "userelationship"
            {
                for target in userelationship_targets(db, a.raw(), b.raw()) {
                    self.edge(site.owner, &target, site.provenance.clone());
                }
            }

            if let (
                Some((_, report)),
                RawRef::Field {
                    table: None, name, ..
                },
            ) = (report, raw)
                && !matches!(binding, dax::Binding::Local { .. })
            {
                let folded = fold_name(unescape_name(name).as_ref());
                for measure in report
                    .measures
                    .iter()
                    .filter(|measure| fold_name(measure.name.as_str()) == folded)
                {
                    self.edge(
                        site.owner,
                        &ObjectId::ReportMeasure {
                            measure: measure.name.clone(),
                        },
                        site.provenance.clone(),
                    );
                }
            }

            let provenance = if matches!(binding, dax::Binding::UnknownRow { .. }) {
                &Provenance::PossibleRowColumn
            } else {
                &site.provenance
            };
            for target in binding.targets() {
                self.edge(site.owner, target, provenance.clone());
            }
            if let RawRef::Field {
                table: Some(table),
                name,
                ..
            } = raw
            {
                // Extended candidates the binder does not know, and the table
                // fallback for a reference that matched nothing at all.
                self.extend_qualified(db, index, &site, table, name, !binding.is_unresolved());
            }
        }
    }

    /// The unresolved-reference policy for one qualified `'Table'[Name]`:
    /// hierarchies and calculation items are candidates the binder does not
    /// know about, and a reference matching nothing keeps its qualifying table
    /// alive — the nearest resolvable candidate the written form asserts.
    fn extend_qualified(
        &mut self,
        db: &TabularDatabase,
        index: &ModelIndex,
        site: &DaxSite<'_>,
        table: &str,
        name: &str,
        binder_resolved: bool,
    ) {
        let table = unescape_name(table);
        let name = unescape_name(name);
        let folded = fold_name(&name);
        let mut extended = false;

        if let Some(t) = index
            .resolve_table(&table)
            .and_then(|handle| db.table(handle))
        {
            if let Some(hierarchy) = t.hierarchies.iter().find(|h| fold_name(&h.name) == folded) {
                self.edge(
                    site.owner,
                    &ObjectId::Hierarchy {
                        table: NameKey::new(&t.name),
                        hierarchy: NameKey::new(&hierarchy.name),
                    },
                    site.provenance.clone(),
                );
                extended = true;
            }
            if let Some(group) = &t.calculation_group {
                for item in group
                    .items
                    .iter()
                    .filter(|item| fold_name(&item.name) == folded)
                {
                    self.edge(
                        site.owner,
                        &ObjectId::CalculationItem {
                            table: NameKey::new(&t.name),
                            item: NameKey::new(&item.name),
                        },
                        site.provenance.clone(),
                    );
                    extended = true;
                }
            }
        }

        if !extended
            && !binder_resolved
            && let Some(table_id) = table_node(db, index, &table)
        {
            self.edge(site.owner, &table_id, site.provenance.clone());
        }
    }

    /// Edges from M expressions to the model objects they reference: the
    /// shared expressions, tables, and columns named by a partition's or
    /// shared expression's Power Query text.
    ///
    /// A column referenced only inside Power Query is refresh-critical —
    /// removing it breaks refresh even though no DAX or report binding touches
    /// it — so its reference keeps it alive, and a merge-source table keeps
    /// the table it merges in. The edges stay ordinary [`Provenance::M`] edges,
    /// so liveness still flows through the owner: a dead table's partition
    /// keeps nothing alive, and a reference never marks anything live on its
    /// own.
    /// Wires the Power Query references into the graph. The pipeline is M →
    /// tables/columns → DAX → reports: deleting a model object can never break
    /// what is upstream of it, and M is upstream of everything. What the two
    /// directions mean here:
    ///
    /// - a **column** named in M is that column's supply chain — the query
    ///   keeps producing it and the model stops mapping it. Unloading the
    ///   column cannot break refresh, so there is deliberately *no* liveness
    ///   edge; the naming expression is recorded in `m_named` instead, so
    ///   findings can say what a *full* removal — script included — must edit.
    ///   Only Data columns qualify: an M step can only name a column it
    ///   produces, so a calculated column (or a calculated-table column)
    ///   matching an M name is coincidence, not supply chain — the auto
    ///   date/time columns named like Desktop's date-template query, for one;
    /// - a **table or shared expression** named in M is different: deleting it
    ///   deletes the query this expression reads or joins, which breaks
    ///   refresh. Those stay real edges.
    fn add_m_edges(&mut self, db: &TabularDatabase, index: &ModelIndex) {
        for expression in db.m_expressions() {
            let owner = expression.owner.to_object_id();
            for binding in crate::m::bindings(db, index, expression.text) {
                for target in binding.targets() {
                    match target {
                        ObjectId::Column { table, column } => {
                            let produced_by_m = index
                                .resolve_qualified(table.as_str(), column.as_str())
                                .and_then(|resolved| match resolved {
                                    Resolved::Column(handle) => db.column(handle),
                                    Resolved::Measure(_) => None,
                                })
                                .is_some_and(|column| matches!(column.kind, ColumnKind::Data));
                            if produced_by_m {
                                self.m_named
                                    .entry(target.clone())
                                    .or_default()
                                    .push(owner.clone());
                            }
                        }
                        ObjectId::Table { table } => {
                            // A partition naming its own table says nothing
                            // new, and the edge would cycle with the
                            // table-partition edge.
                            if let ObjectId::Partition { table: own, .. } = &owner
                                && own == table
                            {
                                continue;
                            }
                            self.edge(&owner, target, Provenance::M);
                        }
                        ObjectId::Expression { .. } => {
                            self.edge(&owner, target, Provenance::M);
                        }
                        _ => {}
                    }
                }
            }
        }
        for owners in self.m_named.values_mut() {
            owners.sort();
            owners.dedup();
        }
    }

    /// The root edges of one report: every binding target, with the binding's
    /// provenance. Bindings that resolve to nothing — or land on a broken
    /// artifact — are recorded as [`BrokenBinding`]s on the way past; their
    /// liveness effect is exactly what it was before (issue #60).
    fn add_roots(
        &mut self,
        db: &TabularDatabase,
        index: &ModelIndex,
        report: &ReportModel,
        report_index: usize,
    ) {
        let report_name = report.name.as_ref().map(NameKey::new);
        for (pages, mobile) in [(&report.pages, false), (&report.mobile_pages, true)] {
            for page in pages {
                for visual in &page.visuals {
                    for (name, expr) in &visual.calculations.expressions {
                        let errors = dax::visual_errors(expr, &visual.calculations);
                        if !errors.is_empty() {
                            self.broken.push(BrokenBinding {
                                report_index,
                                edge: BindingEdge {
                                    kind: BindingSite::VisualCalculation,
                                    report: report_name.clone(),
                                    page: Some(page.name.clone()),
                                    visual: Some(visual.name.clone()),
                                    bookmark: None,
                                    mobile,
                                    labels: site_labels(
                                        report,
                                        Some(&page.name),
                                        Some(&visual.name),
                                        mobile,
                                    ),
                                },
                                target: FieldTarget::Written(crate::FieldRef {
                                    table: None,
                                    name: NameKey::new(name),
                                }),
                                reason: BrokenReason::InvalidVisualCalculation(errors.join(" ")),
                            });
                        }
                    }
                }
            }
        }
        for binding in report.bindings() {
            let edge = BindingEdge {
                kind: binding_site(binding.kind),
                report: report_name.clone(),
                page: binding.page.cloned(),
                visual: binding.visual.cloned(),
                bookmark: binding.bookmark.cloned(),
                mobile: binding.mobile,
                labels: site_labels(report, binding.page, binding.visual, binding.mobile),
            };
            let provenance = Provenance::Binding(Box::new(edge.clone()));
            let outcome = self.field_target_outcome(db, index, report, binding.target);
            for target in &outcome.targets {
                let root = self.root(target.clone(), provenance.clone());
                if edge.visual.is_some()
                    && matches!(
                        report.kind,
                        ReportKind::Pbir | ReportKind::Legacy | ReportKind::Unknown
                    )
                    && let Some(&node) = self.nodes.get(target)
                {
                    self.visual_roots
                        .entry(node)
                        .or_default()
                        .push((report_index, root));
                }
                self.add_selection_edges(db, target, provenance.clone());
            }
            // An inline native measure is many references in one binding:
            // each one that breaks is its own finding, named as written.
            if let FieldTarget::NativeMeasure(native) = binding.target {
                for (target, reason) in broken::native_measure_breakage(
                    db,
                    index,
                    report,
                    report_index,
                    native,
                    &self.broken_artifacts,
                ) {
                    self.broken.push(BrokenBinding {
                        report_index,
                        edge: edge.clone(),
                        target,
                        reason,
                    });
                }
                continue;
            }
            match &outcome.broken {
                Some(reason) => self.broken.push(BrokenBinding {
                    report_index,
                    edge,
                    target: binding.target.clone(),
                    reason: reason.clone(),
                }),
                // Direction 2: the binding resolves, but an artifact it lands
                // on has a DAX error of its own — the visual
                // inherits the artifact's error state. The binding stays a
                // root: resolving is what it does; *resolving to something
                // broken* is what it says.
                None => {
                    for target in &outcome.targets {
                        let artifact_report = matches!(target, ObjectId::ReportMeasure { .. })
                            .then_some(report_index);
                        if self.broken_artifacts.contains_key(&broken::ArtifactKey {
                            id: target.clone(),
                            report_index: artifact_report,
                        }) {
                            self.broken.push(BrokenBinding {
                                report_index,
                                edge: edge.clone(),
                                target: binding.target.clone(),
                                reason: BrokenReason::BoundArtifactBroken {
                                    artifact: Box::new(target.clone()),
                                    report_index: artifact_report,
                                },
                            });
                        }
                    }
                }
            }
        }
    }

    /// A Fabric app's string literals as roots. A literal reads two ways:
    ///
    /// - as DAX, when it carries a field reference (`[`) or an `EVALUATE` —
    ///   a query written out, `'Sales'[Amount]`, `[Total Sales]`;
    /// - when it is a whole literal, as a bare name: a table, a measure, or a
    ///   column. An app composing `'${table}'[${column}]` from a config writes
    ///   the table and column names as separate literals, so a column name
    ///   binds the same-named columns of every table the app names; when none
    ///   of those has it, every same-named column in the model.
    ///
    /// Literal names can coincide with labels or examples. Text is not a binding: a literal that
    /// resolves to nothing is a UI label, never a broken binding. Breakage is
    /// claimed only inside a DAX literal anchored to the model by a reference
    /// that does resolve ([`broken::code_breakage`]).
    fn add_code_roots(
        &mut self,
        db: &TabularDatabase,
        index: &ModelIndex,
        report: &ReportModel,
        report_index: usize,
    ) {
        if report.code.is_empty() {
            return;
        }
        let report_name = report.name.as_ref().map(NameKey::new);
        let code_edge = |position: usize, possible: bool| {
            let literal = &report.code[position];
            BindingEdge {
                kind: BindingSite::Code {
                    inferred: literal.inferred,
                    possible,
                    connector: literal.connector.clone(),
                    file: literal.file.clone(),
                    line: literal.line,
                },
                report: report_name.clone(),
                page: None,
                visual: None,
                bookmark: None,
                mobile: false,
                labels: SiteLabels::default(),
            }
        };
        for breakage in broken::code_breakage(db, index, report, &self.broken_artifacts) {
            self.broken.push(BrokenBinding {
                report_index,
                edge: code_edge(breakage.position, false),
                target: breakage.target,
                reason: breakage.reason,
            });
        }
        let mut found: Vec<(usize, ObjectId)> = Vec::new();
        let mut confirmed = HashSet::new();
        let mut named_tables: HashSet<NameKey> = HashSet::new();
        let mut bare_columns: Vec<(usize, &str)> = Vec::new();
        for (position, literal) in report.code.iter().enumerate() {
            let text = literal.text.as_str();
            if literal.schema_table {
                if let Some(t) = table_struct(db, index, text) {
                    let table = NameKey::new(&t.name);
                    found.push((
                        position,
                        ObjectId::Table {
                            table: table.clone(),
                        },
                    ));
                    found.extend(t.columns.iter().map(|c| {
                        (
                            position,
                            ObjectId::Column {
                                table: table.clone(),
                                column: NameKey::new(&c.name),
                            },
                        )
                    }));
                    found.extend(t.measures.iter().map(|m| {
                        (
                            position,
                            ObjectId::Measure {
                                table: table.clone(),
                                measure: NameKey::new(&m.name),
                            },
                        )
                    }));
                    found.extend(t.hierarchies.iter().map(|h| {
                        (
                            position,
                            ObjectId::Hierarchy {
                                table: table.clone(),
                                hierarchy: NameKey::new(&h.name),
                            },
                        )
                    }));
                }
                continue;
            }
            if broken::looks_like_dax(text) {
                let bindings = dax::bind_query(db, index, text);
                let mut targets = returned_columns(db, index, text, &bindings);
                targets.extend(crate::usage::dax_targets(db, index, bindings));
                for id in targets {
                    if !literal.uncertain {
                        confirmed.insert((position, id.clone()));
                    }
                    found.push((position, id));
                }
            }
            if !literal.whole || text.contains('\n') {
                continue;
            }
            if let Some(table) = index.resolve_table(text).and_then(|h| db.table(h)) {
                found.push((
                    position,
                    ObjectId::Table {
                        table: NameKey::new(table.name.as_str()),
                    },
                ));
            }
            if let Some(id) = index
                .resolve_unqualified(text, None)
                .measure
                .and_then(|h| db.object_id(Resolved::Measure(h)))
            {
                found.push((position, id));
            }
            bare_columns.push((position, text));
        }
        for (_, id) in &found {
            match id {
                ObjectId::Table { table } | ObjectId::Column { table, .. } => {
                    named_tables.insert(table.clone());
                }
                _ => {}
            }
        }
        for (position, text) in bare_columns {
            let columns: Vec<ObjectId> = index
                .resolve_columns(text)
                .into_iter()
                .filter_map(|h| db.object_id(Resolved::Column(h)))
                .collect();
            let scoped: Vec<&ObjectId> = columns
                .iter()
                .filter(|id| matches!(id, ObjectId::Column { table, .. } if named_tables.contains(table)))
                .collect();
            if scoped.is_empty() {
                found.extend(columns.into_iter().map(|id| (position, id)));
            } else {
                found.extend(scoped.into_iter().map(|id| (position, id.clone())));
            }
        }
        found.sort();
        found.dedup();
        for (position, target) in found {
            let possible = !confirmed.contains(&(position, target.clone()));
            let provenance = Provenance::Binding(Box::new(code_edge(position, possible)));
            self.root(target.clone(), provenance.clone());
            self.add_selection_edges(db, &target, provenance);
        }
    }

    /// A consumer's queries as roots — an Excel workbook's DAX query tables.
    /// Each resolves the way a logged query does
    /// ([`crate::usage::query_references`]): query-local definitions name
    /// nothing, an ambiguous name keeps every candidate, and a miss is never
    /// a broken binding. A queried table returns every column, so it keeps
    /// its columns too, as a query-log table does.
    fn add_query_roots(&mut self, db: &TabularDatabase, index: &ModelIndex, report: &ReportModel) {
        let report_name = report.name.as_ref().map(NameKey::new);
        for query in &report.queries {
            let mut targets = match crate::usage::sniff_language(&query.text) {
                crate::usage::QueryLanguage::Dax => {
                    let bindings = dax::bind_query(db, index, &query.text);
                    let mut targets = if query.explicit_projection {
                        returned_columns(db, index, &query.text, &bindings)
                    } else {
                        Vec::new()
                    };
                    targets.extend(crate::usage::dax_targets(db, index, bindings));
                    targets
                }
                crate::usage::QueryLanguage::Mdx => {
                    crate::usage::mdx_references(db, index, &query.text)
                }
            };
            if query.dataset.is_some() {
                targets.extend(paginated::filter_columns(db, index, &query.text));
            }
            let columns: Vec<ObjectId> = targets
                .iter()
                .filter(|_| !query.explicit_projection)
                .filter_map(|id| match id {
                    ObjectId::Table { table } => table_struct(db, index, table.as_str()),
                    _ => None,
                })
                .flat_map(|t| {
                    t.columns.iter().map(|column| ObjectId::Column {
                        table: NameKey::new(&t.name),
                        column: NameKey::new(&column.name),
                    })
                })
                .collect();
            targets.extend(columns);
            targets.sort();
            targets.dedup();
            let provenance = Provenance::Binding(Box::new(BindingEdge {
                kind: BindingSite::Query {
                    connection: query.dataset.as_ref().map_or_else(
                        || query.connection.clone(),
                        |d| format!("{} / {d}", query.connection),
                    ),
                },
                report: report_name.clone(),
                page: None,
                visual: None,
                bookmark: None,
                mobile: false,
                labels: SiteLabels::default(),
            }));
            self.add_dataset_lineage(db, index, report, query, &targets, &provenance);
            for target in targets {
                self.root(target.clone(), provenance.clone());
                self.add_selection_edges(db, &target, provenance.clone());
            }
        }
    }

    /// References saved only on deleted pages belong to the fully stale
    /// bookmark, not to the report's live binding roots.
    fn add_stale_bookmark_edges(
        &mut self,
        db: &TabularDatabase,
        index: &ModelIndex,
        report: &ReportModel,
        report_index: usize,
    ) {
        let provenance = Provenance::Structural {
            role: StructuralEdge::StaleBookmark,
        };
        for bookmark in &report.bookmarks {
            if !bookmark.is_fully_stale() {
                continue;
            }
            let owner = bookmark_id(report_index, bookmark);
            for binding in bookmark.stale_bindings() {
                let outcome = self.field_target_outcome(db, index, report, binding.target);
                for target in &outcome.targets {
                    self.edge(&owner, target, provenance.clone());
                }
            }
        }
    }

    /// A report binding that lands on a calculation-group column can select
    /// any of the group's items by name at query time — a slicer over the
    /// field column, a filter naming an item — so the binding keeps every
    /// item of the group alive too. Written uses only: structural liveness
    /// of the group (its table alive through one explicitly named item)
    /// deliberately does not spread to the unselected items.
    fn add_selection_edges(
        &mut self,
        db: &TabularDatabase,
        target: &ObjectId,
        provenance: Provenance,
    ) {
        let ObjectId::Column { table, .. } = target else {
            return;
        };
        let Some(group) = db
            .tables
            .iter()
            .find(|t| NameKey::new(&t.name) == *table)
            .and_then(|t| t.calculation_group.as_ref())
        else {
            return;
        };
        for item in &group.items {
            self.edge(
                target,
                &ObjectId::CalculationItem {
                    table: table.clone(),
                    item: NameKey::new(&item.name),
                },
                provenance.clone(),
            );
        }
    }

    /// Every resolved target of one written report binding, plus — when the
    /// written reference names something the model lacks — why the binding is
    /// broken (issue #60). The `targets` half is exactly what
    /// resolution always kept alive, broken or not: liveness never narrows
    /// because a binding is broken.
    fn field_target_outcome(
        &self,
        db: &TabularDatabase,
        index: &ModelIndex,
        report: &ReportModel,
        target: &FieldTarget,
    ) -> TargetOutcome {
        match target {
            FieldTarget::Column { table, column } => {
                self.qualified_outcome(db, index, table, column)
            }
            FieldTarget::ChangeDetectionMeasure => {
                TargetOutcome::resolved(self.change_detection_measures.clone())
            }
            FieldTarget::Measure { measure, .. } => {
                // Within its report, a report measure shadows a model measure of
                // the same name.
                if let Some(id) = report_measure(report, measure) {
                    return TargetOutcome::resolved(vec![id]);
                }
                let targets = model_measure(db, index, measure);
                if !targets.is_empty() {
                    return TargetOutcome::resolved(targets);
                }
                // A KPI visual binds its measure's synthesized variants
                // (`… Goal`, `… Status`, `… Trend`, `… Value`): names the model
                // does not carry and the engine materializes. When the base
                // measure resolves, the binding resolves — it stays unrooted
                // (as before) but never flags.
                if let Some(base) = broken::kpi_variant_base(measure.as_str())
                    && (report_measure(report, &NameKey::new(base)).is_some()
                        || !model_measure(db, index, &NameKey::new(base)).is_empty())
                {
                    return TargetOutcome::resolved(Vec::new());
                }
                TargetOutcome::unresolved(Vec::new(), BrokenReason::MeasureNotFound)
            }
            FieldTarget::HierarchyLevel {
                table,
                hierarchy,
                level,
                via_column,
                via_variation,
            } => self.hierarchy_level_outcome(
                db,
                index,
                table,
                hierarchy,
                level,
                via_column.as_ref(),
                via_variation.as_ref(),
            ),
            FieldTarget::Aggregation { inner, .. } => {
                self.field_target_outcome(db, index, report, inner)
            }
            // A written name the parser could not structure: legacy layouts and
            // unresolved query aliases. Resolution runs exactly as before, but a
            // miss is never flagged — the written form is too loose for the
            // precision bar a breakage claim carries.
            FieldTarget::Written(reference) => {
                let targets = match &reference.table {
                    Some(table) => {
                        self.qualified_outcome(db, index, table, &reference.name)
                            .targets
                    }
                    None => match report_measure(report, &reference.name) {
                        Some(id) => vec![id],
                        None => model_measure(db, index, &reference.name),
                    },
                };
                TargetOutcome::resolved(targets)
            }
            FieldTarget::Mdx {
                dimension,
                hierarchy,
                level,
                exact,
            } => self.mdx_outcome(
                db,
                index,
                report,
                dimension,
                hierarchy.as_ref(),
                level.as_ref(),
                *exact,
            ),
            // Breakage inside the expression is per reference
            // ([`broken::native_measure_breakage`]); the outcome carries
            // liveness only.
            FieldTarget::NativeMeasure(native) => TargetOutcome::resolved(native_measure_targets(
                db,
                index,
                report,
                &native.expression,
            )),
        }
    }

    /// The outcome of an MDX unique name. In the MDX view of a tabular model
    /// a table is a dimension, each column is an attribute hierarchy named
    /// after it, and user hierarchies sit beside them; a name resolves to the
    /// column when one matches, else to the user hierarchy (and the drilled
    /// level's column). A scanned name ([`FieldTarget::Mdx::exact`] false)
    /// may continue with a member instead of a level or hierarchy, so only a
    /// missing table or measure breaks it.
    #[expect(
        clippy::too_many_arguments,
        reason = "the MDX target is decomposed by the caller alongside its resolution context"
    )]
    fn mdx_outcome(
        &self,
        db: &TabularDatabase,
        index: &ModelIndex,
        report: &ReportModel,
        dimension: &NameKey,
        hierarchy: Option<&NameKey>,
        level: Option<&NameKey>,
        exact: bool,
    ) -> TargetOutcome {
        if dimension.as_str().eq_ignore_ascii_case("Measures") {
            let Some(measure) = hierarchy else {
                return TargetOutcome::resolved(Vec::new());
            };
            let measure = FieldTarget::Measure {
                home_table: None,
                measure: measure.clone(),
            };
            return self.field_target_outcome(db, index, report, &measure);
        }
        let Some(t) = table_struct(db, index, dimension.as_str()) else {
            return TargetOutcome::unresolved(Vec::new(), BrokenReason::TableNotFound);
        };
        let table_id = ObjectId::Table {
            table: NameKey::new(&t.name),
        };
        let Some(name) = hierarchy else {
            return TargetOutcome::resolved(vec![table_id]);
        };
        if let Some(column) = same_table_column(t, name.as_str()) {
            return TargetOutcome::resolved(vec![column]);
        }
        if let Some(h) = t
            .hierarchies
            .iter()
            .find(|h| NameKey::new(&h.name) == *name)
        {
            let Some(level) = level else {
                return TargetOutcome::resolved(vec![ObjectId::Hierarchy {
                    table: NameKey::new(&t.name),
                    hierarchy: NameKey::new(&h.name),
                }]);
            };
            let targets = hierarchy_targets(t, h, level);
            let broken = (exact
                && h.levels
                    .iter()
                    .find(|l| NameKey::new(&l.name) == *level)
                    .and_then(|l| same_table_column(t, &l.column))
                    .is_none())
            .then_some(BrokenReason::LevelNotFound);
            return TargetOutcome { targets, broken };
        }
        if exact {
            TargetOutcome::unresolved(Vec::new(), BrokenReason::FieldNotFound)
        } else {
            TargetOutcome::resolved(vec![table_id])
        }
    }

    /// The hierarchy-level outcome: which hierarchy (if any) resolves through
    /// the table or the variation machinery, and whether the written level is
    /// really there. A variation-flavored reference (`via_column`) that the
    /// machinery cannot resolve is deliberately never broken — flagging it
    /// would risk calling an auto date/time serialization drift a breakage
    /// (issue #47).
    #[expect(
        clippy::too_many_arguments,
        reason = "the hierarchy target carries both its level and its optional variation path"
    )]
    fn hierarchy_level_outcome(
        &self,
        db: &TabularDatabase,
        index: &ModelIndex,
        table: &NameKey,
        hierarchy: &NameKey,
        level: &NameKey,
        via_column: Option<&NameKey>,
        via_variation: Option<&NameKey>,
    ) -> TargetOutcome {
        let Some(t) = table_struct(db, index, table.as_str()) else {
            return TargetOutcome::unresolved(Vec::new(), BrokenReason::TableNotFound);
        };
        if let Some(h) = t
            .hierarchies
            .iter()
            .find(|h| NameKey::new(&h.name) == *hierarchy)
        {
            let targets = hierarchy_targets(t, h, level);
            // The level resolves when the hierarchy drills through it and its
            // column still exists; either half missing is a breakage the
            // surviving hierarchy node alone does not excuse.
            let broken = h
                .levels
                .iter()
                .find(|l| NameKey::new(&l.name) == *level)
                .and_then(|l| same_table_column(t, &l.column))
                .is_none()
                .then_some(BrokenReason::LevelNotFound);
            return TargetOutcome { targets, broken };
        }
        // A hierarchy reached over a column variation names the *varied* table,
        // but the hierarchy lives on the variation's target — resolve the
        // declaration before giving up on the binding.
        if let Some(via_column) = via_column
            && let Some(targets) = variation_hierarchy_targets(
                db,
                index,
                t,
                via_column,
                via_variation,
                hierarchy,
                level,
            )
        {
            return TargetOutcome::resolved(targets);
        }
        // A hierarchy binding naming a table with no such hierarchy still
        // keeps the table alive.
        let fallback = vec![ObjectId::Table {
            table: NameKey::new(&t.name),
        }];
        if via_column.is_none() {
            TargetOutcome::unresolved(fallback, BrokenReason::HierarchyNotFound)
        } else {
            TargetOutcome::resolved(fallback)
        }
    }

    /// The outcome of a qualified `'Table'[Name]` binding: the
    /// column-or-measure binder rule, plus same-named hierarchies and
    /// calculation items, plus the table fallback when nothing matched. Any
    /// candidate at all resolves the binding — a same-named hierarchy behind a
    /// stale column name is under-claiming, the safe direction for a breakage.
    fn qualified_outcome(
        &self,
        db: &TabularDatabase,
        index: &ModelIndex,
        table: &NameKey,
        field: &NameKey,
    ) -> TargetOutcome {
        let mut targets = Vec::new();
        if let Some(id) = index
            .resolve_qualified(table.as_str(), field.as_str())
            .and_then(|resolved| db.object_id(resolved))
        {
            targets.push(id);
        }
        if let Some(t) = table_struct(db, index, table.as_str()) {
            if let Some(hierarchy) = t
                .hierarchies
                .iter()
                .find(|h| NameKey::new(&h.name) == *field)
            {
                targets.push(ObjectId::Hierarchy {
                    table: NameKey::new(&t.name),
                    hierarchy: NameKey::new(&hierarchy.name),
                });
            }
            if let Some(group) = &t.calculation_group {
                for item in group
                    .items
                    .iter()
                    .filter(|item| NameKey::new(&item.name) == *field)
                {
                    targets.push(ObjectId::CalculationItem {
                        table: NameKey::new(&t.name),
                        item: NameKey::new(&item.name),
                    });
                }
            }
        }
        if !targets.is_empty() {
            return TargetOutcome::resolved(targets);
        }
        if let Some(table_id) = table_node(db, index, table.as_str()) {
            // The field is missing on a table that exists — unless the table
            // is calculated, whose columns exist only in its partition
            // expression's output; a name that expression makes lexically
            // visible is engine-materialized, not a miss (the ColAxis
            // DATATABLE shape, issue #60).
            if broken::calculated_table_field_resolves(
                db,
                index,
                table.as_str(),
                &fold_name(field.as_str()),
            ) {
                return TargetOutcome::resolved(vec![table_id]);
            }
            // The written form asserts a field the model no longer has.
            return TargetOutcome::unresolved(vec![table_id], BrokenReason::FieldNotFound);
        }
        TargetOutcome::unresolved(Vec::new(), BrokenReason::TableNotFound)
    }
}

/// The outcome of resolving one written report binding: the targets it keeps
/// alive exactly as before, plus — when the written reference names something
/// the model lacks — why the binding is broken. `broken` is `Some` only for
/// the structured targets a breakage claim can be precise about; liveness is
/// identical either way.
struct TargetOutcome {
    targets: Vec<ObjectId>,
    broken: Option<BrokenReason>,
}

impl TargetOutcome {
    fn resolved(targets: Vec<ObjectId>) -> Self {
        Self {
            targets,
            broken: None,
        }
    }

    fn unresolved(targets: Vec<ObjectId>, broken: BrokenReason) -> Self {
        Self {
            targets,
            broken: Some(broken),
        }
    }
}

/// The edge site of one DAX expression: its owner node and the provenance
/// every edge leaving it carries.
struct DaxSite<'a> {
    owner: &'a ObjectId,
    provenance: Provenance,
}

/// The column of `table` named `name`, if it exists — for same-table
/// structural references (sort-by, group-by, hierarchy levels, calendars) and
/// relationship endpoints.
fn same_table_column(table: &Table, name: &str) -> Option<ObjectId> {
    let folded = fold_name(name);
    table
        .columns
        .iter()
        .find(|column| fold_name(&column.name) == folded)
        .map(|column| ObjectId::Column {
            table: NameKey::new(&table.name),
            column: NameKey::new(&column.name),
        })
}

/// The binding targets of a resolved hierarchy: the hierarchy node plus the
/// drilled level's column.
fn hierarchy_targets(table: &Table, hierarchy: &Hierarchy, level: &NameKey) -> Vec<ObjectId> {
    let mut out = vec![ObjectId::Hierarchy {
        table: NameKey::new(&table.name),
        hierarchy: NameKey::new(&hierarchy.name),
    }];
    // Drilling to a level uses the level's column too.
    if let Some(level_column) = hierarchy
        .levels
        .iter()
        .find(|l| NameKey::new(&l.name) == *level)
        .and_then(|l| same_table_column(table, &l.column))
    {
        out.push(level_column);
    }
    out
}

/// Resolves a hierarchy binding that arrived over a column variation
/// (`PropertyVariationSource`): the binding names the *varied* (base) table,
/// but the hierarchy lives on the variation's target — for auto date/time the
/// engine's hidden `LocalDateTable_*`.
///
/// The primary path is the model's own declaration: the varied column's
/// [`Variation`] names the relationship (and the default hierarchy)
/// realizing it. When no declaration matches — a serialization that carries
/// the relationship but dropped the variation object — the variation
/// relationship is found by shape instead: the one touching the varied column
/// whose other endpoint is a flagged auto date/time table. `None` when nothing
/// resolves; the caller keeps its own fallback.
fn variation_hierarchy_targets(
    db: &TabularDatabase,
    index: &ModelIndex,
    base: &Table,
    via_column: &NameKey,
    via_variation: Option<&NameKey>,
    hierarchy: &NameKey,
    level: &NameKey,
) -> Option<Vec<ObjectId>> {
    let column = base
        .columns
        .iter()
        .find(|column| NameKey::new(&column.name) == *via_column)?;

    // The declarations to try, most specific first: the variation the binding
    // named, then the column's remaining variations in source order.
    let mut variations: Vec<&Variation> = column.variations.iter().collect();
    if let Some(name) = via_variation {
        variations.sort_by_key(|variation| NameKey::new(&variation.name) != *name);
    }

    // Candidate target tables in try order, each carrying the default
    // hierarchy declared for it, if any.
    let mut candidates: Vec<(&Table, Option<&HierarchyRef>)> = Vec::new();
    for variation in &variations {
        if let Some(relationship) = &variation.relationship
            && let Some(rel) = db
                .relationships
                .iter()
                .find(|rel| rel.name.as_deref() == Some(relationship.as_str()))
            && let Some(table) = variation_endpoint(db, index, rel, base, &column.name)
        {
            push_candidate(&mut candidates, table, variation.default_hierarchy.as_ref());
        }
        if let Some(reference) = &variation.default_hierarchy
            && let Some(table) = table_struct(db, index, &reference.table)
        {
            push_candidate(&mut candidates, table, Some(reference));
        }
    }
    for rel in &db.relationships {
        if let Some(table) = variation_endpoint(db, index, rel, base, &column.name)
            && table.is_local_date_table
        {
            push_candidate(&mut candidates, table, None);
        }
    }

    for (table, default_ref) in candidates {
        let found = table
            .hierarchies
            .iter()
            .find(|h| NameKey::new(&h.name) == *hierarchy)
            .or_else(|| {
                // The binding named a hierarchy this table does not carry, but
                // the declaration names the table's default — the default is
                // what the engine binds the varied column to.
                let reference = default_ref
                    .filter(|reference| fold_name(&reference.table) == fold_name(&table.name))?;
                table
                    .hierarchies
                    .iter()
                    .find(|h| fold_name(&h.name) == fold_name(&reference.hierarchy))
            });
        if let Some(h) = found {
            return Some(hierarchy_targets(table, h, level));
        }
    }
    None
}

/// Adds a candidate target table unless it is already present; the variation's
/// default-hierarchy reference rides along when it points at this table.
fn push_candidate<'a>(
    candidates: &mut Vec<(&'a Table, Option<&'a HierarchyRef>)>,
    table: &'a Table,
    default_ref: Option<&'a HierarchyRef>,
) {
    if !candidates
        .iter()
        .any(|(seen, _)| fold_name(&seen.name) == fold_name(&table.name))
    {
        candidates.push((table, default_ref));
    }
}

/// The relationship's endpoint table away from the given base column — only
/// when that base column is one of the endpoints.
fn variation_endpoint<'a>(
    db: &'a TabularDatabase,
    index: &ModelIndex,
    rel: &Relationship,
    base: &Table,
    column: &str,
) -> Option<&'a Table> {
    let from_matches = fold_name(&rel.from_table) == fold_name(&base.name)
        && fold_name(&rel.from_column) == fold_name(column);
    let to_matches = fold_name(&rel.to_table) == fold_name(&base.name)
        && fold_name(&rel.to_column) == fold_name(column);
    let other = if from_matches {
        &rel.to_table
    } else if to_matches {
        &rel.from_table
    } else {
        return None;
    };
    table_struct(db, index, other)
}

/// The table node for a table name, if the table exists.
fn table_node(db: &TabularDatabase, index: &ModelIndex, name: &str) -> Option<ObjectId> {
    table_struct(db, index, name).map(|table| ObjectId::Table {
        table: NameKey::new(&table.name),
    })
}

/// The table struct for a table name, if the table exists.
pub(super) fn table_struct<'a>(
    db: &'a TabularDatabase,
    index: &ModelIndex,
    name: &str,
) -> Option<&'a Table> {
    index
        .resolve_table(name)
        .and_then(|handle| db.table(handle))
}

/// The (table node, column node) pair of a relationship endpoint, only when
/// both exist — an endpoint keeps an existing column alive, never fabricates
/// one.
fn endpoint_column(
    db: &TabularDatabase,
    index: &ModelIndex,
    table: &str,
    column: &str,
) -> Option<(ObjectId, ObjectId)> {
    let table_id = table_node(db, index, table)?;
    let t = table_struct(db, index, table)?;
    let column_id = same_table_column(t, column)?;
    Some((table_id, column_id))
}

/// The model-global measure of that name, if one exists.
fn model_measure(db: &TabularDatabase, index: &ModelIndex, name: &NameKey) -> Vec<ObjectId> {
    let UnqualifiedMatches { measure, .. } = index.resolve_unqualified(name.as_str(), None);
    measure
        .and_then(|handle| db.object_id(Resolved::Measure(handle)))
        .into_iter()
        .collect()
}

/// The report measure of that name — a distinct node from any model measure.
/// Every object an inline native measure's DAX keeps alive: what a DAX query
/// references ([`crate::usage::dax_references`]), the report's own measures
/// it names unqualified, and — since an unqualified name may be a row-context
/// column of whatever table an iterator walks — every model column of that
/// name. Over-keeping, never under-keeping.
fn native_measure_targets(
    db: &TabularDatabase,
    index: &ModelIndex,
    report: &ReportModel,
    text: &str,
) -> Vec<ObjectId> {
    let mut targets = crate::usage::dax_references(db, index, text);
    for raw in dax::references(text) {
        if let RawRef::Field {
            table: None, name, ..
        } = raw
        {
            let name = unescape_name(name);
            if let Some(id) = report_measure(report, &NameKey::new(name.as_ref())) {
                targets.push(id);
            }
            targets.extend(
                index
                    .resolve_columns(&name)
                    .into_iter()
                    .filter_map(|h| db.object_id(Resolved::Column(h))),
            );
        }
    }
    targets.sort();
    targets.dedup();
    targets
}

fn report_measure(report: &ReportModel, name: &NameKey) -> Option<ObjectId> {
    report
        .measures
        .iter()
        .find(|measure| measure.name == *name)
        .map(|measure| ObjectId::ReportMeasure {
            measure: measure.name.clone(),
        })
}

fn bookmark_id(report_index: usize, bookmark: &Bookmark) -> ObjectId {
    ObjectId::Bookmark {
        report_index,
        bookmark: BookmarkKey {
            name: bookmark.name.clone(),
            display_name: bookmark.display_name.clone(),
        },
    }
}

/// Every model relationship whose endpoints are exactly the two qualified
/// columns of a `USERELATIONSHIP('A'[X], 'B'[Y])` call, in either argument
/// order. Unqualified arguments match nothing (they are invalid in a real
/// call), and an ambiguous pair activates every matching relationship —
/// keeping one more is the safe direction. Empty when the call names no
/// model relationship; the arguments still bind to their columns through the
/// ordinary walk.
fn userelationship_targets(db: &TabularDatabase, a: &RawRef, b: &RawRef) -> Vec<ObjectId> {
    let (
        RawRef::Field {
            table: Some(ft),
            name: fc,
            ..
        },
        RawRef::Field {
            table: Some(tt),
            name: tc,
            ..
        },
    ) = (a, b)
    else {
        return Vec::new();
    };
    let columns = RelationshipColumns::new(
        &unescape_name(ft),
        &unescape_name(fc),
        &unescape_name(tt),
        &unescape_name(tc),
    );
    db.relationships
        .iter()
        .filter(|rel| RelationshipColumns::declared(rel) == columns)
        .map(relationship_node_id)
        .collect()
}

fn relationship_node_id(relationship: &crate::model::Relationship) -> ObjectId {
    ObjectId::Relationship {
        from_table: NameKey::new(&relationship.from_table),
        from_column: NameKey::new(&relationship.from_column),
        to_table: NameKey::new(&relationship.to_table),
        to_column: NameKey::new(&relationship.to_column),
    }
}

/// The display labels of a binding's page and visual, looked up by ID. A
/// phone-layout binding looks in the mobile tree first, which mirrors the
/// desktop one under the same IDs; a bookmark's saved visual is labelled from
/// the live page it was saved on. An ID the report no longer defines simply
/// has no labels.
fn site_labels(
    report: &ReportModel,
    page: Option<&NameKey>,
    visual: Option<&NameKey>,
    mobile: bool,
) -> SiteLabels {
    let Some(page) = page else {
        return SiteLabels::default();
    };
    let desktop = page_named(&report.pages, page);
    let mobile = mobile
        .then(|| page_named(&report.mobile_pages, page))
        .flatten();
    let visual = visual.and_then(|name| {
        mobile
            .into_iter()
            .chain(desktop)
            .flat_map(|page| &page.visuals)
            .find(|visual| visual.name == *name)
    });
    SiteLabels {
        page: mobile
            .and_then(|page| page.display_name.clone())
            .or_else(|| desktop.and_then(|page| page.display_name.clone())),
        visual_type: visual.map(|visual| visual.visual_type.clone()),
        visual_title: visual.and_then(|visual| visual.title.clone()),
    }
}

fn page_named<'a>(pages: &'a [Page], name: &NameKey) -> Option<&'a Page> {
    pages.iter().find(|page| page.name == *name)
}

fn binding_site(kind: BindingKind<'_>) -> BindingSite {
    match kind {
        BindingKind::FieldWell { role } => BindingSite::FieldWell {
            role: role.to_string(),
        },
        BindingKind::Filter => BindingSite::Filter,
        BindingKind::Sort => BindingSite::Sort,
        BindingKind::Drillthrough => BindingSite::Drillthrough,
        BindingKind::ConditionalFormatting => BindingSite::ConditionalFormatting,
        BindingKind::PageRefreshChangeDetection => BindingSite::PageRefreshChangeDetection,
        BindingKind::AltText => BindingSite::AltText,
    }
}

fn member() -> Provenance {
    Provenance::Structural {
        role: StructuralEdge::TableMember,
    }
}

fn table_partition() -> Provenance {
    Provenance::Structural {
        role: StructuralEdge::TablePartition,
    }
}

fn relationship() -> Provenance {
    Provenance::Structural {
        role: StructuralEdge::Relationship,
    }
}

fn relationship_endpoint() -> Provenance {
    Provenance::Structural {
        role: StructuralEdge::RelationshipEndpoint,
    }
}

fn inactive_relationship() -> Provenance {
    Provenance::Structural {
        role: StructuralEdge::InactiveRelationship,
    }
}

fn inactive_relationship_endpoint() -> Provenance {
    Provenance::Structural {
        role: StructuralEdge::InactiveRelationshipEndpoint,
    }
}

fn sort_by() -> Provenance {
    Provenance::Structural {
        role: StructuralEdge::SortByColumn,
    }
}

fn group_by() -> Provenance {
    Provenance::Structural {
        role: StructuralEdge::GroupByColumn,
    }
}

fn hierarchy_level() -> Provenance {
    Provenance::Structural {
        role: StructuralEdge::HierarchyLevel,
    }
}

fn engine_managed() -> Provenance {
    Provenance::Structural {
        role: StructuralEdge::EngineManaged,
    }
}

fn m_parameter_binding() -> Provenance {
    Provenance::Structural {
        role: StructuralEdge::MParameterBinding,
    }
}

fn role_permission() -> Provenance {
    Provenance::Structural {
        role: StructuralEdge::RolePermission,
    }
}

/// Expand only a direct EVALUATE result, never a table argument (COUNTROWS,
/// SELECTCOLUMNS, etc.). Match bound token offsets so query-local names do
/// not accidentally expand a model table with the same spelling.
fn returned_columns(
    db: &TabularDatabase,
    index: &ModelIndex,
    text: &str,
    bindings: &[dax::Binding<'_>],
) -> Vec<ObjectId> {
    use dax::TokenKind as K;
    if !bindings
        .iter()
        .any(|b| matches!(b.raw(), RawRef::Table { .. }))
    {
        return Vec::new();
    }
    let mut tokens = dax::tokenize(text);
    tokens.retain(|t| t.kind != K::Comment);
    // The DAX binder conservatively keeps table names that collide
    // with query variables. Such a collision cannot establish a result schema.
    let locals: HashSet<_> = tokens
        .windows(3)
        .take_while(|w| !w[0].text.eq_ignore_ascii_case("EVALUATE"))
        .filter(|w| {
            (w[0].text.eq_ignore_ascii_case("VAR") || w[0].text.eq_ignore_ascii_case("TABLE"))
                && w[2].text == "="
        })
        .map(|w| fold_name(w[1].text))
        .collect();
    let starts: HashSet<_> = tokens
        .windows(3)
        .filter(|w| {
            w[0].kind == K::Identifier
                && w[0].text.eq_ignore_ascii_case("EVALUATE")
                && !(w[1].kind == K::Identifier && locals.contains(&fold_name(w[1].text)))
                && (matches!(w[2].kind, K::Eof | K::Semicolon)
                    || ["ORDER", "EVALUATE", "START"]
                        .iter()
                        .any(|kw| w[2].text.eq_ignore_ascii_case(kw)))
        })
        .map(|w| w[1].start)
        .collect();
    bindings
        .iter()
        .filter(|b| matches!(b.raw(), RawRef::Table {span,..} if starts.contains(&span.start)))
        .flat_map(|b| b.targets())
        .filter_map(|id| match id {
            ObjectId::Table { table } => table_struct(db, index, table.as_str()),
            _ => None,
        })
        .flat_map(|t| {
            t.columns.iter().map(|c| ObjectId::Column {
                table: NameKey::new(&t.name),
                column: NameKey::new(&c.name),
            })
        })
        .collect()
}
