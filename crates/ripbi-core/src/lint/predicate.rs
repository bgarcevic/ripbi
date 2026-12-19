use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Scope;
use crate::dax::{self, RawRef};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Field {
    Name,
    Hidden,
    Expression,
    ItemCount,
    NoInternalReferences,
    HiddenWithoutInternalReferences,
    DesktopPageCount,
    Height,
    VisibleVisualCount,
    TopNVisualCount,
    AdvancedFilterVisualCount,
    ProjectionCount,
    VisualType,
    Used,
    HasAltText,
    ShowAllCategories,
    HasHexColour,
    HasImplicitAggregation,
    OffCanvas,
    PartiallyClipped,
    DisplayName,
    Role,
    #[serde(untagged)]
    Semantic(super::model_rules::ModelField),
    #[serde(untagged)]
    Object(super::object_rules::ObjectField),
    #[serde(untagged)]
    Column(super::column_rules::ColumnField),
    #[serde(untagged)]
    DaxCheck(super::expression_rules::Check),
}

impl Field {
    fn available_in(self, scope: Scope) -> bool {
        match self {
            Self::DaxCheck(check) => {
                scope == Scope::DaxObject
                    || (scope == Scope::Measure
                        && check == super::expression_rules::Check::DuplicateMeasure)
            }
            Self::Column(_) => scope == Scope::Column,
            Self::Object(_) => scope == Scope::Object,
            Self::Semantic(field) => field.available_in(scope),
            Self::Name => true,
            Self::NoInternalReferences | Self::HiddenWithoutInternalReferences => {
                scope == Scope::GraphObject
            }
            Self::Hidden => matches!(
                scope,
                Scope::Column
                    | Scope::Measure
                    | Scope::CalculationGroup
                    | Scope::Table
                    | Scope::Page
                    | Scope::Visual
            ),
            Self::Expression => matches!(scope, Scope::Measure | Scope::DaxObject),
            Self::ItemCount => scope == Scope::CalculationGroup,
            Self::DesktopPageCount => scope == Scope::Report,
            Self::DisplayName
            | Self::Role
            | Self::Height
            | Self::VisibleVisualCount
            | Self::TopNVisualCount
            | Self::AdvancedFilterVisualCount => scope == Scope::Page,
            Self::VisualType
            | Self::ProjectionCount
            | Self::HasAltText
            | Self::ShowAllCategories
            | Self::OffCanvas
            | Self::PartiallyClipped
            | Self::HasImplicitAggregation
            | Self::HasHexColour => scope == Scope::Visual,
            Self::Used => scope == Scope::CustomVisual,
        }
    }

    fn scalar_type(self) -> ScalarType {
        match self {
            Self::DaxCheck(_) | Self::Column(_) => ScalarType::Boolean,
            Self::Object(_)
            | Self::NoInternalReferences
            | Self::HiddenWithoutInternalReferences => ScalarType::Boolean,
            Self::Semantic(field) => field.scalar_type(),
            Self::Hidden
            | Self::Used
            | Self::HasAltText
            | Self::ShowAllCategories
            | Self::OffCanvas
            | Self::PartiallyClipped
            | Self::HasImplicitAggregation
            | Self::HasHexColour => ScalarType::Boolean,
            Self::ItemCount
            | Self::DesktopPageCount
            | Self::Height
            | Self::VisibleVisualCount
            | Self::TopNVisualCount
            | Self::AdvancedFilterVisualCount
            | Self::ProjectionCount => ScalarType::Count,
            Self::Name | Self::Expression | Self::DisplayName | Self::Role | Self::VisualType => {
                ScalarType::Text
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ScalarType {
    Text,
    Count,
    Boolean,
}

impl fmt::Display for ScalarType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Text => "a string",
            Self::Count => "a nonnegative integer",
            Self::Boolean => "a boolean",
        })
    }
}

/// A predicate compiled against the fields and operators available in its scope.
#[derive(Debug, Clone, Serialize)]
#[serde(transparent)]
pub struct Predicate(Node);

