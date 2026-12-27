//! Only input references and fingerprints. Never store the tenant form,
//! authentication state, an export definition, or query-log rows.
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ripbi_app::{
    config,
    manifest::MANIFEST_PATH,
    scan::{self, ScanOutcome, ScanRequest},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::analysis::ScanOptions;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Role {
    Project,
    Model,
    Report,
    Selection,
    QueryLog,
    Statistics,
    Config,
    Manifest,
    Baseline,
}

impl Role {
    pub fn label(self) -> &'static str {
        match self {
            Self::Project => "Opened project",
            Self::Model => "Model",
            Self::Report => "Report",
            Self::Selection => "Report selection",
            Self::QueryLog => "Query log",
            Self::Statistics => "Storage source",
            Self::Config => "Scan configuration",
            Self::Manifest => "Fetch manifest",
            Self::Baseline => "Comparison folder",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    Current,
    Changed,
    Missing,
    Unavailable,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Current => "Unchanged",
            Self::Changed => "Changed",
            Self::Missing => "Missing",
            Self::Unavailable => "Could not verify",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Input {
    pub role: Role,
    pub path: PathBuf,
    pub directory: bool,
    fingerprint: Option<String>,
    #[serde(default)]
    pub relinked: bool,
}

fn local(path: &Path) -> bool {
    #[cfg(windows)]
    if !matches!(
        path.components().next(),
        Some(std::path::Component::Prefix(prefix))
            if matches!(prefix.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_))
    ) {
        return false;
    }
    let s = path.to_string_lossy();
    path.is_absolute() && path.parent().is_some() && !s.starts_with("//") && !s.contains("://")
}

impl Input {
    pub fn status(&self) -> Status {
        if !local(&self.path) {
            return Status::Unavailable;
        }
        match fingerprint(self.role, &self.path) {
            Ok(hash) if self.fingerprint.as_ref() == Some(&hash) => Status::Current,
            Ok(_) => Status::Changed,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Status::Missing,
            Err(_) => Status::Unavailable,
        }
    }
}

fn fingerprint(role: Role, root: &Path) -> io::Result<String> {
    // Search roots and the opened project can cover an entire repository.
    // The resolved model and each report receive their own content digest.
    let mut hash = Sha256::new();
    let mut pending = vec![root.to_path_buf()];
    let mut buffer = vec![0u8; 65536];
    let mut remaining = 100_000_usize;
    // Directory paths in a shared review are untrusted. Bound the walk, skip
    // generated files and refuse links, devices and special files.
    while let Some(path) = pending.pop() {
        let info = fs::symlink_metadata(&path)?;
        if info.is_symlink() || (!info.is_file() && !info.is_dir()) {
            return Err(io::Error::other("linked or special path"));
        }
        let name = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .as_os_str()
            .as_encoded_bytes();
        hash.update((name.len() as u64).to_le_bytes());
        hash.update([u8::from(info.is_dir())]);
        hash.update(name);
        if info.is_dir() {
            if path == root && matches!(role, Role::Project | Role::Selection) {
                // Capture additions to the search scope. Hash report contents
                // only once, under their resolved Report entries.
                let mut names = fs::read_dir(root)?
                    .take(100_001)
                    .map(|entry| entry.map(|e| e.file_name()))
                    .collect::<Result<Vec<_>, _>>()?;
                if names.len() > remaining {
                    return Err(io::Error::other("too many files"));
                }
                names.sort();
                for name in names {
                    let child = Path::new(&name);
                    if !super::is_session(child) && !name.as_encoded_bytes().starts_with(b".") {
                        hash.update((name.len() as u64).to_le_bytes());
                        hash.update(name.as_encoded_bytes());
                    }
                }
                continue;
            }
            let mut children = Vec::new();
            for entry in fs::read_dir(&path)? {
                let entry = entry?;
                remaining = remaining
                    .checked_sub(1)
                    .ok_or_else(|| io::Error::other("too many files"))?;
                if !super::is_session(&entry.path())
                    && !matches!(
                        entry.file_name().to_str(),
                        Some(".git" | ".pbi" | "target" | "node_modules")
                    )
                {
                    children.push(entry.path());
                }
            }
            children.sort();
            pending.extend(children);
        } else {
            hash.update(info.len().to_le_bytes());
            let mut file = fs::File::open(&path)?;
            loop {
                let read = file.read(&mut buffer)?;
                if read == 0 {
                    break;
                }
                hash.update(&buffer[..read]);
            }
        }
    }
    let mut text = String::new();
    for byte in hash.finalize() {
        use std::fmt::Write as _;
        let _ = write!(&mut text, "{byte:02x}");
    }
    Ok(text)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Inputs {
    pub(super) scanned_at: String,
    pub(super) files: Vec<Input>,
    pub(super) options: ScanOptions,
}

impl Inputs {
    pub(crate) fn capture(
        primary: &Path,
        chosen: &[PathBuf],
        options: &ScanOptions,
        request: &ScanRequest,
        outcome: &ScanOutcome,
    ) -> Self {
        let mut files = Vec::new();
        let mut add = |role: Role, path: &Path| {
            let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
            let directory = path.is_dir();
            let fingerprint = if local(&path) {
                fingerprint(role, &path).ok()
            } else {
                None
            };
            files.push(Input {
                role,
                path,
                directory,
                fingerprint,
                relinked: false,
            });
        };
        let model = Path::new(&outcome.output.target);
        if primary != model {
            add(Role::Project, primary);
        }
        add(Role::Model, model);
        for report in &outcome.output.reports {
            add(Role::Report, Path::new(report));
        }
        for path in chosen {
            add(Role::Selection, path);
        }
        if let Some(path) =
            scan::query_log_path(request.queries_from.as_deref(), outcome.config.as_ref())
        {
            add(Role::QueryLog, &path);
        }
        if let Some(path) = &outcome.output.stats_source {
            add(Role::Statistics, Path::new(path));
        }
        if let Some(path) = &options.compare_root {
            add(Role::Baseline, path);
        }
        if let Ok(Some(config)) = config::find_in(&request.cwd) {
            add(Role::Config, &config.root.join("ripbi.toml"));
        }
        if let Some(parent) = model.parent() {
            let manifest = parent.join(MANIFEST_PATH);
            if manifest.is_file() {
                add(Role::Manifest, &manifest);
            }
        }
        let mut options = options.clone();
        if options.queries_item.is_empty() {
            options.queries_item = scan::query_log_item(None, outcome.config.as_ref())
                .unwrap_or_default()
                .into();
        }
        // Paths are stored once in the typed file list so relinking cannot
        // leave a stale hidden copy of an evidence path.
        options.queries_from = None;
        options.compare_root = None;
        if !options
            .stats_from
            .as_ref()
            .is_some_and(|p| p.as_os_str().eq_ignore_ascii_case("none"))
        {
            options.stats_from = None;
        }
        Self {
            scanned_at: ripbi_app::fetch::layout::rfc3339(SystemTime::now()),
            files,
            options,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.files.iter().filter(|f| f.role == Role::Model).count() != 1
            || self.files.len() > 10000
            || self.scanned_at.is_empty()
            || self.options.compare_root.is_some()
            || self.options.queries_from.is_some()
            || self
                .options
                .stats_from
                .as_ref()
                .is_some_and(|p| !p.as_os_str().eq_ignore_ascii_case("none"))
            || self.files.iter().any(|f| !local(&f.path))
        {
            return Err("The session has invalid or non-local input references.".into());
        }
        Ok(())
    }

    pub(super) fn status(&self) -> Vec<Status> {
        self.files.iter().map(Input::status).collect()
    }

    pub(super) fn relink(&mut self, index: usize, path: PathBuf) -> Result<(), String> {
        let selected = self.files.get(index).ok_or("Unknown input.")?;
        if !local(&path) || !path.exists() || selected.directory != path.is_dir() {
            return Err("Choose an existing local input of the same kind.".into());
        }
        let old = selected.path.clone();
        let project = matches!(selected.role, Role::Project | Role::Model);
        let pair = if matches!(selected.role, Role::Project | Role::Selection) && selected.directory
        {
            Some((old.as_path(), path.as_path()))
        } else if project {
            old.parent().zip(path.parent())
        } else {
            None
        };
        for file in &mut self.files {
            let replacement = if file.path == old {
                Some(path.clone())
            } else if let Some((from, to)) = pair
                && !file.path.exists()
            {
                file.path
                    .strip_prefix(from)
                    .ok()
                    .map(|s| to.join(s))
                    .filter(|p| p.exists())
            } else {
                None
            };
            if let Some(p) = replacement {
                file.path = p;
                file.relinked = true;
            }
        }
        Ok(())
    }

    /// Relinked reports are explicit local anchors, even when discovery in
    /// the original PBIP still points to their old location.
    pub(super) fn request(&self) -> Result<(PathBuf, Vec<PathBuf>, ScanOptions), String> {
        self.validate()?;
        let one = |role| {
            self.files
                .iter()
                .find(|f| f.role == role)
                .map(|f| f.path.clone())
        };
        let many = |role| {
            self.files
                .iter()
                .filter(|f| f.role == role)
                .map(|f| f.path.clone())
                .collect::<Vec<_>>()
        };
        let mut options = self.options.clone();
        options.queries_from = one(Role::QueryLog);
        options.compare_root = one(Role::Baseline);
        options.stats_from = one(Role::Statistics).or(options.stats_from);
        let model = one(Role::Model).ok_or("No saved model path.")?;
        let explicit = self
            .files
            .iter()
            .any(|f| f.relinked && matches!(f.role, Role::Report | Role::Model));
        let target = if explicit {
            model
        } else {
            one(Role::Project).unwrap_or(model)
        };
        let reports = many(if explicit {
            Role::Report
        } else {
            Role::Selection
        });
        Ok((target, reports, options))
    }
}
