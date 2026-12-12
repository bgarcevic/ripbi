//! Microsoft BPA predicates for model structure, security and data sources.
//! Each field is computed from the normalized model, including its TOM metadata.

mod catalog;
pub(super) use catalog::catalog;

use super::predicate::{Fact, Field, ScalarType};
use super::{CoverageStatus, Evaluation, Owner, Rule, Scope, semantic_hit};
use crate::dax::{self, RawRef};
use crate::model::{
    BpaObject, Cardinality, ColumnKind, CrossFilter, Partition, PartitionSource, Relationship,
};
use crate::{NameKey, ObjectId, Table, TabularDatabase};
use serde::{Deserialize, Serialize};
use std::cell::OnceCell;
use std::collections::HashSet;

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ModelField {
    MarkedDateTable,
    ExcessiveComplexRelationships,
    DirectQueryWithoutAggregations,
    CalculatedColumnCount,
    IsCalculated,
    Snowflake,
    DateNameMissingMark,
    AutoDateTable,
    ComplexRls,
    ManyToManyWithRls,
    PivotedMonths,
    RlsWithUserelationship,
    RelationshipCount,
    SinglePartitionMisnamed,
    LargeSinglePartition,
    CrossFilter,
    FromCardinality,
    ToCardinality,
    BidirectionalManyToMany,
    ComplexRelationship,
    InactiveNeverActivated,
    MismatchedTypes,
    InvalidRows,
    HeavyMTransformations,
    QueryOnStructuredSource,
    UnusedSource,
    MemberCount,
    DynamicRls,
    PerspectiveTableCount,
}

impl ModelField {
    pub(super) fn available_in(self, scope: Scope) -> bool {
        use ModelField::*;
        scope
            == match self {
                MarkedDateTable
                | ExcessiveComplexRelationships
                | DirectQueryWithoutAggregations
                | CalculatedColumnCount => Scope::Model,
                IsCalculated
                | Snowflake
                | DateNameMissingMark
                | AutoDateTable
                | ComplexRls
                | ManyToManyWithRls
                | PivotedMonths
                | RlsWithUserelationship
                | RelationshipCount
                | SinglePartitionMisnamed
                | LargeSinglePartition => Scope::Table,
                CrossFilter
                | FromCardinality
                | ToCardinality
                | BidirectionalManyToMany
                | ComplexRelationship
                | InactiveNeverActivated
                | MismatchedTypes
                | InvalidRows => Scope::Relationship,
                HeavyMTransformations | QueryOnStructuredSource => Scope::Partition,
                MemberCount => Scope::Role,
                DynamicRls => Scope::TablePermission,
                PerspectiveTableCount => Scope::Perspective,
                UnusedSource => Scope::DataSource,
            }
    }

    pub(super) fn scalar_type(self) -> ScalarType {
        use ModelField::*;
        match self {
            CrossFilter | FromCardinality | ToCardinality => ScalarType::Text,
            CalculatedColumnCount
            | RelationshipCount
            | InvalidRows
            | MemberCount
            | PerspectiveTableCount => ScalarType::Count,
            _ => ScalarType::Boolean,
        }
    }
}

fn any(values: impl IntoIterator<Item = Option<bool>>) -> Option<bool> {
    let mut result = Some(false);
    for value in values {
        match value {
            Some(true) => return Some(true),
            None => result = None,
            _ => {}
        }
    }
    result
}

fn and(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    any([a.map(|x| !x), b.map(|x| !x)]).map(|x| !x)
}

fn cardinality(value: Cardinality) -> Option<&'static str> {
    match value {
        Cardinality::Many => Some("many"),
        Cardinality::One => Some("one"),
        Cardinality::Unknown => None,
    }
}

fn many_to_many(rel: &Relationship) -> Option<bool> {
    and(
        cardinality(rel.filtering.from).map(|v| v == "many"),
        cardinality(rel.filtering.to).map(|v| v == "many"),
    )
}

fn both(rel: &Relationship) -> Option<bool> {
    (rel.filtering.cross_filter != CrossFilter::Unknown)
        .then_some(rel.filtering.cross_filter == CrossFilter::Both)
}

