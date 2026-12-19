use super::*;
use crate::{Column, Partition, Table};

fn analyze(m: &str, fields: &[&str]) -> Vec<Trace> {
    let model = TabularDatabase {
        tables: vec![Table {
            name: "Sales".into(),
            columns: fields
                .iter()
                .map(|name| Column {
                    name: (*name).into(),
                    ..Column::default()
                })
                .collect(),
            partitions: vec![Partition {
                name: "Import".into(),
                source: PartitionSource::M {
                    expression: m.to_owned(),
                },
                ..Partition::default()
            }],
            ..Table::default()
        }],
        ..TabularDatabase::default()
    };
    traces(&model)
}

#[test]
fn literal_rename_and_removal_keep_separate_identities() {
    let rows = analyze(
        r#"let S = Sql.Database("server","warehouse"),
        Input = S{[Schema="dbo",Item="Orders"]}[Data],
        First = Table.RenameColumns(Input, {{"Gross","Price"}}),
        #"Final names" = Table.RenameColumns(First, {"Price","Amount"}),
        Chosen = Table.SelectColumns(#"Final names", {"Amount","Other"}),
        Keep = Table.RemoveColumns(Chosen, "Other")
        in Keep"#,
        &["Amount"],
    );
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[0].source.as_ref().expect("SQL input").path(),
        "server.warehouse.dbo.Orders"
    );
    assert_eq!(rows[0].source_column.as_deref(), Some("Gross"));
    assert_eq!(rows[0].steps[1].input.as_deref(), Some("Gross"));
    assert_eq!(rows[0].steps[1].output.as_deref(), Some("Price"));
    assert_eq!(rows[0].steps[2].step, "Final names");
    assert_eq!(rows[0].steps[2].output.as_deref(), Some("Amount"));
    assert_eq!(rows[1].source_column.as_deref(), Some("Other"));
    assert!(rows[1].model_column.is_none());
    assert!(rows[1].steps.last().expect("remove").output.is_none());
}

#[test]
fn named_expansion_selects_the_right_id_not_the_left_one() {
    let rows = analyze(
        r#"let
        Left = #table({"Id"},{}), Right = #table({"Id"},{}),
        Merged = Table.NestedJoin(Left,{"Id"},Right,{"Id"},"Details"),
        Expanded = Table.ExpandTableColumn(Merged,"Details",{"Id"},{"Detail.Id"})
        in Expanded"#,
        &["Id", "Detail.Id"],
    );
    assert_eq!(rows[0].origin.as_deref(), Some("Sales / Left"));
    assert_eq!(rows[1].origin.as_deref(), Some("Sales / Right"));
    assert_eq!(rows[1].source_column.as_deref(), Some("Id"));
    assert_eq!(
        rows[1].steps.last().expect("expand").output.as_deref(),
        Some("Detail.Id")
    );
}

#[test]
fn flat_join_needs_a_unique_input_and_combination_keeps_each_origin() {
    let join = analyze(
        r#"let A=#table({"Key","Amount"},{}), B=#table({"Key","City"},{}),
        J=Table.Join(A,"Key",B,"Key") in J"#,
        &["City", "Key"],
    );
    assert_eq!(join[0].origin.as_deref(), Some("Sales / B"));
    assert!(
        join[1]
            .stopped
            .as_deref()
            .is_some_and(|s| s.contains("Ambiguous"))
    );
    let rows = analyze(
        r#"let
        A = #table({"Id"},{}), B = #table({"Other"},{}), C = #table({"Id"},{}),
        Both = Table.Combine({A,B,C})
        in Both"#,
        &["Id"],
    );
    assert_eq!(
        rows.iter()
            .filter_map(|t| t.origin.as_deref())
            .collect::<Vec<_>>(),
        ["Sales / A", "Sales / C"]
    );
}

#[test]
fn unsupported_shapes_and_cycles_are_visible_and_bounded() {
    for expr in [
        "let A = B, B = A in A",
        "let A = Table.RenameColumns(Input, Pairs) in A",
        "let A = Table.TransformColumnNames(Input, each Text.Upper(_)) in A",
        "Table.Combine(DynamicInputs)",
        "Table.ExpandTableColumn(A, Name, Columns)",
        "Table.RenameColumns(S,{{",
        r#"Table.SelectColumns(Input,{"Other"})"#,
    ] {
        let rows = analyze(expr, &["Amount"]);
        assert!(rows[0].stopped.is_some(), "{expr}");
        assert!(rows[0].source_column.is_none(), "{expr}");
    }
}