#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
enum Node {
    #[serde(skip)]
    Imported,
    All {
        all: Vec<Predicate>,
    },
    Any {
        any: Vec<Predicate>,
    },
    Not {
        not: Box<Predicate>,
    },
    Test {
        field: Field,
        #[serde(flatten)]
        operator: Operator,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
enum Operator {
    Eq(Literal),
    Gt(u64),
    Gte(u64),
    Lt(u64),
    Lte(u64),
    StartsWith(String),
    Calls(String),
}

#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
enum Literal {
    Text(String),
    Count(u64),
    Boolean(bool),
}

pub(super) enum Fact<'a> {
    Text(&'a str),
    Count(u64),
    Boolean(bool),
}

impl Operator {
    fn test(&self, fact: Fact<'_>) -> Option<bool> {
        Some(match (self, fact) {
            (Self::Eq(Literal::Text(value)), Fact::Text(text)) => value == text,
            (Self::Eq(Literal::Count(value)), Fact::Count(count)) => *value == count,
            (Self::Eq(Literal::Boolean(value)), Fact::Boolean(boolean)) => *value == boolean,
            (Self::Gt(value), Fact::Count(count)) => count > *value,
            (Self::Gte(value), Fact::Count(count)) => count >= *value,
            (Self::Lt(value), Fact::Count(count)) => count < *value,
            (Self::Lte(value), Fact::Count(count)) => count <= *value,
            (Self::StartsWith(prefix), Fact::Text(text)) => text.starts_with(prefix),
            (Self::Calls(function), Fact::Text(dax)) => dax::references(dax).iter().any(|reference| {
                matches!(reference, RawRef::Function { name, .. } if name.eq_ignore_ascii_case(function))
            }),
            _ => return None,
        })
    }
}

impl Predicate {
    pub(super) fn compile(value: &Value, scope: Scope, depth: usize) -> Result<Self, String> {
        if depth > 64 {
            return Err("predicate nesting exceeds 64 levels".into());
        }
        let map = value
            .as_object()
            .ok_or("expected an object describing a predicate")?;
        if let Some(value) = map.get("field") {
            let name = value.as_str().ok_or("field must be a string")?;
            let field: Field = serde_json::from_value(value.clone())
                .map_err(|_| format!("unknown field '{name}' for {scope}"))?;
            if !field.available_in(scope) {
                return Err(format!("field '{name}' is unavailable on {scope}"));
            }
            if map.len() != 2 {
                return Err(format!(
                    "field '{name}' needs exactly one comparison operator"
                ));
            }
            let (op, operand) = map
                .iter()
                .find(|(k, _)| k.as_str() != "field")
                .ok_or("missing operator")?;
            let operator = compile_operator(field, name, op, operand)?;
            return Ok(Self(Node::Test { field, operator }));
        }
        if map.len() != 1 {
            return Err("expected exactly one of all, any, not, or a field comparison".into());
        }
        let (op, part) = map.iter().next().ok_or("empty predicate")?;
        if op == "not" {
            return Ok(Self(Node::Not {
                not: Box::new(Self::compile(part, scope, depth + 1)?),
            }));
        }
        if op != "any" && op != "all" {
            return Err(format!("unknown predicate operator '{op}'"));
        }
        let parts = part
            .as_array()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| format!("'{op}' requires a nonempty array of predicates"))?;
        let predicates = parts
            .iter()
            .map(|p| Self::compile(p, scope, depth + 1))
            .collect::<Result<_, _>>()?;
        Ok(Self(if op == "all" {
            Node::All { all: predicates }
        } else {
            Node::Any { any: predicates }
        }))
    }

    pub(super) fn imported() -> Self {
        Self(Node::Imported)
    }

    pub(super) fn measure_calls(function: &str) -> Self {
        Self(Node::Test {
            field: Field::Expression,
            operator: Operator::Calls(function.into()),
        })
    }

    pub(super) fn model_bool(field: super::model_rules::ModelField, value: bool) -> Self {
        Self(Node::Test {
            field: Field::Semantic(field),
            operator: Operator::Eq(Literal::Boolean(value)),
        })
    }

    pub(super) fn model_count(
        field: super::model_rules::ModelField,
        greater: bool,
        value: u64,
    ) -> Self {
        let operator = if greater {
            Operator::Gt(value)
        } else {
            Operator::Eq(Literal::Count(value))
        };
        Self(Node::Test {
            field: Field::Semantic(field),
            operator,
        })
    }

    pub(super) fn empty_group() -> Self {
        Self(Node::Test {
            field: Field::ItemCount,
            operator: Operator::Eq(Literal::Count(0)),
        })
    }

    pub(super) fn visible_special_page() -> Self {
        let hidden = Self(Node::Test {
            field: Field::Hidden,
            operator: Operator::Eq(Literal::Boolean(false)),
        });
        let roles = ["tooltip", "drillthrough"]
            .into_iter()
            .map(|role| {
                Self(Node::Test {
                    field: Field::Role,
                    operator: Operator::Eq(Literal::Text(role.into())),
                })
            })
            .collect();
        Self(Node::All {
            all: vec![hidden, Self(Node::Any { any: roles })],
        })
    }

    pub(super) fn max_pages(&self) -> Option<u64> {
        match &self.0 {
            Node::Test {
                field: Field::DesktopPageCount,
                operator: Operator::Gt(value),
            } => Some(*value),
            _ => None,
        }
    }

    pub(super) fn greater(field: Field, limit: u64) -> Self {
        Self(Node::Test {
            field,
            operator: Operator::Gt(limit),
        })
    }

    pub(super) fn boolean(field: Field, value: bool) -> Self {
        Self(Node::Test {
            field,
            operator: Operator::Eq(Literal::Boolean(value)),
        })
    }

    pub(super) fn excluding_type(self, visual_type: &str) -> Self {
        let type_match = Self(Node::Test {
            field: Field::VisualType,
            operator: Operator::Eq(Literal::Text(visual_type.into())),
        });
        Self(Node::All {
            all: vec![
                Self(Node::Not {
                    not: Box::new(type_match),
                }),
                self,
            ],
        })
    }

    pub(super) fn on_visible_page(self) -> Self {
        Self(Node::All {
            all: vec![Self::boolean(Field::Hidden, false), self],
        })
    }

    pub(super) fn visual_budget(max: u64) -> Self {
        Self(Node::Test {
            field: Field::VisibleVisualCount,
            operator: Operator::Gt(max),
        })
    }

    pub(super) fn max_visuals(&self) -> Option<u64> {
        match &self.0 {
            Node::Test {
                field: Field::VisibleVisualCount,
                operator: Operator::Gt(value),
            } => Some(*value),
            _ => None,
        }
    }

    pub(super) fn page_budget(max: u64) -> Self {
        Self(Node::Test {
            field: Field::DesktopPageCount,
            operator: Operator::Gt(max),
        })
    }

    pub(super) fn uses_field(&self, field: Field) -> bool {
        match &self.0 {
            Node::Imported => false,
            Node::Test {
                field: candidate, ..
            } => field == *candidate,
            Node::Not { not } => not.uses_field(field),
            Node::All { all: parts } | Node::Any { any: parts } => {
                parts.iter().any(|part| part.uses_field(field))
            }
        }
    }

    pub(super) fn evaluate<'a>(&self, fact: &impl Fn(Field) -> Option<Fact<'a>>) -> Option<bool> {
        let (parts, decisive) = match &self.0 {
            Node::Imported => return None,
            Node::Test { field, operator } => return operator.test(fact(*field)?),
            Node::Not { not } => return not.evaluate(fact).map(|value| !value),
            Node::All { all } => (all, false),
            Node::Any { any } => (any, true),
        };
        let mut result = Some(!decisive);
        for part in parts {
            match part.evaluate(fact) {
                Some(value) if value == decisive => return Some(value),
                None => result = None,
                Some(_) => {}
            }
        }
        result
    }
}

