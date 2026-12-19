use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Profile;
use super::predicate::Predicate;

/// Severity in increasing gate order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// Informational guidance.
    Info,
    /// An issue to review.
    Warning,
    /// An issue considered erroneous.
    Error,
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        })
    }
}

impl FromStr for Severity {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "info" => Ok(Self::Info),
            "warning" => Ok(Self::Warning),
            "error" => Ok(Self::Error),
            _ => Err(format!(
                "unknown severity '{value}' (expected info, warning, or error)"
            )),
        }
    }
}

/// Kind of owner checked by a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scope {
    /// A model DAX expression owner (measure, column, table, calculation item, KPI or RLS filter).
    #[serde(rename = "model.dax_object")]
    DaxObject,
    /// An object in the model dependency graph.
    #[serde(rename = "model.graph_object")]
    GraphObject,
    /// A named TOM object.
    #[serde(rename = "model.object")]
    Object,
    /// A data, calculated or calculated-table column.
    #[serde(rename = "model.column")]
    Column,
    /// A semantic model.
    #[serde(rename = "model")]
    Model,
    /// A semantic table.
    #[serde(rename = "model.table")]
    Table,
    /// A semantic relationship.
    #[serde(rename = "model.relationship")]
    Relationship,
    /// A semantic partition.
    #[serde(rename = "model.partition")]
    Partition,
    /// A semantic role.
    #[serde(rename = "model.role")]
    Role,
    /// A semantic table permission.
    #[serde(rename = "model.table_permission")]
    TablePermission,
    /// A semantic perspective.
    #[serde(rename = "model.perspective")]
    Perspective,
    /// A semantic data source.
    #[serde(rename = "model.data_source")]
    DataSource,
    /// A measure declared by the semantic model.
    #[serde(rename = "model.measure")]
    Measure,
    /// A table's calculation group.
    #[serde(rename = "model.calculation_group")]
    CalculationGroup,
    /// The report artifact.
    #[serde(rename = "report")]
    Report,
    /// A desktop page within a Power BI report.
    #[serde(rename = "report.page")]
    Page,
    /// An authored visual on the desktop report canvas.
    #[serde(rename = "report.visual")]
    Visual,
    /// A custom visual type declared by the report.
    #[serde(rename = "report.custom_visual")]
    CustomVisual,
}

impl Scope {
    /// Whether this rule's owners belong to the semantic model.
    #[must_use]
    pub fn is_model(self) -> bool {
        matches!(
            self,
            Self::DaxObject
                | Self::GraphObject
                | Self::Column
                | Self::Object
                | Self::Measure
                | Self::CalculationGroup
                | Self::Model
                | Self::Table
                | Self::Relationship
                | Self::Partition
                | Self::Role
                | Self::TablePermission
                | Self::Perspective
                | Self::DataSource
        )
    }
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::DaxObject => "model.dax_object",
            Self::Column => "model.column",
            Self::Object => "model.object",
            Self::GraphObject => "model.graph_object",
            Self::Model => "model",
            Self::Table => "model.table",
            Self::Relationship => "model.relationship",
            Self::Partition => "model.partition",
            Self::Role => "model.role",
            Self::TablePermission => "model.table_permission",
            Self::Perspective => "model.perspective",
            Self::DataSource => "model.data_source",
            Self::Measure => "model.measure",
            Self::CalculationGroup => "model.calculation_group",
            Self::Report => "report",
            Self::Page => "report.page",
            Self::Visual => "report.visual",
            Self::CustomVisual => "report.custom_visual",
        })
    }
}

/// Local pack schema shared by JSON and YAML clients.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RulePack {
    /// Pack schema version. Version one is supported.
    pub version: u32,
    /// Rules declared by the pack.
    pub rules: Vec<Rule>,
}

impl RulePack {
    /// Check the version and case-insensitive ID uniqueness before evaluating.
    ///
    /// # Errors
    /// An unsupported version or duplicate ID in this pack. Field and predicate
    /// types are checked when the rule is deserialized.
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err(format!(
                "unsupported lint pack version {} (expected 1)",
                self.version
            ));
        }
        let mut ids = BTreeSet::new();
        for rule in &self.rules {
            if !ids.insert(rule.id.to_ascii_uppercase()) {
                return Err(format!("duplicate rule ID '{}'", rule.id));
            }
        }
        Ok(())
    }
}

/// A compiled rule. Evaluation has no access to the filesystem or process state.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(try_from = "RuleDefinition")]
pub struct Rule {
    /// Stable identifier used in reports and suppressions.
    pub id: String,
    /// Author-facing name.
    pub title: String,
    /// Type of candidate this predicate is compiled against.
    pub scope: Scope,
    /// Severity after policy overrides.
    pub severity: Severity,
    /// Scoped violation predicate.
    pub when: Predicate,
    /// Guidance shown for every finding.
    pub message: String,
    #[serde(skip)]
    pub(super) origin: Option<&'static str>,
    #[serde(skip)]
    pub(super) profile: Option<Profile>,
    #[serde(skip)]
    pub(super) bpa: Option<super::bpa::Import>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleDefinition {
    id: String,
    title: String,
    scope: Scope,
    severity: Severity,
    when: Value,
    message: String,
}

impl TryFrom<RuleDefinition> for Rule {
    type Error = String;

