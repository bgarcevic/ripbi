//! Evidence from a downstream semantic model or workspace item. The item
//! connection is only a way to resolve fields. It is never a usage root.
pub mod python;

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::dax::{self, TokenKind};
use crate::model::{ColumnKind, PartitionMode, PartitionSource, Table};
use crate::{DependencyGraph, NameKey, ObjectId, Provenance, TabularDatabase};

/// Kind of a field that can cross a semantic model boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// An actual table reference.
    Table,
    /// An imported column.
    Column,
    /// An imported measure.
    Measure,
    /// A named hierarchy.
    Hierarchy,
}

/// The minimum persistent evidence needed to seed a later offline scan.
/// No executable text or connection information is stored.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Field {
    /// Owning table name.
    pub table: String,
    /// Field name, or the table itself for a table reference.
    pub name: String,
    /// Kind from the resolved model.
    pub kind: Kind,
    /// Retain the target without claiming a confirmed use.
    pub possible: bool,
    /// Item / query location or model chain.
    pub evidence: String,
}

impl Field {
    /// Keep a typed, serializable reference for a supported model target.
    #[must_use]
    pub fn from_id(id: &ObjectId, possible: bool, evidence: String) -> Option<Self> {
        let (kind, member) = match id {
            ObjectId::Table { table } => (Kind::Table, table),
            ObjectId::Column { column, .. } => (Kind::Column, column),
            ObjectId::Measure { measure, .. } => (Kind::Measure, measure),
            ObjectId::Hierarchy { hierarchy, .. } => (Kind::Hierarchy, hierarchy),
            _ => return None,
        };
        Some(Self {
            table: id.owning_table()?.as_str().to_owned(),
            name: member.as_str().to_owned(),
            kind,
            possible,
            evidence,
        })
    }

    /// The graph identity, with the same case folding as local objects.
    #[must_use]
    pub fn id(&self) -> ObjectId {
        let table = NameKey::new(&self.table);
        let name = NameKey::new(&self.name);
        match self.kind {
            Kind::Table => ObjectId::Table { table },
            Kind::Column => ObjectId::Column {
                table,
                column: name,
            },
            Kind::Measure => ObjectId::Measure {
                table,
                measure: name,
            },
            Kind::Hierarchy => ObjectId::Hierarchy {
                table,
                hierarchy: name,
            },
        }
    }
}

fn external_measure(expression: &str) -> Option<String> {
    let tokens = dax::tokenize(expression);
    let mut tokens = tokens.iter().filter(|t| t.kind != TokenKind::Comment);
    let name = tokens.next()?;
    if !name.text.eq_ignore_ascii_case("EXTERNALMEASURE")
        || tokens.next()?.kind != TokenKind::OpenParen
    {
        return None;
    }
    let text = tokens.next()?;
    if text.kind != TokenKind::String || tokens.next()?.kind != TokenKind::Comma {
        return None;
    }
    Some(
        text.text
            .strip_prefix('"')?
            .strip_suffix('"')?
            .replace("\"\"", "\""),
    )
}

/// Fields referenced by authored downstream DAX, even without a visual.
/// A remote EXTERNALMEASURE stub is a declaration, not a local consumer.
#[must_use]
pub fn authored_inputs(model: &TabularDatabase, graph: &DependencyGraph) -> BTreeSet<ObjectId> {
    let mut targets = BTreeSet::new();
    for expression in model.dax_expressions() {
        if external_measure(expression.text).is_some() {
            continue;
        }
        for (target, site) in graph.producers_of(&expression.owner.to_object_id()) {
            if matches!(site, Provenance::Dax { .. }) {
                targets.insert(target);
            }
        }
    }
    targets
}

fn table<'a>(model: &'a TabularDatabase, name: &NameKey) -> Option<&'a Table> {
    model.tables.iter().find(|t| NameKey::new(&t.name) == *name)
}

