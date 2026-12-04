//! A typed, bounded subset of Tabular Editor's Dynamic LINQ grammar.
use regex::Regex;
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ScalarKind {
    Bool,
    Text,
    Count,
    ColumnType,
}

#[derive(Clone, Debug)]
pub(super) enum Expr {
    Bool(bool),
    Text(String),
    Count(i64),
    Property(String),
    Not(Box<Self>),
    Logic(bool, Box<Self>, Box<Self>),
    Compare(String, Box<Self>, Box<Self>),
    StringTest(String, Box<Self>, String),
    Blank(bool, Box<Self>),
    Regex(Box<Self>, Regex),
    Aggregate {
        collection: String,
        any: bool,
        predicate: Option<Box<Self>>,
    },
}

type Typed = (Expr, ScalarKind);
type Kinds<'a> = BTreeSet<&'a str>;
const TABLES: &[&str] = &["Table", "CalculatedTable", "CalculationGroup"];
const COLUMNS: &[&str] = &["DataColumn", "CalculatedColumn", "CalculatedTableColumn"];
pub(super) const SCOPES: &[&str] = &[
    "Model",
    "Measure",
    "Table",
    "CalculatedTable",
    "CalculationGroup",
    "DataColumn",
    "CalculatedColumn",
    "CalculatedTableColumn",
    "Hierarchy",
    "Level",
    "CalculationItem",
    "Partition",
    "ModelRole",
    "Perspective",
    "NamedExpression",
    "KPI",
    "TablePermission",
    "Relationship",
    "ProviderDataSource",
    "StructuredDataSource",
];

pub(super) fn compile(source: &str, kinds: &Kinds<'_>) -> Result<Expr, String> {
    if let Some(kind) = kinds.iter().find(|k| !SCOPES.contains(k)) {
        return Err(format!("unsupported TOM scope '{kind}'"));
    }
    let tokens = tokenize(source)?;
    let mut parser = Parser {
        tokens: &tokens,
        pos: 0,
    };
    let (expr, ty) = parser.parse(kinds, 0, 0)?;
    if let Some(extra) = parser.peek() {
        return Err(format!("unexpected token '{extra}'"));
    }
    require(ty, ScalarKind::Bool)?;
    Ok(expr)
}

pub(super) fn data_type(name: &str) -> Option<&'static str> {
    [
        "Automatic",
        "String",
        "Int64",
        "Double",
        "DateTime",
        "Decimal",
        "Boolean",
        "Binary",
        "Unknown",
        "Variant",
    ]
    .into_iter()
    .find(|ty| ty.eq_ignore_ascii_case(name))
}

fn tokenize(mut text: &str) -> Result<Vec<&str>, String> {
    let mut tokens = Vec::new();
    while !text.trim_start().is_empty() {
        text = text.trim_start();
        if tokens.len() >= 512 {
            return Err("expression exceeds 512 tokens".into());
        }
        let bytes = text.as_bytes();
        let size = if bytes[0] == b'"' {
            let mut end = 1;
            loop {
                end += text[end..].find('"').ok_or("unterminated string literal")? + 1;
                if bytes.get(end) != Some(&b'"') {
                    break;
                }
                end += 1;
            }
            end
        } else if bytes[0].is_ascii_alphanumeric() || bytes[0] == b'_' {
            bytes
                .iter()
                .take_while(|b| b.is_ascii_alphanumeric() || **b == b'_')
                .count()
        } else if ["&&", "||", "!=", "==", "<>", "<=", ">="]
            .iter()
            .any(|op| text.starts_with(op))
        {
            2
        } else if b"().,!=<>".contains(&bytes[0]) {
            1
        } else {
            return Err(format!(
                "unsupported token '{}'",
                text.chars().next().unwrap_or_default()
            ));
        };
        let (token, rest) = text.split_at(size);
        tokens.push(token);
        text = rest;
    }
    Ok(tokens)
}

