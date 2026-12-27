//! Fixture tests for TMDL ingestion: a golden model parsed exactly, and
//! resilience fixtures asserting both directions — drift parses *and* is
//! noticed, deliberately-unmodeled metadata stays silent.
//!
//! The golden fixture is valid TMDL, not just text this parser accepts: it
//! loads in the Analysis Services engine (verified with `tomix-cli`'s
//! `tx load`). When editing it, re-validate — the engine is the authority on
//! spellings the samples never exercise (KPI expressions, detail rows,
//! calculation-group selection expressions, `relatedColumnDetails`).

use std::path::PathBuf;

use ripbi_core::ingest::{SkipKind, semantic_model};
use ripbi_core::model::{
    CalculationGroup, CalculationItem, Column, ColumnKind, ColumnPermission, DaxExpressionKind,
    Hierarchy, HierarchyLevel, Kpi, Measure, MetadataPermission, Partition, PartitionSource,
    Relationship, Role, SharedExpression, Table, TablePermission, TabularDatabase,
};
use ripbi_core::{NameKey, ObjectId};

fn fixture(groups: &[&str]) -> PathBuf {
    let mut path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("tmdl");
    for group in groups {
        path.push(group);
    }
    path
}

/// The `Mini` golden model, hand-built: what `Mini.SemanticModel` must parse
/// into, field for field.
fn golden_database() -> TabularDatabase {
    TabularDatabase {
        compatibility_level: None,
        default_mode: ripbi_core::PartitionMode::Import,
        bpa_objects: Default::default(),
        bpa_ignored_rules: Vec::new(),
        name: Some("Mini".to_string()),
        storage_bytes: None,
        tables: vec![
            Table {
                name: "Sales".to_string(),
                lineage: ripbi_core::model::LineageTags { tag: Some("11111111-1111-1111-1111-111111111111".into()), source:None },
                columns: vec![
                    Column {
                        name: "SalesOrderLineKey".to_string(),
                        lineage: ripbi_core::model::LineageTags { tag: Some("33333333-3333-3333-3333-333333333333".into()), source:None },
                        source_column: Some("SalesOrderLineKey".to_owned()),
                        kind: ColumnKind::Data,
                        is_hidden: true,
                        ..Default::default()
                    },
                    Column {
                        name: "Sales Amount".to_string(),
                        lineage: ripbi_core::model::LineageTags { tag: Some("44444444-4444-4444-4444-444444444444".into()), source:None },
                        source_column: Some("Sales Amount".to_owned()),
                        kind: ColumnKind::Data,
                        group_by_columns: vec!["SalesOrderLineKey".to_string()],
                        ..Default::default()
                    },
                    Column {
                        name: "Margin %".to_string(),
                        lineage: ripbi_core::model::LineageTags { tag: Some("55555555-5555-5555-5555-555555555555".into()), source:None },
                        kind: ColumnKind::Calculated {
                            expression: "DIVIDE([Sales Amount], 10)".to_string(),
                        },
                        sort_by_column: Some("Sales Amount".to_string()),
                        ..Default::default()
                    },
                    Column {
                        name: "Supplier Phone".to_string(),
                        lineage: ripbi_core::model::LineageTags { tag: Some("eeeeeeee-eeee-eeee-eeee-eeeeeeeeeeee".into()), source:None },
                        source_column: Some("Supplier Phone".to_owned()),
                        kind: ColumnKind::Data,
                        ..Default::default()
                    },
                    Column {
                        name: "DueDateKey".to_string(),
                        lineage: ripbi_core::model::LineageTags { tag: Some("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb".into()), source:None },
                        source_column: Some("DueDateKey".to_owned()),
                        kind: ColumnKind::Data,
                        is_hidden: true,
                        ..Default::default()
                    },
                    Column {
                        name: "YearNum".to_string(),
                        lineage: ripbi_core::model::LineageTags { tag: Some("cccccccc-cccc-cccc-cccc-cccccccccccc".into()), source:None },
                        source_column: Some("YearNum".to_owned()),
                        kind: ColumnKind::Data,
                        ..Default::default()
                    },
                    Column {
                        name: "Month Name".to_string(),
                        lineage: ripbi_core::model::LineageTags { tag: Some("dddddddd-dddd-dddd-dddd-dddddddddddd".into()), source:None },
                        source_column: Some("Month Name".to_owned()),
                        kind: ColumnKind::Data,
                        ..Default::default()
                    },
                ],
                measures: vec![
                    Measure {
                        name: "Sales".to_string(),
                        lineage: ripbi_core::model::LineageTags { tag: Some("22222222-2222-2222-2222-222222222222".into()), source:None },
                        expression: "SUM('Sales'[Sales Amount])".to_string(),
                        ..Default::default()
                    },
                    Measure {
                        lineage: Default::default(),
                        is_change_detection_measure: false,
                        incomplete_expression: false,
                        unknown_visibility: false,
                        bpa_ignored_rules: Vec::new(),
                        keep: None,
                        name: "Growth %".to_string(),
                        expression: "VAR prior = CALCULATE([Sales], DATEADD('Date'[Date], -1, YEAR))\nRETURN DIVIDE([Sales] - prior, prior)".to_string(),
                        is_hidden: true,
                        format_string_expression: Some("\"0.0%;-0.0%;0.0%\"".to_string()),
                        detail_rows_expression: Some(
                            "SELECTCOLUMNS('Sales', \"Key\", [SalesOrderLineKey])".to_string(),
                        ),
                        kpi: Some(Kpi {
                            target_expression: Some("[Sales Budget]".to_string()),
                            status_expression: Some("IF([Sales] > [Sales Budget], 1, -1)".to_string()),
                            trend_expression: Some("[Sales] - [Sales Budget]".to_string()),
                        }),
                    },
                ],
                partitions: vec![Partition {
                    mode: ripbi_core::PartitionMode::Import,
                    name: "Sales-ab12cd34".to_string(),
                    source: PartitionSource::M {
                        expression: "let\n    Source = Excel.Workbook(File.Contents(\"C:\\Data\\Mini.xlsx\"), null, true),\n\n    Sales_Table = Source{[Item=\"Sales\",Kind=\"Table\"]}[Data]\nin\n    Sales_Table".to_string(),
                    },
                }],
                hierarchies: vec![Hierarchy {
                    keep: None,
                    name: "Fiscal".to_string(),
                    levels: vec![
                        HierarchyLevel {
                            name: "Year".to_string(),
                            column: "YearNum".to_string(),
                        },
                        HierarchyLevel {
                            name: "Month Name".to_string(),
                            column: "Month Name".to_string(),
                        },
                    ],
                    is_hidden: false,
                }],
                detail_rows_expression: Some(
                    "SELECTCOLUMNS('Sales', \"Key\", [SalesOrderLineKey])".to_string(),
                ),
                ..Default::default()
            },
            Table {
                name: "Sales Order".to_string(),
                lineage: ripbi_core::model::LineageTags { tag: Some("88888888-8888-8888-8888-888888888888".into()), source:None },
                columns: vec![
                    Column {
                        name: "SalesOrder".to_string(),
                        source_column: Some("SalesOrder".to_owned()),
                        kind: ColumnKind::Data,
                        ..Default::default()
                    },
                    Column {
                        name: "SalesOrderLineKey".to_string(),
                        source_column: Some("SalesOrderLineKey".to_owned()),
                        kind: ColumnKind::Data,
                        is_hidden: true,
                        ..Default::default()
                    },
                    Column {
                        name: "DueDateKey".to_string(),
                        source_column: Some("DueDateKey".to_owned()),
                        kind: ColumnKind::Data,
                        is_hidden: true,
                        ..Default::default()
                    },
                    Column {
                        name: "It's quoted".to_string(),
                        source_column: Some("Quoted".to_owned()),
                        kind: ColumnKind::Data,
                        ..Default::default()
                    },
                ],
                partitions: vec![Partition {
                    mode: ripbi_core::PartitionMode::Import,
                    name: "SalesOrder-cd34ef56".to_string(),
                    source: PartitionSource::M {
                        expression: "Sql.Database(\"server\", \"db\")".to_string(),
                    },
                }],
                ..Default::default()
            },
            Table {
                name: "Time Intelligence".to_string(),
                lineage: ripbi_core::model::LineageTags { tag: Some("99999999-9999-9999-9999-999999999999".into()), source:None },
                columns: vec![Column {
                    name: "Time Intelligence".to_string(),
                    lineage: ripbi_core::model::LineageTags { tag: Some("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa".into()), source:None },
                    kind: ColumnKind::Data,
                    ..Default::default()
                }],
                calculation_group: Some(CalculationGroup {
                    incomplete_items: false,
                    items: vec![
                        CalculationItem {
                            keep: None,
                            name: "Current".to_string(),
                            expression: "SELECTEDMEASURE()".to_string(),
                            format_string_expression: None,
                        },
                        CalculationItem {
                            keep: None,
                            name: "YoY %".to_string(),
                            expression: "DIVIDE(SELECTEDMEASURE(), CALCULATE(SELECTEDMEASURE(), SAMEPERIODLASTYEAR('Date'[Date])))".to_string(),
                            format_string_expression: Some("\"0%;-0%;0%\"".to_string()),
                        },
                    ],
                    no_selection_expression: Some("SELECTEDMEASURE()".to_string()),
                    no_selection_format_string_expression: Some(
                        "SELECTEDMEASUREFORMATSTRING()".to_string(),
                    ),
                    multiple_or_empty_selection_expression: Some(
                        "ERROR(\"Pick exactly one\")".to_string(),
                    ),
                    multiple_or_empty_selection_format_string_expression: Some(
                        "\"General\"".to_string(),
                    ),
                }),
                partitions: vec![Partition {
                    mode: Default::default(),
                    name: "Partition_Time Intelligence".to_string(),
                    source: PartitionSource::Other {
                        kind: Some("calculationGroup".to_string()),
                    },
                }],
                ..Default::default()
            },
        ],
        relationships: vec![
            Relationship {
                security_filter: ripbi_core::SecurityFilter::Single,
                rely_on_referential_integrity: false,
                keep: None,
                name: Some("00000000-0000-0000-0000-000000000001".to_string()),
                from_table: "Sales".to_string(),
                from_column: "SalesOrderLineKey".to_string(),
                to_table: "Sales Order".to_string(),
                to_column: "SalesOrderLineKey".to_string(),
                is_active: true,
                filtering: Default::default(),
                storage: None,
            },
            Relationship {
                security_filter: ripbi_core::SecurityFilter::Single,
                rely_on_referential_integrity: false,
                keep: None,
                name: Some("00000000-0000-0000-0000-000000000002".to_string()),
                from_table: "Sales Order".to_string(),
                from_column: "SalesOrder".to_string(),
                to_table: "Sales".to_string(),
                to_column: "SalesOrderLineKey".to_string(),
                // Two active relationships between the same table pair are an
                // ambiguous path — the engine rejects them at save time
                // (PFE_XL_USERELATIONSHIP_AMBIGUOUS_PATH), so the second
                // relationship on the pair must stay inactive.
                is_active: false,
                // `crossFilteringBehavior: bothDirections`.
                filtering: ripbi_core::model::RelationshipFiltering {
                    from: ripbi_core::model::Cardinality::One,
                    cross_filter: ripbi_core::model::CrossFilter::Both,
                    ..Default::default()
                },
                storage: None,
            },
            Relationship {
                security_filter: ripbi_core::SecurityFilter::Single,
                rely_on_referential_integrity: false,
                keep: None,
                name: Some("00000000-0000-0000-0000-000000000003".to_string()),
                from_table: "Sales".to_string(),
                from_column: "DueDateKey".to_string(),
                to_table: "Sales Order".to_string(),
                to_column: "DueDateKey".to_string(),
                is_active: false,
                filtering: Default::default(),
                storage: None,
            },
        ],
        roles: vec![Role {
            name: "Administrators".to_string(),
            table_permissions: vec![
                TablePermission {
                    table: "Sales".to_string(),
                    filter_expression: Some("FILTER('Sales', [Sales Amount] > 0)".to_string()),
                },
                TablePermission {
                    table: "Sales Order".to_string(),
                    filter_expression: None,
                },
            ],
            column_permissions: vec![ColumnPermission {
                table: "Sales".to_string(),
                column: "Supplier Phone".to_string(),
                metadata_permission: Some(MetadataPermission::Denied),
            }],
        }],
        expressions: vec![
            SharedExpression {
                name: "ServerName".to_string(),
                expression: "\"localhost\"".to_string(),
                ..Default::default()
            },
            SharedExpression {
                name: "Calendar".to_string(),
                expression: "let\n    StartDate = #date(2024, 1, 1),\n    EndDate = #date(2024, 12, 31)\nin\n    {StartDate, EndDate}".to_string(),
                ..Default::default()
            },
        ],
        functions: Vec::new(),
    }
}

