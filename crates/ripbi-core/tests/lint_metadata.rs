//! BPA suppression and page evidence at the ingestion boundary.
#[expect(
    dead_code,
    reason = "only the archive and ABF builders are needed here"
)]
mod common;

use std::fs;

use common::{Backup, archive, decoded_backup, metadata_db};
use ripbi_core::ingest::{self, SkipKind};
use ripbi_core::report::{PageBindingKind, ReportKind};

#[test]
fn bpa_annotations_follow_the_exact_owner_in_every_model_reader() {
    let dir = tempfile::tempdir().unwrap();
    let definition = dir.path().join("definition");
    fs::create_dir_all(definition.join("tables")).unwrap();
    fs::write(definition.join("model.tmdl"),
        "model Model\nannotation BestPractizeAnalyzer_IgnoreRules = {\"RuleIDs\":[\"OLD\"]}\nannotation BestPracticeAnalyzer_IgnoreRules = {\"RuleIDs\":[\"MODEL\"]}\nref table Sales\n").unwrap();
    fs::write(definition.join("tables/Sales.tmdl"),
        "table Sales\n\tannotation BestPractizeAnalyzer_IgnoreRules = {\"RuleIDs\":[\"TABLE\"]}\n\tmeasure Total = 1\n\t\tannotation BestPracticeAnalyzer_IgnoreRules =\n\t\t\t{\"RuleIDs\":[\"MEASURE\"]}\n").unwrap();
    let tmsl = br#"{"model":{"annotations":[{"name":"BestPracticeAnalyzer_IgnoreRules","value":"{\"RuleIDs\":[\"MODEL\"]}"},{"name":"BestPractizeAnalyzer_IgnoreRules","value":"{\"RuleIDs\":[\"OLD\"]}"}],"tables":[{"name":"Sales","annotations":[{"name":"BestPractizeAnalyzer_IgnoreRules","value":{"RuleIDs":["TABLE"]}}],"measures":[{"name":"Total","expression":"1","annotations":[{"name":"BestPracticeAnalyzer_IgnoreRules","value":["{","\"RuleIDs\":[\"MEASURE\"]","}"]}]}]}]}}"#;
    let bim = dir.path().join("model.bim");
    fs::write(&bim, tmsl).unwrap();
    let pbit = dir.path().join("model.pbit");
    fs::write(&pbit, archive(&[("DataModelSchema", tmsl)])).unwrap();

    let sqlite = metadata_db(
        r#"CREATE TABLE "Annotation" (ID INTEGER, ObjectID INTEGER, ObjectType INTEGER, Name TEXT, Value TEXT);
        INSERT INTO "Annotation" VALUES
            (1, 1, 1, 'BestPracticeAnalyzer_IgnoreRules', '{"RuleIDs":["MODEL"]}'),
            (2, 1, 1, 'BestPractizeAnalyzer_IgnoreRules', '{"RuleIDs":["OLD"]}'),
            (3, 10, 3, 'BestPractizeAnalyzer_IgnoreRules', '{"RuleIDs":["TABLE"]}'),
            (4, 15, 8, 'BestPracticeAnalyzer_IgnoreRules', '{"RuleIDs":["MEASURE"]}');"#,
    );
    let data_model = decoded_backup(&sqlite, &Backup::default());
    let abf = dir.path().join("model.abf");
    fs::write(&abf, &data_model).unwrap();
    let pbix = dir.path().join("model.pbix");
    fs::write(&pbix, archive(&[("DataModel", &data_model)])).unwrap();
    assert_eq!(ingest::archive_model_member(&pbit), Some("DataModelSchema"));
    assert_eq!(ingest::archive_model_member(&pbix), Some("DataModel"));

    for path in [definition, bim, pbit, abf, pbix] {
        let model = ingest::semantic_model_for_lint(&path).unwrap().value;
        assert_eq!(model.bpa_ignored_rules, ["MODEL"], "{path:?}");
        let sales = model.tables.iter().find(|t| t.name == "Sales").unwrap();
        assert_eq!(sales.bpa_ignored_rules, ["TABLE"], "{path:?}");
        let total = sales.measures.iter().find(|m| m.name == "Total").unwrap();
        assert_eq!(total.bpa_ignored_rules, ["MEASURE"], "{path:?}");
    }
}

#[test]
fn malformed_model_fields_supply_no_lint_facts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model.bim");
    fs::write(
        &path,
        r#"{"model":{"tables":[
      {"name":"Sales","isHidden":"false","measures":[
        {"name":"Partial","isHidden":null,"expression":["SUM([Value])",false]},
        {"name":"Hidden","isHidden":true,"expression":"1"}
      ],"calculationGroup":{"calculationItems":{}}},
      {"name":"Unknown group","calculationGroup":"no"},
      {"name":"Empty group","calculationGroup":{}}
    ]}}"#,
    )
    .unwrap();
    let ingested = ingest::semantic_model_for_lint(&path).unwrap();
    let sales = &ingested.value.tables[0];
    assert_eq!(sales.lint_hidden(), None);
    assert_eq!(sales.measures[0].lint_hidden(sales), None);
    assert_eq!(sales.measures[0].expression, "SUM([Value])");
    assert_eq!(sales.measures[0].lint_expression(), None);
    assert_eq!(sales.measures[1].lint_hidden(sales), Some(true));
    assert_eq!(sales.measures[1].lint_expression(), Some("1"));
    assert_eq!(
        sales.calculation_group.as_ref().unwrap().lint_item_count(),
        None
    );
    assert!(ingested.value.tables[1].calculation_group.is_none());
    assert!(
        ingested
            .skips
            .iter()
            .any(|skip| skip.location.as_deref() == Some("/model/tables/1/calculationGroup"))
    );
    assert_eq!(
        ingested.value.tables[2]
            .calculation_group
            .as_ref()
            .unwrap()
            .lint_item_count(),
        Some(0)
    );
}

