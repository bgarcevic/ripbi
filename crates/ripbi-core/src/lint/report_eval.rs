use crate::report::{PageBindingKind, Placement, ReportKind, VisualFacts};
use crate::{NameKey, Page, ReportModel, Visual};

use super::predicate::{Fact, Field};
use super::{CoverageStatus, Evaluation, Hit, Owner, Rule, Scope};

fn visual_count(page: &Page, count: impl Fn(&Visual, &VisualFacts) -> Option<bool>) -> Option<u64> {
    if page.metadata.incomplete_visuals {
        return None;
    }
    page.visuals.iter().try_fold(0, |n, visual| {
        let facts = page.metadata.visual_facts.get(&visual.name)?;
        Some(n + u64::from(count(visual, facts)?))
    })
}

fn page_fact(page: &Page, pbir: bool, field: Field) -> Option<Fact<'_>> {
    match field {
        Field::Name => page.lint_name().map(Fact::Text),
        Field::DisplayName => page.display_name.as_deref().map(Fact::Text),
        Field::Hidden => page.lint_hidden().map(Fact::Boolean),
        Field::Height => page.metadata.height.map(Fact::Count),
        Field::Role if pbir => Some(Fact::Text(match page.lint_role()? {
            PageBindingKind::Default => "default",
            PageBindingKind::Tooltip => "tooltip",
            PageBindingKind::Drillthrough => "drillthrough",
        })),
        Field::VisibleVisualCount if pbir => visual_count(page, |visual, facts| {
            if matches!(
                visual.visual_type.as_str(),
                "shape" | "slicer" | "actionButton" | "textbox"
            ) {
                return Some(false);
            }
            facts.hidden.map(|hidden| !hidden)
        })
        .map(Fact::Count),
        Field::TopNVisualCount if pbir => {
            visual_count(page, |_, facts| facts.top_n).map(Fact::Count)
        }
        Field::AdvancedFilterVisualCount if pbir => {
            visual_count(page, |_, facts| facts.advanced).map(Fact::Count)
        }
        _ => None,
    }
}

fn visual_fact<'a>(
    visual: &'a Visual,
    facts: Option<&VisualFacts>,
    kind: ReportKind,
    field: Field,
) -> Option<Fact<'a>> {
    match field {
        Field::Name => Some(Fact::Text(visual.name.as_str())),
        Field::VisualType => Some(Fact::Text(&visual.visual_type)),
        Field::HasImplicitAggregation => {
            let facts = facts?;
            (!facts.incomplete_aggregations || !facts.aggregations.is_empty())
                .then_some(Fact::Boolean(!facts.aggregations.is_empty()))
        }
        Field::OffCanvas => Some(Fact::Boolean(
            facts?.bounds?.placement() == Placement::Outside,
        )),
        Field::PartiallyClipped => Some(Fact::Boolean(
            facts?.bounds?.placement() == Placement::Clipped,
        )),
        // Legacy layouts only supply the projection and position facts above.
        _ if kind == ReportKind::Legacy => None,
        Field::Hidden => facts?.hidden.map(Fact::Boolean),
        Field::ProjectionCount => facts?.projection_count.map(Fact::Count),
        Field::HasAltText => facts?.has_alt_text.map(Fact::Boolean),
        Field::HasHexColour => Some(Fact::Boolean(facts?.hex_colour)),
        Field::ShowAllCategories => facts?.show_all_categories.map(Fact::Boolean),
        _ => None,
    }
}

fn custom_visuals(rule: &Rule, report: &ReportModel, evaluation: &mut Evaluation) {
    let Some(names) = &report.public_custom_visuals else {
        evaluation.status = CoverageStatus::Incomplete;
        return;
    };
    let complete =
        !report.incomplete_pages && report.pages.iter().all(|p| !p.metadata.incomplete_visuals);
    let used: std::collections::BTreeSet<_> = report
        .pages
        .iter()
        .flat_map(|p| &p.visuals)
        .map(|v| v.visual_type.as_str())
        .collect();
    for name in names {
        let matched = rule.when.evaluate(&|field| match field {
            Field::Name => Some(Fact::Text(name)),
            Field::Used if used.contains(name.as_str()) => Some(Fact::Boolean(true)),
            Field::Used if complete => Some(Fact::Boolean(false)),
            _ => None,
        });
        evaluation.record(matched, || Hit {
            owner: Owner::CustomVisual(NameKey::new(name)),
            label: name.clone(),
            suppressions: Vec::new(),
            duplicate_group: None,
        });
    }
}

