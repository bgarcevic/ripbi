//! Report checks from Fab Inspector's PBIR base catalog. Hidden tooltip pages
//! are defined by the original minimal profile in rules.rs.

use super::predicate::Field;
use super::{Predicate, Profile, Rule, Scope, Severity};

pub(super) const SOURCE: &str = "https://github.com/NatVanG/fab-inspector/blob/3bd9eee3bc06f6be9f5f1c0fec60bd2c446572db/Rules/Base-rules.json";
const VISUAL_BUDGET: &str = "REDUCE_VISUALS_ON_PAGE";

pub(super) fn catalog() -> Vec<Rule> {
    [
        (
            "REMOVE_UNUSED_CUSTOM_VISUALS",
            "Unused custom visual type",
            Scope::CustomVisual,
            Predicate::boolean(Field::Used, false),
            "Review this declared custom visual type; no desktop visual uses it.",
            Profile::Essential,
        ),
        (
            VISUAL_BUDGET,
            "Page exceeds the visible visual budget",
            Scope::Page,
            Predicate::visual_budget(20),
            "Reduce the number of visible data visuals on this page.",
            Profile::Full,
        ),
        (
            "REDUCE_OBJECTS_WITHIN_VISUALS",
            "More than six projections in a visual",
            Scope::Visual,
            Predicate::greater(Field::ProjectionCount, 6),
            "Review the number of fields projected by this visual.",
            Profile::Full,
        ),
        (
            "REDUCE_TOPN_FILTERS",
            "More than four visuals with Top N filters",
            Scope::Page,
            Predicate::greater(Field::TopNVisualCount, 4),
            "Review visuals with Top N filters on this page.",
            Profile::Full,
        ),
        (
            "REDUCE_ADVANCED_FILTERS",
            "More than four visuals with advanced filters",
            Scope::Page,
            Predicate::greater(Field::AdvancedFilterVisualCount, 4),
            "Review visuals with advanced filters on this page.",
            Profile::Full,
        ),
        (
            "REDUCE_PAGES",
            "Report has more than ten desktop pages",
            Scope::Report,
            Predicate::page_budget(10),
            "Review whether every desktop page belongs in this report.",
            Profile::Full,
        ),
        (
            "AVOID_SHOW_ITEMS_WITH_NO_DATA",
            "Category shows items with no data",
            Scope::Visual,
            Predicate::boolean(Field::ShowAllCategories, true),
            "Review Show items with no data on the Category field well.",
            Profile::Full,
        ),
        (
            "ENSURE_THEME_COLOURS",
            "Visual contains a hex colour literal",
            Scope::Visual,
            Predicate::boolean(Field::HasHexColour, true).excluding_type("textbox"),
            "Check this visual for hard-coded colours and use theme colours where appropriate.",
            Profile::Full,
        ),
        (
            "ENSURE_PAGES_DO_NOT_SCROLL_VERTICALLY",
            "Visible report page taller than 720 pixels",
            Scope::Page,
            Predicate::greater(Field::Height, 720).on_visible_page(),
            "Review the height of this visible page.",
            Profile::Full,
        ),
        (
            "ENSURE_ALTTEXT",
            "Visual has no authored alt text",
            Scope::Visual,
            Predicate::boolean(Field::HasAltText, false).excluding_type("shape"),
            "Provide descriptive alt text or an expression for this visual.",
            Profile::Full,
        ),
    ]
    .into_iter()
    .map(|(id, title, scope, when, message, profile)| {
        Rule::bundled(
            (id, title, scope, Severity::Warning, when, message, SOURCE),
            profile,
        )
    })
    .collect()
}

impl Rule {
    /// Effective maximum visible visuals for the bundled page rule.
    pub fn max_visuals(&self) -> Option<u64> {
        (self.id == VISUAL_BUDGET && self.source().is_some())
            .then(|| self.when.max_visuals())
            .flatten()
    }

    /// Set the maximum visible visuals for the bundled page rule.
    ///
    /// # Errors
    /// The rule has no configurable visible visual budget.
    pub fn set_max_visuals(&mut self, max: u64) -> Result<(), String> {
        if self.max_visuals().is_none() {
            return Err(format!("rule '{}' has no setting 'max_visuals'", self.id));
        }
        self.when = Predicate::visual_budget(max);
        Ok(())
    }
}
