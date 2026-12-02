//! Model-wide search, in descending bands of exact relationship count.

use std::collections::BTreeMap;

use petgraph::{Direction, algo::kosaraju_scc, graphmap::DiGraphMap};

use super::{FilterGraph, FilterStep};

/// Minimum number of relationships in a model-wide long path.
pub const MIN_LONG_PATH_HOPS: usize = 3;

struct Link<'g> {
    next: usize,
    relationships: Vec<&'g FilterStep>,
}

struct Frame {
    table: usize,
    next_link: usize,
    variant: usize,
}

/// Lazily enumerates every simple filter path with at least three relationships,
/// longest first. Equal lengths are ordered by source table, downstream tables,
/// then by the relationships along that table sequence.
pub struct LongPaths<'g> {
    outgoing: Vec<Vec<Link<'g>>>,
    starts: Vec<usize>,
    next_start: usize,
    max_vertices: Vec<usize>,
    hops: usize,
    next_hops: usize,
    visited: Vec<bool>,
    stack: Vec<Frame>,
}

impl FilterGraph {
    /// Searches all table pairs. The cursor holds the graph topology and a
    /// traversal stack, so callers can take successive pages from one iterator.
    #[must_use]
    pub fn long_paths(&self, include_inactive: bool) -> LongPaths<'_> {
        let mut outgoing = Vec::with_capacity(self.outgoing.len());
        let mut topology = DiGraphMap::new();
        for (table, edges) in self.outgoing.iter().enumerate() {
            topology.add_node(table);
            // Parallel joins traverse the same tables. Expand their combinations
            // only once the table sequence satisfies the requested hop count.
            let mut by_target = BTreeMap::new();
            for edge in edges.iter().filter(|e| include_inactive || e.step.active) {
                let link = by_target.entry(&edge.step.target.table).or_insert_with(|| {
                    topology.add_edge(table, edge.next, ());
                    Link {
                        next: edge.next,
                        relationships: Vec::new(),
                    }
                });
                link.relationships.push(&edge.step);
            }
            outgoing.push(by_target.into_values().collect());
        }
        let max_vertices = path_bounds(&topology);
        let hops = max_vertices
            .iter()
            .copied()
            .max()
            .unwrap_or(0)
            .saturating_sub(1);
        LongPaths {
            outgoing,
            starts: self.tables.values().copied().collect(),
            next_start: 0,
            max_vertices,
            hops,
            next_hops: 0,
            visited: vec![false; self.outgoing.len()],
            stack: Vec::new(),
        }
    }
}

/// A simple route visits strongly connected components in topological order.
/// On an acyclic graph this gives the exact maximum from every starting table.
/// Inside a cycle each table can occur once and a leaf can only be an endpoint.
fn path_bounds(topology: &DiGraphMap<usize, ()>) -> Vec<usize> {
    let mut bounds = vec![0; topology.node_count()];
    for component in kosaraju_scc(topology) {
        let mut leaves = 0;
        let mut downstream = 0;
        for &table in &component {
            let mut incident = topology
                .neighbors(table)
                .chain(topology.neighbors_directed(table, Direction::Incoming));
            if let Some(first) = incident.next()
                && incident.all(|other| other == first)
            {
                leaves += 1;
            }
            // Successor components already have a bound. Members of the
            // current component still have zero.
            for next in topology.neighbors(table) {
                downstream = downstream.max(bounds[next]);
            }
        }
        let bound = component.len() - leaves + leaves.min(2) + downstream;
        for table in component {
            bounds[table] = bound;
        }
    }
    bounds
}

impl<'g> LongPaths<'g> {
    /// Like `next`, polling `keep_going` during traversal. A false result
    /// pauses the search and returns `None` without consuming the next route.
    pub fn next_while(
        &mut self,
        mut keep_going: impl FnMut() -> bool,
    ) -> Option<Vec<&'g FilterStep>> {
        while self.hops >= MIN_LONG_PATH_HOPS && keep_going() {
            if self.stack.len() == self.hops + 1 {
                self.next_hops = self.hops - 1;
                return Some(self.take_variant());
            }
            let Some(frame) = self.stack.last_mut() else {
                if let Some(&start) = self.starts.get(self.next_start) {
                    self.next_start += 1;
                    if self.can_reach_depth(self.max_vertices[start] - 1) {
                        self.push(start);
                    }
                } else {
                    self.hops = std::mem::take(&mut self.next_hops);
                    self.next_start = 0;
                }
                continue;
            };
            let table = frame.table;
            if let Some(link) = self.outgoing[table].get(frame.next_link) {
                let next = link.next;
                frame.next_link += 1;
                if !self.visited[next]
                    && self.can_reach_depth(self.stack.len() - 1 + self.max_vertices[next])
                {
                    self.push(next);
                }
            } else {
                self.pop();
            }
        }
        None
    }

    fn can_reach_depth(&mut self, bound: usize) -> bool {
        if bound >= self.hops {
            true
        } else {
            // If a cyclic component's initial bound was loose, jump over
            // lengths already ruled out by the completed DFS.
            self.next_hops = self.next_hops.max(bound);
            false
        }
    }

    fn push(&mut self, table: usize) {
        self.visited[table] = true;
        self.stack.push(Frame {
            table,
            next_link: 0,
            variant: 0,
        });
    }

    fn pop(&mut self) {
        if let Some(frame) = self.stack.pop() {
            self.visited[frame.table] = false;
            self.next_hops = self.next_hops.max(self.stack.len().min(self.hops - 1));
        }
    }

    fn take_variant(&mut self) -> Vec<&'g FilterStep> {
        let parents = &mut self.stack[..self.hops];
        let path = parents
            .iter()
            .map(|frame| {
                self.outgoing[frame.table][frame.next_link - 1].relationships[frame.variant]
            })
            .collect();
        for frame in parents.iter_mut().rev() {
            frame.variant += 1;
            if frame.variant
                < self.outgoing[frame.table][frame.next_link - 1]
                    .relationships
                    .len()
            {
                return path;
            }
            frame.variant = 0;
        }
        self.pop();
        path
    }
}

impl<'g> Iterator for LongPaths<'g> {
    type Item = Vec<&'g FilterStep>;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_while(|| true)
    }
}