struct Parser<'a> {
    tokens: &'a [&'a str],
    pos: usize,
}
impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&'a str> {
        self.tokens.get(self.pos).copied()
    }
    fn take(&mut self) -> Result<&'a str, String> {
        let t = self.peek().ok_or("unexpected end of expression")?;
        self.pos += 1;
        Ok(t)
    }
    fn eat(&mut self, t: &str) -> bool {
        if self.peek().is_some_and(|s| s.eq_ignore_ascii_case(t)) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn expect(&mut self, t: &str) -> Result<(), String> {
        if self.eat(t) {
            Ok(())
        } else {
            Err(format!(
                "expected '{t}', found '{}'",
                self.peek().unwrap_or("end of expression")
            ))
        }
    }
    fn parse(&mut self, kinds: &Kinds<'_>, min: u8, depth: usize) -> Result<Typed, String> {
        if depth > 40 {
            return Err("expression nesting exceeds 40 levels".into());
        }
        let mut left = if self.eat("!") || self.eat("not") {
            let (expr, t) = self.parse(kinds, 4, depth + 1)?;
            require(t, ScalarKind::Bool)?;
            (Expr::Not(Box::new(expr)), ScalarKind::Bool)
        } else if self.eat("(") {
            let value = self.parse(kinds, 0, depth + 1)?;
            self.expect(")")?;
            value
        } else {
            self.atom(kinds, depth)?
        };
        while let Some(op) = self.peek() {
            let lower = op.to_ascii_lowercase();
            let precedence = match lower.as_str() {
                "or" | "||" => 1,
                "and" | "&&" => 2,
                "=" | "==" | "!=" | "<>" | "<" | ">" | "<=" | ">=" => 3,
                _ => break,
            };
            if precedence < min {
                break;
            }
            self.pos += 1;
            let (mut right, mut ty) = self.parse(kinds, precedence + 1, depth + 1)?;
            // Dynamic LINQ promotes a string literal to the enum type of its peer.
            if left.1 == ScalarKind::ColumnType
                && let Expr::Text(s) = &mut right
            {
                *s = data_type(s)
                    .ok_or_else(|| format!("unknown DataType '{s}'"))?
                    .into();
                ty = ScalarKind::ColumnType;
            } else if ty == ScalarKind::ColumnType
                && let Expr::Text(s) = &mut left.0
            {
                *s = data_type(s)
                    .ok_or_else(|| format!("unknown DataType '{s}'"))?
                    .into();
                left.1 = ScalarKind::ColumnType;
            }
            require(left.1, ty)?;
            let expr = if precedence < 3 {
                require(ty, ScalarKind::Bool)?;
                Expr::Logic(precedence == 2, Box::new(left.0), Box::new(right))
            } else {
                if !matches!(op, "=" | "==" | "!=" | "<>") {
                    require(ty, ScalarKind::Count)?;
                }
                Expr::Compare(lower, Box::new(left.0), Box::new(right))
            };
            left = (expr, ScalarKind::Bool);
        }
        Ok(left)
    }
    fn literal(&mut self) -> Result<String, String> {
        let t = self.take()?;
        t.strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .map(|s| s.replace("\"\"", "\""))
            .ok_or_else(|| format!("expected a string literal, found '{t}'"))
    }
    fn atom(&mut self, kinds: &Kinds<'_>, depth: usize) -> Result<Typed, String> {
        if self.peek().is_some_and(|s| s.starts_with('"')) {
            return Ok((Expr::Text(self.literal()?), ScalarKind::Text));
        }
        let token = self.take()?;
        if let Ok(n) = token.parse() {
            return Ok((Expr::Count(n), ScalarKind::Count));
        }
        let mut name = token.to_ascii_lowercase();
        if matches!(name.as_str(), "true" | "false") {
            return Ok((Expr::Bool(name == "true"), ScalarKind::Bool));
        }
        if name == "it" {
            self.expect(".")?;
            name = self.take()?.to_ascii_lowercase();
        }
        if matches!(name.as_str(), "string" | "regex") {
            self.expect(".")?;
            let method = self.take()?.to_ascii_lowercase();
            if !matches!(
                (name.as_str(), method.as_str()),
                ("string", "isnullorwhitespace" | "isnullorempty") | ("regex", "ismatch")
            ) {
                return Err(format!("unsupported method '{name}.{method}'"));
            }
            self.expect("(")?;
            let (arg, t) = self.parse(kinds, 0, depth + 1)?;
            require(t, ScalarKind::Text)?;
            let expr = if name == "regex" {
                self.expect(",")?;
                let pattern = self.literal()?;
                // IsMatch needs only a boolean. For these complete Microsoft patterns,
                // consuming one non-comment character or matching EOF is equivalent to
                // the two zero-width assertions. Other patterns keep their own semantics.
                let pattern = match pattern.as_str() {
                    r"\]\s*\/(?!\/)(?!\*)" => r"\]\s*/(?:[^/*]|\z)",
                    r"\)\s*\/(?!\/)(?!\*)" => r"\)\s*/(?:[^/*]|\z)",
                    other => other,
                };
                let regex = Regex::new(pattern)
                    .map_err(|e| format!("unsupported regular expression: {e}"))?;
                Expr::Regex(Box::new(arg), regex)
            } else {
                Expr::Blank(method == "isnullorwhitespace", Box::new(arg))
            };
            self.expect(")")?;
            return Ok((expr, ScalarKind::Bool));
        }
        if name == "datatype" && self.eat(".") {
            let value = self.take()?;
            return data_type(value)
                .map(|s| (Expr::Text(s.into()), ScalarKind::ColumnType))
                .ok_or_else(|| format!("unknown DataType '{value}'"));
        }
        if name == "model" {
            self.expect(".")?;
            name = format!("model.{}", self.take()?.to_ascii_lowercase());
        }
        if let Some(children) = collection(&name, kinds) {
            self.expect(".")?;
            let method = self.take()?.to_ascii_lowercase();
            if !matches!(method.as_str(), "any" | "count") {
                return Err(format!("unsupported collection method '{method}'"));
            }
            let any = method == "any";
            let predicate = if self.eat("(") {
                if self.eat(")") {
                    None
                } else {
                    if children.is_empty() {
                        return Err(format!("filtered '{name}' is unsupported"));
                    }
                    let (p, t) = self.parse(&children.iter().copied().collect(), 0, depth + 1)?;
                    require(t, ScalarKind::Bool)?;
                    self.expect(")")?;
                    Some(Box::new(p))
                }
            } else if any {
                return Err("Any requires parentheses".into());
            } else {
                None
            };
            return Ok((
                Expr::Aggregate {
                    collection: name,
                    any,
                    predicate,
                },
                if any {
                    ScalarKind::Bool
                } else {
                    ScalarKind::Count
                },
            ));
        }
        if name == "table" {
            self.expect(".")?;
            name = format!("table.{}", self.take()?.to_ascii_lowercase());
        }
        let ty = property(&name, kinds).ok_or_else(|| {
            format!(
                "unsupported TOM member '{token}' for {}",
                kinds.iter().copied().collect::<Vec<_>>().join(", ")
            )
        })?;
        let expr = Expr::Property(name);
        if self.eat(".") {
            let m = self.take()?.to_ascii_lowercase();
            if !matches!(m.as_str(), "startswith" | "endswith" | "contains") {
                return Err(format!("unsupported string method '{m}'"));
            }
            require(ty, ScalarKind::Text)?;
            self.expect("(")?;
            let needle = self.literal()?;
            self.expect(")")?;
            Ok((
                Expr::StringTest(m, Box::new(expr), needle),
                ScalarKind::Bool,
            ))
        } else {
            Ok((expr, ty))
        }
    }
}