#[test]
fn golden_model_parses_exactly_with_no_skips() {
    let ingested =
        semantic_model(&fixture(&["golden", "Mini.SemanticModel"])).expect("golden fixture parses");

    assert_eq!(ingested.value, golden_database());
    assert!(
        ingested.skips.is_empty(),
        "deliberately-unmodeled metadata must be silent: {:#?}",
        ingested.skips
    );
}

#[test]
fn accepts_the_definition_folder_directly() {
    let item = fixture(&["golden", "Mini.SemanticModel"]);
    let direct = semantic_model(&item.join("definition")).expect("definition/ parses");
    let via_item = semantic_model(&item).expect("item folder parses");

    assert_eq!(direct.value, via_item.value);
    // `.platform` is still found beside the definition folder.
    assert_eq!(direct.value.name.as_deref(), Some("Mini"));
}

#[test]
fn rejects_a_folder_that_is_not_a_semantic_model() {
    let error = semantic_model(&fixture(&["golden"]));
    assert!(error.is_err(), "the fixtures root has no definition/");
}

/// Real Desktop models organize Power Query into query groups: block
/// declarations in model.tmdl plus `queryGroup:` properties on expressions and
/// partitions, and newer tables carry `excludeFromModelRefresh`. All
/// organizational metadata — parsed cleanly, noticed never.
#[test]
fn query_groups_and_refresh_flags_stay_silent() {
    let ingested = semantic_model(&fixture(&["resilience", "query-groups"]))
        .expect("query-group metadata must not fail the parse");

    assert_eq!(ingested.value.tables.len(), 1);
    assert_eq!(ingested.value.tables[0].name, "Sales");
    assert_eq!(ingested.value.tables[0].columns.len(), 1);
    assert_eq!(ingested.value.expressions.len(), 1);
    assert_eq!(ingested.value.expressions[0].name, "e_Nav");

    assert!(
        ingested.skips.is_empty(),
        "organizational metadata must be silent: {:#?}",
        ingested.skips
    );
}

