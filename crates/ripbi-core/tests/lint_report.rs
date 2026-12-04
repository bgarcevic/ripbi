//! Exercise the full Fab Inspector base catalog through actual PBIR ingestion.
use std::{collections::BTreeMap, fs, path::Path};

use ripbi_core::{ingest, lint};
use serde_json::{Value, json};

fn write_json(path: &Path, value: &Value) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}

fn visual(name: &str, kind: &str) -> Value {
    json!({"name":name, "visual":{"visualType":kind,"visualContainerObjects":{"general":[{
        "properties":{"altText":{"expr":{"Literal":{"Value":"'Quarterly sales'"}}}}
    }]}}})
}

fn fixture(root: &Path, violating: bool) {
    let custom = if violating {
        json!(["someChart", "unusedChart"])
    } else {
        json!(["someChart"])
    };
    write_json(
        &root.join("report.json"),
        &json!({"publicCustomVisuals":custom}),
    );
    let count = if violating { 11 } else { 10 };
    let names: Vec<_> = (0..count).map(|p| format!("p{p}")).collect();
    write_json(&root.join("pages/pages.json"), &json!({"pageOrder":names}));
    for name in &names {
        let mut page = json!({"name":name,"height":720});
        if name == "p0" {
            page["pageBinding"] = json!({"type":"Tooltip"});
            if violating {
                page["height"] = json!(721);
            } else {
                page["visibility"] = json!("HiddenInViewMode");
            }
        }
        write_json(&root.join("pages").join(name).join("page.json"), &page);
    }
    for i in 0..22 {
        let name = format!("v{i}");
        let mut v = visual(
            &name,
            if i == 21 {
                "shape"
            } else if i == 20 {
                "someChart"
            } else {
                "card"
            },
        );
        if i == 21 {
            v["visual"]["visualContainerObjects"] = json!({});
        }
        if i == 20 && !violating {
            v["isHidden"] = json!(true);
        }
        if i < if violating { 5 } else { 4 } {
            v["filterConfig"] =
                json!({"filters":[{"type":"TopN"},{"type":"TopN"},{"type":"Advanced"}]});
        }
        if i == 0 {
            let count = if violating { 7 } else { 6 };
            let projections = vec![
                json!({"field":{"Measure":{"Expression":{"SourceRef":{"Entity":"Sales"}},"Property":"Total"}}});
                count
            ];
            v["visual"]["query"] =
                json!({"queryState":{"Category":{"projections":projections,"showAll":violating}}});
            if violating {
                v["visual"]["visualContainerObjects"] = json!({"general":[{"properties":{"altText":{"expr":{"Literal":{"Value":"''"}}}}}]});
                v["visual"]["objects"] =
                    json!({"labels":[{"properties":{"color":{"solid":{"color":"#f0a"}}}}]});
            } else {
                v["visual"]["visualContainerObjects"]["general"][0]["properties"]["altText"] = json!({"expr":{"Measure":{"Expression":{"SourceRef":{"Entity":"Sales"}},"Property":"Narrative"}}});
            }
        }
        let folder = if i == 0 { "different-folder" } else { &name };
        write_json(
            &root
                .join("pages/p0/visuals")
                .join(folder)
                .join("visual.json"),
            &v,
        );
    }
}

#[test]
fn the_eleven_public_rules_return_the_expected_owners_and_clear_at_the_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("definition");
    let expected = BTreeMap::from([
        ("REMOVE_UNUSED_CUSTOM_VISUALS", "unusedChart"),
        ("REDUCE_VISUALS_ON_PAGE", "p0"),
        ("REDUCE_OBJECTS_WITHIN_VISUALS", "p0/v0"),
        ("REDUCE_TOPN_FILTERS", "p0"),
        ("REDUCE_ADVANCED_FILTERS", "p0"),
        ("REDUCE_PAGES", "report"),
        ("AVOID_SHOW_ITEMS_WITH_NO_DATA", "p0/v0"),
        ("HIDE_TOOLTIP_DRILLTROUGH_PAGES", "p0"),
        ("ENSURE_THEME_COLOURS", "p0/v0"),
        ("ENSURE_PAGES_DO_NOT_SCROLL_VERTICALLY", "p0"),
        ("ENSURE_ALTTEXT", "p0/v0"),
    ]);
    let catalog = lint::curated_rules();
    for violating in [false, true] {
        fixture(&root, violating);
        let report = ingest::report(&root).unwrap().value;
        assert_eq!(
            report.pages[0].visual_source_folder(&"v0".into()),
            "different-folder"
        );
        for (id, owner) in &expected {
            let rule = catalog.iter().find(|r| r.id == *id).unwrap();
            let result = lint::evaluate_report(rule, &report);
            assert_eq!(result.status, lint::CoverageStatus::Evaluated, "{id}");
            let actual: Vec<_> = result
                .findings
                .into_iter()
                .map(|f| f.owner.to_string())
                .collect();
            let owners: Vec<_> = violating.then_some(*owner).into_iter().collect();
            assert_eq!(actual, owners, "{id}");
        }
    }
}

#[test]
fn unreadable_visual_preserves_known_hits_but_prevents_absence_claims() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("definition");
    fixture(&root, true);
    fs::write(root.join("pages/p0/visuals/v2/visual.json"), "{bad").unwrap();
    let report = ingest::report(&root).unwrap().value;
    for (id, hits) in [
        ("REMOVE_UNUSED_CUSTOM_VISUALS", 0),
        ("REDUCE_VISUALS_ON_PAGE", 0),
        ("ENSURE_ALTTEXT", 1),
    ] {
        let rule = lint::curated_rules()
            .into_iter()
            .find(|r| r.id == id)
            .unwrap();
        let evaluation = lint::evaluate_report(&rule, &report);
        assert_eq!(evaluation.status, lint::CoverageStatus::Incomplete, "{id}");
        assert_eq!(evaluation.findings.len(), hits, "{id}");
    }
}
