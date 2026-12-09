//! Small UTF-16 Layout archives derived from the structure of the public
//! pbixray `old-Retail-Analysis-Sample-PBIX.pbix` (MIT licensed).

use std::path::PathBuf;

use ripbi_core::identity::NameKey;
use ripbi_core::ingest::{SkipKind, report, semantic_model};
use ripbi_core::model::PartitionSource;
use ripbi_core::report::FieldTarget;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/legacy")
        .join(name)
}

#[test]
fn legacy_layout_keeps_unknown_visual_textbox_and_visual_calculation_fields() {
    let parsed = report(&fixture("legacy-layout.pbix")).unwrap();
    assert_eq!(parsed.value.pages.len(), 1);
    assert_eq!(parsed.value.pages[0].visuals.len(), 3);
    assert_eq!(parsed.value.pages[0].visuals[0].visual_type, "futureVisual");
    let shape = &parsed.value.pages[0].visuals[0].calculations;
    assert_eq!(
        shape.expressions,
        [(
            "VisualCalc".into(),
            "SUM('Sales'[Quantity]) + [Amount]".into()
        )]
    );
    assert!(!shape.complete);
    assert_eq!(parsed.skips.len(), 2);
    assert!(
        parsed
            .skips
            .iter()
            .any(|notice| notice.kind == SkipKind::UnknownObject)
    );
    assert!(
        parsed
            .skips
            .iter()
            .any(|notice| notice.kind == SkipKind::MalformedValue)
    );

    let bindings = parsed.value.bindings();
    let written: Vec<_> = bindings
        .iter()
        .map(|binding| binding.target.to_string())
        .collect();
    for expected in [
        "'Sales'[Region]",
        "'Sales'[Amount]",
        "'Sales'[Quantity]",
        "'Sales'[Profit]",
        "'Sales'[Caption]",
    ] {
        assert!(
            written.iter().any(|field| field == expected),
            "missing {expected}: {written:?}"
        );
    }
    assert!(bindings.iter().any(|binding| {
        binding
            .visual
            .is_some_and(|visual| visual.as_str() == "TextBox")
            && binding.target.to_string() == "'Sales'[Caption]"
    }));
}

/// Issue #126: legacy prototype queries bind hierarchy levels through a
/// `From` alias (`SourceRef.Source`), which must resolve to the hierarchy.
#[test]
fn legacy_layout_resolves_aliased_hierarchy_bindings() {
    let parsed = report(&fixture("hierarchy-alias.pbix")).unwrap();
    assert!(parsed.skips.is_empty(), "{:?}", parsed.skips);
    let bindings = parsed.value.bindings();
    let targets: Vec<FieldTarget> = bindings
        .iter()
        .map(|binding| binding.target.clone())
        .collect();
    let level = |table: &str, hierarchy: &str, level: &str, via: Option<(&str, &str)>| {
        FieldTarget::HierarchyLevel {
            table: NameKey::new(table),
            hierarchy: NameKey::new(hierarchy),
            level: NameKey::new(level),
            via_column: via.map(|(column, _)| NameKey::new(column)),
            via_variation: via.map(|(_, name)| NameKey::new(name)),
        }
    };
    for expected in [
        level("Accounts", "Street Hierarchy", "State or Province", None),
        level(
            "Date",
            "Date Hierarchy",
            "Year",
            Some(("Date", "Variation")),
        ),
    ] {
        assert!(
            targets.contains(&expected),
            "missing {expected}: {targets:?}"
        );
    }
    assert!(
        targets
            .iter()
            .any(|target| target.to_string() == "'Accounts'[Sales Hierarchy]"),
        "{targets:?}"
    );
}

#[test]
fn missing_m_fails_with_a_coverage_error() {
    let error = semantic_model(&fixture("missing-m.pbit")).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("incomplete M expression coverage")
    );
}

#[test]
fn datamashup_recovers_partition_and_shared_m() {
    let model = semantic_model(&fixture("mashup-fallback.pbit"))
        .unwrap()
        .value;
    assert!(matches!(&model.tables[0].partitions[0].source,
        PartitionSource::M { expression } if expression.contains("Parameter")));
    assert_eq!(model.expressions.len(), 2);
    assert!(
        model
            .expressions
            .iter()
            .any(|item| item.name == "Parameter" && item.expression == "42")
    );
    assert!(
        model
            .expressions
            .iter()
            .any(|item| item.name == "Helper" && item.expression.starts_with("#table"))
    );
}

