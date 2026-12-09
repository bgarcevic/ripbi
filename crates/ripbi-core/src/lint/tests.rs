use super::*;
use crate::report::ReportKind;
use crate::{CalculationGroup, Measure, Page, PageBinding, PageBindingKind, ReportModel, Table};
use serde_json::json;

fn rule(scope: &str, when: serde_json::Value) -> Result<Rule, serde_json::Error> {
    serde_json::from_value(
        json!({"id":"TEAM","scope":scope,"title":"Test","severity":"warning","message":"Fix","when":when}),
    )
}

fn page(name: &str, role: PageBindingKind, hidden: bool) -> Page {
    Page {
        name: NameKey::new(name),
        display_name: Some(name.into()),
        is_hidden: hidden,
        binding: Some(PageBinding {
            kind: role,
            parameters: vec![],
        }),
        filters: vec![],
        visuals: vec![],
        metadata: Default::default(),
    }
}

#[test]
fn evaluateandlog_flags_calls_and_preserves_exact_owner_ignores() {
    let rules = curated_rules();
    let rule = &rules[0];
    let measures = [
        "EVALUATEANDLOG([A])",
        "evaluateandlog ([B])",
        "// EVALUATEANDLOG([C])\n0",
        "\"EVALUATEANDLOG([D])\"",
    ];
    let mut model = TabularDatabase {
        tables: vec![Table {
            name: "Sales".into(),
            bpa_ignored_rules: vec![rule.id.clone()],
            measures: measures
                .iter()
                .enumerate()
                .map(|(i, s)| Measure {
                    name: format!("M{i}"),
                    expression: s.to_string(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }],
        ..Default::default()
    };
    model.tables[0].measures[0]
        .bpa_ignored_rules
        .push(rule.id.to_ascii_lowercase());
    let result = evaluate_model(rule, &model);
    assert_eq!(result.checked, 4);
    assert_eq!(
        result
            .findings
            .iter()
            .map(|f| f.label.as_str())
            .collect::<Vec<_>>(),
        ["'Sales'[M0]", "'Sales'[M1]"]
    );
    assert_eq!(result.findings[0].suppressions, ["object annotation"]);
    assert!(result.findings[1].suppressions.is_empty());
    model.bpa_ignored_rules.push(rule.id.clone());
    let result = evaluate_model(rule, &model);
    assert_eq!(
        result.findings[0].suppressions,
        ["model annotation", "object annotation"]
    );
    assert_eq!(result.findings[1].suppressions, ["model annotation"]);
}

#[test]
fn empty_group_findings_belong_to_the_group_table() {
    let rule = &curated_rules()[1];
    let db = TabularDatabase {
        tables: vec![
            Table {
                name: "Empty".into(),
                calculation_group: Some(CalculationGroup::default()),
                bpa_ignored_rules: vec![rule.id.clone()],
                ..Table::default()
            },
            Table::default(),
        ],
        ..TabularDatabase::default()
    };
    let result = evaluate_model(rule, &db);
    assert_eq!(result.checked, 1);
    assert_eq!(
        result.findings[0].owner,
        Owner::Model(ObjectId::Table {
            table: NameKey::new("Empty")
        })
    );
    assert_eq!(result.findings[0].suppressions, ["object annotation"]);
}

#[test]
fn reports_distinguish_missing_roles_inapplicability_and_desktop_pages() {
    let rules = curated_rules();
    let mut report = ReportModel {
        kind: ReportKind::Pbir,
        pages: vec![
            page("detail", PageBindingKind::Drillthrough, false),
            page("tip", PageBindingKind::Tooltip, true),
            page("overview", PageBindingKind::Default, false),
        ],
        mobile_pages: vec![page("tip", PageBindingKind::Tooltip, false)],
        ..ReportModel::default()
    };
    let matched = evaluate_report(&rules[2], &report);
    assert_eq!(matched.status, CoverageStatus::Evaluated);
    assert_eq!(matched.findings.len(), 1);
    assert_eq!(
        matched.findings[0].owner,
        Owner::Page(NameKey::new("detail"))
    );
    let mut budget = rules[3].clone();
    assert!(!budget.default_enabled());
    budget.set_max_pages(3).unwrap();
    assert!(evaluate_report(&budget, &report).findings.is_empty());
    budget.set_max_pages(2).unwrap();
    assert_eq!(
        evaluate_report(&budget, &report).findings[0].owner,
        Owner::Report
    );

    report.kind = ReportKind::Legacy;
    let legacy = evaluate_report(&rules[2], &report);
    assert_eq!(legacy.status, CoverageStatus::Incomplete);
    assert_eq!((legacy.unknown, legacy.checked), (2, 1));
    assert!(legacy.findings.is_empty());
    let negated = rule(
        "report.page",
        json!({"not":{"field":"role","eq":"tooltip"}}),
    )
    .unwrap();
    assert!(evaluate_report(&negated, &report).findings.is_empty());
    report.kind = ReportKind::Workbook;
    assert_eq!(
        evaluate_report(&rules[2], &report).status,
        CoverageStatus::Inapplicable
    );
    report.kind = ReportKind::Pbir;
    report.stub = true;
    assert_eq!(
        evaluate_report(&budget, &report).status,
        CoverageStatus::Inapplicable
    );
}

#[test]
fn pack_rejects_bad_predicates_and_case_collisions() {
    for (when, problem) in [
        (json!({"field":"bogus","eq":1}), "bogus"),
        (json!({"field":"role","eq":"tooltip"}), "role"),
        (json!({"field":"expression","matches":"x"}), "matches"),
        (json!({"field":"hidden","eq":"false"}), "boolean"),
        (json!({"all":[]}), "nonempty"),
        (
            json!({"field":"name","eq":"one","starts_with":"two"}),
            "exactly one",
        ),
    ] {
        let message = rule("model.measure", when).unwrap_err().to_string();
        assert!(
            message.contains(problem) && message.contains("TEAM"),
            "{message}"
        );
    }
    let valid=rule("model.measure",json!({"all":[{"field":"hidden","eq":false},{"not":{"field":"name","starts_with":"KPI "}}]})).unwrap();
    let mut other = valid.clone();
    other.id = other.id.to_ascii_lowercase();
    assert!(
        RulePack {
            version: 1,
            rules: vec![valid, other]
        }
        .validate()
        .unwrap_err()
        .contains("duplicate")
    );
}

#[test]
fn curated_predicates_round_trip_through_pack_json() {
    let original = serde_json::to_value(RulePack {
        version: 1,
        rules: curated_rules(),
    })
    .unwrap();
    let parsed: RulePack = serde_json::from_value(original.clone()).unwrap();
    parsed.validate().unwrap();
    assert_eq!(serde_json::to_value(parsed).unwrap(), original);
}