#[test]
fn unknown_property_parses_and_is_noticed_once() {
    let ingested = semantic_model(&fixture(&["resilience", "unknown-property"]))
        .expect("drift must not fail the parse");

    assert_eq!(ingested.value.tables.len(), 1);
    assert_eq!(ingested.value.tables[0].name, "Sales");
    assert_eq!(ingested.value.tables[0].columns[0].name, "Amount");

    assert_eq!(ingested.skips.len(), 1);
    let skip = &ingested.skips[0];
    assert_eq!(skip.kind, SkipKind::UnknownProperty);
    assert_eq!(skip.location.as_deref(), Some("line 7"));
    assert!(skip.detail.contains("aiHint"), "{}", skip.detail);
    assert_eq!(
        skip.path.file_name().and_then(|n| n.to_str()),
        Some("Sales.tmdl")
    );
}

#[test]
fn unknown_object_block_parses_and_is_noticed_once() {
    let ingested = semantic_model(&fixture(&["resilience", "unknown-object"]))
        .expect("drift must not fail the parse");

    assert_eq!(ingested.value.tables.len(), 1);

    assert_eq!(ingested.skips.len(), 1);
    let skip = &ingested.skips[0];
    assert_eq!(skip.kind, SkipKind::UnknownObject);
    assert_eq!(skip.location.as_deref(), Some("line 1"));
    assert!(skip.detail.contains("group"), "{}", skip.detail);
    assert_eq!(
        skip.path.file_name().and_then(|n| n.to_str()),
        Some("extras.tmdl")
    );
}