/// Evaluate one report rule using the facts available for the source layout.
/// Archived PBIR and folder PBIR supply the same facts.
#[must_use]
pub fn evaluate_report(rule: &Rule, report: &ReportModel) -> Evaluation {
    if rule.checks_duplicate_measures() {
        return super::evaluate_duplicate_measures(rule, None, &[report])
            .reports
            .pop()
            .unwrap_or_else(|| Evaluation::new(CoverageStatus::Inapplicable));
    }
    if rule.scope.is_model()
        || report.stub
        || !matches!(report.kind, ReportKind::Pbir | ReportKind::Legacy)
    {
        return Evaluation::new(CoverageStatus::Inapplicable);
    }
    let mut result = Evaluation::new(CoverageStatus::Evaluated);
    if rule.scope == Scope::CustomVisual {
        custom_visuals(rule, report, &mut result);
        return result;
    }
    if rule.scope == Scope::Report {
        let matched = rule.when.evaluate(&|field| match field {
            Field::Name => report.name.as_deref().map(Fact::Text),
            Field::DesktopPageCount => report.desktop_page_count().map(Fact::Count),
            _ => None,
        });
        result.record(matched, || Hit {
            owner: Owner::Report,
            label: report.name.clone().unwrap_or_else(|| "report".into()),
            suppressions: Vec::new(),
            duplicate_group: None,
        });
        return result;
    }
    if report.desktop_page_count().is_none() {
        result.status = CoverageStatus::Incomplete;
    }
    for (page_index, page) in report.pages.iter().enumerate() {
        let page_label = || {
            page.display_name.clone().unwrap_or_else(|| {
                if page.name.as_str().starts_with("ReportSection") {
                    format!("Page {}", page_index + 1)
                } else {
                    page.name.as_str().to_owned()
                }
            })
        };
        if rule.scope == Scope::Page {
            let matched = rule
                .when
                .evaluate(&|field| page_fact(page, report.kind == ReportKind::Pbir, field));
            result.record(matched, || Hit {
                owner: Owner::Page(page.name.clone()),
                label: page_label(),
                suppressions: Vec::new(),
                duplicate_group: None,
            });
        } else {
            if page.metadata.incomplete_visuals {
                result.status = CoverageStatus::Incomplete;
            }
            for (visual_index, visual) in page.visuals.iter().enumerate() {
                let facts = page.metadata.visual_facts.get(&visual.name);
                let off_canvas =
                    rule.source() == Some("ripbi") && rule.id == "RIPBI_OFF_CANVAS_VISUAL";
                if off_canvas && facts.is_some_and(|f| f.is_group) {
                    continue;
                }
                let label = || {
                    format!(
                        "{} · {}",
                        page_label(),
                        visual.title.clone().unwrap_or_else(|| format!(
                            "{} {}",
                            visual.visual_type,
                            visual_index + 1
                        ))
                    )
                };
                if rule.source() == Some("ripbi") && rule.id == "RIPBI_IMPLICIT_AGGREGATION" {
                    if facts.is_none_or(|f| f.incomplete_aggregations) {
                        result.status = CoverageStatus::Incomplete;
                        result.unknown += 1;
                        result.reason = Some("A visual has unreadable query projections or an unsupported aggregation. Check its field wells.".into());
                    } else {
                        result.checked += 1;
                    }
                    for agg in facts.into_iter().flat_map(|f| &f.aggregations) {
                        let column = crate::ObjectId::Column {
                            table: agg.table.clone(),
                            column: agg.column.clone(),
                        };
                        let field = format!(
                            "{} · {}({column})",
                            agg.role.as_deref().unwrap_or("Unknown well"),
                            agg.function
                        );
                        result.findings.push(Hit {
                            owner: Owner::Projection {
                                page: page.name.clone(),
                                visual: visual.name.clone(),
                                field: field.clone(),
                                pointer: agg.pointer.clone(),
                            },
                            label: format!("{} · {field}", label()),
                            suppressions: Vec::new(),
                            duplicate_group: None,
                        });
                    }
                    continue;
                }
                let matched = rule
                    .when
                    .evaluate(&|field| visual_fact(visual, facts, report.kind, field));
                if off_canvas && matched.is_none() {
                    result.reason = Some("A visual has missing or invalid bounds, page dimensions or group ancestry. Check the desktop layout.".into());
                }
                result.record(matched, || Hit {
                    owner: Owner::Visual {
                        page: page.name.clone(),
                        visual: visual.name.clone(),
                    },
                    label: match facts.and_then(|f| f.bounds) {
                        Some(bounds) if off_canvas => {
                            format!("{} · {} · {bounds}", label(), visual.name.as_str())
                        }
                        _ => label(),
                    },
                    suppressions: Vec::new(),
                    duplicate_group: None,
                });
            }
        }
    }
    result
}
