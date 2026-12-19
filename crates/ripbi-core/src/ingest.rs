//! Format ingestion: turning Power BI source folders into the crate's ASTs.
//!
//! Entry points return [`Ingested`] — the parsed value plus every
//! [`SkipNotice`] the parser recorded. A notice is a warning carried as data,
//! not control flow: this crate never prints, so the CLI decides how notices
//! are presented. They are collected on every run, not only in debug builds,
//! because a silently skipped object can surface later as a false "unused"
//! finding — the failure mode this tool exists to prevent.
//!
//! Skips come in two tiers. *Deliberately unmodeled* metadata (annotations,
//! lineage tags, display folders, cultures, …) is skipped silently, per the
//! exclusions in `docs/semantic-model.md`. *Unexpected drift* — an unknown
//! object, a property that is neither modeled nor ignored, a value that fails
//! to parse — is recorded as a notice. The full policy, including the curated
//! ignore list, lives in `docs/formats.md`.

mod abf;
mod aggregations;
mod app;
mod archive;
mod bpa;
mod canvas;
mod legacy;
mod pbir;
mod rdl;
mod settings;
mod tmdl;
mod tmsl;
mod vpax;
mod xlsx;
mod xml;

const CHANGE_DETECTION_METADATA: &str = "ChangeDetectionMetadata";

/// Whether a path names a paginated report definition.
pub fn is_rdl(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("rdl"))
}

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::identity::ObjectId;
use crate::model::TabularDatabase;
use crate::report::{DatasetReference, ReportModel};
use crate::{Error, Result};
pub use app::{AppConnection, AppModels, is_data_agent};

/// Power BI writes some text definitions as UTF-16 even without a BOM.
fn decode_json_text(bytes: &[u8], label: &str) -> Result<String> {
    let (bytes, endian) = if let Some(rest) = bytes.strip_prefix(&[0xff, 0xfe]) {
        (rest, Some(false))
    } else if let Some(rest) = bytes.strip_prefix(&[0xfe, 0xff]) {
        (rest, Some(true))
    } else if bytes.starts_with(b"{\0") || bytes.starts_with(b"[\0") || bytes.starts_with(b"<\0") {
        (bytes, Some(false))
    } else if bytes.starts_with(b"\0{") || bytes.starts_with(b"\0[") || bytes.starts_with(b"\0<") {
        (bytes, Some(true))
    } else {
        (
            bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes),
            None,
        )
    };
    if let Some(big_endian) = endian {
        let (chunks, remainder) = bytes.as_chunks::<2>();
        if !remainder.is_empty() {
            return Err(Error::UnsupportedFormat(format!(
                "{label} has an odd UTF-16 byte count"
            )));
        }
        let units = chunks
            .iter()
            .map(|pair| {
                if big_endian {
                    u16::from_be_bytes([pair[0], pair[1]])
                } else {
                    u16::from_le_bytes([pair[0], pair[1]])
                }
            })
            .collect::<Vec<_>>();
        String::from_utf16(&units)
            .map_err(|_| Error::UnsupportedFormat(format!("{label} is not valid UTF-16")))
    } else {
        String::from_utf8(bytes.to_vec())
            .map_err(|_| Error::UnsupportedFormat(format!("{label} is not valid UTF-8")))
    }
}

/// One thing a parser skipped, and why.
///
/// Notices are warnings as data: this crate records them and moves on, never
/// printing and never failing, so a single unexpected property cannot abort an
/// analysis run. Presentation is the CLI's decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkipNotice {
    /// The file the skip was found in, as ingest saw it.
    pub path: PathBuf,
    /// Where in the file the skip lives — a TMDL line number (`line 12`) or a
    /// JSON pointer — when the parser can name one.
    pub location: Option<String>,
    /// What kind of skip this is.
    pub kind: SkipKind,
    /// What was skipped and why, in one sentence.
    pub detail: String,
}