#[test]
fn malformed_relationship_is_dropped_and_noticed() {
    let ingested = semantic_model(&fixture(&["resilience", "malformed-relationship"]))
        .expect("drift must not fail the parse");

    assert!(
        ingested.value.relationships.is_empty(),
        "the unreadable relationship must not reach the AST"
    );
    assert_eq!(ingested.skips.len(), 1);
    assert_eq!(ingested.skips[0].kind, SkipKind::MalformedValue);
    assert_eq!(ingested.skips[0].location.as_deref(), Some("line 1"));
}

/// The incremental-refresh fixture: `Change Detector` is referenced by the
/// policy's polling expression alone, and RangeStart/RangeEnd by its source
/// expression alone. Were the policy not parsed, all three would read as
/// ordinary orphans (issue #53).
#[test]
fn incremental_refresh_policy_parses_with_both_expressions() {
    let ingested = semantic_model(&fixture(&[
        "incremental-refresh",
        "Incremental.SemanticModel",
    ]))
    .expect("the policy fixture parses");

    assert!(
        ingested.skips.is_empty(),
        "policy vocabulary must not be flagged as drift: {:#?}",
        ingested.skips
    );

    let table = &ingested.value.tables[0];
    let policy = table.refresh_policy.as_ref().expect("policy is parsed");
    assert_eq!(policy.policy_type.as_deref(), Some("basicRefreshPolicy"));
    assert_eq!(
        policy.change_detection.as_deref(),
        Some("EVALUATE ROW(\"Bookmark\", 'Sales'[Change Detector])"),
    );
    assert_eq!(
        policy.source_expression.as_deref(),
        Some(concat!(
            "let\n",
            "    Source = Sql.Database(\"server\", \"db\"),\n",
            "    Sales_Data = Source{[Item=\"Sales\",Kind=\"Table\"]}[Data],\n",
            "    Filtered = Table.SelectRows(Sales_Data, each [Modified] >= RangeStart and ",
            "[Modified] < RangeEnd)\n",
            "in\n",
            "    Filtered",
        )),
    );

    // The change-detection expression is a DAX expression of the partition,
    // one per partition the policy refreshes.
    let change_detection: Vec<_> = ingested
        .value
        .dax_expressions()
        .into_iter()
        .filter(|e| e.kind == DaxExpressionKind::ChangeDetection)
        .collect();
    assert_eq!(change_detection.len(), 1);
    assert_eq!(
        change_detection[0].owner.to_object_id(),
        ObjectId::Partition {
            table: NameKey::new("Sales"),
            partition: NameKey::new("Sales"),
        }
    );
    assert_eq!(change_detection[0].home_table, Some("Sales"));

    // Both policy expressions ride the M enumeration too, owned by the
    // partition — beside the partition's own M and the two shared parameters.
    let partition_owner = ObjectId::Partition {
        table: NameKey::new("Sales"),
        partition: NameKey::new("Sales"),
    };
    let m_refs = ingested.value.m_expressions();
    assert_eq!(m_refs.len(), 5);
    for text in [
        policy.source_expression.as_deref().unwrap(),
        policy.change_detection.as_deref().unwrap(),
    ] {
        assert!(
            m_refs
                .iter()
                .any(|e| e.text == text && e.owner.to_object_id() == partition_owner),
            "policy expression must be enumerated as M: {text}"
        );
    }
}

