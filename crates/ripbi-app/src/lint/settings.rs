use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use super::{
    IgnoreScope, LintRequest, Severity,
    policy::{self, Policy},
};
use crate::{ScanError, config, discover};
use sha2::{Digest, Sha256};
use toml_edit::{Array, DocumentMut, Item, Table, TableLike, value};

pub(super) fn user_path() -> Option<PathBuf> {
    let base = env::var_os("XDG_CONFIG_HOME")
        .filter(|p| Path::new(p).is_absolute())
        .map(PathBuf::from)
        .or_else(|| {
            if cfg!(windows) {
                env::var_os("APPDATA").map(PathBuf::from)
            } else {
                env::var_os("HOME").map(|h| {
                    Path::new(&h).join(if cfg!(target_os = "macos") {
                        "Library/Application Support"
                    } else {
                        ".config"
                    })
                })
            }
        });
    base.map(|p| p.join("ripbi/lint.toml"))
}

/// Returns the settings file a persistent action will edit.
/// # Errors
/// Returns invalid project settings or missing user-directory errors.
pub fn config_path(request: &LintRequest, scope: &IgnoreScope) -> Result<PathBuf, ScanError> {
    if scope == &IgnoreScope::User {
        return user_path()
            .ok_or_else(|| ScanError::new("could not locate the user configuration directory"));
    }
    let mut start = request.config_start();
    if let Some(loaded) = config::find_in(&start)? {
        return Ok(loaded.root.join("ripbi.toml"));
    }
    if start.ends_with("definition") || start.join("model.tmdl").is_file() {
        start.pop();
    }
    if start.extension().is_some_and(|ext| {
        ext.eq_ignore_ascii_case("SemanticModel") || ext.eq_ignore_ascii_case("Report")
    }) {
        start.pop();
    }
    Ok(start.join("ripbi.toml"))
}

fn subtable<'a>(
    parent: &'a mut dyn TableLike,
    key: &str,
) -> Result<&'a mut dyn TableLike, ScanError> {
    parent
        .entry(key)
        .or_insert_with(|| Item::Table(Table::new()))
        .as_table_like_mut()
        .ok_or_else(|| ScanError::new(format!("{key} must be a table")))
}

fn array<'a>(parent: &'a mut dyn TableLike, key: &str) -> Result<&'a mut Array, ScanError> {
    parent
        .entry(key)
        .or_insert_with(|| value(Array::new()))
        .as_array_mut()
        .ok_or_else(|| ScanError::new(format!("{key} must be an array")))
}

fn written_path(path: &Path, dir: &Path) -> String {
    let base = discover::canonical_key(dir);
    let absolute = discover::canonical_key(path);
    if let Some(relative) = discover::relative_path(&base, &absolute) {
        return if relative.is_empty() {
            ".".into()
        } else {
            relative
        };
    }
    let path = absolute.to_string_lossy();
    #[cfg(windows)]
    {
        // Canonical Windows paths use verbatim drive/UNC prefixes internally.
        // On another volume the config needs an ordinary absolute path.
        if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
            return format!("//{}", unc.replace('\\', "/"));
        }
        if let Some(drive) = path.strip_prefix(r"\\?\")
            && drive.as_bytes().get(1) == Some(&b':')
        {
            return drive.replace('\\', "/");
        }
        path.replace('\\', "/")
    }
    #[cfg(not(windows))]
    path.into_owned()
}

fn read_existing(path: &Path) -> Result<String, ScanError> {
    match fs::read_to_string(path) {
        Ok(v) => Ok(v),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(ScanError::new(format!(
            "cannot read {}: {e}",
            path.display()
        ))),
    }
}

fn edit(
    request: &LintRequest,
    scope: &IgnoreScope,
    change: impl FnOnce(&mut dyn TableLike, &Path) -> Result<bool, ScanError>,
) -> Result<PathBuf, ScanError> {
    let path = config_path(request, scope)?;
    let dir = path
        .parent()
        .ok_or_else(|| ScanError::new("settings file needs a parent directory"))?;
    fs::create_dir_all(dir)?;
    // A stable lock survives atomic replacement of the actual TOML file.
    let key = discover::canonical_key(dir).join(path.file_name().unwrap_or_default());
    let digest = Sha256::digest(key.as_os_str().as_encoded_bytes());
    let digest: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(env::temp_dir().join(format!("ripbi-lint-{digest}.lock")))?;
    lock.lock()?;
    let old = read_existing(&path)?;
    let mut doc = old
        .parse::<DocumentMut>()
        .map_err(|e| ScanError::new(format!("cannot edit {}: {e}", path.display())))?;
    let section = subtable(doc.as_table_mut(), "lint")?;
    if !change(section, dir)? {
        return Ok(path);
    }
    let updated = doc.to_string();
    if updated != old {
        #[derive(serde::Deserialize)]
        struct Candidate {
            lint: super::LintConfig,
        }
        let prospective: Candidate = toml::from_str(&updated)
            .map_err(|e| ScanError::new(format!("invalid lint settings: {e}")))?;
        Policy::with_config(request, Some((&path, scope, prospective.lint)))?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        if let Ok(meta) = fs::metadata(&path) {
            file.as_file().set_permissions(meta.permissions())?;
        }
        file.write_all(updated.as_bytes())?;
        file.as_file().sync_all()?;
        if read_existing(&path)? != old {
            return Err(ScanError::new(format!(
                "{} changed during the edit; retry",
                path.display()
            )));
        }
        file.persist(&path)
            .map_err(|e| ScanError::new(format!("cannot save {}: {e}", path.display())))?;
    }
    Ok(path)
}