/// Why a parser skipped something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipKind {
    /// An object the AST does not model and the ignore list does not cover.
    UnknownObject,
    /// A property the AST does not model and the ignore list does not cover.
    UnknownProperty,
    /// A modeled property whose value could not be parsed.
    MalformedValue,
    /// The owner was retained and its typed property explicitly records the
    /// missing evidence. Lint evaluates each rule against that property.
    UnavailableProperty,
    /// A query alias that could not be resolved (PBIR `SourceRef.Source`).
    UnresolvedAlias,
    /// Saved or indexed state that refers to objects which no longer exist —
    /// e.g. a bookmark section whose page was deleted from the report.
    StaleState,
    /// A source expression contains a native query whose SQL is not analyzed.
    OpaqueSource,
    /// A consumer-side input ripbi cannot read statically, so nothing it uses
    /// counts: a CUBE formula argument computed at run time, or a workbook
    /// connection that does not query an OLAP model.
    NotAnalyzed,
}

/// A parsed value plus everything unexpected the parser skipped on the way.
///
/// A named wrapper rather than a tuple, so it can grow fields additively —
/// a parse count, for instance — without breaking every call site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ingested<T> {
    /// The parsed value.
    pub value: T,
    /// Everything the parser skipped, in file order.
    pub skips: Vec<SkipNotice>,
}

/// Parses a TMDL folder, TMSL JSON file, ABF backup, or archive model into a
/// [`TabularDatabase`].
///
/// `path` may be a `.SemanticModel` folder (its `definition/` subfolder is
/// located automatically), a `definition/` folder, a `model.bim` file, an
/// `.abf` backup, or a PBIX/PBIT ZIP carrying `DataModelSchema` or a
/// compressed `DataModel`. When an archive carries both, `DataModelSchema`
/// wins. Only the model's metadata is read from a backup, never its data.
/// Unexpected parse drift is reported in [`Ingested::skips`].
///
/// Table order follows `model.tmdl`'s `ref table` directives; tables present as
/// files but never referenced are appended in file-name order. The `cultures/`
/// folder is deliberately not read.
pub fn semantic_model(path: &Path) -> Result<Ingested<TabularDatabase>> {
    read_model(path, false)
}

/// Parses a semantic model and retains the TOM properties, annotations and
/// declaration locations needed for best practice analysis.
/// # Errors
/// Returns the same input and parsing errors as [`semantic_model`].
pub fn semantic_model_for_lint(path: &Path) -> Result<Ingested<TabularDatabase>> {
    read_model(path, true)
}

fn read_model(path: &Path, lint: bool) -> Result<Ingested<TabularDatabase>> {
    if path.is_file() {
        let mut signature = [0; 4];
        let count = fs::File::open(path)?.read(&mut signature)?;
        if count == 4 && signature == *b"PK\x03\x04" {
            return archive::model(path, lint);
        }
        let mut header = [0; abf::SIGNATURE_LEN];
        let count = read_prefix(&mut fs::File::open(path)?, &mut header)?;
        if abf::is_abf(&header[..count]) {
            let mut skips = Vec::new();
            let value = abf::load(fs::File::open(path)?, path, &mut skips, lint)?;
            archive::ensure_m_coverage(&value, path)?;
            return Ok(Ingested { value, skips });
        }
        let bytes = fs::read(path)?;
        let leading = bytes
            .iter()
            .copied()
            .find(|byte| !byte.is_ascii_whitespace());
        let looks_like_json = leading == Some(b'{')
            || bytes.starts_with(&[0xef, 0xbb, 0xbf])
            || bytes.starts_with(&[0xff, 0xfe])
            || bytes.starts_with(&[0xfe, 0xff])
            || bytes.starts_with(b"\0{");
        if looks_like_json
            || path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("bim"))
        {
            let mut skips = Vec::new();
            let value = tmsl::load(&bytes, path, &mut skips, lint)?;
            archive::ensure_m_coverage(&value, path)?;
            return Ok(Ingested { value, skips });
        }
        return Err(Error::UnsupportedFormat(format!(
            "{} is neither TMSL JSON, an ABF backup, nor a PBIX/PBIT archive",
            path.display()
        )));
    }
    let definition = locate_definition(path)?;
    // `.platform` (which carries the display name) sits beside `definition/`.
    let item_root = definition.parent().unwrap_or(path);
    let name = platform_display_name(item_root);
    let mut skips = Vec::new();
    let value = tmdl::load_database(&definition, name, &mut skips, lint)?;
    Ok(Ingested { value, skips })
}

