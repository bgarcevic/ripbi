//! Small, non-interactive tomix boundary. No shell, force, stage or sync.
//! The program receives only the absolute scratch path and selected IDs.
use std::fs;
use std::process::{Command, Stdio};

use ripbi_core::{ObjectId, TabularDatabase};
use serde_json::Value;

use super::{ScanError, project::Scratch};

fn invoke(mut command: Command) -> Result<Value, ScanError> {
    let output = command
        .args([
            "--non-interactive",
            "--no-sync",
            "--yes",
            "--output-format",
            "json",
            "--error-format",
            "json",
        ])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| {
            ScanError::new(format!("cannot run tomix (tx): {e}"))
                .with_hint("install tomix with tx rm --from support and put tx on PATH")
        })?;
    let parsed = serde_json::from_slice::<Value>(&output.stdout)
        .or_else(|_| serde_json::from_slice::<Value>(&output.stderr))
        .unwrap_or_default();
    if let Some(message) = parsed["error"].as_str() {
        return Err(ScanError::new(format!(
            "tomix refused the change: {message}"
        )));
    }
    if (!output.status.success() && parsed["data"]["status"] != "preview")
        || !parsed["data"].is_object()
    {
        let text = String::from_utf8_lossy(&output.stderr);
        return Err(ScanError::new(format!(
            "tomix returned no usable preview or save confirmation: {}",
            text.trim().chars().take(500).collect::<String>()
        ))
        .with_hint("check that tx rm --help includes --from and update tomix if necessary"));
    }
    Ok(parsed["data"].clone())
}

fn saved(data: &Value) -> Result<(), ScanError> {
    if data["saved"] != true || data["newValidationErrors"].as_u64().unwrap_or_default() > 0 {
        return Err(ScanError::new("tomix did not confirm a valid local save"));
    }
    Ok(())
}

#[derive(Default, Debug)]
pub(super) struct Changes {
    pub cascades: Vec<String>,
    pub requires_approval: bool,
    pub blocked: Vec<String>,
}

fn describe(values: &Value) -> Vec<String> {
    values
        .as_array()
        .into_iter()
        .flatten()
        .map(|value| {
            value
                .as_str()
                .or_else(|| value["description"].as_str())
                .or_else(|| value["path"].as_str())
                .map_or_else(|| value.to_string(), str::to_owned)
        })
        .collect()
}

fn inspect(data: &Value, expected: usize) -> Changes {
    let mut changes = Changes {
        cascades: describe(&data["cascades"]),
        ..Changes::default()
    };
    changes.requires_approval = data["cascades"].as_array().is_some_and(|rows| {
        rows.iter()
            .any(|r| r["requiresCascade"].as_bool().unwrap_or(true))
    });
    for reason in describe(&data["blockedBy"]) {
        if reason == "cascade" {
            changes.requires_approval = true;
        } else {
            changes.blocked.push(reason);
        }
    }
    for reference in describe(&data["brokenReferences"]) {
        changes
            .blocked
            .push(format!("Would break DAX in {reference}"));
    }
    if data["status"] != "preview"
        || data["saved"] != false
        || data["targets"]
            .as_array()
            .is_none_or(|rows| rows.len() != expected)
    {
        changes
            .blocked
            .push("tomix did not preview every selected target".into());
    }
    if let Some(rows) = data["targets"].as_array() {
        for row in rows {
            if !matches!(row["action"].as_str(), Some("remove" | "subsumed")) {
                changes.blocked.push(format!(
                    "tomix cannot remove {} ({})",
                    row["path"], row["action"]
                ));
            }
        }
    }
    if data["reason"].is_string() && changes.blocked.is_empty() && !changes.requires_approval {
        changes.blocked.push(data["reason"].to_string());
    }
    changes
}

impl Scratch {
    fn tx(&self, verb: &str) -> Command {
        let mut command = Command::new("tx");
        command.current_dir(self.dir.path()).arg(verb);
        command
    }

    pub fn keep(&self, id: &ObjectId, reason: &str) -> Result<(), ScanError> {
        let mut set = self.tx("set");
        set.arg(id.to_string())
            .arg(&self.model)
            .args(["--type", "measure", "--set"])
            .arg(format!("Annotation:ripbi_keep={reason}"))
            .arg("--save");
        saved(&invoke(set)?)
    }

    pub fn remove(&self, db: &TabularDatabase, ids: &[&ObjectId]) -> Result<Changes, ScanError> {
        if ids.is_empty() {
            return Ok(Changes::default());
        }
        let input = self.dir.path().join("selected.jsonl");
        let mut file = fs::File::create(&input)?;
        crate::tx_rm::write(&mut file, "cleanup selection", db, ids)?;
        drop(file);
        let command = || {
            let mut rm = self.tx("rm");
            rm.arg("--from").arg(&input).arg(&self.model);
            rm
        };
        let preview = invoke(command())?;
        let mut changes = inspect(&preview, ids.len());
        if !changes.blocked.is_empty() {
            return Ok(changes);
        }
        let mut save = command();
        // This always targets the disposable copy. Exporting this exact
        // change is a separate operation with explicit cascade review.
        save.arg("--save");
        if changes.requires_approval {
            save.arg("--cascade");
        }
        let data = invoke(save)?;
        saved(&data)?;
        for extra in describe(&data["cascades"]) {
            if !changes.cascades.contains(&extra) {
                changes.requires_approval = true;
                changes.cascades.push(extra);
            }
        }
        Ok(changes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cascade_needs_review_and_never_excuses_an_invalid_target() {
        let mut report = json!({"status":"preview","saved":false,"targets":[{"action":"remove"}],
            "cascades":[{"description":"relationship","requiresCascade":true}],
            "reason":"would_block","blockedBy":["cascade"]});
        let changes = inspect(&report, 1);
        assert!(changes.requires_approval && changes.blocked.is_empty());
        assert_eq!(changes.cascades, ["relationship"]);
        assert!(!inspect(&report, 2).blocked.is_empty());
        report["brokenReferences"] = json!(["Sales/Other"]);
        assert!(!inspect(&report, 1).blocked.is_empty());
    }
}
