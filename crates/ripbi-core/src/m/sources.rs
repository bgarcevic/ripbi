//! Physical inputs observed in a partition. This is evidence for review,
//! separate from graph edges, liveness and removal candidates.
use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::Serialize;

use super::syntax::{Tokens, field, group, literal, significant};
use super::{TokenKind as K, sql};
use crate::{NameKey, Partition, PartitionSource, TabularDatabase};

/// A connector and its statically visible path. An unresolved component stays
/// absent. Connection strings and SQL statements are never returned.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct PhysicalSource {
    /// Recognized M function, or "Query" for a legacy native partition.
    pub connector: &'static str,
    /// Literal Sql.Database host, when directly available.
    pub server: Option<String>,
    /// Database or project.
    pub database: Option<String>,
    /// Schema or dataset.
    pub schema: Option<String>,
    /// Relation or navigation item.
    pub table: Option<String>,
    /// Why the path cannot establish usage.
    pub uncertainty: Option<&'static str>,
}

impl PhysicalSource {
    fn new(connector: &'static str) -> Self {
        Self {
            connector,
            server: None,
            database: None,
            schema: None,
            table: None,
            uncertainty: None,
        }
    }

    /// Literal components in display order. Missing components are omitted.
    #[must_use]
    pub fn path(&self) -> String {
        [&self.server, &self.database, &self.schema, &self.table]
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(".")
    }
}

fn database(args: &[Tokens<'_>]) -> PhysicalSource {
    let mut source = PhysicalSource::new("Sql.Database");
    // A SQL Server name is not a connection string. Never echo connection
    // options or credentials supplied in place of a name.
    source.server = args
        .first()
        .and_then(|a| literal(a))
        .filter(|s| !s.contains([';', '=', '@']));
    source.database = args
        .get(1)
        .and_then(|a| literal(a))
        .filter(|s| !s.contains([';', '=']));
    if source.server.is_none() || source.database.is_none() {
        source.uncertainty = Some("parameterized");
    }
    source
}

fn native(mut source: PhysicalSource, query: Option<&str>, out: &mut BTreeSet<PhysicalSource>) {
    let relations = query.map(sql::relations).unwrap_or_default();
    if relations.is_empty() {
        source.uncertainty = Some(if query.is_none() {
            "dynamic_sql"
        } else {
            "no_static_relation"
        });
        out.insert(source);
        return;
    }
    for parts in relations {
        let mut row = source.clone();
        let mut parts = parts.into_iter().rev();
        row.table = parts.next();
        row.schema = parts.next();
        if let Some(catalog) = parts.next() {
            row.database = Some(catalog);
        }
        row.uncertainty = Some("opaque_source");
        out.insert(row);
    }
}

fn record<'a>(tokens: Tokens<'a>) -> Option<Vec<Tokens<'a>>> {
    if tokens.first()?.kind != K::OpenBracket {
        return None;
    }
    let (fields, rest) = group(tokens)?;
    rest.is_empty().then_some(fields)
}

pub(super) fn navigate(source: &mut PhysicalSource, suffix: Tokens<'_>) {
    if suffix.first().is_none_or(|t| t.kind != K::OpenBrace) {
        return;
    }
    let selector = group(suffix).and_then(|(keys, _)| {
        if let [key] = keys.as_slice() {
            record(key)
        } else {
            None
        }
    });
    if let Some(fields) = selector {
        source.schema = field(&fields, "Schema").and_then(literal);
        source.table = field(&fields, "Item").and_then(literal);
    }
    if source.schema.is_none() || source.table.is_none() {
        source.uncertainty = Some("dynamic_navigation");
    }
}

