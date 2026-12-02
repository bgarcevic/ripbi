//! Model-only loading and JSON output for the table-to-table filter-path query.

use std::{
    io,
    path::{Path, PathBuf},
};

use serde::{Serialize, Serializer};

use ripbi_core::filter_paths::Endpoint;
pub use ripbi_core::filter_paths::{FilterGraph, FilterStep, PathQuery};
use ripbi_core::ingest;
use ripbi_core::model::Cardinality;

use crate::output::SkipNoticeOut;
use crate::scan::{Observer, Stage, TargetInput, resolve_target, skip_notice_out};
use crate::{ScanError, config, discover};

/// A model's filter graph and notices recorded while reading it.
pub struct LoadedGraph {
    /// Path of the resolved semantic model.
    pub model: PathBuf,
    /// Directed relationship index for the selected model.
    pub graph: FilterGraph,
    /// Ingestion warnings for the selected model.
    pub skips: Vec<SkipNoticeOut>,
}

/// Reads a selected model, or discovers the project using the usual picker
/// and config target. The analysis needs no report bindings.
///
/// # Errors
/// A model cannot be identified or read.
pub fn load(
    cwd: &Path,
    model: Option<&Path>,
    no_input: bool,
    observer: &mut dyn Observer,
) -> Result<LoadedGraph, ScanError> {
    let path = if let Some(model) = model {
        let path = cwd.join(model);
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pbip"))
        {
            discover::resolve_model(&path)?.definition
        } else {
            path
        }
    } else {
        let config = config::find_in(cwd)?.map(|loaded| loaded.config);
        resolve_target(
            TargetInput {
                model: None,
                path: None,
                config_target: config.as_ref().and_then(|c| c.target.as_deref()),
                app_mappings: &[],
                extras: &[],
                no_input,
                quiet: false,
                cwd,
            },
            observer,
        )?
        .paired
        .model
    };
    observer.stage(Stage::Model);
    let loaded = ingest::semantic_model(&path).map_err(|error| {
        ScanError::new(format!("cannot read model {}: {error}", path.display()))
    })?;
    observer.stage(Stage::Graph);
    Ok(LoadedGraph {
        model: path,
        graph: FilterGraph::build(&loaded.value),
        skips: loaded.skips.iter().map(skip_notice_out).collect(),
    })
}

/// Writes schema v1, streaming one path at a time even for dense models.
///
/// # Errors
/// Writing to the destination fails.
pub fn write_json(out: &mut dyn io::Write, query: &PathQuery<'_>) -> io::Result<()> {
    #[derive(Serialize)]
    struct Output<'a, 'g> {
        schema_version: u8,
        source: &'a str,
        target: &'a str,
        include_inactive: bool,
        #[serde(serialize_with = "paths")]
        paths: &'a PathQuery<'g>,
    }

    fn paths<S: Serializer>(query: &PathQuery<'_>, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(
            query
                .paths()
                .map(|path| path.into_iter().map(JsonStep::from).collect::<Vec<_>>()),
        )
    }

    serde_json::to_writer_pretty(
        &mut *out,
        &Output {
            schema_version: 1,
            source: query.source,
            target: query.target,
            include_inactive: query.include_inactive,
            paths: query,
        },
    )?;
    writeln!(out)
}

#[derive(Serialize)]
struct JsonEndpoint<'a> {
    table: &'a str,
    column: &'a str,
    cardinality: &'static str,
}

impl<'a> From<&'a Endpoint> for JsonEndpoint<'a> {
    fn from(endpoint: &'a Endpoint) -> Self {
        Self {
            table: &endpoint.table,
            column: &endpoint.column,
            cardinality: match endpoint.cardinality {
                Cardinality::One => "one",
                Cardinality::Many => "many",
                Cardinality::Unknown => "unknown",
            },
        }
    }
}

#[derive(Serialize)]
struct JsonStep<'a> {
    relationship: Option<&'a str>,
    source: JsonEndpoint<'a>,
    target: JsonEndpoint<'a>,
    cross_filter: &'static str,
    active: bool,
}

impl<'a> From<&'a FilterStep> for JsonStep<'a> {
    fn from(step: &'a FilterStep) -> Self {
        Self {
            relationship: step.relationship.as_deref(),
            source: (&step.source).into(),
            target: (&step.target).into(),
            cross_filter: step.cross_filter.label(),
            active: step.active,
        }
    }
}