/// Where a model object is declared in its source: the file, and the 1-based
/// line its declaration starts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceLocation {
    /// The declared object.
    pub id: ObjectId,
    /// The file declaring it, built on the path the caller passed.
    pub path: PathBuf,
    /// 1-based line of the declaration header.
    pub line: usize,
}

/// Declaration sites of a TMDL model's objects (issue #142), for tools that
/// point at source — SARIF results, an editor's go-to-definition.
///
/// `path` is resolved like [`semantic_model`]'s folder forms. Single-file
/// formats (`model.bim`, `.abf`, PBIX/PBIT) record no per-object positions and
/// yield an empty list, as does a declaration no object came from. This is a
/// separate pass over the files rather than a field on the AST: positions are
/// presentation, and only the callers that point at source pay for them. The
/// first declaration of a duplicated object wins, like the ingest.
///
/// # Errors
/// Fails when the `definition/` folder or a `.tmdl` file cannot be read or
/// tokenized, exactly as [`semantic_model`] would.
pub fn source_locations(path: &Path) -> Result<Vec<SourceLocation>> {
    if path.is_file() {
        return Ok(Vec::new());
    }
    tmdl::source_locations(&locate_definition(path)?)
}

/// Parses a PBIR folder or an archive report into a [`ReportModel`].
///
/// `path` may be a `.Report` folder (its `definition/` subfolder is located
/// automatically), a `definition/` folder, or a PBIX/PBIT ZIP with
/// `Report/Layout` or `Report/definition/report.json`. A report is parsed
/// standalone: the semantic model it connects to need not sit beside it, so
/// one model can be scanned against several reports. When the report ships a
/// phone layout — a `definition.mobile/` folder beside `definition/` — its
/// pages are parsed into [`ReportModel::mobile_pages`] and bind the model
/// exactly like desktop pages (issue #49). Unexpected drift is reported in
/// [`Ingested::skips`]; an unreadable or malformed `report.json`, or an
/// unreadable report directory, fails. A missing or anchor-less
/// phone layout is the common case and is silent.
///
/// A Fabric app folder — one with a Fabric or Rayfin manifest — is read as a
/// code-first consumer: its JS/TS literals and imported DAX become
/// [`ReportModel::code`], which the graph resolves against the model.
///
/// An Excel workbook (`.xlsx`, `.xlsm`) is read as an OLAP consumer: its
/// sheets become pages, and its PivotTables, slicers, timelines, and CUBE
/// formulas become visuals binding
/// [`FieldTarget::Mdx`](crate::report::FieldTarget::Mdx) names; its DAX query
/// tables become [`ReportModel::queries`]. A binary workbook (`.xls`,
/// `.xlsb`) is refused with [`Error::UnsupportedFormat`].
pub fn report(path: &Path) -> Result<Ingested<ReportModel>> {
    if is_rdl(path) {
        return rdl::load(path);
    }
    if xlsx::is_workbook(path) || xlsx::is_binary_workbook(path) {
        return xlsx::load(path);
    }
    if path.is_file() {
        return archive::report(path);
    }
    if is_code_consumer(path) {
        return app::load(path, &[], None, true);
    }
    if let Some(layout) = legacy_report_layout(path)? {
        let mut skips = Vec::new();
        let mut value = legacy::load(&layout, &path.join("report.json"), &mut skips)?;
        value.name = platform_display_name(path);
        value.dataset = pbir::dataset_reference(path, &mut skips);
        return Ok(Ingested { value, skips });
    }
    let definition = locate_report_definition(path)?;
    // `.platform` (which carries the display name) sits beside `definition/`.
    let item_root = definition.parent().unwrap_or(path);
    let name = platform_display_name(item_root);
    let mut skips = Vec::new();
    let mut value = pbir::load_report(&definition, name, &mut skips)?;
    if let Some(mobile) = locate_mobile_definition(&definition) {
        value.mobile_pages = pbir::load_mobile_pages(&mobile, &mut skips)?;
    }
    Ok(Ingested { value, skips })
}