fn has_call(text: &str, names: &[&str]) -> bool {
    dax::references(text).into_iter().any(|r| matches!(r, RawRef::Function {name,..} if names.iter().any(|n| n.eq_ignore_ascii_case(name))))
}

/// The pinned BPA rule matches the zero-argument spelling with adjacent
/// parentheses. Use token spans so comments and string literals cannot match.
fn dynamic_rls(text: &str) -> bool {
    dax::references(text).into_iter().any(|r| {
        matches!(r, RawRef::Function {name,span}
        if ["USERNAME","USERPRINCIPALNAME"].iter().any(|f| f.eq_ignore_ascii_case(name))
        && text[span.end..].starts_with("()"))
    })
}

fn optional_text<'a>(object: &'a BpaObject, key: &str, default: &'a str) -> Option<&'a str> {
    if object.properties.get(key).is_none() {
        Some(default)
    } else {
        object.text(key)
    }
}

#[derive(Default)]
struct Activations {
    pairs: HashSet<crate::model::RelationshipColumns>,
    measure_targets: HashSet<NameKey>,
    incomplete_measures: bool,
    incomplete_items: bool,
}

struct Context<'a> {
    db: &'a TabularDatabase,
    activations: OnceCell<Activations>,
}

impl<'a> Context<'a> {
    fn activations(&self) -> &Activations {
        self.activations.get_or_init(|| {
            let mut active = Activations::default();
            for table in &self.db.tables {
                for measure in &table.measures {
                    if let Some(text) = measure.lint_expression() {
                        dax::refs::visit_activation_calls(text, |pair, target| {
                            active.pairs.insert(pair);
                            active.measure_targets.insert(NameKey::new(target));
                        });
                    } else {
                        active.incomplete_measures = true;
                    }
                }
                if let Some(group) = &table.calculation_group {
                    active.incomplete_items |= group.lint_item_count().is_none();
                    for item in &group.items {
                        if item.expression.trim().is_empty() {
                            active.incomplete_items = true;
                        }
                        active
                            .pairs
                            .extend(dax::refs::activation_calls(&item.expression));
                    }
                }
            }
            active
        })
    }

