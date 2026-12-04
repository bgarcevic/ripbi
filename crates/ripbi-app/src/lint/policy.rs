use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};

use ripbi_core::lint::{Rule, RulePack, curated_rules};
use serde::Deserialize;

use super::{IgnoreScope, IgnoreSetting, LintRequest, Profile, RuleInfo, Severity, settings};
use crate::{ScanError, config, discover};

/// Team policy under the `[lint]` section of ripbi.toml.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LintConfig {
    defaults: Option<bool>,
    profile: Option<Profile>,
    packs: Vec<PathBuf>,
    fail_on: Option<Severity>,
    ignore: Vec<String>,
    rules: BTreeMap<String, RuleOptions>,
    models: BTreeMap<PathBuf, ModelPolicy>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ModelPolicy {
    ignore: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RuleOptions {
    ignore: Vec<String>,
    enabled: Option<bool>,
    severity: Option<Severity>,
    max_pages: Option<u64>,
    max_visuals: Option<u64>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Personal {
    lint: LintConfig,
}

pub(super) struct Policy {
    pub profile: Profile,
    pub rules: Vec<(Rule, RuleInfo)>,
    pub packs: Vec<PathBuf>,
    pub fail_on: Severity,
    ignores: Vec<IgnoreSetting>,
}

/// Loads and validates one versioned YAML or JSON pack without opening a model.
/// # Errors
/// Returns path-qualified file, parsing and validation errors.
pub fn validate_pack(path: &Path) -> Result<RulePack, ScanError> {
    let contents = fs::read_to_string(path)
        .map_err(|e| ScanError::new(format!("cannot read pack {}: {e}", path.display())))?;
    let error = |s: String| ScanError::new(format!("invalid pack {}: {s}", path.display()));
    let extension = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let contents = contents.trim_start_matches('\u{feff}');
    if extension == "json" && contents.trim_start().starts_with('[') {
        let rows: Vec<serde_json::Value> =
            serde_json::from_str(contents).map_err(|e| error(e.to_string()))?;
        let definitions = rows
            .into_iter()
            .enumerate()
            .map(|(i, row)| {
                let id = row
                    .get("ID")
                    .and_then(|v| v.as_str())
                    .unwrap_or("(missing ID)")
                    .to_owned();
                serde_json::from_value(row).map_err(|e| error(format!("BPA rule[{i}] {id}: {e}")))
            })
            .collect::<Result<Vec<_>, _>>()?;
        return ripbi_core::lint::import_bpa(definitions).map_err(error);
    }
    // Keep the ID available when reporting errors in other fields of that rule.
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct PackFile {
        version: u32,
        rules: Vec<serde_json::Value>,
    }
    let raw: PackFile = match extension.as_str() {
        "yaml" | "yml" => serde_saphyr::from_str(contents).map_err(|e| error(e.to_string()))?,
        "json" => serde_json::from_str(contents).map_err(|e| error(e.to_string()))?,
        _ => return Err(error("expected a .yaml, .yml, or .json file".into())),
    };
    let mut rules = Vec::with_capacity(raw.rules.len());
    for (index, row) in raw.rules.into_iter().enumerate() {
        let id = row
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("(missing id)")
            .to_owned();
        let rule =
            serde_json::from_value(row).map_err(|e| error(format!("rules[{index}] {id}: {e}")))?;
        rules.push(rule);
    }
    let pack = RulePack {
        version: raw.version,
        rules,
    };
    pack.validate().map_err(error)?;
    Ok(pack)
}

/// Lists the effective rule catalog without parsing project artifacts.
/// # Errors
/// Returns configuration and rule validation errors.
pub fn rules(request: &LintRequest) -> Result<Vec<RuleInfo>, ScanError> {
    Ok(Policy::read(request)?.descriptors())
}

/// Returns the selected profile and its effective catalog without reading artifacts.
/// # Errors
/// Returns configuration and rule validation errors.
pub fn rule_catalog(request: &LintRequest) -> Result<(Profile, Vec<RuleInfo>), ScanError> {
    let policy = Policy::read(request)?;
    Ok((policy.profile, policy.descriptors()))
}

impl Policy {
    pub(super) fn read(request: &LintRequest) -> Result<Self, ScanError> {
        Self::with_config(request, None)
    }

    pub(super) fn with_config(
        request: &LintRequest,
        replacement: Option<(&Path, &IgnoreScope, LintConfig)>,
    ) -> Result<Self, ScanError> {
        let mut layers = Vec::new();
        if !request.no_user_config
            && let Some(path) = settings::user_path()
        {
            match fs::read_to_string(&path) {
                Ok(s) => {
                    let cfg: Personal = toml::from_str(&s).map_err(|e| {
                        ScanError::new(format!("cannot parse {}: {e}", path.display()))
                    })?;
                    layers.push((path, IgnoreScope::User, cfg.lint));
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => {
                    return Err(ScanError::new(format!(
                        "cannot read {}: {e}",
                        path.display()
                    )));
                }
            }
        }
        if let Some(load) = config::find_in(&request.config_start())? {
            layers.push((
                load.root.join("ripbi.toml"),
                IgnoreScope::Project,
                load.config.lint,
            ));
        }
        if let Some((path, scope, cfg)) = replacement {
            let scope = if scope == &IgnoreScope::User {
                IgnoreScope::User
            } else {
                IgnoreScope::Project
            };
            if let Some(layer) = layers.iter_mut().find(|(_, s, _)| *s == scope) {
                layer.2 = cfg;
            } else if scope == IgnoreScope::User {
                layers.insert(0, (path.into(), scope, cfg));
            } else {
                layers.push((path.into(), scope, cfg));
            }
        }
        let defaults = layers
            .iter()
            .filter_map(|(_, _, c)| c.defaults)
            .next_back()
            .unwrap_or(true);
        let profile = request
            .profile
            .or_else(|| layers.iter().rev().find_map(|(_, _, c)| c.profile))
            .unwrap_or_default();
        let mut policy = Self {
            profile,
            rules: Vec::new(),
            packs: Vec::new(),
            fail_on: Severity::Warning,
            ignores: Vec::new(),
        };
        let mut ids = HashSet::new();
        if defaults {
            for rule in curated_rules() {
                let source = rule.source().unwrap_or("ripbi").to_string();
                let enabled = rule.profile().is_none_or(|minimum| minimum <= profile);
                policy.add(rule, source, enabled, &mut ids)?;
            }
        }
        let paths = layers
            .iter()
            .flat_map(|(path, _, c)| {
                c.packs
                    .iter()
                    .map(|p| path.parent().unwrap_or(Path::new(".")).join(p))
            })
            .chain(request.packs.iter().map(|p| request.absolute(p)));
        let mut seen_packs = HashSet::new();
        for path in paths {
            if !seen_packs.insert(discover::canonical_key(&path)) {
                continue;
            }
            for rule in validate_pack(&path)?.rules {
                // An explicitly imported TE definition supersedes the bundled rule
                // with that ID, even when its edited expression is unsupported.
                if rule.bpa_metadata().is_some()
                    && let Some(i) = policy.rules.iter().position(|(r, info)| {
                        info.profile.is_some() && r.id.eq_ignore_ascii_case(&rule.id)
                    })
                {
                    policy.rules.remove(i);
                    ids.remove(&rule.id.to_ascii_uppercase());
                }
                policy.add(rule, path.display().to_string(), true, &mut ids)?;
            }
            policy.packs.push(path);
        }
        for (path, scope, config) in layers {
            if let Some(level) = config.fail_on {
                policy.fail_on = level;
            }
            for (id, options) in config.rules {
                let Some((rule, info)) = policy
                    .rules
                    .iter_mut()
                    .find(|(r, _)| r.id.eq_ignore_ascii_case(&id))
                else {
                    return Err(unknown(&id, &path));
                };
                info.ignore_objects.extend(options.ignore);
                if let Some(value) = options.enabled {
                    info.enabled = value;
                }
                if let Some(value) = options.severity {
                    rule.severity = value;
                    info.severity = value;
                }
                if let Some(value) = options.max_visuals {
                    rule.set_max_visuals(value)
                        .map_err(|e| ScanError::new(format!("{}: {e}", path.display())))?;
                    info.max_visuals = Some(value);
                }
                if let Some(value) = options.max_pages {
                    rule.set_max_pages(value)
                        .map_err(|e| ScanError::new(format!("{}: {e}", path.display())))?;
                    info.max_pages = Some(value);
                }
            }
            for id in config.ignore {
                policy.add_ignore(&id, &path, scope.clone())?;
            }
            for (model, model_policy) in config.models {
                let key = model_key(&path.parent().unwrap_or(Path::new(".")).join(model));
                for id in model_policy.ignore {
                    policy.add_ignore(&id, &path, IgnoreScope::Model(key.clone()))?;
                }
            }
        }
        for (ids, enabled, flag) in [
            (&request.enable_rules, true, "--enable-rule"),
            (&request.disable_rules, false, "--disable-rule"),
        ] {
            for id in ids {
                let info = policy
                    .rules
                    .iter_mut()
                    .find(|(r, _)| r.id.eq_ignore_ascii_case(id))
                    .ok_or_else(|| ScanError::new(format!("unknown {flag} {id}")))?;
                info.1.enabled = enabled;
            }
        }
        for id in &request.ignore_rules {
            if !ids.contains(&id.to_ascii_uppercase()) {
                return Err(ScanError::new(format!("unknown --ignore-rule {id}")));
            }
        }
        policy
            .rules
            .sort_by(|(_, a), (_, b)| b.severity.cmp(&a.severity).then_with(|| a.id.cmp(&b.id)));
        Ok(policy)
    }

    fn add(
        &mut self,
        rule: Rule,
        source: String,
        enabled: bool,
        ids: &mut HashSet<String>,
    ) -> Result<(), ScanError> {
        if !ids.insert(rule.id.to_ascii_uppercase()) {
            return Err(ScanError::new(format!(
                "duplicate rule ID {} in {source}",
                rule.id
            )));
        }
        let info = RuleInfo {
            id: rule.id.clone(),
            bpa_scope: rule.bpa_metadata().map(|(_, scope)| scope.into()),
            category: rule
                .bpa_metadata()
                .and_then(|(category, _)| category.map(str::to_owned)),
            skipped_reason: rule.skipped_reason().map(str::to_owned),
            title: rule.title.clone(),
            severity: rule.severity,
            scope: rule.scope.to_string(),
            enabled,
            profile: rule.profile(),
            ignore_objects: Vec::new(),
            max_pages: rule.max_pages(),
            max_visuals: rule.max_visuals(),
            source,
        };
        self.rules.push((rule, info));
        Ok(())
    }

    fn add_ignore(&mut self, id: &str, path: &Path, scope: IgnoreScope) -> Result<(), ScanError> {
        let Some((rule, _)) = self
            .rules
            .iter()
            .find(|(r, _)| r.id.eq_ignore_ascii_case(id))
        else {
            // A personal setting may refer to a pack used only by another project.
            if scope == IgnoreScope::User {
                return Ok(());
            }
            return Err(unknown(id, path));
        };
        if matches!(scope, IgnoreScope::Model(_)) && !rule.scope.is_model() {
            return Err(ScanError::new(format!(
                "report rule {id} cannot be ignored for a semantic model in {}. Use a project or user ignore.",
                path.display()
            )));
        }
        self.ignores.push(IgnoreSetting {
            rule_id: rule.id.clone(),
            scope,
            path: path.into(),
        });
        Ok(())
    }

    pub(super) fn descriptors(&self) -> Vec<RuleInfo> {
        self.rules.iter().map(|(_, i)| i.clone()).collect()
    }

    pub(super) fn ignores_for(&self, model: Option<&Path>) -> Vec<IgnoreSetting> {
        let key = model.map(model_key);
        self.ignores
            .iter()
            .filter(|s| match &s.scope {
                IgnoreScope::Model(path) => key.as_ref() == Some(path),
                _ => true,
            })
            .cloned()
            .collect()
    }
}

fn unknown(id: &str, path: &Path) -> ScanError {
    ScanError::new(format!("unknown lint rule {id} in {}", path.display()))
}

pub(super) fn model_key(path: &Path) -> PathBuf {
    if path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("pbip"))
        && let Ok(model) = discover::resolve_model(path)
    {
        return model_key(&model.item_root);
    }
    let path = discover::canonical_key(path);
    if path.ends_with("definition") && path.join("model.tmdl").is_file() {
        return path.parent().unwrap_or(&path).into();
    }
    path
}