/// Read a Fabric app for a selected model. Rayfin query roots are attributed
/// by connector item ID or model name.
pub fn fabric_app_report(
    path: &Path,
    names: &[&str],
    service_id: Option<&str>,
) -> Result<Ingested<ReportModel>> {
    app::load(path, names, service_id, false)
}

/// Read an app that the caller explicitly assigned to this one model. Only
/// a sole connector without a second snapshot route may inherit that assignment.
pub fn explicitly_paired_app_report(
    path: &Path,
    names: &[&str],
    service_id: Option<&str>,
) -> Result<Ingested<ReportModel>> {
    app::load(path, names, service_id, true)
}

/// Whether `path` names an Excel workbook [`report`] reads (`.xlsx`, `.xlsm`,
/// `.xltx`, `.xltm`), by extension.
#[must_use]
pub fn is_workbook(path: &Path) -> bool {
    xlsx::is_workbook(path)
}

/// A Fabric app, snapshot producer or Data Agent.
pub fn is_code_consumer(path: &Path) -> bool {
    is_data_agent(path) || is_fabric_app(path)
}

/// Whether `path` is a Fabric app folder: a directory with a `fabric.yaml`
/// (or `fabric.yml`) at its root, or `rayfin/rayfin.yml`, which [`report`] reads as a code-first
/// consumer. Python projects with traced snapshot requests also qualify.
#[must_use]
pub fn is_fabric_app(path: &Path) -> bool {
    app::is_app(path)
}

/// The semantic models declared by the Fabric profiles and Rayfin connectors: the app's own keys for them and their real item GUIDs. Never
/// fails; an app with no readable model declarations reads empty.
#[must_use]
pub fn fabric_app_models(path: &Path) -> AppModels {
    app::models(path)
}

/// Whether a ZIP archive embeds a semantic model: a TMSL `DataModelSchema`
/// or an ABF `DataModel` member.
#[must_use]
pub fn archive_has_model(path: &Path) -> bool {
    archive_model_member(path).is_some()
}

/// The member containing the definitions that lint results refer to in a PBIX or PBIT.
/// When both forms exist, the model reader selects `DataModelSchema` first.
#[must_use]
pub fn archive_model_member(path: &Path) -> Option<&'static str> {
    archive::model_member(path)
}

/// Whether `path` is a file that opens with an ABF backup signature
/// (uncompressed, or single- or multithreaded XPress9).
#[must_use]
pub fn is_abf(path: &Path) -> bool {
    let mut header = [0; abf::SIGNATURE_LEN];
    fs::File::open(path)
        .and_then(|mut file| read_prefix(&mut file, &mut header))
        .is_ok_and(|count| abf::is_abf(&header[..count]))
}

/// Reads a storage catalog to attach to another model (issue #129): an `.abf`
/// backup (a PBIP's `.pbi/cache.abf` included), a PBIX embedding its
/// compressed `DataModel`, or a VertiPaq Analyzer `.vpax` export (issue #108,
/// recognized by its extension or its `DaxModel.json` part).
///
/// Callers use only the result's [`StorageStats`](crate::StorageStats) and
/// names, through [`TabularDatabase::attach_storage`]; a `.vpax` yields
/// nothing else. A source without a storage catalog — a TMDL folder,
/// `model.bim`, a PBIT, a thin PBIX — is [`Error::UnsupportedFormat`].
pub fn storage_source(path: &Path) -> Result<Ingested<TabularDatabase>> {
    if !path.is_file() {
        return Err(Error::UnsupportedFormat(format!(
            "{} is not a file; {STORAGE_SOURCES}",
            path.display()
        )));
    }
    let named_vpax = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("vpax"));
    if named_vpax || archive::has_member(path, vpax::MODEL_PART) {
        return vpax::load(path);
    }
    let ingested = semantic_model(path)?;
    if ingested.value.storage_bytes.is_none() {
        return Err(Error::UnsupportedFormat(format!(
            "{} has no storage catalog; {STORAGE_SOURCES}",
            path.display()
        )));
    }
    Ok(ingested)
}