/// An unrecognized key inside the policy is drift like any other: the parse
/// survives, and the notice names the property and the table.
#[test]
fn unknown_refresh_policy_key_parses_and_is_noticed_once() {
    let ingested = semantic_model(&fixture(&["resilience", "refresh-policy"]))
        .expect("drift must not fail the parse");

    assert_eq!(ingested.value.tables.len(), 1);
    assert_eq!(ingested.value.tables[0].name, "Sales");
    let policy = ingested.value.tables[0]
        .refresh_policy
        .as_ref()
        .expect("the recognizable policy keys are parsed");
    assert_eq!(policy.policy_type.as_deref(), Some("basicRefreshPolicy"));

    assert_eq!(ingested.skips.len(), 1);
    let skip = &ingested.skips[0];
    assert_eq!(skip.kind, SkipKind::UnknownProperty);
    assert_eq!(skip.location.as_deref(), Some("line 19"));
    assert!(skip.detail.contains("seedGranularity"), "{}", skip.detail);
    assert!(
        skip.detail.contains("refresh policy of table 'Sales'"),
        "{}",
        skip.detail
    );
}

/// Issue #142: every declared object maps to its file and header line — the
/// positions `scan --sarif` points annotations at.
#[test]
fn source_locations_point_at_declaration_headers() {
    let model = fixture(&["golden", "Mini.SemanticModel"]);
    let locations = ripbi_core::ingest::source_locations(&model).expect("locations");
    let at = |id: ObjectId| {
        let location = locations
            .iter()
            .find(|location| location.id == id)
            .unwrap_or_else(|| panic!("no location for {id}"));
        let file = location
            .path
            .file_name()
            .expect("file")
            .to_string_lossy()
            .into_owned();
        (file, location.line)
    };
    let key = NameKey::new;
    assert_eq!(
        at(ObjectId::Table {
            table: key("Sales")
        }),
        ("Sales.tmdl".into(), 2)
    );
    assert_eq!(
        at(ObjectId::Measure {
            table: key("Sales"),
            measure: key("Growth %")
        }),
        ("Sales.tmdl".into(), 12)
    );
    assert_eq!(
        at(ObjectId::Column {
            table: key("Sales Order"),
            column: key("It's quoted")
        }),
        ("Sales Order.tmdl".into(), 21)
    );
    assert_eq!(
        at(ObjectId::Hierarchy {
            table: key("Sales"),
            hierarchy: key("Fiscal")
        }),
        ("Sales.tmdl".into(), 74)
    );
    assert_eq!(
        at(ObjectId::CalculationItem {
            table: key("Time Intelligence"),
            item: key("YoY %")
        }),
        ("Time Intelligence.tmdl".into(), 9)
    );
    assert_eq!(
        at(ObjectId::Expression {
            name: key("Calendar")
        }),
        ("expressions.tmdl".into(), 4)
    );
    assert_eq!(
        at(ObjectId::Role {
            role: key("Administrators")
        }),
        ("Admin.tmdl".into(), 1)
    );
    let relationships: Vec<_> = locations
        .iter()
        .filter(|location| matches!(location.id, ObjectId::Relationship { .. }))
        .map(|location| location.line)
        .collect();
    assert_eq!(relationships, [1, 5, 12]);
}

#[test]
fn single_file_models_record_no_source_locations() {
    let bim =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tmsl/golden/model.bim");
    assert!(
        ripbi_core::ingest::source_locations(&bim)
            .expect("bim")
            .is_empty()
    );
}
