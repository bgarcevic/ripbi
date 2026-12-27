//! Keep the entire tool allowlist here. Capture the ordinary JSON writers,
//! including findings (exit 1), with a separate non-interactive input stream.
use std::io;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::Streams;
use crate::cli::{DepsArgs, LintArgs, ReportArgs, ScanArgs};

pub(super) fn tools() -> Vec<Value> {
    let tool = |name: &str, description: &str, extra: Value, required: &[&str]| {
        let mut properties = json!({
            "path": {"type":"string", "minLength":1, "description":"Local project or model path under the configured root."},
            "reports": {"type":"array", "items":{"type":"string","minLength":1}, "description":"Optional paths to reports or search directories under the root."}
        });
        if let (Some(properties), Some(extra)) = (properties.as_object_mut(), extra.as_object()) {
            properties.extend(extra.clone());
        }
        json!({
            "name":name, "description":description,
            "annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},
            "inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}
        })
    };
    vec![
        tool(
            "scan",
            "Find unused model objects and broken references. Review skipped inputs and consumers outside the scan before removal.",
            json!({
                "types":{"type":"array","items":{"type":"string"},"description":"Limit to scan types, e.g. measure or column."},
                "broken":{"type":"boolean","description":"Select broken bindings and expressions, alone or with types."}
            }),
            &["path"],
        ),
        tool(
            "deps",
            "Trace upstream dependencies and downstream impact of a model object.",
            json!({
                "object":{"type":"string","minLength":1,"description":"Object identifier, e.g. 'Sales'[Total]."},
                "depth":{"type":"integer","minimum":1,"description":"Maximum number of edges in each direction."}
            }),
            &["path", "object"],
        ),
        tool(
            "report_inventory",
            "List pages, visuals, fields and unresolved bindings.",
            json!({
                "pages":{"type":"array","items":{"type":"string"},"description":"Page name or display-name globs."}
            }),
            &["path"],
        ),
        tool(
            "lint",
            "Check model and report best practices using the project policy.",
            json!({
                "profile":{"type":"string","enum":["minimal","essential","full"]}
            }),
            &["path"],
        ),
    ]
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scan {
    #[serde(default)]
    types: Vec<String>,
    #[serde(default)]
    broken: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Dependencies {
    object: String,
    depth: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Inventory {
    #[serde(default)]
    pages: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lint {
    profile: Option<ripbi_app::lint::Profile>,
}

#[derive(Debug)]
pub(super) enum Failure {
    Unknown,
    Invalid(String),
    Analysis(String),
}

fn parse<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, Failure> {
    serde_json::from_value(value).map_err(|e| Failure::Invalid(e.to_string()))
}

fn project_path(root: &Path, value: &Value) -> Result<PathBuf, Failure> {
    let path = value
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| Failure::Invalid("Expected a non-empty path".into()))?;
    let joined = root.join(path);
    if !joined.starts_with(root)
        || joined
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(Failure::Invalid(
            "Use a path within the configured root".into(),
        ));
    }
    let resolved = joined
        .canonicalize()
        .map_err(|e| Failure::Analysis(format!("Cannot open project input: {e}")))?;
    if !resolved.starts_with(root) || !(resolved.is_file() || resolved.is_dir()) {
        return Err(Failure::Invalid(
            "Use a file or directory within the configured root".into(),
        ));
    }
    // The host may have launched us outside the project. Never depend on its cwd.
    Ok(resolved)
}

pub(super) fn invoke(root: &Path, name: &str, args: Value) -> Result<Value, Failure> {
    if !matches!(name, "scan" | "deps" | "report_inventory" | "lint") {
        return Err(Failure::Unknown);
    }
    let Value::Object(mut fields) = args else {
        return Err(Failure::Invalid("Expected an arguments object".into()));
    };
    let path = project_path(root, &fields.remove("path").unwrap_or(Value::Null))?;
    let reports = match fields.remove("reports") {
        None => Vec::new(),
        Some(Value::Array(paths)) => paths
            .iter()
            .map(|p| project_path(root, p))
            .collect::<Result<_, _>>()?,
        _ => return Err(Failure::Invalid("Expected an array of report paths".into())),
    };
    if fields.values().any(Value::is_null) {
        return Err(Failure::Invalid(
            "Omit optional arguments instead of passing null".into(),
        ));
    }
    let args = Value::Object(fields);
    let mut out = Vec::new();
    let mut err = Vec::new();
    let mut streams = Streams {
        out: &mut out,
        err: &mut err,
        input: &mut io::empty(),
        stdin_is_tty: false,
        stdout_is_tty: false,
        stderr_is_tty: false,
    };
    let code = match name {
        "scan" => {
            let Scan { types, broken } = parse(args)?;
            crate::scan::run_in(
                &ScanArgs {
                    path: Some(path),
                    reports,
                    json: true,
                    types,
                    broken,
                    no_input: true,
                    no_color: true,
                    ..ScanArgs::default()
                },
                root,
                &mut streams,
            )
        }
        "deps" => {
            let Dependencies { object, depth } = parse(args)?;
            // The CLI also accepts an RDL *path* in the object position.
            if object.trim().is_empty()
                || ripbi_core::ingest::is_rdl(Path::new(&object))
                || depth == Some(0)
            {
                return Err(Failure::Invalid(
                    "Expected a model object and optional positive depth".into(),
                ));
            }
            crate::deps::run_in(
                &DepsArgs {
                    model: Some(path),
                    reports,
                    json: true,
                    object: Some(object),
                    depth: depth.map(|d| d.to_string()),
                    no_input: true,
                    no_color: true,
                    ..DepsArgs::default()
                },
                root,
                &mut streams,
            )
        }
        "report_inventory" => {
            let Inventory { pages } = parse(args)?;
            crate::report::run_in(
                &ReportArgs {
                    path: Some(path),
                    reports,
                    json: true,
                    page: pages,
                    no_input: true,
                    no_color: true,
                    ..ReportArgs::default()
                },
                root,
                &mut streams,
            )
        }
        "lint" => {
            let Lint { profile } = parse(args)?;
            crate::lint::execute(
                &LintArgs {
                    path: Some(path),
                    reports,
                    json: true,
                    profile,
                    no_input: true,
                    no_color: true,
                    no_user_config: true,
                    ..LintArgs::default()
                },
                root,
                &mut streams,
            )
            .map_err(|e| Failure::Analysis(e.to_string()))?
        }
        _ => return Err(Failure::Unknown),
    };
    if code == 2 || out.is_empty() {
        return Err(Failure::Analysis(
            String::from_utf8_lossy(&err).trim().to_owned(),
        ));
    }
    serde_json::from_slice(&out)
        .map_err(|e| Failure::Analysis(format!("Cannot read analysis result: {e}")))
}
