//! Storage and relationship settings survive ingestion without enabling lint.
use ripbi_core::{PartitionMode, SecurityFilter, ingest::semantic_model, model::CrossFilter};
use std::fs;

#[test]
fn tmdl_and_bim_agree_on_inheritance_overrides_and_security() {
    let dir = tempfile::tempdir().unwrap();
    let definition = dir.path().join("definition");
    fs::create_dir_all(definition.join("tables")).unwrap();
    fs::write(
        definition.join("model.tmdl"),
        "model Model\n\tdefaultMode: directQuery\n",
    )
    .unwrap();
    fs::write(definition.join("tables/A.tmdl"), "table A\n\tcolumn Key\n\tpartition P = m\n\t\tsource = 1\n\tpartition Q = m\n\t\tmode: dual\n\t\tsource = 2\n").unwrap();
    fs::write(definition.join("tables/B.tmdl"), "table B\n\tcolumn Key\n").unwrap();
    fs::write(definition.join("relationships.tmdl"), "relationship R\n\tfromColumn: A.Key\n\ttoColumn: B.Key\n\tsecurityFilteringBehavior: bothDirections\n\trelyOnReferentialIntegrity\n").unwrap();
    let bim = dir.path().join("model.bim");
    fs::write(&bim, r#"{"model":{"defaultMode":"DirectQuery","tables":[
        {"name":"A","columns":[{"name":"Key"}],"partitions":[
            {"name":"P","mode":"default","source":{"type":"m","expression":"1"}},
            {"name":"Q","mode":"Dual","source":{"type":"m","expression":"2"}}]},
        {"name":"B","columns":[{"name":"Key"}]}],
        "relationships":[{"name":"R","fromTable":"A","fromColumn":"Key","toTable":"B","toColumn":"Key",
            "securityFilteringBehavior":"BothDirections","relyOnReferentialIntegrity":true}]}}"#).unwrap();
    for path in [definition, bim] {
        let parsed = semantic_model(&path).unwrap();
        assert!(parsed.skips.is_empty(), "{:?}", parsed.skips);
        let db = parsed.value;
        let parts = &db.tables[0].partitions;
        assert_eq!(parts[0].mode, PartitionMode::Default);
        assert_eq!(parts[0].effective_mode(&db), &PartitionMode::DirectQuery);
        assert_eq!(parts[1].effective_mode(&db), &PartitionMode::Dual);
        let rel = &db.relationships[0];
        assert_eq!(rel.filtering.cross_filter, CrossFilter::Single);
        assert_eq!(rel.security_filter, SecurityFilter::Both);
        assert!(rel.rely_on_referential_integrity);
    }
}

#[test]
fn missing_and_unknown_settings_are_distinct() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("model.bim");
    fs::write(
        &path,
        r#"{"model":{"tables":[{"name":"A","partitions":[
        {"name":"P","source":{"type":"m","expression":"1"}},
        {"name":"Q","mode":"Future","source":{"type":"entity"}},
        {"name":"S","mode":"push","source":{"type":"query","query":"select 1"}}]}],
        "relationships":[{},{"securityFilteringBehavior":"Future"}]}}"#,
    )
    .unwrap();
    let db = semantic_model(&path).unwrap().value;
    let parts = &db.tables[0].partitions;
    assert_eq!(parts[0].effective_mode(&db), &PartitionMode::Import);
    assert_eq!(
        parts[1].effective_mode(&db),
        &PartitionMode::Other("Future".into())
    );
    assert_eq!(parts[2].mode, PartitionMode::Push);
    assert_eq!(db.relationships[0].security_filter, SecurityFilter::Single);
    assert!(!db.relationships[0].rely_on_referential_integrity);
    assert_eq!(
        db.relationships[1].security_filter,
        SecurityFilter::Other("Future".into())
    );
}