fn require(actual: ScalarKind, expected: ScalarKind) -> Result<(), String> {
    if actual == expected {
        Ok(())
    } else {
        Err(format!("expected {expected:?}, found {actual:?}"))
    }
}

fn property(name: &str, kinds: &Kinds<'_>) -> Option<ScalarKind> {
    let all = |pred: fn(&str) -> bool| kinds.iter().all(|k| pred(k));
    match name {
        "name" | "description" => Some(ScalarKind::Text),
        "ishidden"
            if all(|k| {
                TABLES.contains(&k) || COLUMNS.contains(&k) || matches!(k, "Measure" | "Hierarchy")
            }) =>
        {
            Some(ScalarKind::Bool)
        }
        "table.name" | "table.ishidden"
            if all(|k| {
                COLUMNS.contains(&k)
                    || matches!(k, "Measure" | "Hierarchy" | "Partition" | "CalculationItem")
            }) =>
        {
            Some(if name == "table.name" {
                ScalarKind::Text
            } else {
                ScalarKind::Bool
            })
        }
        "expression"
            if all(|k| {
                matches!(
                    k,
                    "Measure" | "CalculatedColumn" | "CalculationItem" | "CalculatedTable"
                )
            }) =>
        {
            Some(ScalarKind::Text)
        }
        "formatstring" if all(|k| COLUMNS.contains(&k) || k == "Measure") => Some(ScalarKind::Text),
        "datatype" if all(|k| COLUMNS.contains(&k)) => Some(ScalarKind::ColumnType),
        "datacategory" if all(|k| COLUMNS.contains(&k) || TABLES.contains(&k)) => {
            Some(ScalarKind::Text)
        }
        "sourcecolumn" if all(|k| k == "DataColumn") => Some(ScalarKind::Text),
        _ => None,
    }
}

fn collection(name: &str, kinds: &Kinds<'_>) -> Option<&'static [&'static str]> {
    let table = kinds.iter().all(|k| TABLES.contains(k));
    match name {
        "columns" if table => Some(COLUMNS),
        "measures" if table => Some(&["Measure"]),
        "partitions" if table => Some(&["Partition"]),
        "tables" if kinds.iter().all(|k| *k == "Model") => Some(TABLES),
        "model.tables" => Some(TABLES),
        "model.allmeasures" => Some(&["Measure"]),
        "model.allcolumns" => Some(COLUMNS),
        "dependson"
            if kinds
                .iter()
                .all(|k| matches!(*k, "Measure" | "CalculatedColumn" | "CalculationItem")) =>
        {
            Some(&[])
        }
        "referencedby"
            if kinds
                .iter()
                .all(|k| COLUMNS.contains(k) || TABLES.contains(k) || *k == "Measure") =>
        {
            Some(&[])
        }
        _ => None,
    }
}
