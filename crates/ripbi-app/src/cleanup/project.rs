//! Treat the source as read-only. Work in a private temporary directory,
//! fingerprint all of the evidence, and publish only to a new destination.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use similar::TextDiff;
use tempfile::TempDir;

use crate::{
    ScanError, config, discover,
    manifest::MANIFEST_PATH,
    scan::{self, ScanOutcome, ScanRequest},
};

pub(super) struct Source {
    pub model: PathBuf,
    reports: Vec<PathBuf>,
    stats: Option<PathBuf>,
    queries: Option<PathBuf>,
    item: Option<String>,
    config: Option<config::Loaded>,
    project: Option<PathBuf>,
    manifest: Option<PathBuf>,
}

fn error(message: &str) -> ScanError {
    ScanError::new(message).with_hint("choose a local TMDL project and rerun the preview")
}

fn file_name(path: &Path) -> Result<&str, ScanError> {
    path.file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.contains(['\n', '\r', '\t', '\\']))
        .ok_or_else(|| error("unsupported project file name"))
}

fn absolute(path: &Path) -> Result<PathBuf, ScanError> {
    fs::canonicalize(path)
        .map_err(|e| ScanError::new(format!("cannot resolve {}: {e}", path.display())))
}

fn existing(path: PathBuf) -> Option<PathBuf> {
    path.is_file().then_some(path)
}

/// Directory traversal for copies and evidence. No linked files, special
/// files, editor caches or source-control metadata enter a scratch model.
fn files(root: &Path) -> Result<Vec<PathBuf>, ScanError> {
    let mut pending = vec![root.to_path_buf()];
    let mut result = Vec::new();
    while let Some(path) = pending.pop() {
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_file() {
            result.push(path);
        } else if meta.is_dir() {
            for entry in fs::read_dir(path)? {
                let entry = entry?;
                if !matches!(
                    entry.file_name().to_str(),
                    Some(".git" | ".pbi" | "node_modules")
                ) {
                    pending.push(entry.path());
                }
            }
        } else {
            return Err(ScanError::new(format!(
                "linked or special files cannot be included in cleanup: {}",
                path.display()
            )));
        }
    }
    result.sort();
    Ok(result)
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), ScanError> {
    fs::create_dir(to)?;
    for src in files(from)? {
        let relative = src
            .strip_prefix(from)
            .map_err(|_| error("invalid project path"))?;
        let dest = to.join(relative);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(src, dest)?;
    }
    Ok(())
}

fn record(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}

