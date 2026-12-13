//! Reachability: the two-pass traversal that separates live objects from dead.
//!
//! Two plain passes encode the relationship policy without any special-cased
//! machinery (the policy itself is documented in [`super`]):
//!
//! 1. **Strong pass** — from the roots (report bindings, roles, and objects
//!    kept by a `ripbi_keep` annotation — a kept table with its members),
//!    over every edge *except* relationship endpoints and the
//!    inactive-relationship edges. Containment fires: a used column keeps its
//!    table alive, a used table keeps its partitions and active relationships
//!    alive. A dead table on a filter path between two distinct live tables
//!    is a bridge: it joins the strong set with everything it keeps,
//!    repeated until no new bridge appears.
//! 2. **Weak pass** — extends the strong set over every edge *except*
//!    containment and the inactive-relationship edges. A live table pulls in
//!    its relationships and both their key columns, but a key column that is
//!    only alive this way can no longer keep its own table alive — so a table
//!    referenced by nothing but a relationship is still reported unused. An
//!    inactive relationship joins only through a live `USERELATIONSHIP`
//!    reference (an ordinary Dax edge); its table references never confer
//!    liveness, so an unactivated one is a finding. The key columns of a
//!    relationship kept by annotation seed this pass directly: keeping it
//!    counts as activating it.
//!
//! A consumer annotation therefore never lies: for any unused object, every
//! referencing object is either itself unused, live only through a
//! relationship endpoint (its `also_unused` flag is `false`), or the table of
//! an inactive relationship the relationship cannot keep alive.

use std::collections::HashSet;

use super::{DependencyGraph, ObjectId, Provenance};

impl DependencyGraph {
    /// Dependencies kept alive by a single bound field, excluding the field
    /// itself. Uses both passes without adding other roots or inferring
    /// bridges between independently used tables. Order is unspecified.
    pub fn field_dependencies(&self, field: &ObjectId) -> Vec<&ObjectId> {
        let Some(&root) = self.nodes.get(field) else {
            return Vec::new();
        };
        let strong = self.reach([root], Provenance::is_strong_pass_edge);
        self.reach(strong, Provenance::is_weak_pass_edge)
            .into_iter()
            .filter(|&idx| idx != root)
            .map(|idx| self.object_at(idx))
            .collect()
    }
}

/// The liveness verdict for one graph: the set of live objects.
pub(super) struct Reachability {
    live: HashSet<ObjectId>,
}

impl Reachability {
    /// Runs both passes over the finished graph.
    pub(super) fn compute(graph: &DependencyGraph) -> Self {
        Self::from_roots(graph, true)
    }

    pub(super) fn from_roots(graph: &DependencyGraph, include_possible: bool) -> Self {
        let eligible = |edge: &Provenance| include_possible || !edge.is_possible();
        // Pass 1 reaches everything except relationship-endpoint targets; pass 2
        // extends that set without letting containment fire again, so weakly
        // alive key columns never drag their tables along — and inactive
        // relationships never confer liveness at all.
        let mut strong = graph.reach(graph.seed_indices(include_possible), |edge| {
            eligible(edge) && edge.is_strong_pass_edge()
        });
        // A dead table between two live ones carries the filter from one to
        // the other: it is live, and so is everything it keeps — which may
        // bridge further tables, so repeat until nothing changes.
        loop {
            let bridges = graph.bridge_tables(&strong);
            if bridges.is_empty() {
                break;
            }
            strong = graph.reach(strong.into_iter().chain(bridges), |edge| {
                eligible(edge) && edge.is_strong_pass_edge()
            });
        }
        let weak_seeds = strong.iter().copied().chain(graph.weak_seed_indices());
        let live = graph.reach(weak_seeds, |edge| {
            eligible(edge) && edge.is_weak_pass_edge()
        });
        Self {
            live: live
                .into_iter()
                .map(|idx| graph.object_at(idx).clone())
                .collect(),
        }
    }

    /// True when the object is live at all.
    pub(super) fn is_live(&self, id: &ObjectId) -> bool {
        self.live.contains(id)
    }
}

/// One object reachability never reached — a `scan` finding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnusedObject {
    /// The unused object.
    pub id: ObjectId,
    /// Every graph edge pointing at it. Empty means nothing references the
    /// object at all: the root cause of its dead chain, deletable outright.
    pub used_by: Vec<UsedBy>,
    /// The M expressions that name this object — its Power Query supply
    /// chain, carried beside the graph because it is deliberately not edges.
    /// Unloading the object cannot break these; removing it from the script
    /// entirely means editing each of them. Non-empty only ever for columns.
    pub named_by_m: Vec<ObjectId>,
}

/// One referencing object behind an [`UnusedObject`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsedBy {
    /// The referencing object.
    pub id: ObjectId,
    /// What kind of use the edge records.
    pub provenance: Provenance,
    /// True when the referencing object is itself unused — the "also unused"
    /// of the `← only used by X (also unused)` annotation. False means the
    /// referencing object is live but its use could not keep this one alive:
    /// a key column kept alive only as an active relationship endpoint,
    /// holding its table's only reference, or the live table of an inactive
    /// relationship nothing activates.
    pub also_unused: bool,
}