fn remote(model: &TabularDatabase, table: &Table) -> bool {
    table.lineage.source.is_some()
        || table.partitions.iter().any(|p| {
            matches!(p.source, PartitionSource::Entity { .. })
                || *p.effective_mode(model) == PartitionMode::DirectQuery
        })
}

/// A source tag wins over all name-based hints. Only an external measure
/// declaration or a remote partition can supply a fallback name. Multiple
/// candidates must be carried as possible uses by the caller.
#[must_use]
pub fn upstream(model: &TabularDatabase, parent: &TabularDatabase, id: &ObjectId) -> Vec<ObjectId> {
    let Some(local) = id.owning_table().and_then(|n| table(model, n)) else {
        return Vec::new();
    };
    let same_table = |candidate: &Table| {
        local.lineage.source.as_ref().map_or_else(
            || remote(model, local) && NameKey::new(&candidate.name) == NameKey::new(&local.name),
            |tag| {
                candidate
                    .lineage
                    .tag
                    .as_ref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(tag))
            },
        )
    };
    let mut result = Vec::new();
    match id {
        ObjectId::Column { column, .. } => {
            let Some(c) = local
                .columns
                .iter()
                .find(|c| NameKey::new(&c.name) == *column)
            else {
                return result;
            };
            if c.kind != ColumnKind::Data {
                return result;
            }
            for t in &parent.tables {
                for candidate in &t.columns {
                    let matched = c.lineage.source.as_ref().map_or_else(
                        || {
                            same_table(t)
                                && NameKey::new(&candidate.name)
                                    == NameKey::new(c.source_column.as_deref().unwrap_or(&c.name))
                        },
                        |tag| {
                            candidate
                                .lineage
                                .tag
                                .as_ref()
                                .is_some_and(|s| s.eq_ignore_ascii_case(tag))
                        },
                    );
                    if matched {
                        result.push(ObjectId::Column {
                            table: NameKey::new(&t.name),
                            column: NameKey::new(&candidate.name),
                        });
                    }
                }
            }
        }
        ObjectId::Measure { measure, .. } => {
            let Some(m) = local
                .measures
                .iter()
                .find(|m| NameKey::new(&m.name) == *measure)
            else {
                return result;
            };
            let original = external_measure(&m.expression).map(NameKey::new);
            for t in &parent.tables {
                for candidate in &t.measures {
                    let matched = m.lineage.source.as_ref().map_or_else(
                        || {
                            original
                                .as_ref()
                                .is_some_and(|n| *n == NameKey::new(&candidate.name))
                        },
                        |tag| {
                            candidate
                                .lineage
                                .tag
                                .as_ref()
                                .is_some_and(|s| s.eq_ignore_ascii_case(tag))
                        },
                    );
                    if matched {
                        result.push(ObjectId::Measure {
                            table: NameKey::new(&t.name),
                            measure: NameKey::new(&candidate.name),
                        });
                    }
                }
            }
        }
        ObjectId::Table { .. } => {
            for t in parent.tables.iter().filter(|t| same_table(t)) {
                result.push(ObjectId::Table {
                    table: NameKey::new(&t.name),
                });
            }
        }
        _ => {}
    }
    result
}

/// Is the absence of an upstream match for this used object a coverage gap?
#[must_use]
pub fn imported(model: &TabularDatabase, id: &ObjectId) -> bool {
    let Some(local) = id.owning_table().and_then(|n| table(model, n)) else {
        return false;
    };
    match id {
        ObjectId::Column { column, .. } => local.columns.iter().any(|c| {
            NameKey::new(&c.name) == *column
                && c.kind == ColumnKind::Data
                && (c.lineage.source.is_some() || remote(model, local))
        }),
        ObjectId::Measure { measure, .. } => local.measures.iter().any(|m| {
            NameKey::new(&m.name) == *measure
                && (m.lineage.source.is_some() || external_measure(&m.expression).is_some())
        }),
        _ => false,
    }
}