impl Source {
    pub fn from_scan(request: &ScanRequest, before: &ScanOutcome) -> Result<Self, ScanError> {
        let target = discover::resolve_model(Path::new(&before.output.target))?;
        let model = absolute(&target.item_root)?;
        if !model.is_dir() || !target.definition.join("model.tmdl").is_file() {
            return Err(error("cleanup requires a local TMDL semantic model"));
        }
        let parent = model
            .parent()
            .ok_or_else(|| error("model has no project directory"))?;
        let config = config::find_in(&request.cwd)?;
        let settings = config.as_ref().map(|c| &c.config);
        let queries = scan::query_log_path(request.queries_from.as_deref(), settings)
            .as_deref()
            .map(absolute)
            .transpose()?;
        let item =
            scan::query_log_item(request.queries_item.as_deref(), settings).map(str::to_owned);
        let stats = before
            .output
            .stats_source
            .as_ref()
            .map(|s| absolute(Path::new(s)))
            .transpose()?;
        let reports = before
            .output
            .reports
            .iter()
            .map(|r| absolute(Path::new(r)))
            .collect::<Result<Vec<_>, _>>()?;
        let manifest = existing(parent.join(MANIFEST_PATH));
        let project = request
            .path
            .as_deref()
            .filter(|p| {
                p.extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("pbip"))
            })
            .map(absolute)
            .transpose()?
            .or_else(|| {
                target
                    .stem
                    .and_then(|stem| existing(parent.join(format!("{stem}.pbip"))))
            });
        Ok(Self {
            model,
            reports,
            queries,
            item,
            stats,
            config,
            manifest,
            project,
        })
    }

    pub fn fingerprint(&self) -> Result<String, ScanError> {
        let mut hash = Sha256::new();
        let config = self.config.as_ref().map(|c| c.root.join("ripbi.toml"));
        let mut inputs = BTreeSet::new();
        record(
            &mut hash,
            self.item.as_deref().unwrap_or_default().as_bytes(),
        );
        for path in std::iter::once(&self.model)
            .chain(&self.reports)
            .chain(&self.project)
            .chain(&self.manifest)
            .chain(&self.stats)
            .chain(&self.queries)
            .chain(&config)
        {
            record(&mut hash, path.as_os_str().as_encoded_bytes());
            inputs.extend(files(path)?);
        }
        let mut buffer = vec![0u8; 65536];
        for path in inputs {
            record(&mut hash, path.as_os_str().as_encoded_bytes());
            let mut file = fs::File::open(&path)?;
            hash.update(file.metadata()?.len().to_le_bytes());
            loop {
                let read = file.read(&mut buffer)?;
                if read == 0 {
                    break;
                }
                hash.update(&buffer[..read]);
            }
        }
        let mut result = String::with_capacity(64);
        for b in hash.finalize() {
            use std::fmt::Write as _;
            let _ = write!(&mut result, "{b:02x}");
        }
        Ok(result)
    }

    pub fn scratch(&self) -> Result<Scratch, ScanError> {
        let dir = tempfile::tempdir()?;
        let model = dir.path().join(file_name(&self.model)?);
        copy_tree(&self.model, &model)?;
        Ok(Scratch { dir, model })
    }

    pub fn check_destination(&self, path: &Path) -> Result<(), ScanError> {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let parent = absolute(parent)?;
        if std::iter::once(&self.model)
            .chain(&self.reports)
            .any(|p| parent.starts_with(p))
        {
            return Err(ScanError::new(
                "choose a destination outside the original model and reports",
            ));
        }
        if path.try_exists()? || path.is_symlink() {
            return Err(ScanError::new(format!("{} already exists", path.display()))
                .with_hint("choose a new destination"));
        }
        Ok(())
    }

    /// The patch applies from the model's parent. Include every changed
    /// model file, including metadata normalized by the serializer.
    pub fn diff(&self, edited: &Path) -> Result<String, ScanError> {
        let mut patch = String::new();
        let old = model_files(&self.model)?;
        let new = model_files(edited)?;
        let names: BTreeSet<_> = old.keys().chain(new.keys()).collect();
        for name in names {
            let from = old.get(name);
            let to = new.get(name);
            if from == to {
                continue;
            }
            let name = format!("{}/{}", file_name(&self.model)?, name);
            let left = if from.is_some() {
                format!("a/{name}\t")
            } else {
                "/dev/null".into()
            };
            let right = if to.is_some() {
                format!("b/{name}\t")
            } else {
                "/dev/null".into()
            };
            let text = |s: Option<&Vec<u8>>| -> Result<String, ScanError> {
                String::from_utf8(s.cloned().unwrap_or_default())
                    .map_err(|_| error("tomix changed a binary project file"))
            };
            let (before, after) = (text(from)?, text(to)?);
            let diff = TextDiff::configure()
                .timeout(std::time::Duration::from_secs(2))
                .diff_lines(&before, &after);
            patch.push_str(
                &diff
                    .unified_diff()
                    .context_radius(3)
                    .header(&left, &right)
                    .to_string(),
            );
        }
        Ok(patch)
    }

    pub fn export_copy(
        &self,
        scratch: &Scratch,
        dest: &Path,
        reviewed: &super::Plan,
        expected: &crate::output::ScanOutput,
    ) -> Result<(), ScanError> {
        let parent = dest
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let staged = tempfile::tempdir_in(parent)?;
        let root = staged.path();
        let target = file_name(&self.model)?;
        copy_tree(&scratch.model, &root.join(target))?;
        let mut reports = Vec::new();
        for report in &self.reports {
            // Preserve sibling PBIR layout and its byPath link. External
            // reports, workbooks, query logs and size evidence stay in place.
            if report.parent() == self.model.parent()
                && report.is_dir()
                && report
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("report"))
            {
                let name = file_name(report)?;
                copy_tree(report, &root.join(name))?;
                reports.push(PathBuf::from(name));
            } else {
                reports.push(report.clone());
            }
        }
        if let Some(path) = &self.project
            && path.parent() == self.model.parent()
            && reports
                .iter()
                .any(|r| r.is_relative() && r.file_stem() == path.file_stem())
        {
            fs::copy(path, root.join(file_name(path)?))?;
        }
        if let Some(path) = &self.manifest {
            fs::create_dir(root.join(".ripbi"))?;
            fs::copy(path, root.join(MANIFEST_PATH))?;
        }
        let settings = self.config.as_ref().map(|c| &c.config);
        let mut values = toml::Table::new();
        let encode = |value: &Path| toml::Value::String(value.to_string_lossy().into_owned());
        values.insert("target".into(), target.into());
        values.insert(
            "reports".into(),
            toml::Value::Array(reports.iter().map(|r| encode(r)).collect()),
        );
        if let Some(path) = &self.queries {
            values.insert("queries_from".into(), encode(path));
        }
        if let Some(item) = &self.item {
            values.insert("queries_item".into(), item.as_str().into());
        }
        let mut scan = toml::Table::new();
        scan.insert(
            "stats_from".into(),
            self.stats.as_deref().map_or_else(|| "none".into(), encode),
        );
        if let Some(config) = settings {
            scan.insert(
                "ignore".into(),
                toml::Value::Array(config.ignore.iter().cloned().map(Into::into).collect()),
            );
            if config.no_external_consumers {
                scan.insert("external_consumers".into(), "none".into());
            }
            let mut apps = toml::Table::new();
            for app in &config.apps {
                let models = app
                    .models
                    .iter()
                    .map(|m| {
                        if discover::resolve_model(m)
                            .is_ok_and(|t| discover::canonical_key(&t.item_root) == self.model)
                        {
                            target.into()
                        } else {
                            encode(m)
                        }
                    })
                    .collect();
                apps.insert(
                    app.app.to_string_lossy().into_owned(),
                    toml::Value::Array(models),
                );
            }
            if !apps.is_empty() {
                values.insert("apps".into(), apps.into());
            }
        }
        values.insert("scan".into(), scan.into());
        fs::write(
            root.join("ripbi.toml"),
            toml::to_string(&values).map_err(|e| ScanError::new(e.to_string()))?,
        )?;
        // Check the exported configuration as a user would open it, before
        // making the staged project visible at the requested destination.
        let request = ScanRequest {
            cwd: absolute(root)?,
            no_input: true,
            ..ScanRequest::default()
        };
        let result = super::complete(scan::run(&request, &mut ())?, reviewed.strict)?;
        let actual = &result.output;
        if actual.roots != expected.roots
            || actual.kept != expected.kept
            || actual.queried != expected.queried
            || actual.reports.len() != expected.reports.len()
            || actual.unused_raw != expected.unused_raw
            || actual.broken_raw != expected.broken_raw
            || actual.broken_artifacts_raw != expected.broken_artifacts_raw
            || actual.skips.len() > expected.skips.len()
            || actual.consumer_coverage != expected.consumer_coverage
        {
            return Err(ScanError::new(
                "reopening the project copy changed its evidence or coverage",
            )
            .with_hint("check external paths or export the reviewed patch instead"));
        }
        if self.fingerprint()? != reviewed.fingerprint {
            return Err(super::stale());
        }
        self.check_destination(dest)?;
        fs::rename(root, dest)?;
        Ok(())
    }
}

fn model_files(root: &Path) -> Result<BTreeMap<String, Vec<u8>>, ScanError> {
    files(root)?
        .into_iter()
        .map(|p| {
            let relative = p
                .strip_prefix(root)
                .map_err(|_| error("invalid project path"))?;
            let name = relative
                .iter()
                .map(|s| file_name(Path::new(s)))
                .collect::<Result<Vec<_>, _>>()?
                .join("/");
            Ok((name, fs::read(p)?))
        })
        .collect()
}

/// Contains the only model tomix is ever given.
pub(super) struct Scratch {
    pub dir: TempDir,
    pub model: PathBuf,
}

pub(super) fn write_new(path: &Path, bytes: &[u8]) -> Result<(), ScanError> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(bytes)?;
    temp.persist_noclobber(path)
        .map_err(|e| ScanError::from(e.error))?;
    Ok(())
}
