//! Import Tabular Editor rules without executing .NET code or fix expressions.
mod expression;
mod objects;

use super::{
    CoverageStatus, Evaluation, Predicate, Rule, RulePack, Scope, Severity, curated_rules,
};
use crate::TabularDatabase;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

/// A rule as published in a Tabular Editor BPA JSON array.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct BpaDefinition {
    #[serde(rename = "ID")]
    id: String,
    name: String,
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    description: Option<String>,
    scope: String,
    expression: String,
    #[serde(default = "default_severity")]
    severity: u32,
    #[serde(default)]
    compatibility_level: u32,
}
fn default_severity() -> u32 {
    1
}

#[derive(Clone, Debug)]
pub(super) struct Import {
    pub category: Option<String>,
    pub scope: String,
    compatibility_level: u32,
    program: Program,
}
#[derive(Clone, Debug)]
enum Program {
    Native,
    Expression(expression::Expr),
    Unsupported(String),
}

impl Rule {
    /// Original Tabular Editor category and TOM scope, including mixed scopes.
    pub fn bpa_metadata(&self) -> Option<(Option<&str>, &str)> {
        self.bpa
            .as_ref()
            .map(|b| (b.category.as_deref(), b.scope.as_str()))
    }
    /// Why the supplied Dynamic LINQ cannot run, if known before opening a model.
    pub fn skipped_reason(&self) -> Option<&str> {
        match &self.bpa.as_ref()?.program {
            Program::Unsupported(reason) => Some(reason),
            _ => None,
        }
    }
}

fn scopes(text: &str) -> BTreeSet<&str> {
    let mut kinds: BTreeSet<_> = text
        .split(',')
        .map(str::trim)
        .map(|name| {
            if name == "Hierarchies" {
                return "Hierarchy";
            }
            let singular = name.strip_suffix('s').unwrap_or(name).replace(' ', "");
            expression::SCOPES
                .iter()
                .copied()
                .chain(["Column", "DataSource"])
                .find(|kind| *kind == singular)
                .unwrap_or(name)
        })
        .collect();
    if kinds.remove("Column") {
        kinds.extend(["DataColumn", "CalculatedColumn", "CalculatedTableColumn"]);
    }
    if kinds.remove("DataSource") {
        kinds.insert("ProviderDataSource");
    }
    kinds
}

/// Compile one BPA file. Unsupported expressions stay in the catalog with a diagnostic.
/// # Errors
/// Returns malformed definitions and duplicate IDs.
pub fn import_bpa(definitions: Vec<BpaDefinition>) -> Result<RulePack, String> {
    let upstream: Vec<BpaDefinition> =
        serde_json::from_str(include_str!("bpa/BPARules.json")).map_err(|e| e.to_string())?;
    let reference: BTreeMap<_, _> = upstream.iter().map(|r| (r.id.as_str(), r)).collect();
    let mut bundled: BTreeMap<_, _> = curated_rules()
        .into_iter()
        .map(|r| (r.id.clone(), r))
        .collect();
    let mut rules = Vec::new();
    for row in definitions {
        if row.id.trim().is_empty()
            || row.name.trim().is_empty()
            || row.scope.trim().is_empty()
            || row.expression.trim().is_empty()
        {
            return Err(format!(
                "BPA rule '{}': ID, Name, Scope and Expression must contain text",
                row.id
            ));
        }
        let kinds = scopes(&row.scope);
        let same = reference.get(row.id.as_str()).is_some_and(|r| {
            scopes(&r.scope) == kinds
                && r.expression.replace("\r\n", "\n").trim()
                    == row.expression.replace("\r\n", "\n").trim()
        });
        let compiled = expression::compile(&row.expression, &kinds);
        let severity = match row.severity {
            1 => Severity::Info,
            2 => Severity::Warning,
            3..=5 => Severity::Error,
            n => return Err(format!("{}: unsupported BPA severity {n}", row.id)),
        };
        // These bundled checks intentionally implement different DAX matching semantics.
        // Prefer reporting the unsupported construct to silently substituting that behavior.
        let can_adapt = same
            && !matches!(
                row.id.as_str(),
                "AVOID_DUPLICATE_MEASURES"
                    | "UNNECESSARY_COLUMNS"
                    | "USE_THE_DIVIDE_FUNCTION_FOR_DIVISION"
                    | "FILTER_COLUMN_VALUES"
                    | "FILTER_MEASURE_VALUES_BY_COLUMNS"
                    | "AVOID_USING_'1-(X/Y)'_SYNTAX"
            );
        let (mut rule, program) = match (
            compiled,
            can_adapt.then(|| bundled.remove(&row.id)).flatten(),
        ) {
            (Err(_), Some(native)) => (native, Program::Native),
            (parsed, _) => (
                Rule {
                    id: row.id.clone(),
                    title: String::new(),
                    message: String::new(),
                    scope: Scope::Object,
                    severity,
                    origin: None,
                    profile: None,
                    bpa: None,
                    when: Predicate::imported(),
                },
                match parsed {
                    Ok(expr) => Program::Expression(expr),
                    Err(reason) => Program::Unsupported(reason),
                },
            ),
        };
        rule.profile = None;
        rule.title = row.name;
        rule.severity = severity;
        rule.message = row
            .description
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| rule.title.clone());
        rule.bpa = Some(Import {
            program,
            compatibility_level: row.compatibility_level,
            scope: row.scope,
            category: row.category,
        });
        rules.push(rule);
    }
    let pack = RulePack { version: 1, rules };
    pack.validate()?;
    Ok(pack)
}

pub(super) fn evaluate(rule: &Rule, db: &TabularDatabase) -> Option<Evaluation> {
    let import = rule.bpa.as_ref()?;
    let skipped = |status, reason| {
        let mut result = Evaluation::new(status);
        result.reason = Some(reason);
        result.unknown = usize::from(status == CoverageStatus::Incomplete);
        Some(result)
    };
    if let Program::Unsupported(reason) = &import.program {
        return skipped(
            CoverageStatus::Incomplete,
            format!("Skipped BPA rule: {reason}"),
        );
    }
    if import.compatibility_level > 0 {
        let Some(level) = db.compatibility_level else {
            return skipped(
                CoverageStatus::Incomplete,
                format!(
                    "BPA rule requires compatibility level {}. The model level is unavailable.",
                    import.compatibility_level
                ),
            );
        };
        if level < import.compatibility_level {
            return skipped(
                CoverageStatus::Inapplicable,
                format!(
                    "BPA rule requires compatibility level {}, model is {level}.",
                    import.compatibility_level
                ),
            );
        }
    }
    match &import.program {
        Program::Expression(expr) => {
            Some(objects::evaluate(rule, db, &scopes(&import.scope), expr))
        }
        _ => None,
    }
}