#[test]
fn malformed_archive_returns_an_error() {
    assert!(report(&fixture("layout-source.json")).is_err());
}

#[test]
fn model_archive_is_detected_by_contents_even_with_a_pbix_extension() {
    let path = std::env::temp_dir().join(format!(
        "ripbi-schema-{}-{}.pbix",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::copy(fixture("mashup-fallback.pbit"), &path).unwrap();
    let result = semantic_model(&path);
    std::fs::remove_file(&path).unwrap();
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn thin_report_pbix_has_no_embedded_model() {
    let error = semantic_model(&fixture("modern-report.pbix")).unwrap_err();
    assert!(
        error.to_string().contains("no embedded semantic model"),
        "{error}"
    );
}

/// A `.Report` folder without `definition/` (saved without the PBIR preview,
/// or exported by the service as `PBIR-Legacy`) carries the Layout document
/// as its root `report.json`, in UTF-8. It parses as a legacy Layout, not as
/// a PBIR `report.json` with no pages.
#[test]
fn a_legacy_report_folder_parses_its_layout() {
    use std::io::Read;

    let mut zip =
        zip::ZipArchive::new(std::fs::File::open(fixture("legacy-layout.pbix")).unwrap()).unwrap();
    let mut utf16 = Vec::new();
    zip.by_name("Report/Layout")
        .unwrap()
        .read_to_end(&mut utf16)
        .unwrap();
    let units: Vec<u16> = utf16
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    let layout = String::from_utf16(&units).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let item = dir.path().join("Sales.Report");
    std::fs::create_dir(&item).unwrap();
    std::fs::write(
        item.join("report.json"),
        layout.trim_start_matches('\u{feff}'),
    )
    .unwrap();
    std::fs::write(
        item.join("definition.pbir"),
        r#"{"version":"1.0","datasetReference":{"byPath":{"path":"../Sales.SemanticModel"}}}"#,
    )
    .unwrap();
    std::fs::write(
        item.join(".platform"),
        r#"{"metadata":{"type":"Report","displayName":"Sales"}}"#,
    )
    .unwrap();

    let parsed = report(&item).unwrap();
    assert!(
        !parsed
            .skips
            .iter()
            .any(|notice| notice.kind == SkipKind::UnknownProperty),
        "{:?}",
        parsed.skips
    );
    assert_eq!(parsed.value.name.as_deref(), Some("Sales"));
    assert_eq!(
        parsed.value.dataset,
        ripbi_core::report::DatasetReference::ByPath {
            path: "../Sales.SemanticModel".to_string()
        }
    );
    assert_eq!(parsed.value.pages.len(), 1);
    assert_eq!(parsed.value.pages[0].visuals.len(), 3);
    assert!(
        parsed
            .value
            .bindings()
            .iter()
            .any(|binding| binding.target.to_string() == "'Sales'[Amount]")
    );
}

#[test]
fn legacy_page_config_counts_only_enabled_change_detection() {
    let dir = tempfile::tempdir().unwrap();
    let config = |show, mode| {
        serde_json::json!({"objects":{"pageRefresh":[{"properties":{
            "show":{"expr":{"Literal":{"Value":show}}},
            "refreshType":{"expr":{"Literal":{"Value":mode}}}
        }}]}})
        .to_string()
    };
    let layout = serde_json::json!({"sections":[
        {"name":"Enabled", "config":config("true", "'CDM'")},
        {"name":"Disabled", "config":config("false", "'CDM'")},
        {"name":"OtherMode", "config":config("true", "'APR'")}
    ]});
    std::fs::write(dir.path().join("report.json"), layout.to_string()).unwrap();
    let parsed = report(dir.path()).unwrap();
    let bindings = parsed.value.bindings();
    assert_eq!(bindings.len(), 1);
    assert_eq!(
        bindings[0].kind,
        ripbi_core::report::BindingKind::PageRefreshChangeDetection
    );
    assert_eq!(bindings[0].page.unwrap().as_str(), "Enabled");
}
