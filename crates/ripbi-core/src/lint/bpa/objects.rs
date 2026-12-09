//! Evaluate compiled predicates against the same normalized TOM owners used by BPA.
use super::expression::Expr;
use crate::lint::{CoverageStatus, Evaluation, Owner, Rule, object_rules::tom_kind, semantic_hit};
use crate::model::BpaObject;
use crate::{
    DaxExpressionKind, DependencyGraph, ModelIndex, ObjectId, Provenance, TabularDatabase,
};
use std::cell::{Cell, OnceCell};
use std::collections::{BTreeMap, BTreeSet};

#[derive(PartialEq)]
enum Value<'a> {
    Bool(bool),
    Text(&'a str),
    Count(i64),
}
impl Value<'_> {
    fn boolean(self) -> Option<bool> {
        if let Self::Bool(b) = self {
            Some(b)
        } else {
            None
        }
    }
}

struct Context<'a> {
    db: &'a TabularDatabase,
    graph: OnceCell<DependencyGraph>,
    unreadable_dax: OnceCell<bool>,
    steps_left: Cell<usize>,
    exhausted: Cell<bool>,
    expressions: OnceCell<BTreeMap<Owner, &'a str>>,
    members: BTreeMap<(&'a str, Option<&'a str>), Vec<&'a BpaObject>>,
}

impl<'a> Context<'a> {
    fn eval<'s>(&'s self, expr: &'s Expr, obj: &'s BpaObject) -> Option<Value<'s>> {
        let Some(left) = self.steps_left.get().checked_sub(1) else {
            self.exhausted.set(true);
            return None;
        };
        self.steps_left.set(left);
        let child = |e| self.eval(e, obj);
        Some(match expr {
            Expr::Text(s) => Value::Text(s),
            Expr::Bool(b) => Value::Bool(*b),
            Expr::Count(n) => Value::Count(*n),
            Expr::Property(p) => return self.property(obj, p),
            Expr::Not(x) => Value::Bool(!child(x)?.boolean()?),
            Expr::Logic(and, l, r) => {
                let left = child(l).and_then(Value::boolean);
                if left == Some(!and) {
                    return Some(Value::Bool(!and));
                }
                let right = child(r).and_then(Value::boolean);
                Value::Bool(if right == Some(!and) {
                    !and
                } else {
                    left?;
                    right?
                })
            }
            Expr::Compare(op, l, r) => {
                let a = child(l)?;
                let b = child(r)?;
                Value::Bool(match op.as_str() {
                    "=" | "==" => a == b,
                    "<>" | "!=" => a != b,
                    _ => {
                        let (Value::Count(a), Value::Count(b)) = (a, b) else {
                            return None;
                        };
                        match op.as_str() {
                            ">" => a > b,
                            "<" => a < b,
                            ">=" => a >= b,
                            "<=" => a <= b,
                            _ => return None,
                        }
                    }
                })
            }
            Expr::StringTest(method, v, arg) => {
                let Value::Text(s) = child(v)? else {
                    return None;
                };
                Value::Bool(match method.as_str() {
                    "startswith" => s.starts_with(arg),
                    "endswith" => s.ends_with(arg),
                    "contains" => s.contains(arg),
                    _ => return None,
                })
            }
            Expr::Blank(trim, v) => {
                let Value::Text(s) = child(v)? else {
                    return None;
                };
                Value::Bool(if *trim {
                    s.trim().is_empty()
                } else {
                    s.is_empty()
                })
            }
            Expr::Regex(v, re) => {
                let Value::Text(s) = child(v)? else {
                    return None;
                };
                Value::Bool(re.is_match(s))
            }
            Expr::Aggregate {
                collection,
                any,
                predicate,
            } => {
                let count = if matches!(collection.as_str(), "dependson" | "referencedby") {
                    let Owner::Model(id) = obj.owner() else {
                        return None;
                    };
                    if *self.unreadable_dax.get_or_init(|| {
                        crate::lint::expression_rules::has_unreadable_expression(self.db)
                    }) {
                        return None;
                    }
                    let graph = self
                        .graph
                        .get_or_init(|| DependencyGraph::build(self.db, &[]));
                    if graph.unknown_row_sources().iter().any(|source| {
                        if collection == "dependson" {
                            source.owner == id
                        } else {
                            source.candidates.contains(&id)
                        }
                    }) {
                        return None;
                    }
                    let edges = if collection == "dependson" {
                        graph.producers_of(&id)
                    } else {
                        graph.consumers_of(&id)
                    };
                    edges
                        .into_iter()
                        .filter(|(_, p)| matches!(p, Provenance::Dax { .. }))
                        .map(|(id, _)| id)
                        .collect::<BTreeSet<_>>()
                        .len()
                } else {
                    let (kind, parent) = match collection.as_str() {
                        "columns" => ("Column", Some(obj.name.as_str())),
                        "measures" => ("Measure", Some(obj.name.as_str())),
                        "partitions" => ("Partition", Some(obj.name.as_str())),
                        "tables" | "model.tables" => ("Table", None),
                        "model.allmeasures" => ("Measure", None),
                        "model.allcolumns" => ("Column", None),
                        _ => return None,
                    };
                    let members = self
                        .members
                        .get(&(kind, parent))
                        .map(Vec::as_slice)
                        .unwrap_or_default();
                    let Some(predicate) = predicate else {
                        return Some(if *any {
                            Value::Bool(!members.is_empty())
                        } else {
                            Value::Count(i64::try_from(members.len()).ok()?)
                        });
                    };
                    let mut count = 0;
                    let mut unknown = false;
                    for member in members {
                        if self.exhausted.get() {
                            return None;
                        }
                        let found = self.eval(predicate, member).and_then(Value::boolean);
                        match found {
                            Some(true) if *any => return Some(Value::Bool(true)),
                            Some(true) => count += 1,
                            None => unknown = true,
                            Some(false) => {}
                        }
                    }
                    if unknown {
                        return None;
                    }
                    count
                };
                if *any {
                    Value::Bool(count > 0)
                } else {
                    Value::Count(i64::try_from(count).ok()?)
                }
            }
        })
    }

    fn property<'s>(&'s self, obj: &'s BpaObject, p: &str) -> Option<Value<'s>> {
        let (obj, p) = if let Some(p) = p.strip_prefix("table.") {
            (
                self.db.bpa_object("Table", None, obj.parent.as_deref()?)?,
                p,
            )
        } else {
            (obj, p)
        };
        match p {
            "name" => Some(Value::Text(&obj.name)),
            "ishidden" => Some(Value::Bool(match obj.properties.get("isHidden") {
                None => false,
                Some(v) => v.as_bool()?,
            })),
            "datatype" => Some(Value::Text(super::expression::data_type(
                obj.text("dataType")?,
            )?)),
            "description" | "sourcecolumn" | "formatstring" | "datacategory" => {
                let key = match p {
                    "sourcecolumn" => "sourceColumn",
                    "formatstring" => "formatString",
                    "datacategory" => "dataCategory",
                    _ => "description",
                };
                Some(Value::Text(match obj.properties.get(key) {
                    None => "",
                    Some(v) => v.as_str()?,
                }))
            }
            "expression" => {
                if obj
                    .properties
                    .get("expression")
                    .is_some_and(|v| !v.is_string())
                {
                    return None;
                }
                let expressions = self.expressions.get_or_init(|| {
                    self.db
                        .dax_expressions()
                        .into_iter()
                        .filter_map(|e| {
                            use DaxExpressionKind as K;
                            let id = match e.kind {
                                K::Measure | K::CalculatedColumn | K::CalculationItem => {
                                    e.owner.to_object_id()
                                }
                                K::CalculatedTable => ObjectId::Table {
                                    table: e.home_table?.into(),
                                },
                                _ => return None,
                            };
                            Some((Owner::Model(id), e.text))
                        })
                        .collect()
                });
                Some(Value::Text(
                    expressions.get(&obj.owner()).copied().unwrap_or(""),
                ))
            }
            _ => None,
        }
    }
}

