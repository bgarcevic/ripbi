//! Directed relationship paths between two model tables. The path query uses
//! model topology. An independent index explains which DAX expressions
//! directly activate an individual relationship.

mod long;

pub use long::{LongPaths, MIN_LONG_PATH_HOPS};

use std::{
    collections::{BTreeMap, HashMap},
    fmt,
    sync::Arc,
};

use serde::Serialize;

use crate::identity::Quoted;
use crate::model::{Cardinality, CrossFilter, DaxExpressionKind, RelationshipColumns};
use crate::report::ReportMeasure;
use crate::{ModelIndex, NameKey, ObjectId, TabularDatabase};

/// A column at one end of a filter step, with its cardinality.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Endpoint {
    /// Table name, in model casing.
    pub table: String,
    /// Column name, in model casing.
    pub column: String,
    /// Cardinality at this end.
    pub cardinality: Cardinality,
}

impl fmt::Display for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}[{}]", Quoted(&self.table), self.column)
    }
}

/// One relationship oriented in the direction the query traversed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FilterStep {
    /// Relationship name when supplied by the model.
    pub relationship: Option<String>,
    /// Column on the table supplying the filter.
    pub source: Endpoint,
    /// Column on the table receiving the filter.
    pub target: Endpoint,
    /// Effective cross-filter direction.
    pub cross_filter: CrossFilter,
    /// Whether this relationship is active by default.
    pub active: bool,
}

/// A measure or calculation item whose value expression directly calls
/// USERELATIONSHIP for a relationship's two columns.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ActivationOwner {
    /// Identity of the model measure, calculation item, or report-local measure.
    pub object: ObjectId,
    /// Source report for a report-local measure. Its name is unique only in that report.
    pub report: Option<Arc<str>>,
}

impl fmt::Display for FilterStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} ({}) → {} ({}) · {} · {}",
            self.source,
            self.source.cardinality.symbol(),
            self.target,
            self.target.cardinality.symbol(),
            self.cross_filter.label(),
            if self.active { "active" } else { "inactive" }
        )
    }
}

/// A directed multigraph over model tables. Parallel relationships retain their
/// column identities even when they connect the same pair of tables.
#[derive(Debug)]
pub struct FilterGraph {
    tables: BTreeMap<NameKey, usize>,
    outgoing: Vec<Vec<Edge>>,
    incoming: Vec<Vec<(usize, bool)>>,
    activations: HashMap<RelationshipColumns, Vec<ActivationOwner>>,
}

#[derive(Debug)]
struct Edge {
    next: usize,
    step: FilterStep,
}

impl FilterGraph {
    /// Indexes relationships with resolvable endpoint columns. An automatic
    /// direction guarantees to → from only. An unknown direction is skipped.
    pub fn build(model: &TabularDatabase) -> Self {
        let index = ModelIndex::build(model);
        let mut graph = Self {
            tables: BTreeMap::new(),
            outgoing: (0..model.tables.len()).map(|_| Vec::new()).collect(),
            incoming: vec![Vec::new(); model.tables.len()],
            activations: HashMap::new(),
        };
        for (i, table) in model.tables.iter().enumerate() {
            graph.tables.entry(NameKey::new(&table.name)).or_insert(i);
        }
        let endpoint = |table: &str, column: &str, cardinality| {
            let handle = index.resolve_column(table, column)?;
            Some((
                handle.table,
                Endpoint {
                    table: model.tables[handle.table].name.clone(),
                    column: model.column(handle)?.name.clone(),
                    cardinality,
                },
            ))
        };
        for rel in &model.relationships {
            let (Some((from, from_col)), Some((to, to_col))) = (
                endpoint(&rel.from_table, &rel.from_column, rel.filtering.from),
                endpoint(&rel.to_table, &rel.to_column, rel.filtering.to),
            ) else {
                continue;
            };
            let direction = rel.filtering.direction();
            if from == to || direction == CrossFilter::Unknown {
                continue;
            }
            graph
                .activations
                .entry(RelationshipColumns::declared(rel))
                .or_default();
            let mut add = |table: usize, next: usize, source, target| {
                graph.incoming[next].push((table, rel.is_active));
                graph.outgoing[table].push(Edge {
                    next,
                    step: FilterStep {
                        relationship: rel.name.clone(),
                        source,
                        target,
                        cross_filter: direction,
                        active: rel.is_active,
                    },
                });
            };
            if direction == CrossFilter::Both {
                add(from, to, from_col.clone(), to_col.clone());
            }
            add(to, from, to_col, from_col);
        }
        for edges in &mut graph.outgoing {
            edges.sort_by(|a, b| {
                fn key(step: &FilterStep) -> (bool, &str, &str, &str, &Option<String>) {
                    (
                        !step.active,
                        &step.target.table,
                        &step.source.column,
                        &step.target.column,
                        &step.relationship,
                    )
                }
                key(&a.step).cmp(&key(&b.step))
            });
        }
        for expression in model.dax_expressions() {
            if matches!(
                expression.kind,
                DaxExpressionKind::Measure | DaxExpressionKind::CalculationItem
            ) {
                graph.index_activations(expression.text, || ActivationOwner {
                    object: expression.owner.to_object_id(),
                    report: None,
                });
            }
        }
        graph
    }

