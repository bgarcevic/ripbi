use super::*;
use std::fs;
use tempfile::tempdir;

const DEBUG: &str = "EVALUATEANDLOG_SHOULD_NOT_BE_USED_IN_PRODUCTION_MODELS";

fn request(cwd: &Path) -> LintRequest {
    LintRequest {
        cwd: cwd.into(),
        no_user_config: true,
        no_input: true,
        ..Default::default()
    }
}

#[test]
fn concurrent_settings_edits_preserve_comments_and_independent_changes() {
    let dir = tempdir().unwrap();
    let req = request(dir.path());
    let config = dir.path().join("ripbi.toml");
    fs::write(
        &config,
        "# finance scan policy\n[scan]\nignore = ['Legacy*'] # owned by Finance\n",
    )
    .unwrap();
    let ids = [DEBUG, "HIDE_TOOLTIP_DRILLTROUGH_PAGES"];
    std::thread::scope(|threads| {
        for id in ids {
            let req = &req;
            threads.spawn(move || set_ignore(req, id, &IgnoreScope::Project, true).unwrap());
        }
    });
    let text = fs::read_to_string(&config).unwrap();
    assert!(dir.path().join("ripbi.toml.lock").is_file());
    assert!(text.contains("ignore = ['Legacy*'] # owned by Finance"));
    let cfg = config::find_in(dir.path()).unwrap().unwrap();
    assert_eq!(cfg.config.ignore, ["Legacy*"]);
    let policy = policy::Policy::read(&req).unwrap();
    let settings = policy.ignores_for(None);
    assert_eq!(settings.len(), 2);
    assert!(
        ids.iter()
            .all(|id| settings.iter().any(|entry| entry.rule_id == *id))
    );
    // A bad option must leave the entire file byte-for-byte intact.
    assert!(set_rule_options(&req, DEBUG, None, None, Some(12)).is_err());
    assert_eq!(fs::read_to_string(&config).unwrap(), text);
}

#[test]
fn model_settings_are_selected_by_artifact_even_with_equal_display_names() {
    let dir = tempdir().unwrap();
    let first = dir.path().join("finance/Sales.bim");
    let other = dir.path().join("archive/Sales.bim");
    for path in [&first, &other] {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path,r#"{"name":"Sales","model":{"tables":[{"name":"Sales","measures":[{"name":"One","expression":"EVALUATEANDLOG(1)"}]}]}}"#).unwrap();
    }
    fs::write(dir.path().join("ripbi.toml"), "# root config\n").unwrap();
    let mut req = request(dir.path());
    req.path = Some(first.clone());
    set_ignore(&req, DEBUG, &IgnoreScope::Model(first), true).unwrap();
    assert_eq!(run(&req, &mut ()).unwrap().suppressed, 1);
    req.path = Some(other);
    let result = run(&req, &mut ()).unwrap();
    assert_eq!(result.suppressed, 0);
    assert!(result.findings.iter().any(|f| f.rule_id == DEBUG));
}

#[test]
fn importing_a_conflicting_pack_preserves_the_previous_policy() {
    let dir = tempdir().unwrap();
    let req = request(dir.path());
    let body = format!(
        r#"{{"version":1,"rules":[{{"id":"{DEBUG}","scope":"report","title":"Budget","severity":"warning","message":"Review","when":{{"field":"desktop_page_count","gt":0}}}}]}}"#
    );
    let pack = dir.path().join("team.json");
    fs::write(&pack, body).unwrap();
    let err = add_pack(&req, &pack).unwrap_err();
    assert!(err.to_string().contains("duplicate rule ID"), "{err}");
    assert!(!dir.path().join("ripbi.toml").exists());
}