fn compile_operator(
    field: Field,
    name: &str,
    op: &str,
    operand: &Value,
) -> Result<Operator, String> {
    let kind = field.scalar_type();
    let wrong_type = || format!("'{op}' on '{name}' needs {kind}");
    if op == "eq" {
        return Ok(Operator::Eq(match kind {
            ScalarType::Text => Literal::Text(operand.as_str().ok_or_else(wrong_type)?.to_owned()),
            ScalarType::Count => Literal::Count(operand.as_u64().ok_or_else(wrong_type)?),
            ScalarType::Boolean => Literal::Boolean(operand.as_bool().ok_or_else(wrong_type)?),
        }));
    }
    match (op, kind) {
        ("gt" | "gte" | "lt" | "lte", ScalarType::Count) => {
            let value = operand.as_u64().ok_or_else(wrong_type)?;
            Ok(match op {
                "gt" => Operator::Gt(value),
                "gte" => Operator::Gte(value),
                "lt" => Operator::Lt(value),
                _ => Operator::Lte(value),
            })
        }
        ("starts_with", ScalarType::Text) => Ok(Operator::StartsWith(
            operand.as_str().ok_or_else(wrong_type)?.to_owned(),
        )),
        ("calls", _) if field == Field::Expression => {
            let name = operand
                .as_str()
                .filter(|text| !text.trim().is_empty())
                .ok_or("calls requires a nonempty DAX function name")?;
            Ok(Operator::Calls(name.to_owned()))
        }
        _ => Err(format!("unsupported operator '{op}' for '{name}'")),
    }
}
