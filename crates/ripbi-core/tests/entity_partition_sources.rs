//! The shared expression that supplies an entity partition is a model dependency.

use std::{fs, path::Path};

use ripbi_core::graph::{DependencyGraph, Provenance, StructuralEdge};
use ripbi_core::ingest::semantic_model;
use ripbi_core::{NameKey, ObjectId};

fn assert_entity_source(path: &Path) {
    let model = semantic_model(path).unwrap().value;
    let graph = DependencyGraph::build(&model, &[]);
    let source = ObjectId::Expression {
        name: NameKey::new("Lake source"),
    };
    assert_eq!(
        graph.consumers_of(&source),
        vec![(
            ObjectId::Partition {
                table: NameKey::new("Sales"),
                partition: NameKey::new("Sales"),
            },
            Provenance::Structural {
                role: StructuralEdge::PartitionExpressionSource
            }
        )]
    );
    // An unqueried partition does not independently keep the expression live.
    assert!(graph.unused_objects().iter().any(|u| u.id == source));
}

#[test]
fn tmdl_and_tmsl_entity_partitions_name_their_shared_source() {
    let temp = tempfile::tempdir().unwrap();
    let model = temp.path().join("Sales.SemanticModel/definition");
    fs::create_dir_all(model.join("tables")).unwrap();
    fs::write(
        model.join("model.tmdl"),
        "model Sales\n\nexpression 'Lake source' = 1\n",
    )
    .unwrap();
    fs::write(model.join("tables/Sales.tmdl"),
              "table Sales\n\tpartition Sales = entity\n\t\tmode: directLake\n\t\tsource\n\t\t\tentityName: sales\n\t\t\texpressionSource: 'Lake source'\n").unwrap();
    assert_entity_source(&model);

    let bim = temp.path().join("Sales.bim");
    fs::write(
        &bim,
        r#"{"model":{"expressions":[{"name":"Lake source","kind":"m","expression":"1"}],
        "tables":[{"name":"Sales","partitions":[{"name":"Sales","source":{"type":"entity",
        "entityName":"sales","expressionSource":"Lake source"}}]}]}}"#,
    )
    .unwrap();
    assert_entity_source(&bim);
}