#[test]
fn sibling_pack_and_model_settings_travel_with_the_project() {
    let dir = tempdir().unwrap();
    let checkout = dir.path().join("checkout");
    let project = checkout.join("reports");
    let shared = checkout.join("shared");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir(&shared).unwrap();
    fs::write(project.join("ripbi.toml"), "# report policy\n").unwrap();
    let pack = shared.join("quality.json");
    let model = shared.join("Finance.bim");
    fs::write(&pack, r#"{"version":1,"rules":[{"id":"TEAM_PAGES","scope":"report","title":"Pages","severity":"warning","message":"Review","when":{"field":"desktop_page_count","gt":10}}]}"#).unwrap();
    fs::write(&model, r#"{"name":"Finance","model":{"tables":[]}}"#).unwrap();
    let mut req = request(&project);
    req.path = Some(project);
    add_pack(&req, &pack).unwrap();
    let settings = set_ignore(&req, DEBUG, &IgnoreScope::Model(model), true).unwrap();
    let config: toml::Value = toml::from_str(&fs::read_to_string(settings).unwrap()).unwrap();
    assert_eq!(
        config["lint"]["packs"][0].as_str(),
        Some("../shared/quality.json")
    );
    assert_eq!(
        config["lint"]["models"]["../shared/Finance.bim"]["ignore"][0].as_str(),
        Some(DEBUG)
    );

    let relocated = dir.path().join("relocated");
    fs::rename(&checkout, &relocated).unwrap();
    let req = request(&relocated.join("reports"));
    let policy = policy::Policy::read(&req).unwrap();
    assert!(policy.descriptors().iter().any(|r| r.id == "TEAM_PAGES"));
    let model = relocated.join("shared/Finance.bim");
    assert!(
        policy
            .ignores_for(Some(&model))
            .iter()
            .any(|s| s.rule_id == DEBUG)
    );
}

#[test]
fn removing_an_absent_ignore_preserves_the_project() {
    let dir = tempdir().unwrap();
    let req = request(dir.path());
    let path = set_ignore(&req, DEBUG, &IgnoreScope::Project, false).unwrap();
    assert!(!path.exists());
    fs::write(&path, "# project settings\n").unwrap();
    set_ignore(&req, DEBUG, &IgnoreScope::Project, false).unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), "# project settings\n");
}

#[test]
fn sarif_preserves_annotation_and_external_suppressions() {
    let dir = tempdir().unwrap();
    let model = dir.path().join("model.bim");
    let model_data = serde_json::json!({"model": {"tables": [{
        "name": "Sales",
        "measures": [{
            "name": "Debug",
            "expression": "EVALUATEANDLOG(1)",
            "formatString": "0",
            "annotations": [{"name": "BestPracticeAnalyzer_IgnoreRules", "value": {"RuleIDs": [DEBUG]}}]
        }]
    }]}});
    fs::write(&model, model_data.to_string()).unwrap();
    let mut req = request(dir.path());
    req.path = Some(model);
    req.show_suppressed = true;
    req.ignore_rules.push(DEBUG.into());
    let outcome = run(&req, &mut ()).unwrap();
    assert_eq!(outcome.suppressed, 1);
    assert_eq!(outcome.exit_code(), 0);
    let mut buf = Vec::new();
    outcome.write_sarif(&mut buf).unwrap();
    let log: serde_json::Value = serde_json::from_slice(&buf).unwrap();
    let suppressed = &log["runs"][0]["results"][0]["suppressions"];
    assert_eq!(suppressed[0]["kind"], "inSource");
    assert_eq!(suppressed[0]["justification"], "object annotation");
    assert_eq!(suppressed[1]["kind"], "external");
}

#[test]
fn documented_pack_loads_and_report_budget_respects_the_boundary() {
    let guide = include_str!("../../../ripbi-cli/docs/lint.md").replace("\r\n", "\n");
    let yaml = guide
        .split_once("```yaml\n")
        .unwrap()
        .1
        .split_once("\n```")
        .unwrap()
        .0;
    let dir = tempdir().unwrap();
    let path = dir.path().join("team.yml");
    fs::write(&path, yaml).unwrap();
    let rule = &validate_pack(&path).unwrap().rules[0];
    let mut canvas = ReportModel {
        kind: ripbi_core::report::ReportKind::Pbir,
        ..Default::default()
    };
    let sample = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ripbi-cli/tests/fixtures/lint-project/Lint.Report");
    let page = ingest::report(&sample).unwrap().value.pages.remove(0);
    canvas.pages = vec![page.clone(); 10];
    canvas.mobile_pages = vec![page.clone()];
    assert!(lint::evaluate_report(rule, &canvas).findings.is_empty());
    canvas.pages.push(page);
    assert_eq!(lint::evaluate_report(rule, &canvas).findings.len(), 1);
}

