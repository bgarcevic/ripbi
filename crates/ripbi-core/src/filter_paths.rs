//! Directed relationship paths between two model tables. Reports and DAX
//! liveness do not participate in this query.

use std::{collections::BTreeMap, fmt};

use crate::identity::Quoted;
use crate::model::{Cardinality, CrossFilter};
use crate::{ModelIndex, NameKey, TabularDatabase};

/// A column at one end of a filter step, with its cardinality.
#[derive(Debug, Clone, PartialEq, Eq)]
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
#[derive(Debug, Clone, PartialEq, Eq)]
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
        graph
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
        let model = TabularDatabase {
            tables: ["A", "B", "C", "D"]
                .into_iter()
                .map(|name| Table {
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