pub(super) fn evaluate(
    rule: &Rule,
    db: &TabularDatabase,
    kinds: &BTreeSet<&str>,
    expr: &Expr,
) -> Evaluation {
    let mut result = Evaluation::new(CoverageStatus::Evaluated);
    if db.bpa_objects.is_empty() {
        result.status = CoverageStatus::Incomplete;
        result.unknown = 1;
        return result;
    }
    let mut members: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for obj in db.bpa_objects.values() {
        members
            .entry((obj.kind.as_str(), None))
            .or_default()
            .push(obj);
        if let Some(parent) = obj.parent.as_deref() {
            members
                .entry((obj.kind.as_str(), Some(parent)))
                .or_default()
                .push(obj);
        }
    }
    let cx = Context {
        db,
        graph: OnceCell::new(),
        unreadable_dax: OnceCell::new(),
        // Nested collection filters can otherwise multiply the work for every owner.
        steps_left: Cell::new(db.bpa_objects.len().saturating_mul(512).max(100_000)),
        exhausted: Cell::new(false),
        expressions: OnceCell::new(),
        members,
    };
    let index = ModelIndex::build(db);
    for obj in db
        .bpa_objects
        .values()
        .filter(|o| o.kind != "CalculationGroup")
    {
        let kind = if obj.kind == "DataSource" {
            if obj
                .text("type")
                .is_some_and(|t| t.eq_ignore_ascii_case("provider"))
            {
                "ProviderDataSource"
            } else if obj
                .text("type")
                .is_some_and(|t| t.eq_ignore_ascii_case("structured"))
            {
                "StructuredDataSource"
            } else {
                "DataSource"
            }
        } else {
            tom_kind(obj, db, &index)
        };
        if kinds.contains(kind) {
            result.record(cx.eval(expr, obj).and_then(Value::boolean), || {
                semantic_hit(obj.owner(), rule, &db.bpa_ignored_rules, &obj.ignores)
            });
        }
    }
    if cx.exhausted.get() {
        result.reason =
            Some("Dynamic LINQ evaluation exceeded the work limit for this model.".into());
    }
    result
}