#[test]
fn report_locations_follow_authored_ids_to_actual_files_and_archive_members() {
    let dir = tempdir().unwrap();
    let definition = dir.path().join("Canvas.Report/definition");
    let page = definition.join("pages/page-folder");
    let visual = page.join("visuals/visual-folder");
    fs::create_dir_all(&visual).unwrap();
    fs::write(
        definition.join("report.json"),
        r#"{"publicCustomVisuals":["Custom"]}"#,
    )
    .unwrap();
    fs::write(page.join("page.json"), r#"{"name":"page-id","height":730}"#).unwrap();
    fs::write(visual.join("visual.json"), r#"{"name":"visual-id","visual":{"visualType":"card","query":{"queryState":{"Category":{"showAll":true}}}}}"#).unwrap();
    let report = ingest::report(&definition).unwrap().value;
    let owner = Owner::Visual {
        page: "page-id".into(),
        visual: "visual-id".into(),
    };
    let id = "AVOID_SHOW_ITEMS_WITH_NO_DATA";
    let local = report_location(definition.parent().unwrap(), &report, &owner, id);
    assert_eq!(local.path, visual.join("visual.json"));
    let json: serde_json::Value = serde_json::from_slice(&fs::read(&local.path).unwrap()).unwrap();
    assert_eq!(
        json.pointer(local.pointer.as_deref().unwrap()),
        Some(&serde_json::Value::Bool(true))
    );
    let archive = dir.path().join("Canvas.pbit");
    let packed = report_location(&archive, &report, &owner, id);
    assert_eq!(packed.path, archive);
    assert_eq!(
        packed.member.as_deref(),
        Some("Report/definition/pages/page-folder/visuals/visual-folder/visual.json")
    );
    let custom = report_location(
        &definition,
        &report,
        &Owner::CustomVisual("Custom".into()),
        "REMOVE_UNUSED_CUSTOM_VISUALS",
    );
    assert_eq!(custom.path, definition.join("report.json"));
    assert_eq!(custom.pointer.as_deref(), Some("/publicCustomVisuals/0"));
}

#[test]
fn saved_profile_and_visual_budget_work_with_existing_project_policy() {
    let dir = tempdir().unwrap();
    let mut req = request(dir.path());
    fs::write(
        dir.path().join("ripbi.toml"),
        "# shared scan settings\n[scan]\nignore=['Test*']\n",
    )
    .unwrap();
    set_profile(&req, Profile::Essential).unwrap();
    let (active, rules) = rule_catalog(&req).unwrap();
    assert_eq!(active, Profile::Essential);
    assert_eq!(rules.iter().filter(|r| r.enabled).count(), 22);
    let visual = "REDUCE_VISUALS_ON_PAGE";
    set_visual_budget(&req, visual, 9).unwrap();
    req.profile = Some(Profile::Full);
    let budget = rule_catalog(&req)
        .unwrap()
        .1
        .into_iter()
        .find(|r| r.id == visual)
        .unwrap();
    assert_eq!((budget.enabled, budget.max_visuals), (true, Some(9)));
    assert!(set_visual_budget(&req, DEBUG, 3).is_err());
    let saved = fs::read_to_string(dir.path().join("ripbi.toml")).unwrap();
    assert!(saved.starts_with("# shared scan settings"));
    assert!(!saved.contains(DEBUG));
}

#[test]
fn object_rule_uses_authored_name_suppression_and_json_pointer() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("data.bim");
    let id = "TRIM_OBJECT_NAMES";
    let db = serde_json::json!({"model":{"tables":[{"name":"Sales","measures":[
        {"name":" Extra ","expression":"1","annotations":[{"name":"BestPracticeAnalyzer_IgnoreRules","value":{"RuleIDs":[id]}}]},
        {"name":"Other","expression":"2"}
    ]}]}});
    fs::write(&path, db.to_string()).unwrap();
    let mut req = request(dir.path());
    req.path = Some(path.clone());
    req.profile = Some(Profile::Full);
    req.show_suppressed = true;
    let out = run(&req, &mut ()).unwrap();
    let hits: Vec<_> = out.findings.iter().filter(|f| f.rule_id == id).collect();
    assert_eq!(hits.len(), 1);
    let f = hits[0];
    assert_eq!(f.suppressions, ["object annotation"]);
    assert_eq!(f.location.path, path);
    let pointer = f.location.pointer.as_ref().unwrap();
    assert_eq!(db.pointer(pointer).unwrap()["name"], " Extra ");
}

#[test]
fn custom_only_configuration_ignores_bundled_profiles() {
    let dir = tempdir().unwrap();
    let mut req = request(dir.path());
    let pack = dir.path().join("rules.json");
    fs::write(&pack,r#"{"version":1,"rules":[{"id":"CUSTOM","title":"Økonomi","scope":"report","severity":"warning","message":"Review","when":{"field":"desktop_page_count","gt":10}}]}"#).unwrap();
    fs::write(
        dir.path().join("ripbi.toml"),
        "[lint]\ndefaults=false\npacks=['rules.json']\n",
    )
    .unwrap();
    for p in [Profile::Minimal, Profile::Essential, Profile::Full] {
        req.profile = Some(p);
        let rules = rules(&req).unwrap();
        assert_eq!(rules.len(), 1);
        assert!(rules[0].enabled && rules[0].profile.is_none());
        let filter = RuleFilter {
            search: "  øKONomi\tRULES.JSON report custom ".into(),
            ..Default::default()
        };
        assert!(filter.matches(&rules[0]));
    }
}
