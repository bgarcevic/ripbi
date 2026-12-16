//! The dependency graph: one [`petgraph`] DAG over the semantic model and the
//! reports that share it, plus the reachability analysis that isolates dead
//! objects.
//!
//! # Shape
//!
//! Nodes are [`ObjectId`]s — every table, column, measure, partition,
//! hierarchy, relationship, role, calculation item, shared expression,
//! user-defined function, report measure, and fully stale bookmark, whether or not anything
//! references them. Edges point from user to used and carry their
//! [`Provenance`] as first-class data, so a reverse query
//! ([`consumers_of`](DependencyGraph::consumers_of)) is a pure read and a
//! second view over the graph (`ripbi deps`) is pure rendering in the CLI.
//! Live report sites — visuals, pages, bookmarks — are not model objects, so
//! their bindings live beside the graph as [`roots`](DependencyGraph::roots)
//! with full provenance. Fully stale bookmarks are dead nodes whose saved
//! fields form explanation-only edges.
//!
//! # Liveness policy (conservative — what "unused" means)
//!
//! Reachability starts from the roots: every
//! [`ReportModel::bindings`](crate::ReportModel::bindings) target and every
//! role (roles are security configuration, never dead weight; their permission
//! edges keep the referenced tables and columns alive). From there, two passes
//! over the edge catalog decide liveness — the full catalog with the reasoning
//! behind every rule lives in `docs/graph.md` beside this module:
//!
//! - **DAX references** (`dax::bind`, every candidate — an unqualified
//!   `[Name]` keeps the measure *and* the home-table column alive) and their
//!   extended candidates (hierarchies, calculation items, and, for a
//!   reference matching nothing, its qualifying table). A reference that
//!   matches nothing and has no resolvable part keeps nothing alive.
//! - **M references** (`m::bind`, same conservatism). The pipeline is M →
//!   tables/columns → DAX → reports, so M is upstream of everything and
//!   deletion flows one way. A **table or shared expression** named in M — a
//!   merge source, a referenced parameter query — keeps alive: deleting it
//!   deletes the query another partition reads, which breaks refresh. A
//!   **column** named in M is the column's *supply chain*, not a consumer:
//!   the query keeps producing it and the model just stops mapping it, so
//!   unloading cannot break refresh and there is deliberately no edge.
//!   Only Data columns qualify — an M step can only name a column it
//!   produces, so a calculated column matching an M name (the auto date/time
//!   columns named like Desktop's date-template query) is not recorded.
//!   Instead the naming expressions ride along on the finding
//!   ([`UnusedObject::named_by_m`]) — the what-a-full-removal-must-edit
//!   context. Liveness still flows through the owner, so a dead table's
//!   partition keeps nothing alive.
//! - **Report bindings** with their provenance, report measures shadowing
//!   model measures of the same name. An unused report measure is dead like
//!   any other node — its body's references stay alive only through it.
//! - **Containment**: a used member (column, measure, hierarchy, calculation
//!   item) keeps its table alive; a used table keeps its partitions,
//!   relationships, and engine-managed columns (calculated-table columns,
//!   calculation-group columns, calendar columns) alive.
//! - **Relationships**: live if either endpoint table is reachable. An
//!   **active** relationship keeps both key columns alive — but a key column
//!   kept alive *only* as a relationship endpoint does **not** keep its table
//!   alive, so a table referenced by nothing but a relationship is still
//!   unused. An **inactive** relationship is live only when a live DAX
//!   reference (`USERELATIONSHIP`) activates it — switching one on at query
//!   time is DAX's job, and nothing else can. Unactivated, it is a finding
//!   itself, and its key columns are findings chained under it.
//! - **Bridges**: the exception to the far-table rule. A table on the filter
//!   path between two distinct live tables (`Sales → Bridge → User`) is live,
//!   because deleting it would cut the filter from one to the other.
//!   Filters run from a relationship's "to" side to its "from" side, and
//!   back when it filters both ways.
//!
//! The conservatism rule from name resolution governs everything: marking an
//! object used too many is harmless; marking one too few tells a user to
//! delete live code. A model scanned with no reports and no roles therefore
//! reports *everything* as unused — callers decide whether that is a finding
//! or a missing report.
//!
//! # Examples
//!
//! ```
//! use ripbi_core::{
//!     Column, FieldTarget, FieldWell, Measure, NameKey, Page, Projection,
//!     ReportModel, Table, TabularDatabase, Visual,
//! };
//! use ripbi_core::graph::DependencyGraph;
//!
//! let db = TabularDatabase {
//!     tables: vec![Table {
//!         name: "Sales".to_string(),
//!         columns: vec![
//!             Column { name: "Amount".to_string(), ..Default::default() },
//!             Column { name: "Legacy".to_string(), ..Default::default() },
//!         ],
//!         measures: vec![Measure {
//!             name: "Total".to_string(),
//!             expression: "SUM('Sales'[Amount])".to_string(),
//!             ..Default::default()
//!         }],
//!         ..Default::default()
//!     }],
//!     ..Default::default()
//! };
//! // One visual projecting the Total measure keeps it — and its column — alive.
//! let report = ReportModel {
//!     pages: vec![Page {
//!         metadata: Default::default(),
//!         name: NameKey::new("P1"),
//!         display_name: None,
//!         is_hidden: false,
//!         filters: Vec::new(),
//!         binding: None,
//!         visuals: vec![Visual {
//!             name: NameKey::new("V1"),
//!             visual_type: "card".to_string(),
//!             title: None,
//!             calculations: Default::default(),
//!             wells: vec![FieldWell {
//!                 role: "Values".to_string(),
//!                 projections: vec![Projection {
//!                     target: FieldTarget::Measure {
//!                         home_table: Some(NameKey::new("Sales")),
//!                         measure: NameKey::new("Total"),
//!                     },
//!                     query_ref: None,
//!                     active: true,
//!                 }],
//!             }],
//!             filters: Vec::new(),
//!             sorts: Vec::new(),
//!             conditional_formatting: Vec::new(),
//!             alt_text: Vec::new(),
//!             tooltip_page: None,
//!         }],
//!     }],
//!     ..Default::default()
//! };
//!
//! let graph = DependencyGraph::build(&db, &[&report]);
//!
//! // The visual well is a root with provenance…
//! assert_eq!(graph.roots().len(), 1);
//! let total = ripbi_core::ObjectId::Measure {
//!     table: NameKey::new("Sales"),
//!     measure: NameKey::new("Total"),
//! };
//! assert_eq!(graph.roots_of(&total).len(), 1);
//! // …and nothing touches `Legacy`, so it is the one unused object.
//! let unused = graph.unused_objects();
//! assert_eq!(unused.len(), 1);
//! assert_eq!(unused[0].id.to_string(), "'Sales'[Legacy]");
//! assert!(unused[0].used_by.is_empty(), "nothing references it at all");
//! ```

use std::collections::{HashMap, HashSet};

use petgraph::Direction;
use petgraph::graph::{DiGraph, NodeIndex};
use petgraph::visit::EdgeRef;

pub mod broken;
pub mod provenance;
pub mod slice;

mod builder;
mod reachability;

pub use broken::{BrokenArtifact, BrokenBinding, BrokenReason};
pub use provenance::{BindingEdge, BindingSite, Provenance, SiteLabels, StructuralEdge};
pub use reachability::{UnusedObject, UsedBy};
pub use slice::{DepEdge, DepSlice};

use crate::identity::{NameKey, ObjectId, fold_name};
use crate::model::TabularDatabase;
use crate::report::ReportModel;
use crate::usage::{QueriedObject, QueryLog};

/// The dependency graph of one semantic model and the reports sharing it.
///
/// Build it once with [`DependencyGraph::build`], then query: who uses an
/// object ([`consumers_of`](DependencyGraph::consumers_of)), what an object
/// uses ([`producers_of`](DependencyGraph::producers_of)), and what nothing
/// reaches ([`unused_objects`](DependencyGraph::unused_objects)).
#[derive(Debug)]
pub struct DependencyGraph {
    /// The object-to-object edges, user → used, weighted by provenance.
    graph: DiGraph<ObjectId, Provenance>,
    /// Node key → petgraph index. Every model and report object has a node.
    nodes: HashMap<ObjectId, NodeIndex>,
    /// The reachability roots: report bindings pointing at model objects, with
    /// their binding provenance, in report order.
    roots: Vec<(ObjectId, Provenance)>,
    /// Canvas bindings by target node, as (report index, root index). Separate
    /// reports can share an unnamed or identically named binding in `roots`.
    visual_roots: HashMap<NodeIndex, Vec<(usize, usize)>>,
    /// Data columns named by M expressions: the supply chain that is
    /// deliberately *not* edges. Key: the column. Value: the naming
    /// expressions, sorted. Engine-computed columns are excluded — an M step
    /// can only name a column it produces.
    m_named: HashMap<ObjectId, Vec<ObjectId>>,
    /// Report bindings whose written reference resolves to nothing, or lands
    /// on a broken artifact, sorted by where the binding lives (issue #60).
    /// Computed with the same resolution the roots come from; liveness is
    /// untouched by them.
    broken: Vec<BrokenBinding>,
    /// Broken DAX owners, independently of report bindings (issue #84).
    broken_artifacts: Vec<BrokenArtifact>,
    /// The objects the model itself declares deliberately kept — the
    /// `ripbi_keep` annotation, in model order (issue #151). Roots beside the
    /// report bindings, standing in for a consumer ripbi cannot see.
    kept: Vec<KeptObject>,
    /// The objects logged queries reference directly (workspace monitoring),
    /// in identity order. Roots beside the report bindings and the kept
    /// objects: a consumer ripbi cannot see, observed rather than declared.
    queried: Vec<QueriedObject>,
    /// The direction filters travel along each relationship, between table
    /// nodes. Not edges: a table on a filter path between two live tables is
    /// live only because *both* ends are, which no single edge can say.
    filter_flows: Vec<FilterFlow>,
    unknown_row_sources: Vec<UnknownRowSource>,
}

/// A bare field read from an iterator whose output schema is unavailable.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct UnknownRowSource {
    /// Expression owner.
    pub owner: ObjectId,
    /// Report index for a report-local expression.
    pub report_index: Option<usize>,
    /// Field as authored.
    pub field: String,
    /// Model objects that could supply this field.
    pub candidates: Vec<ObjectId>,
}

/// One direction a relationship carries filters in: from the `filtering`
/// table to the `filtered` one.
#[derive(Debug, Clone, Copy)]
pub(super) struct FilterFlow {
    /// The relationship node carrying the filter.
    pub(super) relationship: NodeIndex,
    /// Whether the relationship is active. An inactive one carries filters
    /// only while live — activated by a live `USERELATIONSHIP`.
    pub(super) is_active: bool,
    /// The table whose filter propagates.
    pub(super) filtering: NodeIndex,
    /// The table the filter lands on.
    pub(super) filtered: NodeIndex,
}

impl DependencyGraph {
    /// Builds the graph for one model and every report that shares it.
    ///
    /// Never fails: resolution misses are data, never errors. Passing no
    /// reports leaves every model object unused unless a role keeps it alive.
    #[must_use]
    pub fn build(db: &TabularDatabase, reports: &[&ReportModel]) -> Self {
        builder::build(db, reports)
    }

    /// Builds the graph like [`build`](DependencyGraph::build), then adds the
    /// objects `log`'s queries reference as reachability roots: a queried
    /// object stays live, and so does everything it uses. An empty log builds
    /// exactly what [`build`](DependencyGraph::build) does.
    #[must_use]
    pub fn build_with_queries(
        db: &TabularDatabase,
        reports: &[&ReportModel],
        log: &QueryLog,
    ) -> Self {
        let mut graph = builder::build(db, reports);
        graph.queried = crate::usage::queried_objects(db, log);
        graph
    }

    /// Assembles a finished graph from its parts. Only the builder calls this.
    pub(super) fn assemble(
        graph: DiGraph<ObjectId, Provenance>,
        nodes: HashMap<ObjectId, NodeIndex>,
        roots: Vec<(ObjectId, Provenance)>,
        m_named: HashMap<ObjectId, Vec<ObjectId>>,
        broken: Vec<BrokenBinding>,
        broken_artifacts: Vec<BrokenArtifact>,
        kept: Vec<KeptObject>,
    ) -> Self {
        Self {
            graph,
            nodes,
            roots,
            visual_roots: HashMap::new(),
            m_named,
            broken,
            broken_artifacts,
            kept,
            queried: Vec::new(),
            filter_flows: Vec::new(),
            unknown_row_sources: Vec::new(),
        }
    }

    /// Fields whose row source could not be established during DAX binding.
    pub fn unknown_row_sources(&self) -> &[UnknownRowSource] {
        &self.unknown_row_sources
    }

    /// Every object in the graph, in build order (model order, then
    /// relationships, roles, shared expressions, functions, report measures).
    pub fn object_ids(&self) -> impl Iterator<Item = &ObjectId> {
        self.graph.node_indices().map(|index| &self.graph[index])
    }

    pub(crate) fn has_incoming_reference(&self, id: &ObjectId) -> bool {
        self.nodes.get(id).is_some_and(|&index| {
            self.graph
                .neighbors_directed(index, Direction::Incoming)
                .next()
                .is_some()
        })
    }

    /// Incoming model uses other than declaring a member or loading its own partition.
    pub(crate) fn has_non_ownership_reference(&self, id: &ObjectId) -> bool {
        self.nodes.get(id).is_some_and(|&index| {
            self.graph
                .edges_directed(index, Direction::Incoming)
                .any(|edge| {
                    !matches!(
                        edge.weight(),
                        Provenance::Structural {
                            role: StructuralEdge::TableMember | StructuralEdge::TablePartition
                        }
                    )
                })
        })
    }

    /// The objects that use `id`, with what kind of use each edge records —
    /// the query the `ripbi deps` view is built on. Report bindings are not
    /// object-to-object edges; they are answered by
    /// [`roots_of`](DependencyGraph::roots_of).
    pub fn consumers_of(&self, id: &ObjectId) -> Vec<(ObjectId, Provenance)> {
        self.neighbors(id, Direction::Incoming)
    }

    /// The objects that `id` uses, with what kind of use each edge records.
    pub fn producers_of(&self, id: &ObjectId) -> Vec<(ObjectId, Provenance)> {
        self.neighbors(id, Direction::Outgoing)
    }

    /// Every reachability root: the report bindings, with their targets and
    /// provenance, in report order. Deterministic for a given set of reports.
    pub fn roots(&self) -> &[(ObjectId, Provenance)] {
        &self.roots
    }

    /// The provenance of every report binding that targets `id`.
    pub fn roots_of(&self, id: &ObjectId) -> Vec<&Provenance> {
        self.roots
            .iter()
            .filter(|(target, _)| target == id)
            .map(|(_, provenance)| provenance)
            .collect()
    }

    /// Exclude `ripbi_keep` annotations from reachability and impact queries
    /// on this graph. The model and all other usage evidence stay intact.
    #[must_use]
    pub fn without_keep_annotations(mut self) -> Self {
        self.kept.clear();
        self
    }

    /// Every object kept by a `ripbi_keep` annotation in this graph,
    /// in model order (issue #151). Each is a reachability root:
    /// it stays live, and so does everything it references. A kept table
    /// keeps its members too; a kept relationship counts as activated, so its
    /// key columns stay live even when it is inactive — but, like any
    /// relationship, it never keeps its tables alive.
    pub fn kept(&self) -> &[KeptObject] {
        &self.kept
    }