    fn try_from(raw: RuleDefinition) -> Result<Self, Self::Error> {
        if raw.id.is_empty()
            || !raw
                .id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.-/()'".contains(&c))
        {
            return Err(format!(
                "invalid rule ID '{}': use ASCII letters, digits or one of _ . - / ( ) '",
                raw.id
            ));
        }
        if raw.title.trim().is_empty() || raw.message.trim().is_empty() {
            return Err(format!(
                "rule '{}': title and message must contain text",
                raw.id
            ));
        }
        let when = Predicate::compile(&raw.when, raw.scope, 0)
            .map_err(|detail| format!("rule '{}': {detail}", raw.id))?;
        Ok(Self {
            id: raw.id,
            title: raw.title,
            scope: raw.scope,
            severity: raw.severity,
            when,
            message: raw.message,
            bpa: None,
            origin: None,
            profile: None,
        })
    }
}

impl Rule {
    pub(super) fn bundled(
        (id, title, scope, severity, when, message, source): (
            &str,
            &str,
            Scope,
            Severity,
            Predicate,
            &str,
            &'static str,
        ),
        profile: Profile,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            scope,
            severity,
            when,
            message: message.into(),
            bpa: None,
            origin: Some(source),
            profile: Some(profile),
        }
    }

    /// First profile to include this rule. Local pack rules belong to every profile.
    #[must_use]
    pub fn profile(&self) -> Option<Profile> {
        self.profile
    }

    /// Source of a bundled rule. The app supplies the local pack path for custom rules.
    #[must_use]
    pub fn source(&self) -> Option<&'static str> {
        self.origin
    }

    /// Whether the rule is enabled in the absence of an explicit policy.
    #[must_use]
    pub fn default_enabled(&self) -> bool {
        self.profile
            .is_none_or(|minimum| minimum <= Profile::default())
    }

    /// Effective threshold for the configurable built-in page budget.
    #[must_use]
    pub fn max_pages(&self) -> Option<u64> {
        if self.id == PAGE_BUDGET && self.origin.is_some() {
            self.when.max_pages()
        } else {
            None
        }
    }

    /// Override the built-in page budget.
    ///
    /// # Errors
    /// This rule has no configurable page threshold.
    pub fn set_max_pages(&mut self, max: u64) -> Result<(), String> {
        if self.origin.is_none() || self.id != PAGE_BUDGET {
            return Err(format!("rule '{}' has no setting 'max_pages'", self.id));
        }
        self.when = Predicate::page_budget(max);
        Ok(())
    }
}

const PAGE_BUDGET: &str = "RIPBI_REPORT_PAGE_BUDGET";
pub(super) const MICROSOFT_BPA: &str = "https://github.com/microsoft/Analysis-Services/blob/50e8ce5028dd7046e73974ec69cb79af225e41b0/BestPracticeRules/BPARules.json";

/// The built-in catalog, including opt-in rules. Filter on
/// [`Rule::default_enabled`] when applying the effective configuration.
#[must_use]
pub fn curated_rules() -> Vec<Rule> {
    [
        (
            "EVALUATEANDLOG_SHOULD_NOT_BE_USED_IN_PRODUCTION_MODELS",
            "Debug logging in a measure",
            Scope::Measure,
            Severity::Info,
            Predicate::measure_calls("EVALUATEANDLOG"),
            "Remove EVALUATEANDLOG from this measure before publishing.",
            MICROSOFT_BPA,
        ),
        (
            "CALCULATION_GROUPS_WITH_NO_CALCULATION_ITEMS",
            "Empty calculation group",
            Scope::CalculationGroup,
            Severity::Warning,
            Predicate::empty_group(),
            "Add a calculation item or remove the empty calculation group.",
            MICROSOFT_BPA,
        ),
        (
            "HIDE_TOOLTIP_DRILLTROUGH_PAGES",
            "Visible tooltip or drillthrough page",
            Scope::Page,
            Severity::Warning,
            Predicate::visible_special_page(),
            "Hide this tooltip or drillthrough page from report navigation.",
            super::report_rules::SOURCE,
        ),
        (
            PAGE_BUDGET,
            "Report exceeds the desktop page budget",
            Scope::Report,
            Severity::Warning,
            Predicate::page_budget(12),
            "Review the number of desktop pages in this report.",
            "ripbi",
        ),
        (
            "RIPBI_OFF_CANVAS_VISUAL",
            "Visual lies outside the page canvas",
            Scope::Visual,
            Severity::Warning,
            Predicate::boolean(super::Field::OffCanvas, true),
            "Move the visual onto the page or review whether it can be removed. Its fields still count as used.",
            "ripbi",
        ),
        (
            "RIPBI_IMPLICIT_AGGREGATION",
            "Visual aggregates a column directly",
            Scope::Visual,
            Severity::Warning,
            Predicate::boolean(super::Field::HasImplicitAggregation, true),
            "Create an explicit DAX measure for this aggregation and use it in the visual.",
            "ripbi",
        ),
        (
            "RIPBI_MODEL_INTERNAL_ORPHAN",
            "Hidden object with no references within the semantic model",
            Scope::GraphObject,
            Severity::Info,
            Predicate::boolean(super::Field::HiddenWithoutInternalReferences, true),
            "External reports, Excel or XMLA clients may still use this object. Run ripbi scan with --report <path> before considering removal.",
            "ripbi",
        ),
    ]
    .into_iter()
    .map(|row| {
        let profile = if row.6 == "ripbi" {
            Profile::Full
        } else {
            Profile::Minimal
        };
        Rule::bundled(row, profile)
    })
    .chain(super::report_rules::catalog())
    .chain(super::expression_rules::catalog())
    .chain(super::object_rules::catalog())
    .chain(super::column_rules::catalog())
    .chain(super::model_rules::catalog())
    .collect()
}