/// Persist or remove a rule suppression, preserving other settings.
/// # Errors
/// Returns config, unknown rule, or write failures.
pub fn set_ignore(
    request: &LintRequest,
    id: &str,
    scope: &IgnoreScope,
    ignored: bool,
) -> Result<PathBuf, ScanError> {
    let canonical = if ignored {
        policy::rules(request)?
            .into_iter()
            .find(|r| r.id.eq_ignore_ascii_case(id))
            .ok_or_else(|| ScanError::new(format!("unknown lint rule {id}")))?
            .id
    } else {
        id.to_string()
    };
    edit(request, scope, |lint, dir| {
        let target = if let IgnoreScope::Model(path) = scope {
            let target = discover::resolve_model(&request.absolute(path))?;
            let key = policy::model_key(&target.item_root);
            let models = subtable(lint, "models")?;
            let already = models
                .iter()
                .map(|(k, _)| k)
                .find(|k| policy::model_key(&dir.join(k)) == key)
                .map(str::to_string);
            subtable(models, &already.unwrap_or_else(|| written_path(&key, dir)))?
        } else {
            lint
        };
        let list = array(target, "ignore")?;
        let matches_id = |v: &toml_edit::Value| {
            v.as_str()
                .is_some_and(|id| id.eq_ignore_ascii_case(&canonical))
        };
        if list.iter().any(matches_id) == ignored {
            return Ok(false);
        }
        if ignored {
            list.push(canonical);
        } else {
            list.retain(|v| !matches_id(v));
        }
        Ok(true)
    })
}

/// Validates and attaches a pack to the project.
/// # Errors
/// Returns invalid pack, conflicting rule ID, and write errors.
pub fn add_pack(request: &LintRequest, pack: &Path) -> Result<PathBuf, ScanError> {
    let path = request.absolute(pack);
    policy::validate_pack(&path)?;
    edit(request, &IgnoreScope::Project, |lint, dir| {
        let list = array(lint, "packs")?;
        if list
            .iter()
            .filter_map(|v| v.as_str())
            .any(|p| discover::canonical_key(&dir.join(p)) == discover::canonical_key(&path))
        {
            return Ok(false);
        }
        list.push(written_path(&path, dir));
        Ok(true)
    })
}

/// Saves the bundled lint profile in this project.
///
/// # Errors
/// Returns invalid configuration and write errors.
pub fn set_profile(request: &LintRequest, profile: super::Profile) -> Result<PathBuf, ScanError> {
    edit(request, &IgnoreScope::Project, |lint, _| {
        let name = profile.to_string();
        if lint.get("profile").and_then(Item::as_str) == Some(&name) {
            return Ok(false);
        }
        lint.insert("profile", value(name));
        Ok(true)
    })
}

fn rule_options<'a>(
    lint: &'a mut dyn TableLike,
    id: &str,
) -> Result<&'a mut dyn TableLike, ScanError> {
    let rules = subtable(lint, "rules")?;
    let key = rules
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(id))
        .map(|(k, _)| k.to_owned())
        .unwrap_or_else(|| id.to_owned());
    subtable(rules, &key)
}

/// Updates the visible visual budget on a desktop report page.
/// # Errors
/// Returns invalid option, unknown rule and write errors.
pub fn set_visual_budget(request: &LintRequest, id: &str, max: u64) -> Result<PathBuf, ScanError> {
    edit(request, &IgnoreScope::Project, |lint, _| {
        rule_options(lint, id)?.insert(
            "max_visuals",
            value(
                i64::try_from(max)
                    .map_err(|_| ScanError::new("max_visuals exceeds the TOML integer range"))?,
            ),
        );
        Ok(true)
    })
}

/// Saves the supplied project-level options of a rule.
/// # Errors
/// Returns invalid option, unknown rule and write errors.
pub fn set_rule_options(
    request: &LintRequest,
    id: &str,
    enabled: Option<bool>,
    severity: Option<Severity>,
    max_pages: Option<u64>,
) -> Result<PathBuf, ScanError> {
    edit(request, &IgnoreScope::Project, |lint, _| {
        let opts = rule_options(lint, id)?;
        if let Some(v) = enabled {
            opts.insert("enabled", value(v));
        }
        if let Some(v) = severity {
            opts.insert("severity", value(v.to_string()));
        }
        if let Some(v) = max_pages {
            opts.insert(
                "max_pages",
                value(
                    i64::try_from(v)
                        .map_err(|_| ScanError::new("max_pages exceeds the TOML integer range"))?,
                ),
            );
        }
        Ok(true)
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn settings_on_another_drive_or_unc_share_use_ordinary_absolute_paths() {
        let project = Path::new(r"\\?\C:\bi\project");
        assert_eq!(
            written_path(Path::new(r"\\?\D:\quality\pack.yml"), project),
            "D:/quality/pack.yml"
        );
        assert_eq!(
            written_path(Path::new(r"\\?\UNC\server\share\Finance.bim"), project),
            "//server/share/Finance.bim"
        );
    }
}