    fn model_object(&self) -> Option<&'a BpaObject> {
        self.db.bpa_objects.values().find(|obj| obj.kind == "Model")
    }

    fn missing_owners(&self, key: &str) -> usize {
        self.model_object()
            .and_then(|o| o.integer(key))
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or_default()
    }

    fn column(&self, table: &str, name: &str) -> Option<&'a BpaObject> {
        self.db.bpa_object("Column", Some(table), name)
    }

    fn marked_date(&self, table: &Table) -> Option<bool> {
        let obj = self.db.bpa_object("Table", None, &table.name)?;
        let time = optional_text(obj, "dataCategory", "").map(|v| v.eq_ignore_ascii_case("time"));
        let key = any(table.columns.iter().map(|column| {
            let c = self.column(&table.name, &column.name)?;
            let is_key = if c.properties.get("isKey").is_none() {
                Some(false)
            } else {
                c.boolean("isKey")
            };
            and(
                is_key,
                c.text("dataType")
                    .map(|v| v.eq_ignore_ascii_case("datetime")),
            )
        }));
        and(time, key)
    }

    fn model_fact(&self, field: Field) -> Option<Fact<'a>> {
        use ModelField::*;
        if field == Field::Name {
            return self
                .model_object()
                .map(|m| Fact::Text(m.name.as_str()))
                .or_else(|| self.db.name.as_deref().map(Fact::Text));
        }
        let Field::Semantic(field) = field else {
            return None;
        };
        Some(match field {
            CalculatedColumnCount => Fact::Count(
                self.db
                    .tables
                    .iter()
                    .flat_map(|t| &t.columns)
                    .filter(|c| matches!(c.kind, ColumnKind::Calculated { .. }))
                    .count() as u64,
            ),
            MarkedDateTable => {
                Fact::Boolean(any(self.db.tables.iter().map(|t| self.marked_date(t)))?)
            }
            ExcessiveComplexRelationships => {
                let mut known = 0;
                let mut unknown = 0;
                for setting in self
                    .db
                    .relationships
                    .iter()
                    .flat_map(|r| [both(r), many_to_many(r)])
                {
                    match setting {
                        Some(true) => known += 1,
                        None => unknown += 1,
                        _ => {}
                    }
                }
                let limit = self.db.relationships.len().max(1) * 3;
                // Microsoft counts a bidirectional many-to-many relationship twice.
                if known * 10 > limit {
                    Fact::Boolean(true)
                } else if (known + unknown) * 10 <= limit {
                    Fact::Boolean(false)
                } else {
                    return None;
                }
            }
            DirectQueryWithoutAggregations => {
                let model = self.model_object()?;
                let v3 = optional_text(model, "defaultPowerBIDataSourceVersion", "powerBI_V1")
                    .map(|v| v.eq_ignore_ascii_case("powerBI_V3"));
                let dq = any(self
                    .db
                    .tables
                    .iter()
                    .flat_map(|t| t.partitions.iter().map(move |p| (t, p)))
                    .map(|(t, p)| {
                        let part = self.db.bpa_object("Partition", Some(&t.name), &p.name)?;
                        let mode = optional_text(part, "mode", "default")?;
                        let mode = if mode.eq_ignore_ascii_case("default") {
                            optional_text(model, "defaultMode", "import")?
                        } else {
                            mode
                        };
                        Some(mode.eq_ignore_ascii_case("directQuery"))
                    }));
                let aggregated = any(self
                    .db
                    .tables
                    .iter()
                    .flat_map(|t| t.columns.iter().map(move |c| (t, c)))
                    .map(|(t, c)| self.column(&t.name, &c.name)?.boolean("hasAlternateOf")));
                Fact::Boolean(and(and(v3, dq), aggregated.map(|v| !v))?)
            }
            _ => return None,
        })
    }

    fn table_fact(&self, table: &'a Table, field: Field) -> Option<Fact<'a>> {
        use ModelField::*;
        match field {
            Field::Name => return Some(Fact::Text(&table.name)),
            Field::Hidden => return table.lint_hidden().map(Fact::Boolean),
            _ => {}
        }
        let Field::Semantic(field) = field else {
            return None;
        };
        let from = |r: &Relationship| r.from_table.eq_ignore_ascii_case(&table.name);
        let to = |r: &Relationship| r.to_table.eq_ignore_ascii_case(&table.name);
        let related = || self.db.relationships.iter().filter(|r| from(r) || to(r));
        let filters = || {
            self.db
                .roles
                .iter()
                .flat_map(|r| &r.table_permissions)
                .filter(|p| p.table.eq_ignore_ascii_case(&table.name))
                .filter_map(|p| p.filter_expression.as_deref())
        };
        let ordinary = table.calculation_group.is_none();
        Some(match field {
            IsCalculated => Fact::Boolean(ordinary && table.is_calculated()),
            AutoDateTable => Fact::Boolean(
                ordinary
                    && table.is_calculated()
                    && (table.name.starts_with("LocalDateTable_")
                        || table.name.starts_with("DateTableTemplate_")),
            ),
            RelationshipCount => Fact::Count(related().count() as u64),
            SinglePartitionMisnamed => Fact::Boolean(
                ordinary
                    && !table.is_calculated()
                    && matches!(table.partitions.as_slice(), [part] if !part.name.eq_ignore_ascii_case(&table.name)),
            ),
            Snowflake => Fact::Boolean(
                self.db.relationships.iter().any(from) && self.db.relationships.iter().any(to),
            ),
            DateNameMissingMark => {
                let name = table.name.to_ascii_lowercase();
                Fact::Boolean(
                    (name.contains("date") || name.contains("calendar"))
                        && !self.marked_date(table)?,
                )
            }
            ManyToManyWithRls => Fact::Boolean(and(
                Some(ordinary && !table.is_calculated() && filters().any(|e| !e.is_empty())),
                any(related().map(many_to_many)),
            )?),
            ComplexRls => Fact::Boolean(
                filters().any(|e| has_call(e, &["RIGHT", "LEFT", "UPPER", "LOWER", "FIND"])),
            ),
            RlsWithUserelationship => {
                if filters().next().is_none() {
                    Fact::Boolean(false)
                } else {
                    let active = self.activations();
                    let found = active.measure_targets.contains(&NameKey::new(&table.name));
                    if !found && active.incomplete_measures {
                        return None;
                    }
                    Fact::Boolean(found)
                }
            }
            PivotedMonths => {
                // All six month fragments must have at least one numeric column.
                let missing = any(["jan", "feb", "mar", "apr", "may", "jun"]
                    .iter()
                    .map(|month| {
                        any(table
                            .columns
                            .iter()
                            .filter(|c| c.name.to_ascii_lowercase().contains(month))
                            .map(|c| {
                                let ty = self.column(&table.name, &c.name)?.text("dataType")?;
                                Some(
                                    ["int64", "decimal", "double"]
                                        .iter()
                                        .any(|t| t.eq_ignore_ascii_case(ty)),
                                )
                            }))
                        .map(|found| !found)
                    }));
                Fact::Boolean(!missing?)
            }
            LargeSinglePartition => {
                if !ordinary || table.is_calculated() || table.partitions.len() != 1 {
                    Fact::Boolean(false)
                } else {
                    let rows = self
                        .db
                        .bpa_object("Table", None, &table.name)
                        .and_then(|o| o.annotation("Vertipaq_RowCount"))
                        .map(str::trim)
                        .map(str::parse::<u64>);
                    let rows = match rows {
                        Some(r) => r.ok()?,
                        None => table.storage?.rows?,
                    };
                    Fact::Boolean(rows > 25_000_000)
                }
            }
            _ => return None,
        })
    }

    fn relationship_fact(&self, rel: &'a Relationship, field: Field) -> Option<Fact<'a>> {
        use ModelField::*;
        if field == Field::Name {
            return rel.name.as_deref().map(Fact::Text);
        }
        let Field::Semantic(field) = field else {
            return None;
        };
        Some(match field {
            CrossFilter => Fact::Text(
                (rel.filtering.cross_filter != crate::model::CrossFilter::Unknown)
                    .then(|| rel.filtering.cross_filter.label())?,
            ),
            FromCardinality => Fact::Text(cardinality(rel.filtering.from)?),
            ToCardinality => Fact::Text(cardinality(rel.filtering.to)?),
            BidirectionalManyToMany => Fact::Boolean(and(both(rel), many_to_many(rel))?),
            ComplexRelationship => Fact::Boolean(any([both(rel), many_to_many(rel)])?),
            InactiveNeverActivated => {
                if rel.is_active {
                    Fact::Boolean(false)
                } else {
                    let active = self.activations();
                    let found = active
                        .pairs
                        .contains(&crate::model::RelationshipColumns::declared(rel));
                    if !found && (active.incomplete_items || active.incomplete_measures) {
                        return None;
                    }
                    Fact::Boolean(!found)
                }
            }
            MismatchedTypes => {
                let a = self
                    .column(&rel.from_table, &rel.from_column)?
                    .text("dataType")?;
                let b = self
                    .column(&rel.to_table, &rel.to_column)?
                    .text("dataType")?;
                Fact::Boolean(!a.eq_ignore_ascii_case(b))
            }
            InvalidRows => Fact::Count(
                self.db
                    .bpa_object("Relationship", None, rel.name.as_deref()?)?
                    .annotation("Vertipaq_RIViolationInvalidRows")?
                    .trim()
                    .parse()
                    .ok()?,
            ),
            _ => return None,
        })
    }

    fn partition_fact(
        &self,
        table: &'a Table,
        part: &'a Partition,
        field: Field,
    ) -> Option<Fact<'a>> {
        if field == Field::Name {
            return Some(Fact::Text(&part.name));
        }
        let Field::Semantic(field) = field else {
            return None;
        };
        Some(Fact::Boolean(match field {
            ModelField::HeavyMTransformations => match &part.source {
                PartitionSource::M { expression } if !expression.is_empty() => [
                    "Table.Combine(",
                    "Table.Join(",
                    "Table.NestedJoin(",
                    "Table.AddColumn(",
                    "Table.Group(",
                    "Table.Sort(",
                    "Table.Pivot(",
                    "Table.Unpivot(",
                    "Table.UnpivotOtherColumns(",
                    "Table.Distinct(",
                    "[Query=\"SELECT",
                    "Value.NativeQuery",
                    "OleDb.Query",
                    "Odbc.Query",
                ]
                .iter()
                .any(|s| expression.contains(s)),
                PartitionSource::M { .. } | PartitionSource::Other { kind: None } => return None,
                _ => false,
            },
            ModelField::QueryOnStructuredSource => {
                if matches!(part.source, PartitionSource::Query { .. }) {
                    let name = self
                        .db
                        .bpa_object("Partition", Some(&table.name), &part.name)?
                        .text("dataSource")?;
                    self.db
                        .bpa_object("DataSource", None, name)?
                        .text("type")?
                        .eq_ignore_ascii_case("structured")
                } else {
                    false
                }
            }
            _ => return None,
        }))
    }

    fn unused_source(&self, source: &str) -> Option<bool> {
        let referenced = any(self
            .db
            .tables
            .iter()
            .flat_map(|t| t.partitions.iter().map(move |p| (t, p)))
            .map(|(t, p)| {
                let obj = self.db.bpa_object("Partition", Some(&t.name), &p.name)?;
                if obj
                    .text("dataSource")
                    .is_some_and(|s| s.eq_ignore_ascii_case(source))
                {
                    return Some(true);
                }
                match &p.source {
                    PartitionSource::M { expression }
                    | PartitionSource::Calculated { expression }
                        if !expression.is_empty() =>
                    {
                        Some(expression.contains(source))
                    }
                    PartitionSource::Query { query } if !query.is_empty() => {
                        Some(query.contains(source))
                    }
                    PartitionSource::Entity { .. } | PartitionSource::Other { kind: Some(_) } => {
                        Some(false)
                    }
                    _ => None,
                }
            }));
        referenced.map(|used| !used)
    }
}