#[test]
fn incomplete_desktop_page_sets_supply_no_count() {
    let dir = tempfile::tempdir().unwrap();
    let definition = dir.path().join("definition");
    let pages = definition.join("pages");
    let folder = pages.join("p");
    fs::create_dir_all(&folder).unwrap();
    fs::write(definition.join("report.json"), "{}").unwrap();
    let page = folder.join("page.json");
    for contents in [None, Some("bad")] {
        if let Some(text) = contents {
            fs::write(&page, text).unwrap();
        }
        let report = ingest::report(&definition).unwrap();
        assert_eq!(report.value.desktop_page_count(), None);
        assert!(report.skips.iter().any(|skip| skip.path == page));
    }
    fs::write(&page, r#"{"name":"p"}"#).unwrap();
    fs::write(pages.join("pages.json"), r#"{"pageOrder":["p","missing"]}"#).unwrap();
    assert_eq!(
        ingest::report(&definition)
            .unwrap()
            .value
            .desktop_page_count(),
        None
    );
    fs::write(pages.join("pages.json"), r#"{"pageOrder":["p"]}"#).unwrap();
    assert_eq!(
        ingest::report(&definition)
            .unwrap()
            .value
            .desktop_page_count(),
        Some(1)
    );
    fs::write(&page, "{}").unwrap();
    assert_eq!(
        ingest::report(&definition).unwrap().value.pages[0].lint_name(),
        None
    );
}

#[test]
fn malformed_canonical_annotation_does_not_apply_its_legacy_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("model.bim");
    fs::write(&file, r#"{"model":{"tables":[{"name":"Sales","measures":[{"name":"Total","expression":"1","annotations":[{"name":"BestPractizeAnalyzer_IgnoreRules","value":"{\"RuleIDs\":[\"ALL\"]}"},{"name":"BestPracticeAnalyzer_IgnoreRules","value":"{\"RuleIDs\":42}"}]}]}]}}"#).unwrap();
    let model = ingest::semantic_model_for_lint(&file).unwrap();
    assert!(
        model.value.tables[0].measures[0]
            .bpa_ignored_rules
            .is_empty()
    );
    assert_eq!(model.skips.len(), 1);
    let note = &model.skips[0];
    assert_eq!(note.kind, SkipKind::MalformedValue);
    assert_eq!(
        note.location.as_deref(),
        Some("/model/tables/0/measures/0/annotations/1/value")
    );
    assert!(note.detail.contains("Total"));
}

#[test]
fn pbir_reports_authored_role_and_visibility_at_the_actual_page_folder() {
    let dir = tempfile::tempdir().unwrap();
    let definition = dir.path().join("definition");
    let folder = definition.join("pages/real-folder");
    fs::create_dir_all(&folder).unwrap();
    fs::write(definition.join("report.json"), "{}").unwrap();
    let file = folder.join("page.json");
    fs::write(&file, r#"{"name":"id","displayName":"Tip","type":"Tooltip","pageBinding":{"type":"Default","parameters":[]},"visibility":"HiddenInViewMode"}"#).unwrap();
    let report = ingest::report(&definition).unwrap().value;
    assert_eq!(report.kind, ReportKind::Pbir);
    let page = &report.pages[0];
    assert_eq!(page.source_folder(), "real-folder");
    assert_eq!(page.lint_hidden(), Some(true));
    assert_eq!(page.lint_role(), Some(PageBindingKind::Tooltip));
    assert_eq!(page.role_pointer(), Some("/type"));

    fs::write(
        &file,
        r#"{"name":"id","pageBinding":{"type":"FutureRole"},"visibility":false}"#,
    )
    .unwrap();
    let report = ingest::report(&definition).unwrap();
    let page = &report.value.pages[0];
    assert_eq!(page.lint_hidden(), None);
    assert_eq!(page.lint_role(), None);
    assert_eq!(page.role_pointer(), None);
    assert!(
        report
            .skips
            .iter()
            .any(|n| n.location.as_deref() == Some("/visibility"))
    );
}

#[test]
fn tmdl_descriptions_use_the_authored_declaration_and_line() {
    let project = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/tmdl/golden/Mini.SemanticModel");
    let model = ingest::semantic_model_for_lint(&project).unwrap().value;
    let table = model.bpa_object("Table", None, "Sales").unwrap();
    assert_eq!(table.text("description"), Some("Sales fact table."));
    let measure = model.bpa_object("Measure", Some("Sales"), "Sales").unwrap();
    assert_eq!(measure.text("description"), Some("Total sales revenue."));
    assert_eq!(measure.line, Some(6));
    let ordinary = ingest::semantic_model(&project).unwrap().value;
    assert!(ordinary.bpa_objects.is_empty());
    assert_eq!(ordinary.tables, model.tables);
}