    /// Why `id` is kept by annotation: its own [`KeptObject`], or its table's
    /// when a kept table carries it along as a member. `None` when no
    /// annotation keeps it — it may still be live through other roots.
    pub fn kept_by(&self, id: &ObjectId) -> Option<&KeptObject> {
        self.kept.iter().find(|kept| &kept.id == id).or_else(|| {
            let table = table_member_of(id)?;
            self.kept.iter().find(|kept| {
                matches!(&kept.id, ObjectId::Table { table: kept_table } if kept_table == table)
            })
        })
    }

    /// Every object a logged query references directly, in identity order —
    /// empty unless the graph was built with
    /// [`build_with_queries`](DependencyGraph::build_with_queries). Each is a
    /// reachability root. A queried table also keeps its columns alive — a
    /// table expression returns every one — but, unlike a kept table, not its
    /// measures or other members. The list itself names only what the queries
    /// named.
    pub fn queried(&self) -> &[QueriedObject] {
        &self.queried
    }

    /// How logged queries use `id` directly, when they do.
    pub fn queried_by(&self, id: &ObjectId) -> Option<&QueriedObject> {
        self.queried
            .binary_search_by(|queried| queried.id.cmp(id))
            .ok()
            .map(|index| &self.queried[index])
    }

    /// Every report binding whose written field reference resolves to nothing
    /// in the model — the table is gone, or the column/measure/hierarchy is
    /// gone — plus the bindings that land on an artifact whose own DAX no
    /// longer resolves. Sorted by where the binding lives; deterministic for
    /// a given set of reports.
    ///
    /// This is the liveness graph's inverted question. The conservatism rule
    /// mirrors: a liveness claim may over-keep, a breakage claim must
    /// under-claim, so anything the resolution machinery might resolve —
    /// KPI-suffixed variants, auto date/time hierarchies, same-named
    /// hierarchies behind a stale qualifier — never appears here.
    pub fn broken_bindings(&self) -> &[BrokenBinding] {
        &self.broken
    }

    /// Every DAX owner with unresolved field references, whether a report
    /// binds it or not. Model owners sort by identity, followed by report
    /// measures in report order and then identity.
    pub fn broken_artifacts(&self) -> &[BrokenArtifact] {
        &self.broken_artifacts
    }

    /// The M expressions that name `id` — its Power Query supply chain. A
    /// name is not a consumer: unloading a column these expressions produce
    /// cannot break refresh. But removing the column *entirely* — model and
    /// script — means editing each of them, which is what this answers.
    /// Non-empty only ever for Data columns: an M step can only name a column
    /// it produces, so an engine-computed column matching an M name is
    /// coincidence, not supply chain.
    pub fn named_by_m(&self, id: &ObjectId) -> &[ObjectId] {
        self.m_named.get(id).map(Vec::as_slice).unwrap_or_default()
    }

    /// Objects retained solely by uncertain app references, including their
    /// transitive dependencies. A confirmed path from any consumer wins.
    pub fn possibly_used(&self) -> Vec<ObjectId> {
        if !self.roots.iter().any(|(_, site)| site.is_possible()) {
            return Vec::new();
        }
        let all = reachability::Reachability::compute(self);
        let confirmed = reachability::Reachability::from_roots(self, false);
        let mut ids: Vec<_> = self
            .nodes
            .keys()
            .filter(|id| all.is_live(id) && !confirmed.is_live(id))
            .cloned()
            .collect();
        ids.sort();
        ids
    }

    /// Every object reachability never reached, sorted by object identity:
    /// the `scan` findings. Each finding names who still references it —
    /// empty for a true orphan, and every referencing object is either
    /// itself unused, a key column kept alive only as an active relationship
    /// endpoint, or the table of an inactive relationship it cannot keep
    /// alive.
    pub fn unused_objects(&self) -> Vec<UnusedObject> {
        let reach = reachability::Reachability::compute(self);
        let mut out: Vec<UnusedObject> = self
            .graph
            .node_indices()
            .filter(|index| !reach.is_live(&self.graph[*index]))
            .map(|index| {
                let id = self.graph[index].clone();
                let mut used_by: Vec<UsedBy> = self
                    .graph
                    .edges_directed(index, Direction::Incoming)
                    .map(|edge| UsedBy {
                        id: self.graph[edge.source()].clone(),
                        provenance: edge.weight().clone(),
                        also_unused: !reach.is_live(&self.graph[edge.source()]),
                    })
                    .collect();
                used_by.sort_by(|a, b| a.id.cmp(&b.id));
                let named_by_m = self.named_by_m(&id).to_vec();
                UnusedObject {
                    id,
                    used_by,
                    named_by_m,
                }
            })
            .collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// Every auto date/time table — flagged at ingestion or matching the
    /// engine's `LocalDateTable_` / `DateTableTemplate_` name prefixes — with
    /// the second verdict over the same graph the reachability findings come
    /// from, sorted by object identity.
    ///
    /// The verdict is deliberately *not* reachability. The engine's own
    /// relationship to the user's date column keeps the machinery alive for
    /// as long as that column is used, so "alive" says nothing about whether
    /// a report binds it; a table counts as used only when a report binding
    /// ([`Provenance::Binding`]) lands on the table itself or on one of its
    /// members. This is the same data the reachability findings are computed
    /// from, read with a different question — not a separate analysis.
    pub fn auto_date_time_tables(&self, db: &TabularDatabase) -> Vec<AutoDateTimeVerdict> {
        let reach = reachability::Reachability::compute(self);
        let mut out: Vec<AutoDateTimeVerdict> = db
            .tables
            .iter()
            .filter(|table| table.is_local_date_table || table.is_template_date_table)
            .map(|table| {
                let id = ObjectId::Table {
                    table: NameKey::new(&table.name),
                };
                let verdict = if self.bound_with_reports(&id) {
                    AutoDateTimeStatus::InUse
                } else if !reach.is_live(&id) {
                    AutoDateTimeStatus::Dead
                } else {
                    AutoDateTimeStatus::UnusedByReports
                };
                AutoDateTimeVerdict {
                    id,
                    verdict,
                    source_column: variation_source_column(db, &table.name),
                }
            })
            .collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// Whether any report binding lands on the table itself or on one of its
    /// members (columns, measures, hierarchies, partitions, calculation
    /// items). Binding roots are not edges, so both the root list and the
    /// incoming `Binding` edges (the calculation-item selection case) count.
    /// A binding on the *varied* (user-side) column does not count: the
    /// framework relationship is not a consumer.
    fn bound_with_reports(&self, table: &ObjectId) -> bool {
        let ObjectId::Table { table: name } = table else {
            return false;
        };
        let is_member = |id: &ObjectId| match id {
            ObjectId::Column { table, .. }
            | ObjectId::Measure { table, .. }
            | ObjectId::Hierarchy { table, .. }
            | ObjectId::Partition { table, .. }
            | ObjectId::CalculationItem { table, .. } => table == name,
            _ => false,
        };
        let is_binding = |provenance: &Provenance| matches!(provenance, Provenance::Binding(_));
        self.roots.iter().any(|(target, provenance)| {
            is_binding(provenance) && (target == table || is_member(target))
        }) || self
            .consumers_of(table)
            .iter()
            .any(|(_, provenance)| is_binding(provenance))
    }

    fn neighbors(&self, id: &ObjectId, direction: Direction) -> Vec<(ObjectId, Provenance)> {
        let Some(&index) = self.nodes.get(id) else {
            return Vec::new();
        };
        self.graph
            .edges_directed(index, direction)
            .map(|edge| {
                let other = match direction {
                    Direction::Incoming => edge.source(),
                    Direction::Outgoing => edge.target(),
                };
                (self.graph[other].clone(), edge.weight().clone())
            })
            .collect()
    }

    /// The petgraph indices reachability starts from: every root target,
    /// every role, every kept object — a kept table with its members — and
    /// every queried object, a queried table with its columns.
    pub(super) fn seed_indices(&self, include_possible: bool) -> Vec<NodeIndex> {
        let mut seeds: Vec<NodeIndex> = self
            .roots
            .iter()
            .filter(|(_, site)| include_possible || !site.is_possible())
            .filter_map(|(id, _)| self.nodes.get(id).copied())
            .collect();
        let kept = !self.kept.is_empty();
        // A table expression (`EVALUATE 'Sales'`, an Excel drillthrough,
        // `ADDCOLUMNS('Sales', …)`) returns every column, so a queried table
        // keeps its columns — but not its measures, which it never returns.
        let queried_tables: HashSet<&NameKey> = self
            .queried
            .iter()
            .filter_map(|queried| match &queried.id {
                ObjectId::Table { table } => Some(table),
                _ => None,
            })
            .collect();
        seeds.extend(
            self.nodes
                .iter()
                .filter(|(id, _)| {
                    matches!(id, ObjectId::Role { .. })
                        || (kept && self.kept_by(id).is_some())
                        || matches!(id, ObjectId::Column { table, .. } if queried_tables.contains(table))
                })
                .map(|(_, &index)| index),
        );
        seeds.extend(
            self.queried
                .iter()
                .filter_map(|queried| self.nodes.get(&queried.id).copied()),
        );
        seeds
    }

    /// The petgraph indices the weak pass starts from on its own: the key
    /// columns of every kept relationship. Keeping a relationship counts as
    /// activating it, so its keys stay live even when it is inactive — weakly,
    /// because a relationship never keeps its tables alive.
    pub(super) fn weak_seed_indices(&self) -> Vec<NodeIndex> {
        self.kept
            .iter()
            .filter_map(|kept| match &kept.id {
                ObjectId::Relationship {
                    from_table,
                    from_column,
                    to_table,
                    to_column,
                } => Some([
                    ObjectId::Column {
                        table: from_table.clone(),
                        column: from_column.clone(),
                    },
                    ObjectId::Column {
                        table: to_table.clone(),
                        column: to_column.clone(),
                    },
                ]),
                _ => None,
            })
            .flatten()
            .filter_map(|id| self.nodes.get(&id).copied())
            .collect()
    }

    /// The set of nodes reachable from `seeds` over the edges `allowed`.
    pub(super) fn reach(
        &self,
        seeds: impl IntoIterator<Item = NodeIndex>,
        allowed: impl Fn(&Provenance) -> bool,
    ) -> HashSet<NodeIndex> {
        let mut seen: HashSet<NodeIndex> = seeds.into_iter().collect();
        let mut queue: Vec<NodeIndex> = seen.iter().copied().collect();
        while let Some(index) = queue.pop() {
            for edge in self.graph.edges_directed(index, Direction::Outgoing) {
                if !allowed(edge.weight()) {
                    continue;
                }
                if seen.insert(edge.target()) {
                    queue.push(edge.target());
                }
            }
        }
        seen
    }

    /// The tables outside `live` that lie on a filter path between two
    /// distinct live tables: removing one would cut the path, so a filter on
    /// the first table would stop reaching the second. Only a live
    /// relationship's direction counts — a path that dead-ends in a table, or
    /// leads back to where it started, keeps nothing.
    pub(super) fn bridge_tables(&self, live: &HashSet<NodeIndex>) -> HashSet<NodeIndex> {
        let mut forward: HashMap<NodeIndex, Vec<NodeIndex>> = HashMap::new();
        let mut backward: HashMap<NodeIndex, Vec<NodeIndex>> = HashMap::new();
        let mut live_tables: HashSet<NodeIndex> = HashSet::new();
        for flow in &self.filter_flows {
            if !flow.is_active && !live.contains(&flow.relationship) {
                continue;
            }
            forward
                .entry(flow.filtering)
                .or_default()
                .push(flow.filtered);
            backward
                .entry(flow.filtered)
                .or_default()
                .push(flow.filtering);
            live_tables.extend(
                [flow.filtering, flow.filtered]
                    .into_iter()
                    .filter(|table| live.contains(table)),
            );
        }
        let mut bridges = HashSet::new();
        for &start in &live_tables {
            // The dead tables a filter on `start` reaches, and the other live
            // tables it lands on through them.
            let mut reached: HashSet<NodeIndex> = HashSet::new();
            let mut ends: Vec<NodeIndex> = Vec::new();
            let mut queue = vec![start];
            while let Some(table) = queue.pop() {
                for &next in forward.get(&table).into_iter().flatten() {
                    if live.contains(&next) {
                        if table != start && next != start {
                            ends.push(next);
                        }
                    } else if reached.insert(next) {
                        queue.push(next);
                    }
                }
            }
            // Walk back from those ends: every reached dead table on the way
            // carries the filter to one of them.
            let mut on_path: HashSet<NodeIndex> = HashSet::new();
            let mut queue = ends;
            while let Some(table) = queue.pop() {
                for &previous in backward.get(&table).into_iter().flatten() {
                    if reached.contains(&previous) && on_path.insert(previous) {
                        queue.push(previous);
                    }
                }
            }
            bridges.extend(on_path);
        }
        bridges
    }

    /// The node key at a petgraph index.
    pub(super) fn object_at(&self, index: NodeIndex) -> &ObjectId {
        &self.graph[index]
    }
}

/// One object the model declares deliberately kept: a `ripbi_keep` annotation
/// on it (issue #151).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptObject {
    /// The annotated object.
    pub id: ObjectId,
    /// The annotation's free-text reason; empty when it gives none.
    pub reason: String,
}

/// The table `id` is a member of, for the kinds a kept table carries along:
/// columns, measures, hierarchies, calculation items, and partitions.
fn table_member_of(id: &ObjectId) -> Option<&NameKey> {
    match id {
        ObjectId::Column { table, .. }
        | ObjectId::Measure { table, .. }
        | ObjectId::Hierarchy { table, .. }
        | ObjectId::CalculationItem { table, .. }
        | ObjectId::Partition { table, .. } => Some(table),
        _ => None,
    }
}

/// One auto date/time table with the second, provenance-based verdict: does a
/// report *bind* the machinery, or is it kept alive only by the engine's own
/// relationship?
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoDateTimeVerdict {
    /// The auto date/time table.
    pub id: ObjectId,
    /// The verdict.
    pub verdict: AutoDateTimeStatus,
    /// The user's date column the machinery serves, when a variation
    /// declaration or the hidden relationship ties the table to one — the
    /// `for 'Date'[OrderDate]` display. `None` for the template table, which
    /// relates to nothing.
    pub source_column: Option<ObjectId>,
}

/// The provenance-based verdict for one auto date/time table — the three
/// states of issue #16, none of which plain reachability can produce.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AutoDateTimeStatus {
    /// A report binding lands on the table or one of its members: the
    /// machinery is in use, and the advice is to replace it with a real date
    /// table.
    InUse,
    /// No report binding touches it, yet the machinery is still live: the
    /// framework relationship to a used date column keeps it alive. Pure
    /// bloat — disable auto date/time.
    UnusedByReports,
    /// Reachability never reached it at all: dead with its dead chain.
    Dead,
}

