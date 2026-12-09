//! Check structural BPA facts at each reader boundary, including the ABF catalog.
#[expect(dead_code, reason = "only the ABF builder is used by this test")]
mod common;

use common::{Backup, decoded_backup, metadata_db};
use ripbi_core::{
    ingest,
    lint::{CoverageStatus, curated_rules, evaluate_model},
};
use std::fs;

#[test]
fn data_sources_roles_perspectives_and_statistics_agree_across_formats() {
    let dir = tempfile::tempdir().unwrap();
    let tmdl = dir.path().join("definition");
    fs::create_dir_all(tmdl.join("perspectives")).unwrap();
    fs::create_dir_all(tmdl.join("tables")).unwrap();
    fs::write(
        tmdl.join("model.tmdl"),
        "model Model\nref table Sales\nref table Product\n",
    )
    .unwrap();
    fs::write(tmdl.join("tables/Sales.tmdl"),"table Sales\n\tcolumn ProductKey\n\t\tdataType: string\n\tpartition Sales = query\n\t\tsource\n\t\t\tquery = SELECT 1\n\t\t\tdataSource: DW\n\tannotation Vertipaq_RowCount = 25000001\n").unwrap();
    fs::write(
        tmdl.join("tables/Product.tmdl"),
        "table Product\n\tcolumn Key\n\t\tdataType: int64\n",
    )
    .unwrap();
    fs::write(tmdl.join("relationships.tmdl"),"relationship rel-1\n\tfromColumn: Sales.ProductKey\n\ttoColumn: Product.Key\n\tannotation Vertipaq_RIViolationInvalidRows = 1\n").unwrap();
    fs::write(tmdl.join("dataSources.tmdl"), "dataSource DW\n").unwrap();
    fs::write(tmdl.join("perspectives/Empty.tmdl"), "perspective Empty\n").unwrap();
    fs::write(tmdl.join("security.tmdl"), "role Reader\n").unwrap();
    let bim = dir.path().join("model.bim");
    fs::write(&bim,r#"{"model":{"tables":[{"name":"Sales","columns":[{"name":"ProductKey","dataType":"string"}],"partitions":[{"name":"Sales","source":{"type":"query","query":"SELECT 1","dataSource":"DW"}}],"annotations":[{"name":"Vertipaq_RowCount","value":"25000001"}]},{"name":"Product","columns":[{"name":"Key","dataType":"int64"}]}],"dataSources":[{"name":"DW","type":"structured"}],"perspectives":[{"name":"Empty"}],"roles":[{"name":"Reader"}],"relationships":[{"name":"rel-1","fromTable":"Sales","fromColumn":"ProductKey","toTable":"Product","toColumn":"Key","annotations":[{"name":"Vertipaq_RIViolationInvalidRows","value":"1"}]}]}}"#).unwrap();
    let db = metadata_db(
        r#"
        ALTER TABLE "Column" ADD COLUMN ExplicitDataType INTEGER;
        UPDATE "Column" SET ExplicitDataType = CASE WHEN ID=12 THEN 2 ELSE 6 END;
        ALTER TABLE "Partition" ADD COLUMN DataSourceID INTEGER;
        UPDATE "Partition" SET Type=1, DataSourceID=201, QueryDefinition='SELECT 1' WHERE ID=17;
        CREATE TABLE DataSource (ID INTEGER,Name TEXT,Type INTEGER);
        INSERT INTO DataSource VALUES(201,'DW',2);
        CREATE TABLE Perspective (ID INTEGER,Name TEXT);
        INSERT INTO Perspective VALUES(301,'Empty');
        CREATE TABLE PerspectiveTable (ID INTEGER, PerspectiveID INTEGER);
        CREATE TABLE RoleMembership (ID INTEGER, RoleID INTEGER);
        CREATE TABLE Annotation (ID INTEGER,ObjectID INTEGER,ObjectType INTEGER,Name TEXT,Value TEXT);
        INSERT INTO Annotation VALUES(401,10,3,'Vertipaq_RowCount','25000001'),(402,50,7,'Vertipaq_RIViolationInvalidRows','1');
    "#,
    );
    let abf = dir.path().join("model.abf");
    fs::write(&abf, decoded_backup(&db, &Backup::default())).unwrap();
    let rules = curated_rules();
    for path in [tmdl, bim, abf] {
        let model = ingest::semantic_model_for_lint(&path).unwrap().value;
        for (id, owner) in [
            (
                "AVOID_STRUCTURED_DATA_SOURCES_WITH_PROVIDER_PARTITIONS",
                "partition 'Sales'[Sales]",
            ),
            ("REMOVE_ROLES_WITH_NO_MEMBERS", "role 'Reader'"),
            ("PERSPECTIVES_WITH_NO_OBJECTS", "Perspective 'Empty'"),
            (
                "RELATIONSHIP_COLUMNS_SAME_DATA_TYPE",
                "relationship 'Sales'[ProductKey] -> 'Product'[Key]",
            ),
            (
                "FIX_REFERENTIAL_INTEGRITY_VIOLATIONS",
                "relationship 'Sales'[ProductKey] -> 'Product'[Key]",
            ),
            ("LARGE_TABLES_SHOULD_BE_PARTITIONED", "table 'Sales'"),
        ] {
            let rule = rules.iter().find(|r| r.id == id).unwrap();
            let r = evaluate_model(rule, &model);
            assert_eq!(
                r.findings
                    .iter()
                    .map(|h| h.owner.to_string())
                    .collect::<Vec<_>>(),
                [owner],
                "{path:?} {id}"
            );
            if id != "LARGE_TABLES_SHOULD_BE_PARTITIONED" {
                assert_eq!(r.status, CoverageStatus::Evaluated, "{path:?} {id}");
            }
        }
    }
}

#[test]
fn an_unreadable_perspective_only_affects_lint_ingestion() {
    let dir = tempfile::tempdir().unwrap();
    let definition = dir.path().join("definition");
    fs::create_dir_all(definition.join("perspectives")).unwrap();
    fs::write(definition.join("model.tmdl"), "model Sales\n").unwrap();
    fs::write(definition.join("perspectives/Broken.tmdl"), "= broken\n").unwrap();
    assert!(
        ingest::semantic_model(&definition)
            .unwrap()
            .value
            .bpa_objects
            .is_empty()
    );
    let error = ingest::semantic_model_for_lint(&definition).unwrap_err();
    assert!(error.to_string().contains("Broken.tmdl"), "{error}");
}
