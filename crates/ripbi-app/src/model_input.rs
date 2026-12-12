//! Shared input resolution for commands that need only a semantic model.
use crate::scan::{Observer, Stage};
use crate::{ScanError, config, discover};
use ripbi_core::{Ingested, TabularDatabase, ingest};
use std::path::{Path, PathBuf};

pub(crate) fn load(
    cwd: &Path,
    model: Option<&Path>,
    no_input: bool,
    observer: &mut dyn Observer,
) -> Result<(PathBuf, Ingested<TabularDatabase>), ScanError> {
    let explicit = match model {
        Some(path) => Some(cwd.join(path)),
        None => config::find_in(cwd)?.and_then(|loaded| loaded.config.target),
    };
    let path = match explicit {
        Some(path) if !path.exists() => {
            return Err(
                ScanError::new(format!("no such path: {}", path.display())).with_hint(
                    "pass a local model or .pbip project, or run inside the project folder",
                ),
            );
        }
        Some(path)
            if discover::is_project_folder(&path)
                || path.extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("pbip") || ext.eq_ignore_ascii_case("Report")
                }) =>
        {
            crate::scan::resolve_explicit(&path)?.model
        }
        Some(path) => path,
        None => {
            crate::scan::discover_target(no_input, false, cwd, observer)?
                .0
                .model
        }
    };
    observer.stage(Stage::Model);
    let loaded = ingest::semantic_model(&path).map_err(|error| {
        ScanError::new(format!("cannot read model {}: {error}", path.display()))
    })?;
    Ok((path, loaded))
}