pub(super) fn evaluate(rule: &Rule, db: &TabularDatabase) -> Evaluation {
    let cx = Context {
        db,
        activations: OnceCell::new(),
    };
    let mut result = Evaluation::new(CoverageStatus::Evaluated);
    let mut record = |matched, owner, kind, parent: Option<&str>, name: &str| {
        result.record(matched, || {
            semantic_hit(
                owner,
                rule,
                &db.bpa_ignored_rules,
                db.bpa_ignores(kind, parent, name),
            )
        });
    };
    match rule.scope {
        Scope::Model => {
            let model = cx.model_object();
            let name = model.map_or("Model", |o| o.name.as_str());
            record(
                rule.when.evaluate(&|f| cx.model_fact(f)),
                model.map_or_else(|| Owner::Semantic("Model".into()), BpaObject::owner),
                "Model",
                None,
                name,
            );
        }
        Scope::Table | Scope::Partition => {
            for table in &db.tables {
                if rule.scope == Scope::Table {
                    // In TOM calculation-group tables have their own distinct BPA scope.
                    if table.calculation_group.is_some()
                        && rule.source() == Some(super::rules::MICROSOFT_BPA)
                    {
                        continue;
                    }
                    let matched = rule.when.evaluate(&|f| cx.table_fact(table, f));
                    let owner = Owner::Model(ObjectId::Table {
                        table: NameKey::new(&table.name),
                    });
                    result.record(matched, || {
                        semantic_hit(owner, rule, &db.bpa_ignored_rules, &table.bpa_ignored_rules)
                    });
                } else {
                    for part in &table.partitions {
                        let matched = rule.when.evaluate(&|f| cx.partition_fact(table, part, f));
                        let owner = Owner::Model(ObjectId::Partition {
                            table: NameKey::new(&table.name),
                            partition: NameKey::new(&part.name),
                        });
                        result.record(matched, || {
                            semantic_hit(
                                owner,
                                rule,
                                &db.bpa_ignored_rules,
                                db.bpa_ignores("Partition", Some(&table.name), &part.name),
                            )
                        });
                    }
                }
            }
        }
        Scope::Relationship => {
            for rel in &db.relationships {
                let valid_owner = [
                    &rel.from_table,
                    &rel.from_column,
                    &rel.to_table,
                    &rel.to_column,
                ]
                .iter()
                .all(|s| !s.is_empty());
                let matched = valid_owner
                    .then(|| rule.when.evaluate(&|f| cx.relationship_fact(rel, f)))
                    .flatten();
                let owner = Owner::Model(ObjectId::Relationship {
                    from_table: NameKey::new(&rel.from_table),
                    from_column: NameKey::new(&rel.from_column),
                    to_table: NameKey::new(&rel.to_table),
                    to_column: NameKey::new(&rel.to_column),
                });
                record(
                    matched,
                    owner,
                    "Relationship",
                    None,
                    rel.name.as_deref().unwrap_or_default(),
                );
            }
        }
        Scope::TablePermission => {
            for role in &db.roles {
                for perm in &role.table_permissions {
                    let obj = db.bpa_object("TablePermission", Some(&role.name), &perm.table);
                    let matched = rule.when.evaluate(&|f| match f {
                        Field::Name => Some(Fact::Text(&perm.table)),
                        Field::Semantic(ModelField::DynamicRls) => Some(Fact::Boolean(
                            perm.filter_expression.as_deref().is_some_and(dynamic_rls),
                        )),
                        _ => None,
                    });
                    let owner = obj.map_or_else(
                        || {
                            Owner::Semantic(format!(
                                "TablePermission {} {}",
                                NameKey::new(&role.name).quoted(),
                                NameKey::new(&perm.table).quoted()
                            ))
                        },
                        BpaObject::owner,
                    );
                    record(
                        matched,
                        owner,
                        "TablePermission",
                        Some(&role.name),
                        &perm.table,
                    );
                }
            }
        }
        Scope::Role | Scope::Perspective | Scope::DataSource => {
            let kind = match rule.scope {
                Scope::Role => "ModelRole",
                Scope::Perspective => "Perspective",
                _ => "DataSource",
            };
            for obj in db.bpa_objects.values().filter(|o| o.kind == kind) {
                let matched = rule.when.evaluate(&|f| match f {
                    Field::Name => Some(Fact::Text(&obj.name)),
                    Field::Semantic(ModelField::MemberCount) => {
                        Some(Fact::Count(obj.integer("memberCount")?.try_into().ok()?))
                    }
                    Field::Semantic(ModelField::PerspectiveTableCount) => {
                        Some(Fact::Count(obj.integer("tableCount")?.try_into().ok()?))
                    }
                    Field::Semantic(ModelField::UnusedSource) => {
                        Some(Fact::Boolean(cx.unused_source(&obj.name)?))
                    }
                    _ => None,
                });
                let owner = if rule.scope == Scope::Role {
                    Owner::Model(ObjectId::Role {
                        role: NameKey::new(&obj.name),
                    })
                } else {
                    obj.owner()
                };
                record(matched, owner, kind, None, &obj.name);
            }
        }
        _ => result.status = CoverageStatus::Inapplicable,
    }
    let collection = match rule.scope {
        Scope::Role => Some("unknownRoles"),
        Scope::Perspective => Some("unknownPerspectives"),
        Scope::DataSource => Some("unknownDataSources"),
        Scope::TablePermission => Some("unknownTablePermissions"),
        _ => None,
    };
    if let Some(unknown) = collection
        .map(|key| cx.missing_owners(key))
        .filter(|n| *n > 0)
    {
        result.status = CoverageStatus::Incomplete;
        result.unknown += unknown;
    }
    result
}

#[cfg(test)]
mod tests;