/// Read the supported M call shapes without running any M or SQL.
#[must_use]
pub fn extract(expression: &str) -> Vec<PhysicalSource> {
    let tokens = significant(expression);
    let mut out = BTreeSet::new();
    let mut i = 0;
    while i + 1 < tokens.len() {
        let function = tokens[i];
        i += 1;
        if function.kind != K::Identifier || tokens[i].kind != K::OpenParen {
            continue;
        }
        let connector = if function.text.eq_ignore_ascii_case("Sql.Database") {
            "Sql.Database"
        } else if function.text.eq_ignore_ascii_case("Value.NativeQuery") {
            "Value.NativeQuery"
        } else if function.text.eq_ignore_ascii_case("Odbc.Query") {
            "Odbc.Query"
        } else {
            continue;
        };
        let Some((args, suffix)) = group(&tokens[i..]) else {
            let mut source = PhysicalSource::new(connector);
            source.uncertainty = Some("incomplete_call");
            out.insert(source);
            break;
        };
        i = tokens.len() - suffix.len();
        if connector == "Sql.Database" {
            let mut source = database(&args);
            if let Some(options) = args.get(2) {
                let Some(fields) = record(options) else {
                    source.uncertainty = Some("dynamic_options");
                    out.insert(source);
                    continue;
                };
                if let Some(sql) = field(&fields, "Query") {
                    native(source, literal(sql).as_deref(), &mut out);
                    continue;
                }
            }
            navigate(&mut source, suffix);
            out.insert(source);
        } else {
            let mut source = PhysicalSource::new(connector);
            // A direct nested call can identify the database. A variable,
            // ODBC connection string or compound expression cannot.
            if connector == "Value.NativeQuery"
                && let Some([name, rest @ ..]) = args.first().copied()
                && name.kind == K::Identifier
                && name.text.eq_ignore_ascii_case("Sql.Database")
                && rest.first().is_some_and(|t| t.kind == K::OpenParen)
                && let Some((db_args, [])) = group(rest)
            {
                source = database(&db_args);
                source.connector = connector;
            }
            let sql = args.get(1).and_then(|arg| literal(arg));
            native(source, sql.as_deref(), &mut out);
        }
    }
    out.into_iter().collect()
}

impl Partition {
    /// Resolve physical paths on demand from the normalized AST. This keeps
    /// edited partitions and every ingestion format on exactly the same path.
    #[must_use]
    pub fn physical_sources(&self) -> Vec<PhysicalSource> {
        match &self.source {
            PartitionSource::M { expression } => extract(expression),
            PartitionSource::Query { query } => {
                let mut out = BTreeSet::new();
                native(PhysicalSource::new("Query"), Some(query), &mut out);
                out.into_iter().collect()
            }
            _ => Vec::new(),
        }
    }
}

/// One distinct model table reading this path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Consumer {
    /// Model table name.
    pub table: String,
    /// Partition names reading the path.
    pub partitions: BTreeSet<String>,
    /// Reachability before display filters and baseline comparison.
    pub reachable: bool,
}

/// A supply-side observation, never a removal recommendation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// At least one model table using this path is reachable.
    Reachable,
    /// No reachable consumer in a scan with complete coverage.
    Unused,
    /// Extraction or coverage is incomplete.
    Unknown,
}

/// One row of the physical source index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Usage {
    /// The observed path.
    pub source: PhysicalSource,
    /// Distinct consumers in stable order, including unreachable tables.
    pub consumers: Vec<Consumer>,
    /// Usage within these inputs only.
    pub status: Status,
    /// The coverage reason behind an unknown result.
    pub reason: Option<&'static str>,
}