/// The user's date column whose variation points at `table` — through the
/// variation's relationship or its default-hierarchy reference.
fn variation_source_column(db: &TabularDatabase, table: &str) -> Option<ObjectId> {
    let target = fold_name(table);
    for t in &db.tables {
        for column in &t.columns {
            for variation in &column.variations {
                let via_hierarchy = variation
                    .default_hierarchy
                    .as_ref()
                    .is_some_and(|reference| fold_name(&reference.table) == target);
                let via_relationship = variation
                    .relationship
                    .as_ref()
                    .and_then(|name| {
                        db.relationships
                            .iter()
                            .find(|rel| rel.name.as_deref() == Some(name.as_str()))
                    })
                    .is_some_and(|rel| {
                        fold_name(&rel.from_table) == target || fold_name(&rel.to_table) == target
                    });
                if via_hierarchy || via_relationship {
                    return Some(ObjectId::Column {
                        table: NameKey::new(&t.name),
                        column: NameKey::new(&column.name),
                    });
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::NameKey;
    use crate::model::{
        Column, ColumnKind, ColumnPermission, DaxExpressionKind, Function, Hierarchy,
        HierarchyLevel, HierarchyRef, Measure, MetadataPermission, ParameterValuesColumn,
        Partition, PartitionSource, RefreshPolicy, Relationship, Role, SharedExpression, Table,
        TablePermission, Variation,
    };
    use crate::report::{
        Bookmark, BookmarkSection, BookmarkVisual, FieldTarget, FieldWell, Filter, Page,
        Projection, Visual,
    };

    fn column(name: &str) -> Column {
        Column {
            name: name.to_string(),
            ..Default::default()
        }
    }

    fn measure(name: &str, expression: &str) -> Measure {
        Measure {
            name: name.to_string(),
            expression: expression.to_string(),
            ..Default::default()
        }
    }

    fn m_partition(name: &str, expression: &str) -> Partition {
        Partition {
            mode: Default::default(),
            name: name.to_string(),
            source: PartitionSource::M {
                expression: expression.to_string(),
            },
        }
    }

    fn table(name: &str) -> Table {
        Table {
            name: name.to_string(),
            ..Default::default()
        }
    }

    fn table_id(name: &str) -> ObjectId {
        ObjectId::Table {
            table: NameKey::new(name),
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

    fn report_measure_id(name: &str) -> ObjectId {
        ObjectId::ReportMeasure {
            measure: NameKey::new(name),
        }
    }

    /// A visual on page `page` projecting `targets` into its Values well.
    fn visual_page(page: &str, visual: &str, targets: &[FieldTarget]) -> ReportModel {
        ReportModel {
            name: Some("Mini".to_string()),
            pages: vec![Page {
                metadata: Default::default(),
                name: NameKey::new(page),
                display_name: None,
                is_hidden: false,
                filters: Vec::new(),
                binding: None,
                visuals: vec![Visual {
                    calculations: Default::default(),
                    name: NameKey::new(visual),
                    visual_type: "card".to_string(),
                    title: None,
                    wells: vec![FieldWell {
                        role: "Values".to_string(),
                        projections: targets
                            .iter()
                            .map(|target| Projection {
                                target: target.clone(),
                                query_ref: None,
                                active: true,
                            })
                            .collect(),
                    }],
                    filters: Vec::new(),
                    sorts: Vec::new(),
                    conditional_formatting: Vec::new(),
                    alt_text: Vec::new(),
                    tooltip_page: None,
                }],
            }],
            ..Default::default()
        }
    }

    fn measure_target(table: &str, name: &str) -> FieldTarget {
        FieldTarget::Measure {
            home_table: Some(NameKey::new(table)),
            measure: NameKey::new(name),
        }
    }

    fn column_target(table: &str, column: &str) -> FieldTarget {
        FieldTarget::Column {
            table: NameKey::new(table),
            column: NameKey::new(column),
        }
    }

    /// A visual in the phone layout (`definition.mobile/`) projecting `targets`
    /// into its Values well — the layout-aware twin of [`visual_page`].
    fn visual_mobile_page(page: &str, visual: &str, targets: &[FieldTarget]) -> ReportModel {
        let mut report = visual_page(page, visual, targets);
        report.mobile_pages = std::mem::take(&mut report.pages);
        report
    }

    /// The finding for `id`, panicking with a readable message when absent.
    fn find<'a>(unused: &'a [UnusedObject], id: &ObjectId) -> &'a UnusedObject {
        unused
            .iter()
            .find(|finding| &finding.id == id)
            .unwrap_or_else(|| panic!("{id} expected in the unused set"))
    }

    fn not_unused(unused: &[UnusedObject], id: &ObjectId) {
        assert!(
            !unused.iter().any(|finding| &finding.id == id),
            "{id} must be live"
        );
    }

    mod construction {
        use super::*;

        #[test]
        fn every_model_object_gets_a_node_even_when_isolated() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    columns: vec![column("Amount")],
                    ..Default::default()
                }],
                functions: vec![Function {
                    keep: None,
                    name: "MyFunc".to_string(),
                    expression: "1".to_string(),
                    is_hidden: false,
                }],
                ..Default::default()
            };

            let graph = DependencyGraph::build(&db, &[]);

            let ids: Vec<_> = graph.object_ids().cloned().collect();
            assert!(ids.contains(&table_id("Sales")));
            assert!(ids.contains(&column_id("Sales", "Amount")));
            assert!(ids.contains(&ObjectId::Function {
                name: NameKey::new("MyFunc")
            }));
        }

        #[test]
        fn identical_edges_are_deduped_but_distinct_provenance_is_kept() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    columns: vec![column("Amount")],
                    measures: vec![measure(
                        "Total",
                        "SUM('Sales'[Amount]) + SUM('Sales'[Amount])",
                    )],
                    ..Default::default()
                }],
                ..Default::default()
            };

            let graph = DependencyGraph::build(&db, &[]);

            // The measure's outgoing edges: containment in its table, plus
            // exactly ONE DAX edge to the column even though the reference is
            // written twice.
            let producers = graph.producers_of(&measure_id("Sales", "Total"));
            assert_eq!(producers.len(), 2);
            assert_eq!(
                producers
                    .iter()
                    .filter(|(id, _)| *id == column_id("Sales", "Amount"))
                    .count(),
                1,
                "identical (from, to, provenance) triples dedupe"
            );
            // …while the column's only consumer is the measure's DAX edge; its
            // containment edge points the other way, at the table.
            let consumers = graph.consumers_of(&column_id("Sales", "Amount"));
            assert_eq!(consumers.len(), 1);
            assert!(matches!(
                consumers[0].1,
                Provenance::Dax {
                    kind: DaxExpressionKind::Measure
                }
            ));
            assert_eq!(consumers[0].0, measure_id("Sales", "Total"));
            assert!(
                graph
                    .consumers_of(&table_id("Sales"))
                    .iter()
                    .any(|(id, p)| *id == column_id("Sales", "Amount")
                        && matches!(
                            p,
                            Provenance::Structural {
                                role: StructuralEdge::TableMember
                            }
                        ))
            );
        }

        /// A shared expression whose M text names itself keeps nothing alive:
        /// self-references are dropped rather than recorded.
        #[test]
        fn self_references_are_dropped() {
            let db = TabularDatabase {
                expressions: vec![SharedExpression {
                    name: "Recursive".to_string(),
                    expression: "Recursive + 1".to_string(),
                    ..Default::default()
                }],
                ..Default::default()
            };

            let graph = DependencyGraph::build(&db, &[]);
            let id = ObjectId::Expression {
                name: NameKey::new("Recursive"),
            };

            assert!(graph.producers_of(&id).is_empty());
            assert!(graph.consumers_of(&id).is_empty());
        }
    }

    mod liveness {
        use super::*;

        /// A field bound only by the phone layout is live: phone users see it,
        /// so ignoring `definition.mobile/` would report a false "unused"
        /// (issue #49).
        #[test]
        fn a_mobile_only_binding_keeps_its_target_alive() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    columns: vec![column("Units")],
                    measures: vec![measure("Total", "SUM('Sales'[Units])")],
                    partitions: vec![m_partition("Sales", "let Source = 1 in Source")],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let report = visual_mobile_page("P1", "VM", &[measure_target("Sales", "Total")]);
            let graph = DependencyGraph::build(&db, &[&report]);
            let unused = graph.unused_objects();

            not_unused(&unused, &measure_id("Sales", "Total"));
            not_unused(&unused, &table_id("Sales"));

            // The root carries the phone-layout marker, so an audit can tell
            // the two layouts apart.
            let roots = graph.roots();
            assert_eq!(roots.len(), 1);
            assert_eq!(roots[0].0, measure_id("Sales", "Total"));
            let Provenance::Binding(edge) = &roots[0].1 else {
                panic!("a root carries binding provenance");
            };
            assert!(edge.mobile);
        }

        /// The far-table policy: a live table keeps its relationship and both
        /// key columns alive, but the far table stays unused — its key column,
        /// alive only as a relationship endpoint, cannot keep it.
        #[test]
        fn a_relationship_does_not_keep_its_far_table_alive() {
            let db = TabularDatabase {
                tables: vec![
                    Table {
                        name: "Sales".to_string(),
                        columns: vec![column("Key")],
                        partitions: vec![m_partition("Sales", "let Source = 1 in Source")],
                        ..Default::default()
                    },
                    Table {
                        name: "DimOld".to_string(),
                        columns: vec![column("Key"), column("Notes")],
                        partitions: vec![m_partition("DimOld", "let Source = 2 in Source")],
                        ..Default::default()
                    },
                ],
                relationships: vec![Relationship {
                    keep: None,
                    name: None,
                    from_table: "Sales".to_string(),
                    from_column: "Key".to_string(),
                    to_table: "DimOld".to_string(),
                    to_column: "Key".to_string(),
                    is_active: true,
                    ..Default::default()
                }],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[column_target("Sales", "Key")]);
            let graph = DependencyGraph::build(&db, &[&report]);
            let unused = graph.unused_objects();

            // The used side is entirely live, weak parts included.
            not_unused(&unused, &table_id("Sales"));
            not_unused(&unused, &column_id("Sales", "Key"));
            not_unused(
                &unused,
                &ObjectId::Relationship {
                    from_table: NameKey::new("Sales"),
                    from_column: NameKey::new("Key"),
                    to_table: NameKey::new("DimOld"),
                    to_column: NameKey::new("Key"),
                },
            );

            // The far table is unused despite its live key column…
            let dim_old = find(&unused, &table_id("DimOld"));
            assert_eq!(dim_old.used_by.len(), 2, "its two columns contain it");
            let by_key = dim_old
                .used_by
                .iter()
                .find(|used| used.id == column_id("DimOld", "Key"))
                .expect("the key column references its table");
            assert!(
                !by_key.also_unused,
                "the key column is live, kept by the relationship endpoint"
            );
            assert!(matches!(
                by_key.provenance,
                Provenance::Structural {
                    role: StructuralEdge::TableMember
                }
            ));

            // …and so are its other column and its partition, annotated.
            let notes = find(&unused, &column_id("DimOld", "Notes"));
            assert!(notes.used_by.is_empty(), "an orphan has no consumers");
            let partition = find(
                &unused,
                &ObjectId::Partition {
                    table: NameKey::new("DimOld"),
                    partition: NameKey::new("DimOld"),
                },
            );
            assert_eq!(partition.used_by.len(), 1);
            assert!(partition.used_by[0].also_unused);
            assert_eq!(partition.used_by[0].id, table_id("DimOld"));
        }

        /// One table per name, its columns, and a partition.
        fn plain_table(name: &str, columns: &[&str]) -> Table {
            Table {
                name: name.to_string(),
                columns: columns.iter().map(|name| column(name)).collect(),
                partitions: vec![m_partition(name, "let Source = 1 in Source")],
                ..Default::default()
            }
        }

        /// An active many-to-one relationship on same-named key columns.
        fn many_to_one(from_table: &str, to_table: &str, key: &str) -> Relationship {
            Relationship {
                from_table: from_table.to_string(),
                from_column: key.to_string(),
                to_table: to_table.to_string(),
                to_column: key.to_string(),
                ..Default::default()
            }
        }

        /// A snowflake `Sales → Bridge → User`, plus `Bridge → Region` off to
        /// the side: a filter on `User` reaches `Sales` only through `Bridge`.
        fn snowflake() -> TabularDatabase {
            TabularDatabase {
                tables: vec![
                    plain_table("Sales", &["Amt", "BridgeKey"]),
                    plain_table("Bridge", &["BridgeKey", "UserKey", "RegionKey", "Notes"]),
                    plain_table("User", &["UserKey", "Name"]),
                    plain_table("Region", &["RegionKey"]),
                ],
                relationships: vec![
                    many_to_one("Sales", "Bridge", "BridgeKey"),
                    many_to_one("Bridge", "User", "UserKey"),
                    many_to_one("Bridge", "Region", "RegionKey"),
                ],
                ..Default::default()
            }
        }

        /// Two fact tables sharing a `Date` dimension: `Date` filters both,
        /// but neither filters the other through it — unless `Sales → Date`
        /// filters both ways.
        fn shared_dimension(sales_both_ways: bool) -> TabularDatabase {
            let mut sales = many_to_one("Sales", "Date", "DateKey");
            if sales_both_ways {
                sales.filtering.cross_filter = crate::model::CrossFilter::Both;
            }
            TabularDatabase {
                tables: vec![
                    plain_table("Sales", &["Amt", "DateKey"]),
                    plain_table("Budget", &["Amt", "DateKey"]),
                    plain_table("Date", &["DateKey"]),
                ],
                relationships: vec![sales, many_to_one("Budget", "Date", "DateKey")],
                ..Default::default()
            }
        }

        /// A dead table on the filter path between two live tables is a
        /// bridge: deleting it would break the filter, so it stays live —
        /// with its partition, but not its unreferenced columns.
        #[test]
        fn a_table_bridging_two_live_tables_stays_live() {
            let report = visual_page(
                "P1",
                "V1",
                &[column_target("Sales", "Amt"), column_target("User", "Name")],
            );
            let unused = DependencyGraph::build(&snowflake(), &[&report]).unused_objects();

            not_unused(&unused, &table_id("Bridge"));
            not_unused(
                &unused,
                &ObjectId::Partition {
                    table: NameKey::new("Bridge"),
                    partition: NameKey::new("Bridge"),
                },
            );
            assert!(
                find(&unused, &column_id("Bridge", "Notes"))
                    .used_by
                    .is_empty()
            );
            // A table off the path stays unused.
            find(&unused, &table_id("Region"));
        }

        /// The path runs in the filter's direction, from any live table: a
        /// filter on `Region` reaches `Sales` through `Bridge` too.
        #[test]
        fn a_bridge_is_found_from_either_live_end() {
            let report = visual_page(
                "P1",
                "V1",
                &[
                    column_target("Sales", "Amt"),
                    column_target("Region", "RegionKey"),
                ],
            );
            let unused = DependencyGraph::build(&snowflake(), &[&report]).unused_objects();
            not_unused(&unused, &table_id("Bridge"));
            find(&unused, &table_id("User"));
        }

        /// A dead dimension filtering two live fact tables carries no filter
        /// between them, so it is not a bridge.
        #[test]
        fn a_dead_dimension_shared_by_two_facts_is_not_a_bridge() {
            let report = visual_page(
                "P1",
                "V1",
                &[
                    column_target("Sales", "Amt"),
                    column_target("Budget", "Amt"),
                ],
            );
            let unused =
                DependencyGraph::build(&shared_dimension(false), &[&report]).unused_objects();
            find(&unused, &table_id("Date"));
        }

        /// A both-ways relationship carries the filter back up to the
        /// dimension, and on to the other fact table.
        #[test]
        fn a_both_ways_relationship_makes_a_shared_dimension_a_bridge() {
            let report = visual_page(
                "P1",
                "V1",
                &[
                    column_target("Sales", "Amt"),
                    column_target("Budget", "Amt"),
                ],
            );
            let unused =
                DependencyGraph::build(&shared_dimension(true), &[&report]).unused_objects();
            not_unused(&unused, &table_id("Date"));
        }

        /// An inactive relationship nothing activates carries no filter, so
        /// a path through it bridges nothing.
        #[test]
        fn an_unactivated_inactive_relationship_bridges_nothing() {
            let mut db = snowflake();
            db.relationships[1].is_active = false;
            let report = visual_page(
                "P1",
                "V1",
                &[column_target("Sales", "Amt"), column_target("User", "Name")],
            );
            let unused = DependencyGraph::build(&db, &[&report]).unused_objects();
            find(&unused, &table_id("Bridge"));
        }

        /// An inactive relationship nothing activates is itself a finding,
        /// and its key columns are findings pointing back at it — the
        /// `only used by … (also unused)` chain shape. Only a live
        /// `USERELATIONSHIP` reference can switch it on at query time.
        #[test]
        fn an_unactivated_inactive_relationship_is_a_finding_with_its_keys() {
            let relationship_id = ObjectId::Relationship {
                from_table: NameKey::new("Sales"),
                from_column: NameKey::new("Key"),
                to_table: NameKey::new("DimOld"),
                to_column: NameKey::new("Key"),
            };
            let db = TabularDatabase {
                tables: vec![
                    Table {
                        name: "Sales".to_string(),
                        columns: vec![column("Amt"), column("Key")],
                        measures: vec![measure("Total", "SUM('Sales'[Amt])")],
                        partitions: vec![m_partition("Sales", "let Source = 1 in Source")],
                        ..Default::default()
                    },
                    Table {
                        name: "DimOld".to_string(),
                        columns: vec![column("Key"), column("Notes")],
                        partitions: vec![m_partition("DimOld", "let Source = 2 in Source")],
                        ..Default::default()
                    },
                ],
                relationships: vec![Relationship {
                    keep: None,
                    name: None,
                    from_table: "Sales".to_string(),
                    from_column: "Key".to_string(),
                    to_table: "DimOld".to_string(),
                    to_column: "Key".to_string(),
                    is_active: false,
                    ..Default::default()
                }],
                ..Default::default()
            };
            // Only `Total` is bound: `Sales` is live, `DimOld` is not, and
            // the inactive relationship must not rescue its keys — or itself.
            let report = visual_page("P1", "V1", &[measure_target("Sales", "Total")]);
            let graph = DependencyGraph::build(&db, &[&report]);
            let unused = graph.unused_objects();

            let dependencies = graph.field_dependencies(&measure_id("Sales", "Total"));
            assert!(dependencies.contains(&&table_id("Sales")));
            assert!(!dependencies.contains(&&relationship_id));

            not_unused(&unused, &table_id("Sales"));

            // The relationship is a finding; its two tables are the recorded
            // consumers that could not keep it alive — `Sales` live, `DimOld`
            // itself unused.
            let relationship = find(&unused, &relationship_id);
            assert_eq!(relationship.used_by.len(), 2);
            assert!(relationship.used_by.iter().all(|used| matches!(
                &used.provenance,
                Provenance::Structural {
                    role: StructuralEdge::InactiveRelationship
                }
            )));
            let sales_side = relationship
                .used_by
                .iter()
                .find(|used| used.id == table_id("Sales"))
                .expect("the from table references the relationship");
            assert!(!sales_side.also_unused);

            // Both keys point back at the unactivated relationship — the
            // `only used by … (also unused)` chain shape.
            for (table_name, column_name) in [("Sales", "Key"), ("DimOld", "Key")] {
                let finding = find(&unused, &column_id(table_name, column_name));
                assert_eq!(
                    finding.used_by.len(),
                    1,
                    "the inactive relationship is the only reference"
                );
                assert!(finding.used_by[0].also_unused);
                assert_eq!(finding.used_by[0].id, relationship_id);
                assert!(matches!(
                    &finding.used_by[0].provenance,
                    Provenance::Structural {
                        role: StructuralEdge::InactiveRelationshipEndpoint
                    }
                ));
            }
            // And `DimOld` is still a finding: a dead key column must not
            // pull its own table along.
            find(&unused, &table_id("DimOld"));
        }

        /// The other half of the rule: a live measure switching the inactive
        /// relationship on with `USERELATIONSHIP` is an ordinary DAX
        /// reference, and it keeps both key columns alive.
        #[test]
        fn a_live_userelationship_measure_keeps_inactive_keys_alive() {
            let db = TabularDatabase {
                tables: vec![
                    Table {
                        name: "Sales".to_string(),
                        columns: vec![column("Amt"), column("Key")],
                        measures: vec![measure(
                            "Old Total",
                            "CALCULATE(SUM('Sales'[Amt]), USERELATIONSHIP('Sales'[Key], 'DimOld'[Key]))",
                        )],
                        partitions: vec![m_partition("Sales", "let Source = 1 in Source")],
                        ..Default::default()
                    },
                    Table {
                        name: "DimOld".to_string(),
                        columns: vec![column("Key"), column("Notes")],
                        partitions: vec![m_partition("DimOld", "let Source = 2 in Source")],
                        ..Default::default()
                    },
                ],
                relationships: vec![Relationship {
                    keep: None,
                    name: None,
                    from_table: "Sales".to_string(),
                    from_column: "Key".to_string(),
                    to_table: "DimOld".to_string(),
                    to_column: "Key".to_string(),
                    is_active: false,
                    ..Default::default()
                }],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[measure_target("Sales", "Old Total")]);
            let graph = DependencyGraph::build(&db, &[&report]);
            let unused = graph.unused_objects();

            not_unused(&unused, &column_id("Sales", "Key"));
            not_unused(&unused, &column_id("DimOld", "Key"));
            // The live measure's call is the activation edge itself: the
            // relationship stays alive even though no table needs it.
            not_unused(
                &unused,
                &ObjectId::Relationship {
                    from_table: NameKey::new("Sales"),
                    from_column: NameKey::new("Key"),
                    to_table: NameKey::new("DimOld"),
                    to_column: NameKey::new("Key"),
                },
            );
            // The measure's `USERELATIONSHIP` arguments are ordinary DAX
            // references, so containment applies on top: `DimOld` stays alive
            // through its live key column, and only `Notes` is left dead.
            not_unused(&unused, &table_id("DimOld"));
            let notes = find(&unused, &column_id("DimOld", "Notes"));
            assert!(notes.used_by.is_empty());
        }

        /// An RLS filter is rooted at its role: the filtered column stays alive
        /// even though no report binding and no DAX references it.
        #[test]
        fn an_rls_filter_keeps_its_column_and_table_alive() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    columns: vec![column("Region")],
                    ..Default::default()
                }],
                roles: vec![Role {
                    name: "Reader".to_string(),
                    table_permissions: vec![TablePermission {
                        table: "Sales".to_string(),
                        filter_expression: Some("'Sales'[Region] = \"West\"".to_string()),
                    }],
                    column_permissions: Vec::new(),
                }],
                ..Default::default()
            };

            let graph = DependencyGraph::build(&db, &[]);
            let unused = graph.unused_objects();

            assert!(
                unused.is_empty(),
                "the role seeds the filter, the filter keeps the column, the column keeps the table"
            );
            let consumers = graph.consumers_of(&column_id("Sales", "Region"));
            assert_eq!(consumers.len(), 1);
            assert_eq!(
                consumers[0].0,
                ObjectId::Role {
                    role: NameKey::new("Reader")
                }
            );
            assert!(matches!(
                consumers[0].1,
                Provenance::Dax {
                    kind: DaxExpressionKind::RlsFilter
                }
            ));
        }

        /// A metadata-only role permission keeps the granted table alive.
        #[test]
        fn a_metadata_only_permission_keeps_its_table_alive() {
            let db = TabularDatabase {
                tables: vec![table("Sales")],
                roles: vec![Role {
                    name: "Reader".to_string(),
                    table_permissions: vec![TablePermission {
                        table: "Sales".to_string(),
                        filter_expression: None,
                    }],
                    column_permissions: Vec::new(),
                }],
                ..Default::default()
            };

            let graph = DependencyGraph::build(&db, &[]);

            assert!(graph.unused_objects().is_empty());
        }

        /// An object-level permission keeps its column alive whether it grants
        /// or revokes (`none`) access, with the same provenance as the table
        /// rule; the kept-alive column carries its table along through
        /// containment, since dropping the table would break the role too.
        #[test]
        fn a_column_permission_keeps_its_column_alive() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    columns: vec![column("Customer Email")],
                    ..Default::default()
                }],
                roles: vec![Role {
                    name: "Reader".to_string(),
                    table_permissions: Vec::new(),
                    column_permissions: vec![ColumnPermission {
                        table: "Sales".to_string(),
                        column: "Customer Email".to_string(),
                        metadata_permission: Some(MetadataPermission::Denied),
                    }],
                }],
                ..Default::default()
            };

            let graph = DependencyGraph::build(&db, &[]);
            let unused = graph.unused_objects();

            assert!(unused.is_empty(), "the role references the column");
            let consumers = graph.consumers_of(&column_id("Sales", "Customer Email"));
            assert_eq!(consumers.len(), 1);
            assert_eq!(
                consumers[0].0,
                ObjectId::Role {
                    role: NameKey::new("Reader")
                }
            );
            assert!(matches!(
                consumers[0].1,
                Provenance::Structural {
                    role: StructuralEdge::RolePermission
                }
            ));
            // Containment: the secured column keeps its table alive.
            not_unused(&unused, &table_id("Sales"));
        }

        /// A permission naming a column the model no longer has keeps nothing
        /// alive — the miss is data, never a fabricated node.
        #[test]
        fn a_column_permission_on_a_missing_column_keeps_nothing_alive() {
            let db = TabularDatabase {
                tables: vec![table("Sales")],
                roles: vec![Role {
                    name: "Reader".to_string(),
                    table_permissions: Vec::new(),
                    column_permissions: vec![ColumnPermission {
                        table: "Sales".to_string(),
                        column: "Dropped".to_string(),
                        metadata_permission: Some(MetadataPermission::Granted),
                    }],
                }],
                ..Default::default()
            };

            let graph = DependencyGraph::build(&db, &[]);
            let unused = graph.unused_objects();

            find(&unused, &table_id("Sales"));
        }

        /// With no reports and no roles, nothing is reachable: everything is
        /// unused, which is the caller's signal that no roots were found.
        #[test]
        fn a_model_with_no_roots_reports_everything_unused() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    columns: vec![column("Amount")],
                    partitions: vec![m_partition("Sales", "let Source = 1 in Source")],
                    ..Default::default()
                }],
                ..Default::default()
            };

            let graph = DependencyGraph::build(&db, &[]);

            assert_eq!(graph.unused_objects().len(), 3);
            assert!(graph.roots().is_empty());
        }

        /// An unused report measure is dead, and what only it references
        /// carries the "also unused" annotation.
        #[test]
        fn an_unused_report_measure_is_dead_and_annotates_its_chain() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    columns: vec![column("Amount"), column("Old")],
                    measures: vec![measure("Total", "SUM('Sales'[Amount])")],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let mut report = visual_page("P1", "V1", &[measure_target("Sales", "Total")]);
            report.measures.push(crate::report::ReportMeasure {
                name: NameKey::new("Local"),
                expression: "SUM('Sales'[Old])".to_string(),
                format_string: None,
            });

            let graph = DependencyGraph::build(&db, &[&report]);
            let unused = graph.unused_objects();

            let local = find(&unused, &report_measure_id("Local"));
            assert!(local.used_by.is_empty(), "no visual binds it");
            let old = find(&unused, &column_id("Sales", "Old"));
            assert_eq!(old.used_by.len(), 1);
            assert_eq!(old.used_by[0].id, report_measure_id("Local"));
            assert!(old.used_by[0].also_unused);
            not_unused(&unused, &column_id("Sales", "Amount"));
        }

        /// A visual can bind a report measure directly; the report measure
        /// shadows a model measure of the same name, which then reads as
        /// unreferenced from this report.
        #[test]
        fn a_visual_binding_resolves_to_the_shadowing_report_measure() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    measures: vec![measure("Total", "0")],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let mut report = visual_page("P1", "V1", &[measure_target("Sales", "Total")]);
            report.measures.push(crate::report::ReportMeasure {
                name: NameKey::new("Total"),
                expression: "[Model Total]".to_string(),
                format_string: None,
            });

            let graph = DependencyGraph::build(&db, &[&report]);

            // The binding landed on the report measure, not the model measure.
            assert_eq!(graph.roots_of(&report_measure_id("Total")).len(), 1);
            assert!(graph.roots_of(&measure_id("Sales", "Total")).is_empty());
            let unused = graph.unused_objects();
            not_unused(&unused, &report_measure_id("Total"));
            let shadowed = find(&unused, &measure_id("Sales", "Total"));
            assert!(shadowed.used_by.is_empty());
        }

        /// Sort-by chains: an unused sorted column drags its unused sort
        /// column along, with the annotation naming the chain.
        #[test]
        fn a_sort_by_chain_is_annotated() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Date".to_string(),
                    columns: vec![
                        Column {
                            name: "Month Name".to_string(),
                            sort_by_column: Some("Month Num".to_string()),
                            ..Default::default()
                        },
                        column("Month Num"),
                    ],
                    ..Default::default()
                }],
                ..Default::default()
            };

            let graph = DependencyGraph::build(&db, &[]);
            let unused = graph.unused_objects();

            let month_name = find(&unused, &column_id("Date", "Month Name"));
            assert!(month_name.used_by.is_empty());
            let month_num = find(&unused, &column_id("Date", "Month Num"));
            assert_eq!(month_num.used_by.len(), 1);
            assert_eq!(month_num.used_by[0].id, column_id("Date", "Month Name"));
            assert!(month_num.used_by[0].also_unused);
            assert!(matches!(
                month_num.used_by[0].provenance,
                Provenance::Structural {
                    role: StructuralEdge::SortByColumn
                }
            ));
        }

        /// Group-by chains mirror sort-by: an unused grouping column drags
        /// its unused group column along, with the annotation naming the chain.
        #[test]
        fn a_group_by_chain_is_annotated() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    columns: vec![
                        Column {
                            name: "Amount".to_string(),
                            group_by_columns: vec!["Bucket".to_string()],
                            ..Default::default()
                        },
                        column("Bucket"),
                    ],
                    ..Default::default()
                }],
                ..Default::default()
            };

            let graph = DependencyGraph::build(&db, &[]);
            let unused = graph.unused_objects();

            let amount = find(&unused, &column_id("Sales", "Amount"));
            assert!(amount.used_by.is_empty());
            let bucket = find(&unused, &column_id("Sales", "Bucket"));
            assert_eq!(bucket.used_by.len(), 1);
            assert_eq!(bucket.used_by[0].id, column_id("Sales", "Amount"));
            assert!(bucket.used_by[0].also_unused);
            assert!(matches!(
                bucket.used_by[0].provenance,
                Provenance::Structural {
                    role: StructuralEdge::GroupByColumn
                }
            ));
        }

        /// A used column keeps its group-by column alive: grouping is part of
        /// how the engine aggregates the column, so a column referenced only
        /// through a group-by is not dead.
        #[test]
        fn a_used_column_keeps_its_group_by_column_alive() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    columns: vec![
                        Column {
                            name: "Amount".to_string(),
                            group_by_columns: vec!["Bucket".to_string()],
                            ..Default::default()
                        },
                        column("Bucket"),
                    ],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[column_target("Sales", "Amount")]);

            let graph = DependencyGraph::build(&db, &[&report]);

            assert!(graph.unused_objects().is_empty());
        }

        /// A dead hierarchy keeps its level columns from being orphans: they
        /// are referenced only by the hierarchy, which is itself unused.
        #[test]
        fn a_dead_hierarchy_annotates_its_level_columns() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Date".to_string(),
                    columns: vec![column("Year")],
                    hierarchies: vec![crate::model::Hierarchy {
                        keep: None,
                        name: "Calendar".to_string(),
                        levels: vec![crate::model::HierarchyLevel {
                            name: "Year".to_string(),
                            column: "Year".to_string(),
                        }],
                        is_hidden: false,
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            };

            let graph = DependencyGraph::build(&db, &[]);
            let unused = graph.unused_objects();

            let hierarchy = find(
                &unused,
                &ObjectId::Hierarchy {
                    table: NameKey::new("Date"),
                    hierarchy: NameKey::new("Calendar"),
                },
            );
            assert!(hierarchy.used_by.is_empty());
            let year = find(&unused, &column_id("Date", "Year"));
            assert_eq!(year.used_by.len(), 1);
            assert!(matches!(
                year.used_by[0].provenance,
                Provenance::Structural {
                    role: StructuralEdge::HierarchyLevel
                }
            ));
            assert!(year.used_by[0].also_unused);
        }

        /// A hierarchy referenced from DAX (`ISINSCOPE('Date'[Calendar])`) is
        /// an extended-resolution candidate the plain binder does not know.
        #[test]
        fn dax_keeps_a_referenced_hierarchy_alive() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Date".to_string(),
                    columns: vec![column("Year")],
                    hierarchies: vec![crate::model::Hierarchy {
                        keep: None,
                        name: "Calendar".to_string(),
                        levels: vec![crate::model::HierarchyLevel {
                            name: "Year".to_string(),
                            column: "Year".to_string(),
                        }],
                        is_hidden: false,
                    }],
                    measures: vec![measure("In Scope", "ISINSCOPE('Date'[Calendar])")],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[measure_target("Date", "In Scope")]);

            let graph = DependencyGraph::build(&db, &[&report]);

            assert!(graph.unused_objects().is_empty());
        }

        /// A report binding on a calculation-group column keeps every item of
        /// its group alive: a slicer or filter over the column can select any
        /// item by name at query time. Structural liveness of the group alone
        /// does not: the dead-chain fixture pins an unselected item staying
        /// dead when only another item's explicit DAX use keeps the table up.
        #[test]
        fn a_binding_on_a_calculation_group_column_keeps_its_items_alive() {
            let db = TabularDatabase {
                tables: vec![
                    Table {
                        name: "Sales".to_string(),
                        columns: vec![column("Amount")],
                        measures: vec![measure("Total", "SUM('Sales'[Amount])")],
                        ..Default::default()
                    },
                    Table {
                        name: "Date Role".to_string(),
                        columns: vec![column("Date Role")],
                        calculation_group: Some(crate::model::CalculationGroup {
                            items: vec![
                                crate::model::CalculationItem {
                                    keep: None,
                                    name: "By Ship Date".to_string(),
                                    expression: "SELECTEDMEASURE()".to_string(),
                                    format_string_expression: None,
                                },
                                crate::model::CalculationItem {
                                    keep: None,
                                    name: "By Due Date".to_string(),
                                    expression: "SELECTEDMEASURE()".to_string(),
                                    format_string_expression: None,
                                },
                            ],
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            };
            let report = visual_page(
                "P1",
                "Slicer",
                &[
                    measure_target("Sales", "Total"),
                    column_target("Date Role", "Date Role"),
                ],
            );

            let graph = DependencyGraph::build(&db, &[&report]);

            assert!(
                graph.unused_objects().is_empty(),
                "the bound column keeps the group, the group's items, and the model alive"
            );
            let consumers = graph.consumers_of(&ObjectId::CalculationItem {
                table: NameKey::new("Date Role"),
                item: NameKey::new("By Ship Date"),
            });
            assert!(
                consumers.iter().any(|(id, provenance)| {
                    *id == column_id("Date Role", "Date Role")
                        && matches!(provenance, Provenance::Binding(_))
                }),
                "the column's binding edge names the item, with the binding site as provenance"
            );
        }

        /// A qualified reference into a calculation group keeps the named
        /// calculation item alive.
        #[test]
        fn dax_keeps_a_referenced_calculation_item_alive() {
            let db = TabularDatabase {
                tables: vec![
                    Table {
                        name: "Sales".to_string(),
                        measures: vec![measure(
                            "YTD Sales",
                            "CALCULATE(SUM('Sales'[Amount]), 'Time Intelligence'[YTD])",
                        )],
                        ..Default::default()
                    },
                    Table {
                        name: "Time Intelligence".to_string(),
                        calculation_group: Some(crate::model::CalculationGroup {
                            items: vec![
                                crate::model::CalculationItem {
                                    keep: None,
                                    name: "YTD".to_string(),
                                    expression: "SELECTEDMEASURE()".to_string(),
                                    format_string_expression: None,
                                },
                                crate::model::CalculationItem {
                                    keep: None,
                                    name: "MTD".to_string(),
                                    expression: "SELECTEDMEASURE()".to_string(),
                                    format_string_expression: None,
                                },
                            ],
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[measure_target("Sales", "YTD Sales")]);

            let graph = DependencyGraph::build(&db, &[&report]);
            let unused = graph.unused_objects();
            let unused_ids: Vec<&ObjectId> = unused.iter().map(|finding| &finding.id).collect();

            assert_eq!(
                unused_ids,
                [&ObjectId::CalculationItem {
                    table: NameKey::new("Time Intelligence"),
                    item: NameKey::new("MTD"),
                }],
                "only the unselected calculation item is unused"
            );
        }

        /// A qualified reference matching nothing keeps its qualifying table
        /// alive — the nearest resolvable candidate.
        #[test]
        fn an_unresolved_qualified_reference_keeps_its_table_alive() {
            let db = TabularDatabase {
                tables: vec![
                    Table {
                        name: "Sales".to_string(),
                        measures: vec![measure("M", "'Ghost'[Nope]")],
                        ..Default::default()
                    },
                    table("Ghost"),
                ],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[measure_target("Sales", "M")]);

            let graph = DependencyGraph::build(&db, &[&report]);

            assert!(graph.unused_objects().is_empty(), "Ghost stays alive");
        }

        /// A reference whose table does not exist either keeps nothing alive.
        #[test]
        fn an_unresolved_reference_without_a_resolvable_part_keeps_nothing_alive() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    measures: vec![measure("M", "'Ghost'[Nope] + [Also Nope]")],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[measure_target("Sales", "M")]);

            let graph = DependencyGraph::build(&db, &[&report]);

            assert_eq!(graph.unused_objects().len(), 0, "only Sales and M exist");
        }

        /// A shared expression named in an M partition is referenced by it —
        /// and if the partition's table is dead, the annotation says so.
        #[test]
        fn m_references_keep_shared_expressions_alive() {
            let db = TabularDatabase {
                tables: vec![
                    Table {
                        name: "Sales".to_string(),
                        partitions: vec![m_partition(
                            "Sales",
                            "let Source = Sql.Database(ServerName) in Source",
                        )],
                        ..Default::default()
                    },
                    Table {
                        name: "DimOld".to_string(),
                        partitions: vec![m_partition(
                            "DimOld",
                            "let Source = LegacyParam in Source",
                        )],
                        ..Default::default()
                    },
                ],
                expressions: vec![
                    SharedExpression {
                        name: "ServerName".to_string(),
                        expression: "\"localhost\"".to_string(),
                        ..Default::default()
                    },
                    SharedExpression {
                        name: "LegacyParam".to_string(),
                        expression: "5".to_string(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            };
            // The visual binds a column that does not exist; the written form
            // still keeps its qualifying table alive.
            let report = visual_page("P1", "V1", &[column_target("Sales", "Anything")]);

            let graph = DependencyGraph::build(&db, &[&report]);
            let unused = graph.unused_objects();

            not_unused(
                &unused,
                &ObjectId::Expression {
                    name: NameKey::new("ServerName"),
                },
            );
            let legacy = find(
                &unused,
                &ObjectId::Expression {
                    name: NameKey::new("LegacyParam"),
                },
            );
            assert_eq!(legacy.used_by.len(), 1);
            assert_eq!(
                legacy.used_by[0].id,
                ObjectId::Partition {
                    table: NameKey::new("DimOld"),
                    partition: NameKey::new("DimOld"),
                }
            );
            assert!(legacy.used_by[0].also_unused);
            assert!(matches!(legacy.used_by[0].provenance, Provenance::M));
        }

        /// Issue #50: a dynamic M query parameter keeps its bound column
        /// alive. The chain: report binding → SampleData[Days] → table →
        /// partition → `MinDays` (M reference) → `DaysList[Days]` (the
        /// `parameterValuesColumn` binding). Nothing references the bound
        /// column directly; no DAX or report field names it.
        #[test]
        fn a_consumed_parameter_keeps_its_bound_column_alive() {
            let db = TabularDatabase {
                tables: vec![
                    Table {
                        name: "DaysList".to_string(),
                        columns: vec![column("Days")],
                        ..Default::default()
                    },
                    Table {
                        name: "SampleData".to_string(),
                        columns: vec![column("Days")],
                        partitions: vec![m_partition(
                            "SampleData",
                            "let Source = Sql.Database(\"s\", \"db\") in Table.SelectRows(Source, each [Days] >= MinDays)",
                        )],
                        ..Default::default()
                    },
                ],
                expressions: vec![SharedExpression {
                    keep: None,
                    name: "MinDays".to_string(),
                    expression: "15".to_string(),
                    parameter_values_column: Some(ParameterValuesColumn {
                        table: "DaysList".to_string(),
                        column: "Days".to_string(),
                    }),
                }],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[column_target("SampleData", "Days")]);

            let graph = DependencyGraph::build(&db, &[&report]);
            let unused = graph.unused_objects();

            assert!(
                unused.is_empty(),
                "the whole chain is live, bound column included: {unused:?}"
            );
            // The bound column is kept alive by exactly one edge: the
            // parameter binding.
            assert_eq!(
                graph.consumers_of(&column_id("DaysList", "Days")),
                [(
                    ObjectId::Expression {
                        name: NameKey::new("MinDays"),
                    },
                    Provenance::Structural {
                        role: StructuralEdge::MParameterBinding,
                    }
                )]
            );
        }

        /// The binding propagates liveness only downward (parameter → column):
        /// an unconsumed parameter is itself a finding, and its bound column
        /// dies with it; a binding naming a column the model no longer has
        /// keeps nothing alive.
        #[test]
        fn an_unconsumed_or_dangling_binding_keeps_nothing_alive() {
            let db = TabularDatabase {
                tables: vec![
                    Table {
                        name: "DaysList".to_string(),
                        columns: vec![column("Days")],
                        ..Default::default()
                    },
                    Table {
                        name: "SampleData".to_string(),
                        columns: vec![column("Days")],
                        partitions: vec![m_partition(
                            "SampleData",
                            "let Source = Sql.Database(\"s\", \"db\") in Source",
                        )],
                        ..Default::default()
                    },
                ],
                expressions: vec![
                    SharedExpression {
                        keep: None,
                        name: "Unconsumed".to_string(),
                        expression: "15".to_string(),
                        parameter_values_column: Some(ParameterValuesColumn {
                            table: "DaysList".to_string(),
                            column: "Days".to_string(),
                        }),
                    },
                    SharedExpression {
                        keep: None,
                        name: "Dangling".to_string(),
                        expression: "1".to_string(),
                        parameter_values_column: Some(ParameterValuesColumn {
                            table: "Ghost".to_string(),
                            column: "Nope".to_string(),
                        }),
                    },
                ],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[column_target("SampleData", "Days")]);

            let graph = DependencyGraph::build(&db, &[&report]);
            let unused = graph.unused_objects();

            let unconsumed = find(
                &unused,
                &ObjectId::Expression {
                    name: NameKey::new("Unconsumed"),
                },
            );
            assert!(unconsumed.used_by.is_empty(), "no partition names it");

            // The bound column survives only through the dead parameter, so it
            // is a finding whose annotation points back at the binding.
            let bound = find(&unused, &column_id("DaysList", "Days"));
            assert_eq!(bound.used_by.len(), 1);
            assert_eq!(
                bound.used_by[0].id,
                ObjectId::Expression {
                    name: NameKey::new("Unconsumed"),
                }
            );
            assert!(matches!(
                bound.used_by[0].provenance,
                Provenance::Structural {
                    role: StructuralEdge::MParameterBinding
                }
            ));
            assert!(bound.used_by[0].also_unused);

            // The dangling binding resolved to nothing: recorded on neither
            // side, never a panic.
            let dangling = find(
                &unused,
                &ObjectId::Expression {
                    name: NameKey::new("Dangling"),
                },
            );
            assert!(dangling.used_by.is_empty());
        }

        /// Shared expressions reference each other: a partition keeps its
        /// staging query alive, and the staging query keeps the parameter it
        /// names alive — one M edge per hop.
        #[test]
        fn an_m_chain_keeps_shared_expressions_alive() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    partitions: vec![m_partition(
                        "Sales",
                        "let Source = Sql.Database(#\"Staging Query\") in Source",
                    )],
                    ..Default::default()
                }],
                expressions: vec![
                    SharedExpression {
                        name: "Staging Query".to_string(),
                        expression: "ServerName".to_string(),
                        ..Default::default()
                    },
                    SharedExpression {
                        name: "ServerName".to_string(),
                        expression: "\"localhost\"".to_string(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[column_target("Sales", "Anything")]);

            let graph = DependencyGraph::build(&db, &[&report]);
            let unused = graph.unused_objects();

            not_unused(
                &unused,
                &ObjectId::Expression {
                    name: NameKey::new("Staging Query"),
                },
            );
            not_unused(
                &unused,
                &ObjectId::Expression {
                    name: NameKey::new("ServerName"),
                },
            );

            // The second hop is the M-to-M edge: the staging query, not the
            // partition, is what names ServerName.
            assert_eq!(
                graph.consumers_of(&ObjectId::Expression {
                    name: NameKey::new("ServerName"),
                }),
                [(
                    ObjectId::Expression {
                        name: NameKey::new("Staging Query"),
                    },
                    Provenance::M
                )]
            );
        }

        /// A column named only inside its own table's Power Query partition
        /// is **not** kept alive. M produces the column and the model maps
        /// onto the query's output, so unloading the column cannot break
        /// refresh — the issue #39 keep was inverted. What the partition's
        /// mention is worth rides on the finding instead
        /// ([`UnusedObject::named_by_m`]): removing the column from the
        /// *script* too means editing those steps.
        #[test]
        fn an_m_partition_names_its_columns_without_keeping_them_alive() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    columns: vec![
                        column("Pk"),
                        column("Amount"),
                        column("Region"),
                        column("Orphaned"),
                    ],
                    partitions: vec![m_partition(
                        "Sales",
                        concat!(
                            "let\n",
                            "    Source = Sql.Database(ServerName, \"db\"),\n",
                            "    Typed = Table.TransformColumnTypes(Source, {{\"Amount\", type text}}),\n",
                            "    Expanded = Table.ExpandTableColumn(Typed, \"Detail\", {\"Region\"}),\n",
                            "    Filtered = Table.SelectRows(Expanded, each [Orphaned] = \"West\")\n",
                            "in\n",
                            "    Filtered",
                        ),
                    )],
                    ..Default::default()
                }],
                expressions: vec![SharedExpression {
                    name: "ServerName".to_string(),
                    expression: "\"localhost\"".to_string(),
                    ..Default::default()
                }],
                ..Default::default()
            };
            // The report binds Pk only: that keeps the table (and with it the
            // partition) alive, while Amount, Region, and Orphaned have no
            // DAX or report binding anywhere.
            let report = visual_page("P1", "V1", &[column_target("Sales", "Pk")]);

            let graph = DependencyGraph::build(&db, &[&report]);
            let unused = graph.unused_objects();

            let partition = ObjectId::Partition {
                table: NameKey::new("Sales"),
                partition: NameKey::new("Sales"),
            };
            let expected_named = [partition];
            for name in ["Amount", "Region", "Orphaned"] {
                let finding = find(&unused, &column_id("Sales", name));
                assert!(
                    finding.used_by.is_empty(),
                    "M names are not consumers: no edge points at the column"
                );
                assert_eq!(finding.named_by_m, expected_named);
            }
            // The shared expression the partition's M reads is still kept —
            // the liveness half of the rule.
            not_unused(
                &unused,
                &ObjectId::Expression {
                    name: NameKey::new("ServerName"),
                },
            );
        }

        /// A liveness edge must never outrun its owner: when the table is
        /// dead, its partition is unreachable and keeps nothing alive — the
        /// columns die with the table they belong to.
        #[test]
        fn a_dead_tables_partition_keeps_nothing_alive() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "DimOld".to_string(),
                    columns: vec![column("Key")],
                    partitions: vec![m_partition(
                        "DimOld",
                        "let Source = Table.SelectRows(#\"DimOld\", each [Key] <> null) in Source",
                    )],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let graph = DependencyGraph::build(&db, &[]);
            let unused = graph.unused_objects();

            find(&unused, &column_id("DimOld", "Key"));
            // The partition names DimOld itself and [Key]; the self-table
            // reference is dropped, but nothing else could keep the table
            // alive either.
            find(&unused, &table_id("DimOld"));
        }

        /// The incremental refresh policy's change-detection expression is
        /// evaluated at refresh time: deleting the measure it names breaks
        /// refresh, so the reference is an ordinary liveness edge (issue #53).
        #[test]
        fn a_change_detection_measure_is_live_while_its_table_is_live() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    columns: vec![column("Pk")],
                    measures: vec![measure("Change Detector", "COUNTROWS('Sales')")],
                    partitions: vec![m_partition(
                        "Sales",
                        "let Source = Sql.Database(\"s\", \"db\") in Source",
                    )],
                    refresh_policy: Some(RefreshPolicy {
                        policy_type: Some("basicRefreshPolicy".to_string()),
                        change_detection: Some(
                            "EVALUATE ROW(\"Bookmark\", 'Sales'[Change Detector])".to_string(),
                        ),
                        ..Default::default()
                    }),
                    ..Default::default()
                }],
                ..Default::default()
            };
            // The report binds Pk only: that keeps the table — and with it the
            // partition whose policy the measure lives through.
            let report = visual_page("P1", "V1", &[column_target("Sales", "Pk")]);

            let graph = DependencyGraph::build(&db, &[&report]);
            let unused = graph.unused_objects();

            not_unused(&unused, &measure_id("Sales", "Change Detector"));
        }

        /// Liveness flows through the owner: a dead table's partition is
        /// unreachable, so its policy keeps nothing alive and the measure
        /// reads as a finding whose only consumer is the policy.
        #[test]
        fn a_dead_tables_policy_flags_its_measure_with_policy_provenance() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "DimOld".to_string(),
                    measures: vec![measure("Change Detector", "COUNTROWS('DimOld')")],
                    partitions: vec![m_partition(
                        "DimOld",
                        "let Source = Sql.Database(\"s\", \"db\") in Source",
                    )],
                    refresh_policy: Some(RefreshPolicy {
                        change_detection: Some(
                            "EVALUATE ROW(\"Bookmark\", 'DimOld'[Change Detector])".to_string(),
                        ),
                        ..Default::default()
                    }),
                    ..Default::default()
                }],
                ..Default::default()
            };
            let graph = DependencyGraph::build(&db, &[]);
            let unused = graph.unused_objects();

            let finding = find(&unused, &measure_id("DimOld", "Change Detector"));
            assert_eq!(
                finding.used_by,
                [UsedBy {
                    id: ObjectId::Partition {
                        table: NameKey::new("DimOld"),
                        partition: NameKey::new("DimOld"),
                    },
                    provenance: Provenance::Dax {
                        kind: DaxExpressionKind::ChangeDetection,
                    },
                    also_unused: true,
                }],
                "the partition references the measure through its policy"
            );
        }

        /// The policy's source expression names the RangeStart/RangeEnd
        /// parameters — in the Desktop "Full DataView" shape, the partition's
        /// own M never does. The M-side keep is what stops them reading as
        /// orphans (issue #53).
        #[test]
        fn a_policy_source_expression_keeps_the_parameters_it_names_alive() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    columns: vec![column("Pk"), column("Modified")],
                    partitions: vec![m_partition(
                        "Sales",
                        "let Source = Sql.Database(\"s\", \"db\") in Source",
                    )],
                    refresh_policy: Some(RefreshPolicy {
                        source_expression: Some(concat!(
                            "let\n",
                            "    Source = Sql.Database(\"s\", \"db\"),\n",
                            "    Filtered = Table.SelectRows(Source, each [Modified] >= RangeStart ",
                            "and [Modified] < RangeEnd)\n",
                            "in\n",
                            "    Filtered",
                        )
                        .to_string()),
                        ..Default::default()
                    }),
                    ..Default::default()
                }],
                expressions: vec![
                    SharedExpression {
                        name: "RangeStart".to_string(),
                        expression: "#datetime(2024, 1, 1, 0, 0, 0)".to_string(),
                        ..Default::default()
                    },
                    SharedExpression {
                        name: "RangeEnd".to_string(),
                        expression: "#datetime(2024, 12, 31, 0, 0, 0)".to_string(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[column_target("Sales", "Pk")]);

            let graph = DependencyGraph::build(&db, &[&report]);
            let unused = graph.unused_objects();

            not_unused(
                &unused,
                &ObjectId::Expression {
                    name: NameKey::new("RangeStart"),
                },
            );
            not_unused(
                &unused,
                &ObjectId::Expression {
                    name: NameKey::new("RangeEnd"),
                },
            );
        }

        /// The documented custom-polling shape: the change-detection expression
        /// is the *name* of a shared M query. Deleting that query breaks
        /// refresh, so the M-side keep applies here too.
        #[test]
        fn change_detection_polling_by_shared_query_name_keeps_it_alive() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    columns: vec![column("Pk")],
                    partitions: vec![m_partition(
                        "Sales",
                        "let Source = Sql.Database(\"s\", \"db\") in Source",
                    )],
                    refresh_policy: Some(RefreshPolicy {
                        change_detection: Some("DetectDataChangesQuery".to_string()),
                        ..Default::default()
                    }),
                    ..Default::default()
                }],
                expressions: vec![SharedExpression {
                    name: "DetectDataChangesQuery".to_string(),
                    expression: "let Source = Sql.Database(\"s\", \"db\") in Source".to_string(),
                    ..Default::default()
                }],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[column_target("Sales", "Pk")]);

            let graph = DependencyGraph::build(&db, &[&report]);
            let unused = graph.unused_objects();

            not_unused(
                &unused,
                &ObjectId::Expression {
                    name: NameKey::new("DetectDataChangesQuery"),
                },
            );
        }

        /// A table consumed only as another query's merge source is
        /// refresh-critical: `#"DimOld"` in a NestedJoin deletes the query the
        /// join reads when the table goes, so the table keeps alive. Its
        /// *column* does not — the `{"Key"}` strings merely name it.
        #[test]
        fn an_m_merge_source_keeps_the_joined_table_alive() {
            let db = TabularDatabase {
                tables: vec![
                    Table {
                        name: "Sales".to_string(),
                        columns: vec![column("Key")],
                        partitions: vec![m_partition(
                            "Sales",
                            concat!(
                                "let\n",
                                "    Source = Sql.Database(ServerName, \"db\"),\n",
                                "    Joined = Table.NestedJoin(Source, {\"Key\"}, #\"DimOld\", {\"Key\"}, \"Dim\")\n",
                                "in\n",
                                "    Joined",
                            ),
                        )],
                        ..Default::default()
                    },
                    Table {
                        name: "DimOld".to_string(),
                        columns: vec![column("Key")],
                        partitions: vec![m_partition("DimOld", "let Source = DimOld in Source")],
                        ..Default::default()
                    },
                ],
                expressions: vec![SharedExpression {
                    name: "ServerName".to_string(),
                    expression: "\"localhost\"".to_string(),
                    ..Default::default()
                }],
                ..Default::default()
            };
            // Sales is reachable only through a relationship-free report
            // binding on its column; DimOld has no binding anywhere.
            let report = visual_page("P1", "V1", &[column_target("Sales", "Key")]);

            let graph = DependencyGraph::build(&db, &[&report]);
            let unused = graph.unused_objects();

            not_unused(&unused, &table_id("DimOld"));
            // The join keys are named, not kept: Sales' partition rides on
            // DimOld's column finding as supply-chain context.
            let finding = find(&unused, &column_id("DimOld", "Key"));
            assert_eq!(
                finding.named_by_m,
                [ObjectId::Partition {
                    table: NameKey::new("Sales"),
                    partition: NameKey::new("Sales"),
                }]
            );
        }

        /// A qualified field access names the query it reads from:
        /// `#"DimOld"[Key]` keeps the whole DimOld table alive even when no
        /// argument-position mention of the table exists anywhere.
        #[test]
        fn a_qualified_m_field_access_keeps_the_named_table_alive() {
            let db = TabularDatabase {
                tables: vec![
                    Table {
                        name: "Sales".to_string(),
                        columns: vec![column("Key")],
                        partitions: vec![m_partition(
                            "Sales",
                            "let Source = #\"DimOld\"[Key] in Source",
                        )],
                        ..Default::default()
                    },
                    Table {
                        name: "DimOld".to_string(),
                        columns: vec![column("Key")],
                        partitions: vec![m_partition("DimOld", "let Source = DimOld in Source")],
                        ..Default::default()
                    },
                ],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[column_target("Sales", "Key")]);

            let graph = DependencyGraph::build(&db, &[&report]);
            let unused = graph.unused_objects();

            not_unused(&unused, &table_id("DimOld"));
        }

        /// The lexer narrowed the old substring match, deliberately: a shared
        /// expression whose name appears only inside an M comment or an
        /// unrelated string is no longer "referenced".
        #[test]
        fn a_name_inside_an_m_comment_or_string_keeps_nothing_alive() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    partitions: vec![m_partition(
                        "Sales",
                        concat!(
                            "let\n",
                            "    // ServerName was renamed; this step is retired.\n",
                            "    Text = \"ServerName is mentioned here as data\",\n",
                            "    Source = 1\n",
                            "in\n",
                            "    Source",
                        ),
                    )],
                    ..Default::default()
                }],
                expressions: vec![SharedExpression {
                    name: "ServerName".to_string(),
                    expression: "\"localhost\"".to_string(),
                    ..Default::default()
                }],
                ..Default::default()
            };
            let graph = DependencyGraph::build(&db, &[]);
            let unused = graph.unused_objects();

            find(
                &unused,
                &ObjectId::Expression {
                    name: NameKey::new("ServerName"),
                },
            );
        }

        /// A bookmark's saved filter is a root like a live one.
        #[test]
        fn a_bookmark_saved_filter_is_a_root() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    columns: vec![column("Region")],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let report = ReportModel {
                bookmarks: vec![Bookmark {
                    name: NameKey::new("B1"),
                    display_name: None,
                    filters: Vec::new(),
                    sections: vec![BookmarkSection {
                        page: NameKey::new("P1"),
                        filters: Vec::new(),
                        visuals: vec![BookmarkVisual {
                            visual: NameKey::new("V1"),
                            wells: Vec::new(),
                            filters: vec![Filter {
                                target: Some(column_target("Sales", "Region")),
                                ..Default::default()
                            }],
                        }],
                    }],
                    stale_sections: Vec::new(),
                }],
                ..Default::default()
            };

            let graph = DependencyGraph::build(&db, &[&report]);

            assert!(graph.unused_objects().is_empty());
            let roots = graph.roots();
            assert_eq!(roots.len(), 1);
            assert!(matches!(
                &roots[0].1,
                Provenance::Binding(edge) if edge.bookmark.is_some()
            ));
        }

        /// Engine-managed columns ride along with their table: calculated-table
        /// columns cannot be dropped independently.
        #[test]
        fn calculated_table_columns_stay_with_their_table() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Top Products".to_string(),
                    columns: vec![Column {
                        name: "Product".to_string(),
                        kind: ColumnKind::CalculatedTableColumn,
                        ..Default::default()
                    }],
                    partitions: vec![Partition {
                        mode: Default::default(),
                        name: "Top Products".to_string(),
                        source: PartitionSource::Calculated {
                            expression: "TOPN(10, 'Product')".to_string(),
                        },
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[column_target("Top Products", "Product")]);

            let graph = DependencyGraph::build(&db, &[&report]);

            assert!(graph.unused_objects().is_empty());
        }

        /// Calendar-bound columns ride along with their table: the engine
        /// materializes them through the calendar, so a column referenced
        /// only through a calendar is not dead.
        #[test]
        fn calendar_columns_stay_with_their_table() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Date".to_string(),
                    columns: vec![column("Day")],
                    calendars: vec![crate::model::Calendar {
                        name: "Fiscal Calendar".to_string(),
                        columns: vec!["Day".to_string()],
                        ..Default::default()
                    }],
                    measures: vec![measure("Rows", "COUNTROWS('Date')")],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[measure_target("Date", "Rows")]);

            let graph = DependencyGraph::build(&db, &[&report]);

            assert!(graph.unused_objects().is_empty());
        }

        /// A dead table drags its calendar-bound columns along, annotated:
        /// the calendar is the only thing that ever referenced them.
        #[test]
        fn a_dead_table_annotates_its_calendar_columns() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Date".to_string(),
                    columns: vec![column("Day")],
                    calendars: vec![crate::model::Calendar {
                        name: "Fiscal Calendar".to_string(),
                        columns: vec!["Day".to_string()],
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            };

            let graph = DependencyGraph::build(&db, &[]);
            let unused = graph.unused_objects();

            let day = find(&unused, &column_id("Date", "Day"));
            assert_eq!(day.used_by.len(), 1);
            assert_eq!(day.used_by[0].id, table_id("Date"));
            assert!(day.used_by[0].also_unused);
            assert!(matches!(
                day.used_by[0].provenance,
                Provenance::Structural {
                    role: StructuralEdge::EngineManaged
                }
            ));
        }
    }

    /// The `ripbi_keep` annotation (issue #151): a kept object is a root.
    mod kept {
        use super::*;

        fn kept(reason: &str) -> Option<String> {
            Some(reason.to_string())
        }

        /// `Sales` with an unbound `[Excel Margin %]` over `[Margin]` over
        /// `Amt`, and an unrelated `[Other]`.
        fn sales(keep_measure: Option<String>) -> Table {
            let mut margin = measure("Excel Margin %", "DIVIDE([Margin], 2)");
            margin.keep = keep_measure;
            Table {
                name: "Sales".to_string(),
                columns: vec![column("Amt"), column("Unused")],
                measures: vec![
                    margin,
                    measure("Margin", "SUM('Sales'[Amt])"),
                    measure("Other", "1"),
                ],
                ..Default::default()
            }
        }

        #[test]
        fn a_kept_measure_is_live_and_so_is_everything_it_references() {
            let db = TabularDatabase {
                tables: vec![sales(kept("Finance Excel pivot (FIN-231)"))],
                ..Default::default()
            };
            let graph = DependencyGraph::build(&db, &[]);
            let unused = graph.unused_objects();

            for id in [
                measure_id("Sales", "Excel Margin %"),
                measure_id("Sales", "Margin"),
                column_id("Sales", "Amt"),
                table_id("Sales"),
            ] {
                not_unused(&unused, &id);
            }
            find(&unused, &measure_id("Sales", "Other"));
            find(&unused, &column_id("Sales", "Unused"));

            let kept = graph
                .kept_by(&measure_id("Sales", "Excel Margin %"))
                .expect("the annotated measure is kept");
            assert_eq!(kept.reason, "Finance Excel pivot (FIN-231)");
            assert!(
                graph.kept_by(&measure_id("Sales", "Margin")).is_none(),
                "an input is live through the kept measure, not kept itself"
            );
            assert!(graph.roots().is_empty(), "kept objects are not bindings");
        }

        #[test]
        fn without_the_annotation_the_chain_is_dead() {
            let db = TabularDatabase {
                tables: vec![sales(None)],
                ..Default::default()
            };
            let graph = DependencyGraph::build(&db, &[]);
            let unused = graph.unused_objects();
            find(&unused, &measure_id("Sales", "Excel Margin %"));
            find(&unused, &column_id("Sales", "Amt"));
            assert!(graph.kept().is_empty());
        }

        #[test]
        fn a_kept_table_keeps_its_members() {
            let mut table = sales(None);
            table.keep = kept("");
            table.hierarchies.push(Hierarchy {
                name: "H".to_string(),
                levels: vec![HierarchyLevel {
                    name: "L".to_string(),
                    column: "Amt".to_string(),
                }],
                ..Default::default()
            });
            let db = TabularDatabase {
                tables: vec![table, self::table("Other")],
                ..Default::default()
            };
            let graph = DependencyGraph::build(&db, &[]);
            let unused = graph.unused_objects();

            for id in [
                table_id("Sales"),
                column_id("Sales", "Unused"),
                measure_id("Sales", "Other"),
                ObjectId::Hierarchy {
                    table: NameKey::new("Sales"),
                    hierarchy: NameKey::new("H"),
                },
            ] {
                not_unused(&unused, &id);
                let kept = graph.kept_by(&id).expect("carried by the kept table");
                assert_eq!(kept.id, table_id("Sales"));
                assert_eq!(kept.reason, "");
            }
            find(&unused, &table_id("Other"));
        }

        /// Keeping an inactive relationship counts as activating it: its keys
        /// stay live, but — like any relationship — it never keeps a table.
        #[test]
        fn a_kept_inactive_relationship_keeps_its_keys_but_not_its_tables() {
            let relationship_id = ObjectId::Relationship {
                from_table: NameKey::new("Sales"),
                from_column: NameKey::new("Key"),
                to_table: NameKey::new("DimOld"),
                to_column: NameKey::new("Key"),
            };
            let db = TabularDatabase {
                tables: vec![
                    Table {
                        name: "Sales".to_string(),
                        columns: vec![column("Key")],
                        ..Default::default()
                    },
                    Table {
                        name: "DimOld".to_string(),
                        columns: vec![column("Key")],
                        ..Default::default()
                    },
                ],
                relationships: vec![Relationship {
                    from_table: "Sales".to_string(),
                    from_column: "Key".to_string(),
                    to_table: "DimOld".to_string(),
                    to_column: "Key".to_string(),
                    is_active: false,
                    keep: kept("USERELATIONSHIP in the Excel workbook"),
                    ..Default::default()
                }],
                ..Default::default()
            };
            let graph = DependencyGraph::build(&db, &[]);
            let unused = graph.unused_objects();

            not_unused(&unused, &relationship_id);
            not_unused(&unused, &column_id("Sales", "Key"));
            not_unused(&unused, &column_id("DimOld", "Key"));
            find(&unused, &table_id("Sales"));
            find(&unused, &table_id("DimOld"));
        }

        #[test]
        fn kept_expressions_and_functions_are_live() {
            let db = TabularDatabase {
                expressions: vec![
                    SharedExpression {
                        name: "Kept".to_string(),
                        expression: "Staging".to_string(),
                        keep: kept("Dataflow export"),
                        ..Default::default()
                    },
                    SharedExpression {
                        name: "Staging".to_string(),
                        expression: "1".to_string(),
                        ..Default::default()
                    },
                ],
                functions: vec![Function {
                    name: "Fx".to_string(),
                    expression: "1".to_string(),
                    keep: kept("Shared library"),
                    ..Default::default()
                }],
                ..Default::default()
            };
            let graph = DependencyGraph::build(&db, &[]);
            let unused = graph.unused_objects();
            assert!(unused.is_empty(), "{unused:?}");
            assert_eq!(graph.kept().len(), 2);
        }
    }

    mod queries {
        use super::*;

        #[test]
        fn queries_on_an_unknown_object_are_empty() {
            let graph = DependencyGraph::build(&TabularDatabase::default(), &[]);

            assert!(graph.consumers_of(&table_id("Nope")).is_empty());
            assert!(graph.producers_of(&table_id("Nope")).is_empty());
            assert!(graph.roots_of(&table_id("Nope")).is_empty());
        }

        #[test]
        fn unused_objects_are_sorted_by_identity() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    columns: vec![column("B"), column("A")],
                    ..Default::default()
                }],
                ..Default::default()
            };

            let graph = DependencyGraph::build(&db, &[]);
            let unused = graph.unused_objects();
            let ids: Vec<&ObjectId> = unused.iter().map(|finding| &finding.id).collect();
            let mut sorted = ids.clone();
            sorted.sort();

            assert_eq!(ids, sorted);
        }

        #[test]
        fn the_root_carries_the_full_binding_provenance() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    measures: vec![measure("Total", "0")],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let report = visual_page("P2", "Card", &[measure_target("Sales", "Total")]);

            let graph = DependencyGraph::build(&db, &[&report]);
            let roots = graph.roots();

            assert_eq!(roots.len(), 1);
            assert_eq!(roots[0].0, measure_id("Sales", "Total"));
            let Provenance::Binding(edge) = &roots[0].1 else {
                panic!("a root carries binding provenance");
            };
            let BindingEdge {
                kind,
                report: report_name,
                page,
                visual,
                bookmark,
                mobile,
                labels,
            } = edge.as_ref();
            assert!(matches!(kind, BindingSite::FieldWell { role } if role == "Values"));
            assert_eq!(report_name.as_ref().map(NameKey::as_str), Some("Mini"));
            assert_eq!(page.as_ref().map(NameKey::as_str), Some("P2"));
            assert_eq!(visual.as_ref().map(NameKey::as_str), Some("Card"));
            assert!(bookmark.is_none());
            assert!(!mobile);
            assert_eq!(labels.visual_type.as_deref(), Some("card"));
        }
    }

    /// The auto date/time story end to end: a varied date column, the engine's
    /// hidden `LocalDateTable_*`, and the three verdicts no reachability pass
    /// can produce on its own.
    mod auto_date_time {
        use super::*;

        fn hierarchy_level_target(
            table: &str,
            hierarchy: &str,
            level: &str,
            via_column: Option<&str>,
            via_variation: Option<&str>,
        ) -> FieldTarget {
            FieldTarget::HierarchyLevel {
                table: NameKey::new(table),
                hierarchy: NameKey::new(hierarchy),
                level: NameKey::new(level),
                via_column: via_column.map(NameKey::new),
                via_variation: via_variation.map(NameKey::new),
            }
        }

        /// `'Sales'[Date]` varying through `LocalDateTable_x` — the model's
        /// declaration plus the hidden relationship it names.
        fn varied_model(variation: Option<Variation>) -> TabularDatabase {
            let local_date_table = Table {
                name: "LocalDateTable_9e0bbdfc-9803-41d0-b204-481ce398f228".to_string(),
                is_local_date_table: true,
                is_hidden: true,
                columns: vec![column("Date"), column("Year"), column("Month")],
                hierarchies: vec![Hierarchy {
                    name: "Date Hierarchy".to_string(),
                    levels: vec![
                        HierarchyLevel {
                            name: "Year".to_string(),
                            column: "Year".to_string(),
                        },
                        HierarchyLevel {
                            name: "Month".to_string(),
                            column: "Month".to_string(),
                        },
                    ],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let mut date = column("Date");
            date.variations = variation.into_iter().collect();
            TabularDatabase {
                tables: vec![
                    Table {
                        name: "Sales".to_string(),
                        columns: vec![date, column("Amount")],
                        ..Default::default()
                    },
                    local_date_table,
                ],
                relationships: vec![Relationship {
                    from_table: "Sales".to_string(),
                    from_column: "Date".to_string(),
                    to_table: "LocalDateTable_9e0bbdfc-9803-41d0-b204-481ce398f228".to_string(),
                    to_column: "Date".to_string(),
                    ..Default::default()
                }],
                ..Default::default()
            }
        }

        fn declared_variation() -> Variation {
            Variation {
                name: "Variation".to_string(),
                is_default: true,
                relationship: Some("b10a0bfa-b7fe-4437-8b2d-85624b0f085f".to_string()),
                default_hierarchy: Some(HierarchyRef {
                    table: "LocalDateTable_9e0bbdfc-9803-41d0-b204-481ce398f228".to_string(),
                    hierarchy: "Date Hierarchy".to_string(),
                }),
            }
        }

        fn local_table_id() -> ObjectId {
            table_id("LocalDateTable_9e0bbdfc-9803-41d0-b204-481ce398f228")
        }

        fn hierarchy_id() -> ObjectId {
            ObjectId::Hierarchy {
                table: NameKey::new("LocalDateTable_9e0bbdfc-9803-41d0-b204-481ce398f228"),
                hierarchy: NameKey::new("Date Hierarchy"),
            }
        }

        /// The headline fix: a visual's date hierarchy over a varied column
        /// resolves through the variation declaration onto the hidden table's
        /// hierarchy, and the whole machinery goes alive.
        #[test]
        fn a_variation_bound_date_hierarchy_keeps_the_machinery_alive() {
            let db = varied_model(Some(declared_variation()));
            let report = visual_page(
                "P1",
                "V1",
                &[hierarchy_level_target(
                    "Sales",
                    "Date Hierarchy",
                    "Year",
                    Some("Date"),
                    Some("Variation"),
                )],
            );

            let graph = DependencyGraph::build(&db, &[&report]);
            let unused = graph.unused_objects();

            assert_eq!(
                graph.roots_of(&hierarchy_id()).len(),
                1,
                "the binding lands on the date table's hierarchy"
            );
            not_unused(&unused, &hierarchy_id());
            not_unused(&unused, &local_table_id());
            not_unused(
                &unused,
                &column_id(
                    "LocalDateTable_9e0bbdfc-9803-41d0-b204-481ce398f228",
                    "Year",
                ),
            );
            // The machinery is bound, so the verdict is InUse and names the
            // varied column.
            let verdicts = graph.auto_date_time_tables(&db);
            assert_eq!(verdicts.len(), 1);
            assert_eq!(verdicts[0].verdict, AutoDateTimeStatus::InUse);
            assert_eq!(verdicts[0].source_column, Some(column_id("Sales", "Date")));
        }

        /// A serialization that dropped the variation object still carries the
        /// relationship — and the flag marks which related table is the
        /// machinery.
        #[test]
        fn the_relationship_fallback_resolves_without_the_declaration() {
            let db = varied_model(None);
            let report = visual_page(
                "P1",
                "V1",
                &[hierarchy_level_target(
                    "Sales",
                    "Date Hierarchy",
                    "Month",
                    Some("Date"),
                    None,
                )],
            );

            let graph = DependencyGraph::build(&db, &[&report]);

            assert_eq!(graph.roots_of(&hierarchy_id()).len(), 1);
            let unused = graph.unused_objects();
            not_unused(&unused, &local_table_id());
            not_unused(
                &unused,
                &column_id(
                    "LocalDateTable_9e0bbdfc-9803-41d0-b204-481ce398f228",
                    "Month",
                ),
            );
        }

        /// The flag keeps the fallback honest: a related table that is not
        /// date machinery does not absorb the binding.
        #[test]
        fn a_related_table_that_is_not_date_machinery_does_not_resolve() {
            let mut db = varied_model(None);
            db.tables[1].is_local_date_table = false;
            let report = visual_page(
                "P1",
                "V1",
                &[hierarchy_level_target(
                    "Sales",
                    "Date Hierarchy",
                    "Year",
                    Some("Date"),
                    None,
                )],
            );

            let graph = DependencyGraph::build(&db, &[&report]);

            assert!(graph.roots_of(&hierarchy_id()).is_empty());
            // The coarse fallback still keeps the table the binding named.
            assert_eq!(graph.roots_of(&table_id("Sales")).len(), 1);
        }

        /// The verdict no reachability pass can produce: DAX keeps the
        /// machinery alive, so it is not dead — but no report binds it, which
        /// is the bloat the scan findings cannot express.
        #[test]
        fn machinery_alive_only_through_dax_is_unused_by_reports() {
            let db = TabularDatabase {
                tables: vec![
                    Table {
                        name: "Sales".to_string(),
                        measures: vec![measure("Years", "COUNTROWS('LocalDateTable_x')")],
                        ..Default::default()
                    },
                    Table {
                        name: "LocalDateTable_x".to_string(),
                        is_local_date_table: true,
                        columns: vec![column("Year")],
                        ..Default::default()
                    },
                ],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[measure_target("Sales", "Years")]);

            let graph = DependencyGraph::build(&db, &[&report]);
            let unused = graph.unused_objects();

            not_unused(&unused, &local_table_id());
            let verdicts = graph.auto_date_time_tables(&db);
            assert_eq!(verdicts.len(), 1);
            assert_eq!(verdicts[0].verdict, AutoDateTimeStatus::UnusedByReports);
            assert_eq!(verdicts[0].source_column, None);
        }

        /// With no DAX and no variation keeping it alive, the machinery is
        /// simply dead.
        #[test]
        fn unbound_unreferenced_machinery_is_dead() {
            let db = varied_model(Some(declared_variation()));

            let graph = DependencyGraph::build(&db, &[]);
            let unused = graph.unused_objects();

            let dead = find(&unused, &local_table_id());
            assert!(dead.used_by.iter().all(|used| used.also_unused));
            let verdicts = graph.auto_date_time_tables(&db);
            assert_eq!(verdicts[0].verdict, AutoDateTimeStatus::Dead);
            assert_eq!(verdicts[0].source_column, Some(column_id("Sales", "Date")));
        }
    }

    /// The broken-visual records (issue #60): written bindings that resolve
    /// to nothing, plus bindings onto broken artifacts. Liveness is asserted
    /// to be untouched throughout — the records ride along, they never change
    /// the verdicts.
    mod broken {
        use super::*;
        use crate::graph::{BrokenBinding, BrokenReason};

        fn hierarchy_level_target(
            table: &str,
            hierarchy: &str,
            level: &str,
            via_column: Option<&str>,
        ) -> FieldTarget {
            FieldTarget::HierarchyLevel {
                table: NameKey::new(table),
                hierarchy: NameKey::new(hierarchy),
                level: NameKey::new(level),
                via_column: via_column.map(NameKey::new),
                via_variation: None,
            }
        }

        fn written_target(table: Option<&str>, name: &str) -> FieldTarget {
            FieldTarget::Written(crate::identity::FieldRef {
                table: table.map(NameKey::new),
                name: NameKey::new(name),
            })
        }

        fn broken_of<'a>(graph: &'a DependencyGraph, target: &FieldTarget) -> &'a BrokenBinding {
            graph
                .broken_bindings()
                .iter()
                .find(|binding| &binding.target == target)
                .unwrap_or_else(|| panic!("{target} expected among the broken bindings"))
        }

        fn not_broken(graph: &DependencyGraph, target: &FieldTarget) {
            assert!(
                !graph
                    .broken_bindings()
                    .iter()
                    .any(|binding| &binding.target == target),
                "{target} must not be broken"
            );
        }

        /// The headline case: a visual projects `'Sales'[Color]`, the column
        /// was dropped. One broken record with the full binding provenance —
        /// and the qualifying table stays rooted exactly as before.
        #[test]
        fn a_missing_column_on_a_live_table_is_broken() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    columns: vec![column("Amount")],
                    measures: vec![measure("Total", "SUM('Sales'[Amount])")],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let report = visual_page(
                "P1",
                "V1",
                &[
                    measure_target("Sales", "Total"),
                    column_target("Sales", "Color"),
                ],
            );

            let graph = DependencyGraph::build(&db, &[&report]);

            let broken = broken_of(&graph, &column_target("Sales", "Color"));
            assert_eq!(broken.reason, BrokenReason::FieldNotFound);
            assert_eq!(
                broken.target.to_string(),
                "'Sales'[Color]",
                "the written form is the display id"
            );
            assert_eq!(broken.edge.visual.as_ref().map(NameKey::as_str), Some("V1"));
            assert_eq!(broken.edge.page.as_ref().map(NameKey::as_str), Some("P1"));
            assert_eq!(
                broken.edge.report.as_ref().map(NameKey::as_str),
                Some("Mini")
            );
            // Liveness untouched: the fallback still roots the table.
            not_unused(&graph.unused_objects(), &table_id("Sales"));
        }

        #[test]
        fn a_binding_whose_table_is_gone_is_broken() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    measures: vec![measure("Total", "0")],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[column_target("Ghost", "X")]);

            let graph = DependencyGraph::build(&db, &[&report]);

            assert_eq!(
                broken_of(&graph, &column_target("Ghost", "X")).reason,
                BrokenReason::TableNotFound
            );
        }

        #[test]
        fn a_binding_naming_a_missing_measure_is_broken() {
            let db = TabularDatabase {
                tables: vec![table("Sales")],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[measure_target("Sales", "Gone")]);

            let graph = DependencyGraph::build(&db, &[&report]);

            assert_eq!(
                broken_of(&graph, &measure_target("Sales", "Gone")).reason,
                BrokenReason::MeasureNotFound
            );
        }

        /// A KPI visual binds its measure's synthesized `… Goal` variant: the
        /// name resolves to nothing in the model, but the engine materializes
        /// it — resolved, never flagged.
        #[test]
        fn a_kpi_variant_binding_resolves_instead_of_flagging() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    measures: vec![measure("Total", "0")],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[measure_target("Sales", "Total Goal")]);

            let graph = DependencyGraph::build(&db, &[&report]);

            assert!(graph.broken_bindings().is_empty());
        }

        /// A KPI suffix over a base measure that is itself gone is still a
        /// breakage — the variant is only believed when the base resolves.
        #[test]
        fn a_kpi_variant_over_a_missing_base_measure_still_flags() {
            let db = TabularDatabase {
                tables: vec![table("Sales")],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[measure_target("Sales", "Gone Status")]);

            let graph = DependencyGraph::build(&db, &[&report]);

            assert_eq!(
                broken_of(&graph, &measure_target("Sales", "Gone Status")).reason,
                BrokenReason::MeasureNotFound
            );
        }

        /// A plain hierarchy binding naming a hierarchy the table does not
        /// carry is broken; a variation-flavored one that the machinery
        /// cannot resolve is deliberately not — that way lies false
        /// auto-date/time breakage claims (issue #47).
        #[test]
        fn a_plain_missing_hierarchy_flags_but_a_variation_one_does_not() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    columns: vec![column("Date")],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let report = visual_page(
                "P1",
                "V1",
                &[
                    hierarchy_level_target("Sales", "Calendar", "Year", None),
                    hierarchy_level_target("Sales", "Fiscal", "Year", Some("Date")),
                ],
            );

            let graph = DependencyGraph::build(&db, &[&report]);

            assert_eq!(
                broken_of(
                    &graph,
                    &hierarchy_level_target("Sales", "Calendar", "Year", None)
                )
                .reason,
                BrokenReason::HierarchyNotFound
            );
            not_broken(
                &graph,
                &hierarchy_level_target("Sales", "Fiscal", "Year", Some("Date")),
            );
        }

        /// The hierarchy exists but the drilled level is gone — a breakage on
        /// top of the surviving hierarchy node, which stays rooted as before.
        #[test]
        fn a_missing_level_in_a_live_hierarchy_is_broken() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Date".to_string(),
                    columns: vec![column("Year")],
                    hierarchies: vec![Hierarchy {
                        keep: None,
                        name: "Calendar".to_string(),
                        levels: vec![HierarchyLevel {
                            name: "Year".to_string(),
                            column: "Year".to_string(),
                        }],
                        is_hidden: false,
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let report = visual_page(
                "P1",
                "V1",
                &[hierarchy_level_target("Date", "Calendar", "Quarter", None)],
            );

            let graph = DependencyGraph::build(&db, &[&report]);

            assert_eq!(
                broken_of(
                    &graph,
                    &hierarchy_level_target("Date", "Calendar", "Quarter", None)
                )
                .reason,
                BrokenReason::LevelNotFound
            );
            not_unused(
                &graph.unused_objects(),
                &ObjectId::Hierarchy {
                    table: NameKey::new("Date"),
                    hierarchy: NameKey::new("Calendar"),
                },
            );
        }

        /// Written names the parser could not structure are too loose for a
        /// breakage claim: they resolve (or not) as before and never flag.
        #[test]
        fn a_written_miss_is_never_broken() {
            let db = TabularDatabase {
                tables: vec![table("Sales")],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[written_target(Some("Ghost"), "X")]);

            let graph = DependencyGraph::build(&db, &[&report]);

            assert!(graph.broken_bindings().is_empty());
        }

        /// Direction 2: the visual binds a measure whose own DAX names a
        /// column the model dropped. The binding still roots the measure —
        /// resolving is what it does — and the record names the artifact.
        #[test]
        fn a_binding_on_a_broken_measure_inherits_the_breakage() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    columns: vec![column("Amount")],
                    measures: vec![
                        measure("Total", "SUM('Sales'[Amount])"),
                        measure("Broken", "SUM('Sales'[Nope])"),
                    ],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[measure_target("Sales", "Broken")]);

            let graph = DependencyGraph::build(&db, &[&report]);

            let broken = broken_of(&graph, &measure_target("Sales", "Broken"));
            assert_eq!(
                broken.reason,
                BrokenReason::BoundArtifactBroken {
                    artifact: Box::new(measure_id("Sales", "Broken")),
                    report_index: None,
                }
            );
            not_unused(&graph.unused_objects(), &measure_id("Sales", "Broken"));
        }

        /// An artifact whose DAX is broken but that no visual binds produces
        /// no broken-binding record — the artifact's own finding kind is
        /// issue #84's scope, not the visual's.
        #[test]
        fn an_unbound_broken_measure_produces_no_binding_record() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "Sales".to_string(),
                    columns: vec![column("Amount")],
                    measures: vec![
                        measure("Total", "SUM('Sales'[Amount])"),
                        measure("Dead Broken", "SUM('Sales'[Nope])"),
                    ],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[measure_target("Sales", "Total")]);

            let graph = DependencyGraph::build(&db, &[&report]);

            assert!(graph.broken_bindings().is_empty());
            assert_eq!(graph.broken_artifacts().len(), 1);
            assert_eq!(
                graph.broken_artifacts()[0].unresolved_references,
                ["'Sales'[Nope]"]
            );
            let unused = graph.unused_objects();
            find(&unused, &measure_id("Sales", "Dead Broken"));
        }

        #[test]
        fn equally_named_report_measures_keep_breakage_in_their_own_report() {
            let db = TabularDatabase {
                tables: vec![table("Sales")],
                ..Default::default()
            };
            let mut healthy = visual_page("P1", "V1", &[measure_target("Sales", "Local")]);
            healthy.measures.push(crate::report::ReportMeasure {
                name: NameKey::new("Local"),
                expression: "1".to_string(),
                format_string: None,
            });
            let mut broken = visual_page("P2", "V2", &[measure_target("Sales", "Local")]);
            broken.measures.push(crate::report::ReportMeasure {
                name: NameKey::new("Local"),
                expression: "SUM('Sales'[Gone])".to_string(),
                format_string: None,
            });

            let graph = DependencyGraph::build(&db, &[&healthy, &broken]);
            assert_eq!(graph.broken_artifacts().len(), 1);
            assert_eq!(graph.broken_artifacts()[0].report_index, Some(1));
            assert_eq!(graph.broken_bindings().len(), 1);
            assert_eq!(
                graph.broken_bindings()[0].edge.page,
                Some(NameKey::new("P2"))
            );
            assert_eq!(
                graph.broken_bindings()[0].reason,
                BrokenReason::BoundArtifactBroken {
                    artifact: Box::new(ObjectId::ReportMeasure {
                        measure: NameKey::new("Local"),
                    }),
                    report_index: Some(1),
                }
            );
        }

        /// The records are ordered by where the binding lives: report, page,
        /// visual, then the written target.
        #[test]
        fn the_records_sort_by_binding_site_then_target() {
            let db = TabularDatabase {
                tables: vec![table("Sales")],
                ..Default::default()
            };
            let mut report = visual_page(
                "P2",
                "V2",
                &[column_target("Sales", "B"), column_target("Sales", "A")],
            );
            report.pages.insert(
                0,
                Page {
                    metadata: Default::default(),
                    name: NameKey::new("P1"),
                    display_name: None,
                    is_hidden: false,
                    filters: Vec::new(),
                    binding: None,
                    visuals: vec![Visual {
                        calculations: Default::default(),
                        name: NameKey::new("V1"),
                        visual_type: "card".to_string(),
                        title: None,
                        wells: vec![FieldWell {
                            role: "Values".to_string(),
                            projections: vec![Projection {
                                target: column_target("Sales", "C"),
                                query_ref: None,
                                active: true,
                            }],
                        }],
                        filters: Vec::new(),
                        sorts: Vec::new(),
                        conditional_formatting: Vec::new(),
                        alt_text: Vec::new(),
                        tooltip_page: None,
                    }],
                },
            );

            let graph = DependencyGraph::build(&db, &[&report]);

            let targets: Vec<String> = graph
                .broken_bindings()
                .iter()
                .map(|binding| binding.target.to_string())
                .collect();
            assert_eq!(
                targets,
                ["'Sales'[C]", "'Sales'[A]", "'Sales'[B]"],
                "page P1 before P2, then the written targets in order"
            );
        }

        /// The ColAxis shape: a calculated table whose `DATATABLE` headers
        /// are its only schema — TMDL declares no columns. Bindings on the
        /// header names resolve (the engine materializes them), and the
        /// qualifying table stays rooted exactly as before.
        #[test]
        fn a_binding_on_a_calculated_tables_datatable_header_resolves() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "ColAxis (Outlook Bosteder)".to_string(),
                    partitions: vec![Partition {
                        mode: Default::default(),
                        name: "ColAxisOutlook".to_string(),
                        source: PartitionSource::Calculated {
                            expression: "DATATABLE(\"Ordinal\", INTEGER, \"Group\", STRING, \"MonthNum\", INTEGER, \"StaticLabel\", STRING, {\"Outlook\", \"Jan\", 1, \"Jan\"})"
                                .to_string(),
                        },
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let report = visual_page(
                "P1",
                "V1",
                &[
                    column_target("ColAxis (Outlook Bosteder)", "Group"),
                    column_target("ColAxis (Outlook Bosteder)", "StaticLabel"),
                ],
            );

            let graph = DependencyGraph::build(&db, &[&report]);

            assert!(
                graph.broken_bindings().is_empty(),
                "the DATATABLE headers resolve: {:?}",
                graph.broken_bindings()
            );
            not_unused(
                &graph.unused_objects(),
                &table_id("ColAxis (Outlook Bosteder)"),
            );
        }

        /// A calculated table only vouches for names its expression still
        /// makes visible: rename a header and the binding on the old name is
        /// real breakage — the case the blanket "calculated ⇒ resolved" rule
        /// would have gone silent on.
        #[test]
        fn a_binding_off_the_calculated_tables_visible_names_still_flags() {
            let db = TabularDatabase {
                tables: vec![Table {
                    name: "ColAxis".to_string(),
                    partitions: vec![Partition {
                        mode: Default::default(),
                        name: "ColAxis".to_string(),
                        source: PartitionSource::Calculated {
                            expression: "DATATABLE(\"Gruppe\", STRING, {\"Outlook\"})".to_string(),
                        },
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[column_target("ColAxis", "Group")]);

            let graph = DependencyGraph::build(&db, &[&report]);

            let broken = broken_of(&graph, &column_target("ColAxis", "Group"));
            assert_eq!(broken.reason, BrokenReason::FieldNotFound);
            not_unused(&graph.unused_objects(), &table_id("ColAxis"));
        }

        /// A calculated table wrapping another table (`FILTER`/`VALUES`/
        /// `CALCULATETABLE`) passes the wrapped table's columns through: a
        /// binding on one of them resolves without the expression naming it.
        #[test]
        fn a_binding_on_a_calculated_tables_wrapped_table_columns_resolves() {
            let db = TabularDatabase {
                tables: vec![
                    Table {
                        name: "Sales".to_string(),
                        columns: vec![column("Color"), column("Amount")],
                        ..Default::default()
                    },
                    Table {
                        name: "Top Sales".to_string(),
                        partitions: vec![Partition {
                            mode: Default::default(),
                            name: "Top Sales".to_string(),
                            source: PartitionSource::Calculated {
                                expression: "CALCULATETABLE(VALUES('Sales'))".to_string(),
                            },
                        }],
                        ..Default::default()
                    },
                ],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[column_target("Top Sales", "Color")]);

            let graph = DependencyGraph::build(&db, &[&report]);

            not_broken(&graph, &column_target("Top Sales", "Color"));
            // A name neither written in nor passed through still flags.
            not_unused(&graph.unused_objects(), &table_id("Top Sales"));
        }

        #[test]
        fn a_foreign_column_of_a_calculated_table_still_flags() {
            let db = TabularDatabase {
                tables: vec![
                    Table {
                        name: "Sales".to_string(),
                        columns: vec![column("Color"), column("Amount")],
                        ..Default::default()
                    },
                    Table {
                        name: "Top Sales".to_string(),
                        partitions: vec![Partition {
                            mode: Default::default(),
                            name: "Top Sales".to_string(),
                            source: PartitionSource::Calculated {
                                expression: "CALCULATETABLE(VALUES('Sales'))".to_string(),
                            },
                        }],
                        ..Default::default()
                    },
                ],
                ..Default::default()
            };
            let report = visual_page("P1", "V1", &[column_target("Top Sales", "Region")]);

            let graph = DependencyGraph::build(&db, &[&report]);

            assert_eq!(
                broken_of(&graph, &column_target("Top Sales", "Region")).reason,
                BrokenReason::FieldNotFound
            );
        }
    }
}