const STORAGE_SOURCES: &str =
    "storage comes from an .abf backup, a .pbix with its data, or a .vpax export";

/// The data cache Power BI Desktop saves beside a PBIP semantic model —
/// `<Model>.SemanticModel/.pbi/cache.abf` — when it exists.
///
/// `model` may be the `.SemanticModel` folder, its `definition/` folder, or
/// the `model.bim` file inside it. Any other path, or a folder without the
/// cache, is `None`.
#[must_use]
pub fn pbip_storage_cache(model: &Path) -> Option<PathBuf> {
    let item_root = if model.is_file() {
        let is_bim = model
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("bim"));
        if !is_bim {
            return None;
        }
        model.parent()?.to_path_buf()
    } else {
        // A bare TMDL folder (`model.tmdl` directly inside, not named
        // `definition`) is its own item root: never look above it.
        let definition = locate_definition(model).ok()?;
        let nested = definition
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("definition"));
        if nested {
            definition.parent()?.to_path_buf()
        } else {
            definition
        }
    };
    let cache = item_root.join(".pbi").join("cache.abf");
    cache.is_file().then_some(cache)
}

/// Reads up to `buf.len()` leading bytes, returning how many were read.
fn read_prefix(reader: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..])? {
            0 => break,
            count => filled += count,
        }
    }
    Ok(filled)
}

/// Whether a ZIP archive contains either supported report representation.
#[must_use]
pub fn archive_has_report(path: &Path) -> bool {
    archive::has_member(path, "Report/Layout")
        || archive::has_member(path, "Report/definition/report.json")
}

/// Reads a report item's `definition.pbir` dataset reference without parsing
/// the rest of the report.
///
/// `item_root` is the `.Report` folder (the file sits beside `definition/`).
/// Intended for callers that must pair many report items cheaply — a folder
/// walk can read thousands of `definition.pbir` files while only the connected
/// reports are ingested in full. Unexpected drift is returned as
/// [`SkipNotice`]s, exactly as [`report`] would record it.
#[must_use]
pub fn dataset_reference(item_root: &Path) -> (DatasetReference, Vec<SkipNotice>) {
    let mut skips = Vec::new();
    let reference = pbir::dataset_reference(item_root, &mut skips);
    (reference, skips)
}

/// Resolves the `definition/` folder of a semantic-model item.
///
/// Accepts the `.SemanticModel` folder itself, its `definition/` subfolder, or
/// any directory that directly contains a `model.tmdl`.
pub fn locate_definition(path: &Path) -> Result<PathBuf> {
    if !path.is_dir() {
        return Err(Error::UnsupportedFormat(format!(
            "not a semantic model: {} is not a directory",
            path.display()
        )));
    }
    let nested = path.join("definition");
    if nested.is_dir() {
        return Ok(nested);
    }
    let looks_like_definition = path.join("model.tmdl").is_file()
        || path
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("definition"));
    if looks_like_definition {
        return Ok(path.to_path_buf());
    }
    Err(Error::UnsupportedFormat(format!(
        "not a semantic model: no definition/ or model.tmdl under {}",
        path.display()
    )))
}