/// Aggregate partition evidence using the graph's raw unreachable table set.
/// Missing reports, skips and opaque queries can conceal another consumer.
#[must_use]
pub fn index(model: &TabularDatabase, unused: &HashSet<NameKey>, complete: bool) -> Vec<Usage> {
    let mut entries = BTreeMap::<PhysicalSource, BTreeMap<String, Consumer>>::new();
    let mut uncertain = false;
    for table in &model.tables {
        let reachable = !unused.contains(&NameKey::new(&table.name));
        for partition in &table.partitions {
            let sources = partition.physical_sources();
            let opaque = sources.iter().any(|source| source.uncertainty.is_some());
            uncertain |= opaque;
            for mut source in sources {
                if opaque && source.uncertainty.is_none() {
                    source.uncertainty = Some("incomplete_partition");
                }
                entries
                    .entry(source)
                    .or_default()
                    .entry(table.name.clone())
                    .or_insert_with(|| Consumer {
                        table: table.name.clone(),
                        partitions: BTreeSet::new(),
                        reachable,
                    })
                    .partitions
                    .insert(partition.name.clone());
            }
        }
    }
    // A database-only observation is broader than any specific navigation
    // item in that database. A live item rules out a dead database claim.
    let live_databases: BTreeSet<_> = entries
        .iter()
        .filter(|(_, tables)| tables.values().any(|t| t.reachable))
        .map(|(s, _)| (s.server.clone(), s.database.clone()))
        .collect();
    entries
        .into_iter()
        .map(|(source, tables)| {
            let live = tables.values().any(|consumer| consumer.reachable);
            let reason = source.uncertainty.or({
                if live {
                    None
                } else if !complete {
                    Some("incomplete_coverage")
                } else if source.table.is_none()
                    && live_databases.contains(&(source.server.clone(), source.database.clone()))
                {
                    Some("shared_database")
                } else if uncertain {
                    Some("unresolved_inputs")
                } else {
                    None
                }
            });
            let status = if reason.is_some() {
                Status::Unknown
            } else if live {
                Status::Reachable
            } else {
                Status::Unused
            };
            Usage {
                source,
                consumers: tables.into_values().collect(),
                status,
                reason,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Table;

    #[test]
    fn native_paths_preserve_parts_and_never_expose_the_odbc_connection() {
        let rows = extract(
            r#"Value.NativeQuery(Sql.Database(ServerName, "Warehouse"), "select *#(lf)FROM dbo.FactSales s JOIN dbo.DimProduct p ON s.Id=p.Id")"#,
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].path(), "Warehouse.dbo.DimProduct");
        assert_eq!(rows[1].path(), "Warehouse.dbo.FactSales");
        assert!(
            rows.iter()
                .all(|r| r.server.is_none() && r.uncertainty == Some("opaque_source"))
        );
        let rows = extract(r#"Odbc.Query("dsn=foo;Pwd=secret", "select * from `p.ds.t`")"#);
        assert_eq!(rows[0].path(), "p.ds.t");
        assert!(!format!("{rows:?}").contains("secret"));
    }

    #[test]
    fn dynamic_missing_and_malformed_sources_are_explicit() {
        for expr in [
            r#"Sql.Database(Server, "db")"#,
            r#"Value.NativeQuery(s, "select 1")"#,
            r#"Odbc.Query(dsn, "select * from " & param)"#,
            r#"Sql.Database("s","d"){[Item=Param]}[Data]"#,
            r#"Sql.Database("s","d",[Query="select * from dbo.T"])"#,
            "Value.NativeQuery(",
        ] {
            let rows = extract(expr);
            assert_eq!(rows.len(), 1, "{expr}");
            assert!(rows[0].uncertainty.is_some(), "{expr}");
        }
        assert!(
            extract(
                r#"// Sql.Database("s","d")
            "Odbc.Query(""dsn"", ""FROM nope"")""#
            )
            .is_empty()
        );
    }

    #[test]
    fn one_reachable_consumer_prevents_an_unused_claim() {
        let table = |name: &str| Table {
            name: name.into(),
            partitions: vec![Partition {
                name: "Import".into(),
                source: PartitionSource::M {
                    expression: r#"Sql.Database("s", "d"){[Schema="dbo", Item="T"]}[Data]"#.into(),
                },
                ..Partition::default()
            }],
            ..Table::default()
        };
        let model = TabularDatabase {
            tables: vec![table("A"), table("B")],
            ..TabularDatabase::default()
        };
        let mut unused = HashSet::from([NameKey::new("A")]);
        let rows = index(&model, &unused, true);
        assert_eq!(rows[0].consumers.len(), 2);
        assert_eq!(rows[0].source.path(), "s.d.dbo.T");
        assert_eq!(rows[0].status, Status::Reachable);
        unused.insert(NameKey::new("B"));
        assert_eq!(index(&model, &unused, true)[0].status, Status::Unused);
        assert_eq!(index(&model, &unused, false)[0].status, Status::Unknown);
    }
}