    fn index_activations(&mut self, text: &str, owner: impl Fn() -> ActivationOwner) {
        for columns in crate::dax::refs::activation_calls(text) {
            if let Some(owners) = self.activations.get_mut(&columns) {
                let owner = owner();
                if let Err(i) = owners.binary_search(&owner) {
                    owners.insert(i, owner);
                }
            }
        }
    }

    /// Includes direct calls in the measures of a report checked against this model.
    pub fn include_report_measures(&mut self, report: &str, measures: &[ReportMeasure]) {
        let report = Arc::<str>::from(report);
        for measure in measures {
            self.index_activations(&measure.expression, || ActivationOwner {
                object: ObjectId::ReportMeasure {
                    measure: measure.name.clone(),
                },
                report: Some(Arc::clone(&report)),
            });
        }
    }

    /// Direct USERELATIONSHIP callers from the model and any included reports,
    /// in deterministic identity order. Reversing the path gives the same callers.
    #[must_use]
    pub fn activation_owners(&self, step: &FilterStep) -> &[ActivationOwner] {
        let columns = RelationshipColumns::new(
            &step.source.table,
            &step.source.column,
            &step.target.table,
            &step.target.column,
        );
        self.activations.get(&columns).map_or(&[], Vec::as_slice)
    }

    /// Table names available for either operand, in case-insensitive name order.
    pub fn tables(&self) -> impl Iterator<Item = &str> {
        self.tables.keys().map(NameKey::as_str)
    }

    /// Resolves two distinct model tables, case-insensitively.
    ///
    /// # Errors
    /// An operand does not name a model table, or both name the same table.
    pub fn query(
        &self,
        source: &str,
        target: &str,
        include_inactive: bool,
    ) -> Result<PathQuery<'_>, PathError> {
        let resolve = |name: &str| {
            self.tables
                .get_key_value(&NameKey::new(name))
                .ok_or_else(|| PathError::UnknownTable(name.to_owned()))
        };
        let (source_name, &start) = resolve(source)?;
        let (target_name, &end) = resolve(target)?;
        if start == end {
            return Err(PathError::SameTable);
        }
        Ok(PathQuery {
            graph: self,
            start,
            end,
            source: source_name.as_str(),
            target: target_name.as_str(),
            include_inactive,
        })
    }
}

/// Invalid operands to a filter-path query.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PathError {
    /// One operand could not be resolved in this model.
    #[error("unknown table '{0}'")]
    UnknownTable(String),
    /// The query requires two distinct tables.
    #[error("choose two different tables to trace a relationship path")]
    SameTable,
}

/// A validated query that can stream any number of simple paths.
pub struct PathQuery<'a> {
    graph: &'a FilterGraph,
    start: usize,
    end: usize,
    /// Resolved source table name.
    pub source: &'a str,
    /// Resolved target table name.
    pub target: &'a str,
    /// Whether inactive relationships can participate.
    pub include_inactive: bool,
}

impl<'a> PathQuery<'a> {
    /// Enumerates paths lazily, without repeating a table within a path.
    pub fn paths(&self) -> impl Iterator<Item = Vec<&'a FilterStep>> + '_ {
        let mut visited = vec![false; self.graph.outgoing.len()];
        visited[self.start] = true;
        let mut stack = vec![(self.start, self.choices(self.start, &visited))];
        let mut path = Vec::new();
        std::iter::from_fn(move || {
            loop {
                let (table, choices) = stack.last_mut()?;
                if let Some(edge) = choices.next() {
                    if edge.next == self.end {
                        let mut result = path.clone();
                        result.push(&edge.step);
                        return Some(result);
                    }
                    visited[edge.next] = true;
                    path.push(&edge.step);
                    stack.push((edge.next, self.choices(edge.next, &visited)));
                } else {
                    visited[*table] = false;
                    stack.pop();
                    path.pop();
                }
            }
        })
    }