/// The bytes of a PBIR-Legacy item's `report.json`, if `path` is one.
///
/// A `.Report` folder saved without the PBIR preview, or exported by the
/// service as `PBIR-Legacy`, has no `definition/`; its root `report.json` is
/// the PBIX `Report/Layout` document. It is told apart from a PBIR
/// `report.json` (whose folder was given directly) by its `sections` or
/// `config`, which PBIR never writes.
fn legacy_report_layout(path: &Path) -> Result<Option<Vec<u8>>> {
    let file = path.join("report.json");
    if !path.is_dir() || path.join("definition").join("report.json").is_file() || !file.is_file() {
        return Ok(None);
    }
    let bytes = fs::read(&file)?;
    let text = decode_json_text(&bytes, "report.json")?;
    let root: serde_json::Value = serde_json::from_str(&text)?;
    let legacy = root.get("sections").is_some() || root.get("config").is_some();
    Ok(legacy.then_some(bytes))
}

/// Resolves the `definition/` folder of a PBIR report item.
///
/// Accepts the `.Report` folder itself, its `definition/` subfolder, or any
/// directory that directly contains a `report.json`.
fn locate_report_definition(path: &Path) -> Result<PathBuf> {
    if !path.is_dir() {
        return Err(Error::UnsupportedFormat(format!(
            "not a report: {} is not a directory",
            path.display()
        )));
    }
    let nested = path.join("definition");
    if nested.join("report.json").is_file() {
        return Ok(nested);
    }
    if path.join("report.json").is_file() {
        return Ok(path.to_path_buf());
    }
    Err(Error::UnsupportedFormat(format!(
        "not a report: no definition/report.json or report.json under {}",
        path.display()
    )))
}

/// Resolves the `definition.mobile/` phone layout of a report item, if it
/// ships one.
///
/// The layout is optional and anchor-less — unlike `definition/`, it carries
/// no `report.json` — so presence is decided by its `pages/` folder, and any
/// absence is silent, never drift.
fn locate_mobile_definition(definition: &Path) -> Option<PathBuf> {
    let mobile = definition.parent()?.join("definition.mobile");
    if mobile.join("pages").is_dir() {
        Some(mobile)
    } else {
        None
    }
}

/// Reads the item's display name from `.platform`, best-effort.
///
/// TMDL itself records no usable model name (`model.tmdl` names its root
/// object `Model`), so the Fabric item metadata is the only source. Any
/// absence or drift yields `None` — a name is provenance, never liveness.
#[must_use]
pub fn platform_display_name(item_root: &Path) -> Option<String> {
    let text = fs::read_to_string(item_root.join(".platform")).ok()?;
    let platform: serde_json::Value = serde_json::from_str(&text).ok()?;
    platform
        .get("metadata")?
        .get("displayName")?
        .as_str()
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::pbip_storage_cache;

    #[test]
    fn pbip_storage_cache_sits_beside_definition() {
        let dir = tempfile::tempdir().unwrap();
        let item = dir.path().join("Sales.SemanticModel");
        let definition = item.join("definition");
        fs::create_dir_all(&definition).unwrap();
        fs::write(definition.join("model.tmdl"), "model Model\n").unwrap();
        fs::write(item.join("model.bim"), "{}").unwrap();
        assert_eq!(pbip_storage_cache(&item), None);

        fs::create_dir_all(item.join(".pbi")).unwrap();
        let cache = item.join(".pbi").join("cache.abf");
        fs::write(&cache, b"").unwrap();
        for model in [&item, &definition, &item.join("model.bim")] {
            assert_eq!(
                pbip_storage_cache(model).as_ref(),
                Some(&cache),
                "{model:?}"
            );
        }
    }

    #[test]
    fn a_bare_tmdl_folder_never_looks_above_itself() {
        let dir = tempfile::tempdir().unwrap();
        let tmdl = dir.path().join("tmdl");
        fs::create_dir_all(&tmdl).unwrap();
        fs::write(tmdl.join("model.tmdl"), "model Model\n").unwrap();
        fs::create_dir_all(dir.path().join(".pbi")).unwrap();
        fs::write(dir.path().join(".pbi").join("cache.abf"), b"").unwrap();
        assert_eq!(pbip_storage_cache(&tmdl), None);
    }
}
