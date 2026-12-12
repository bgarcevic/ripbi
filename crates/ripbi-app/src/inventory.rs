//! Model declarations and their storage and filtering settings. No report
//! ingestion or dependency traversal is needed to list a semantic model.
use ripbi_core::model::{Cardinality, CrossFilter};
use ripbi_core::{
    NameKey, ObjectId, PartitionMode, PartitionSource, SecurityFilter, TabularDatabase,
};
use serde::Serialize;
use std::{
    io,
    path::{Path, PathBuf},
};

use crate::{
    Observer, ScanError,
    output::{SkipNoticeOut, kind_of},
    scan::skip_notice_out,
};

/// Semantic model kinds accepted by the inventory selector.
pub const KINDS: &[&str] = &[
    "table",
    "column",
    "measure",
    "hierarchy",
    "partition",
    "relationship",
    "role",
    "calculation_item",
    "expression",
    "function",
];

/// Settings attached to a model object in both front ends.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum Metadata {
    /// Distinct effective modes, including every partition of a hybrid table.
    Table {
        /// Ordered by name. Empty for tables without partitions.
        storage_modes: Vec<String>,
    },
    /// A partition's declaration and its resolved storage mode.
    Partition {
        /// Source kind only, never the M, SQL or DAX text.
        source: String,
        /// Mode before model inheritance.
        mode: String,
        /// Mode after model inheritance.
        effective_mode: String,
    },
    /// Relationship endpoints and settings in TOM declaration order.
    Relationship {
        /// Table on the from side.
        from_table: String,
        /// Column on the from side.
        from_column: String,
        /// Table on the to side.
        to_table: String,
        /// Column on the to side.
        to_column: String,
        /// Whether the relationship is active.
        active: bool,
        /// Cardinality at the from endpoint.
        from_cardinality: Cardinality,
        /// Cardinality at the to endpoint.
        to_cardinality: Cardinality,
        /// Ordinary declared cross-filter direction.
        cross_filter: CrossFilter,
        /// RLS propagation.
        security_filter: String,
        /// Whether matching keys are assumed.
        rely_on_referential_integrity: bool,
    },
}

pub(crate) fn mode_name(mode: &PartitionMode) -> &str {
    match mode {
        PartitionMode::Default => "Default",
        PartitionMode::Import => "Import",
        PartitionMode::DirectQuery => "DirectQuery",
        PartitionMode::DirectLake => "DirectLake",
        PartitionMode::Push => "Push",
        PartitionMode::Dual => "Dual",
        PartitionMode::Other(s) if s.is_empty() => "Unknown",
        PartitionMode::Other(s) => s,
    }
}

/// Project just the settings used by the desktop alongside its graph.
pub(crate) fn metadata(db: &TabularDatabase, mut add: impl FnMut(ObjectId, Metadata)) {
    for t in &db.tables {
        let table = NameKey::new(&t.name);
        let mut modes = Vec::new();
        for p in &t.partitions {
            let effective = mode_name(p.effective_mode(db));
            modes.push(effective);
            let source = match &p.source {
                PartitionSource::M { .. } => "M",
                PartitionSource::Calculated { .. } => "calculated",
                PartitionSource::Query { .. } => "query",
                PartitionSource::Entity { .. } => "entity",
                PartitionSource::Other { kind } => kind.as_deref().unwrap_or("unknown"),
            };
            add(
                ObjectId::Partition {
                    table: table.clone(),
                    partition: NameKey::new(&p.name),
                },
                Metadata::Partition {
                    source: source.into(),
                    mode: mode_name(&p.mode).into(),
                    effective_mode: effective.into(),
                },
            );
        }
        modes.sort_unstable();
        modes.dedup();
        add(
            ObjectId::Table { table },
            Metadata::Table {
                storage_modes: modes.into_iter().map(String::from).collect(),
            },
        );
    }
    for r in &db.relationships {
        let security = match &r.security_filter {
            SecurityFilter::Single => "single",
            SecurityFilter::Both => "both",
            SecurityFilter::None => "none",
            SecurityFilter::Other(s) if s.is_empty() => "unknown",
            SecurityFilter::Other(s) => s,
        };
        add(
            ObjectId::Relationship {
                from_table: NameKey::new(&r.from_table),
                from_column: NameKey::new(&r.from_column),
                to_table: NameKey::new(&r.to_table),
                to_column: NameKey::new(&r.to_column),
            },
            Metadata::Relationship {
                from_table: r.from_table.clone(),
                from_column: r.from_column.clone(),
                to_table: r.to_table.clone(),
                to_column: r.to_column.clone(),
                active: r.is_active,
                from_cardinality: r.filtering.from,
                to_cardinality: r.filtering.to,
                cross_filter: r.filtering.cross_filter,
                security_filter: security.into(),
                rely_on_referential_integrity: r.rely_on_referential_integrity,
            },
        );
    }
}