    fn choices(&self, table: usize, visited: &[bool]) -> std::vec::IntoIter<&'a Edge> {
        let mut edges: Vec<_> = self.graph.outgoing[table]
            .iter()
            .filter(|edge| !visited[edge.next] && (edge.step.active || self.include_inactive))
            .collect();
        if edges.len() > 1 {
            // At a fork, prune branches that can reach the target only by
            // returning through the current prefix. Otherwise a disconnected
            // target can cost factorial time in a bidirectional component.
            let mut reachable = vec![false; visited.len()];
            let mut pending = vec![self.end];
            reachable[self.end] = true;
            while let Some(node) = pending.pop() {
                for &(prev, active) in &self.graph.incoming[node] {
                    if !visited[prev] && !reachable[prev] && (active || self.include_inactive) {
                        reachable[prev] = true;
                        pending.push(prev);
                    }
                }
            }
            edges.retain(|edge| reachable[edge.next]);
        }
        edges.into_iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Column, Relationship, Table};

    fn relation(source: &str, target: &str) -> Relationship {
        Relationship {
            from_table: target.into(),
            from_column: "Key".into(),
            to_table: source.into(),
            to_column: "Key".into(),
            ..Default::default()
        }
    }

    fn graph(relationships: Vec<Relationship>) -> FilterGraph {
        graph_with_tables(&["A", "B", "C", "D"], relationships)
    }

    fn graph_with_tables(tables: &[&str], relationships: Vec<Relationship>) -> FilterGraph {
        let model = TabularDatabase {
            tables: tables
                .iter()
                .map(|&name| Table {
                    name: name.into(),
                    columns: vec![Column {
                        name: "Key".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                })
                .collect(),
            relationships,
            ..Default::default()
        };
        FilterGraph::build(&model)
    }

    #[test]
    fn long_paths_include_all_slices_of_a_six_hop_chain_and_parallel_variants() {
        let tables = [
            "Region",
            "Country",
            "Territory",
            "District",
            "Store",
            "Sales Order",
            "Sales",
        ];
        let mut edges: Vec<_> = tables.windows(2).map(|p| relation(p[0], p[1])).collect();
        edges[5].name = Some("Primary".into());
        edges.push(Relationship {
            name: Some("Alternate".into()),
            is_active: false,
            ..edges[5].clone()
        });
        let graph = graph_with_tables(&tables, edges);
        let mut cursor = graph.long_paths(false);
        let page: Vec<_> = cursor.by_ref().take(2).map(|p| p.len()).collect();
        assert_eq!(page, [6, 5]);
        assert_eq!(
            cursor.map(|p| p.len()).collect::<Vec<_>>(),
            [5, 4, 4, 4, 3, 3, 3, 3]
        );

        let routes: Vec<_> = graph.long_paths(true).collect();
        assert_eq!(routes.len(), 14);
        assert!(routes.windows(2).all(|p| p[0].len() >= p[1].len()));
        assert_eq!(routes[0][5].relationship.as_deref(), Some("Primary"));
        assert_eq!(routes[1][5].relationship.as_deref(), Some("Alternate"));
        assert_eq!(
            routes
                .iter()
                .filter(|r| r.iter().any(|e| !e.active))
                .count(),
            4
        );
    }

    #[test]
    fn long_paths_match_every_pair_in_a_cyclic_multigraph() {
        let tables = ["A", "B", "C", "D", "E", "F", "G"];
        let mut edges = vec![
            relation("A", "B"),
            relation("B", "C"),
            relation("C", "D"),
            relation("D", "A"),
            relation("A", "C"),
            relation("D", "E"),
            relation("E", "F"),
            relation("B", "G"),
        ];
        edges[1].filtering.cross_filter = CrossFilter::Both;
        for i in [0, 2] {
            edges.push(Relationship {
                name: Some(format!("alternate{i}")),
                is_active: false,
                ..edges[i].clone()
            });
        }
        let graph = graph_with_tables(&tables, edges);
        for inactive in [false, true] {
            let mut routes: Vec<_> = graph.long_paths(inactive).collect();
            assert!(routes.windows(2).all(|p| p[0].len() >= p[1].len()));
            assert_eq!(routes, graph.long_paths(inactive).collect::<Vec<_>>());
            for source in tables {
                for target in tables.iter().filter(|&&name| name != source) {
                    let query = graph.query(source, target, inactive).unwrap();
                    for path in query
                        .paths()
                        .filter(|path| path.len() >= MIN_LONG_PATH_HOPS)
                    {
                        let found = routes
                            .iter()
                            .position(|p| *p == path)
                            .expect("missing route");
                        routes.swap_remove(found);
                    }
                }
            }
            assert!(routes.is_empty());
        }
    }

    #[test]
    fn a_long_path_search_can_pause_before_its_first_result_and_resume() {
        let tables = ["A", "B", "C", "D", "E"];
        let graph = graph_with_tables(
            &tables,
            tables.windows(2).map(|p| relation(p[0], p[1])).collect(),
        );
        let mut cursor = graph.long_paths(false);
        let mut polls = 0;
        assert!(
            cursor
                .next_while(|| {
                    polls += 1;
                    polls < 3
                })
                .is_none()
        );
        assert_eq!(polls, 3);
        assert_eq!(
            cursor.collect::<Vec<_>>(),
            graph.long_paths(false).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_star_has_no_long_paths_even_when_filters_travel_both_ways() {
        let tables = ["A", "B", "C", "D", "E"];
        let edges = tables[1..]
            .iter()
            .map(|name| {
                let mut edge = relation("A", name);
                edge.filtering.cross_filter = CrossFilter::Both;
                edge
            })
            .collect();
        let graph = graph_with_tables(&tables, edges);
        assert!(graph.long_paths(true).next().is_none());
    }

    #[test]
    fn a_loose_cyclic_bound_still_yields_every_attainable_length() {
        let tables = ["Hub", "A", "B", "C", "A2", "B2", "C2"];
        let mut edges = Vec::new();
        for (middle, end) in [("A", "A2"), ("B", "B2"), ("C", "C2")] {
            for mut edge in [relation("Hub", middle), relation(middle, end)] {
                edge.filtering.cross_filter = CrossFilter::Both;
                edges.push(edge);
            }
        }
        let graph = graph_with_tables(&tables, edges);
        let lengths: Vec<_> = graph.long_paths(false).map(|p| p.len()).collect();
        assert_eq!(&lengths[..6], &[4; 6]);
        assert_eq!(&lengths[6..], &[3; 12]);
    }

    #[test]
    fn directed_cycle_keeps_each_distinct_simple_route() {
        let mut both = relation("B", "C");
        both.filtering.cross_filter = CrossFilter::Both;
        let g = graph(vec![
            both,
            relation("A", "B"),
            relation("A", "C"),
            relation("C", "D"),
            relation("B", "D"),
        ]);
        let query = g.query("a", "D", false).unwrap();
        let routes: Vec<String> = query
            .paths()
            .map(|path| path.iter().map(|s| s.target.table.as_str()).collect())
            .collect();
        assert_eq!(routes, ["BCD", "BD", "CBD", "CD"]);
        assert_eq!(g.query("D", "A", true).unwrap().paths().count(), 0);
    }

    #[test]
    fn inactive_intermediate_hop_requires_opt_in_even_if_it_is_the_only_route() {
        let g = graph(vec![
            Relationship {
                is_active: false,
                ..relation("B", "C")
            },
            relation("A", "B"),
        ]);
        assert_eq!(g.query("A", "C", false).unwrap().paths().count(), 0);
        let query = g.query("A", "C", true).unwrap();
        let path = query.paths().next().unwrap();
        assert_eq!(
            path.iter().map(|s| s.active).collect::<Vec<_>>(),
            [true, false]
        );
    }

    #[test]
    fn automatic_direction_and_unknown_metadata_do_not_invent_routes() {
        let mut automatic = relation("A", "B");
        automatic.filtering.cross_filter = CrossFilter::Automatic;
        automatic.filtering.to = Cardinality::Many;
        let mut unknown = relation("B", "C");
        unknown.filtering.cross_filter = CrossFilter::Unknown;
        let mut broken = relation("A", "D");
        broken.to_column = "Missing".into();
        let g = graph(vec![automatic, unknown, broken]);
        let query = g.query("A", "B", false).unwrap();
        let step = query.paths().next().unwrap()[0];
        assert_eq!(
            (
                step.cross_filter,
                step.source.cardinality,
                step.target.cardinality
            ),
            (CrossFilter::Automatic, Cardinality::Many, Cardinality::Many)
        );
        for (start, end) in [("B", "A"), ("A", "C"), ("A", "D")] {
            assert_eq!(g.query(start, end, true).unwrap().paths().count(), 0);
        }
    }

    #[test]
    fn one_to_one_is_bidirectional_and_parallel_relationships_keep_their_identity() {
        let mut one = relation("A", "B");
        one.name = Some("First".into());
        one.filtering.from = Cardinality::One;
        let mut other = one.clone();
        other.name = Some("Second".into());
        let g = graph(vec![other, one]);
        let query = g.query("B", "A", false).unwrap();
        let names: Vec<_> = query
            .paths()
            .map(|path| {
                assert_eq!(path[0].cross_filter, CrossFilter::Both);
                path[0].relationship.as_deref()
            })
            .collect();
        assert_eq!(names, [Some("First"), Some("Second")]);
        assert!(matches!(
            g.query("a", "A", false),
            Err(PathError::SameTable)
        ));
        assert!(matches!(
            g.query("a", "missing", false),
            Err(PathError::UnknownTable(_))
        ));
    }
}