/// One declaration, using the same display ID and type as scan and deps.
#[derive(Debug, Serialize)]
pub struct Entry {
    /// Selector vocabulary.
    pub kind: &'static str,
    /// Qualified display ID.
    pub id: String,
    /// Owning table (the from table for relationships).
    pub table: Option<String>,
    /// Additional properties for tables, relationships and partitions.
    #[serde(flatten)]
    pub metadata: Option<Metadata>,
}

/// Filtered list, sorted by kind and case-insensitive model identity.
#[derive(Debug, Serialize)]
pub struct Inventory {
    schema_version: u8,
    /// Resolved input path.
    pub model: PathBuf,
    /// Storage mode inherited by Default partitions.
    pub default_mode: String,
    /// All declarations matching both selectors.
    pub objects: Vec<Entry>,
    /// Notices from model ingestion.
    pub skips: Vec<SkipNoticeOut>,
}

/// Load and select model declarations, including objects with no consumers.
pub fn run(
    cwd: &Path,
    model: Option<&Path>,
    table: Option<&str>,
    types: &[String],
    no_input: bool,
    observer: &mut dyn Observer,
) -> Result<Inventory, ScanError> {
    for kind in types {
        if !KINDS.contains(&kind.as_str()) {
            return Err(
                ScanError::new(format!("--type {kind} is not a model object type"))
                    .with_hint(format!("choose from {}", KINDS.join(", "))),
            );
        }
    }
    let (path, loaded) = crate::model_input::load(cwd, model, no_input, observer)?;
    let db = &loaded.value;
    let selected = table.map(NameKey::new);
    if let Some(name) = &selected
        && !db.tables.iter().any(|t| NameKey::new(&t.name) == *name)
    {
        return Err(ScanError::new(format!(
            "no table named {} in {}",
            name.quoted(),
            path.display()
        ))
        .with_hint("replace --table NAME with --type table to list the available tables"));
    }
    let mut rows = Vec::new();
    let mut add = |id: ObjectId, settings| {
        if selected
            .as_ref()
            .is_none_or(|t| id.owning_table() == Some(t))
            && (types.is_empty() || types.iter().any(|kind| kind == kind_of(&id)))
        {
            rows.push((id, settings));
        }
    };
    metadata(db, |id, settings| add(id, Some(settings)));
    for t in &db.tables {
        let table = NameKey::new(&t.name);
        for c in &t.columns {
            add(
                ObjectId::Column {
                    table: table.clone(),
                    column: NameKey::new(&c.name),
                },
                None,
            );
        }
        for m in &t.measures {
            add(
                ObjectId::Measure {
                    table: table.clone(),
                    measure: NameKey::new(&m.name),
                },
                None,
            );
        }
        for h in &t.hierarchies {
            add(
                ObjectId::Hierarchy {
                    table: table.clone(),
                    hierarchy: NameKey::new(&h.name),
                },
                None,
            );
        }
        if let Some(group) = &t.calculation_group {
            for item in &group.items {
                add(
                    ObjectId::CalculationItem {
                        table: table.clone(),
                        item: NameKey::new(&item.name),
                    },
                    None,
                );
            }
        }
    }
    for r in &db.roles {
        add(
            ObjectId::Role {
                role: NameKey::new(&r.name),
            },
            None,
        );
    }
    for e in &db.expressions {
        add(
            ObjectId::Expression {
                name: NameKey::new(&e.name),
            },
            None,
        );
    }
    for f in &db.functions {
        add(
            ObjectId::Function {
                name: NameKey::new(&f.name),
            },
            None,
        );
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    let objects = rows
        .into_iter()
        .map(|(id, metadata)| Entry {
            kind: kind_of(&id),
            table: id.owning_table().map(|t| t.as_str().to_owned()),
            id: id.to_string(),
            metadata,
        })
        .collect();
    Ok(Inventory {
        schema_version: 1,
        model: path,
        default_mode: mode_name(&db.default_mode).to_owned(),
        objects,
        skips: loaded.skips.iter().map(skip_notice_out).collect(),
    })
}

/// Write the inventory as a single versioned JSON document.
pub fn write_json(out: &mut dyn io::Write, inventory: &Inventory) -> io::Result<()> {
    serde_json::to_writer_pretty(&mut *out, inventory)?;
    writeln!(out)
}
