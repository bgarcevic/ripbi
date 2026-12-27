use std::{
    io::{self, Write},
    path::Path,
};

use serde_json::{Value, json};

use super::{BaselineState, Finding, LintOutcome, Severity};
use crate::sarif;

fn level(severity: Severity) -> &'static str {
    match severity {
        Severity::Info => "note",
        Severity::Warning => "warning",
        Severity::Error => "error",
    }
}

impl LintOutcome {
    /// Writes the versioned lint result as UTF-8 JSON.
    /// # Errors
    /// Returns an error when the destination cannot be written.
    pub fn write_json(&self, mut writer: impl Write) -> io::Result<()> {
        serde_json::to_writer_pretty(&mut writer, self)?;
        writeln!(writer)
    }

    /// Writes a SARIF 2.1.0 log including custom rules and selected suppressions.
    /// # Errors
    /// Returns an error when the destination cannot be written.
    pub fn write_sarif(&self, mut writer: impl Write) -> io::Result<()> {
        let rules: Vec<_> = self
            .rules
            .iter()
            .map(|rule| {
                json!({
                    "id": rule.id,
                    "shortDescription": {"text": rule.title},
                    "defaultConfiguration": {"level": level(rule.severity), "enabled": rule.enabled},
                    "properties": {"scope": rule.scope, "source": rule.source}
                })
            })
            .collect();
        let mut results: Vec<_> = self
            .findings
            .iter()
            .map(|f| sarif_result(f, &self.root))
            .collect();
        let mut notifications: Vec<_> = self
            .coverage
            .iter()
            .filter(|item| item.status == super::CoverageStatus::Incomplete)
            .map(|item| {
                let reason = item.reason.as_deref().unwrap_or_default();
                let message = format!(
                    "Incomplete coverage for {} in {}. {reason}",
                    item.rule_id,
                    item.artifact.display()
                );
                json!({"level": "warning", "message": {"text": message}})
            })
            .collect();
        if let Some(compare) = &self.compare {
            results.extend(compare.fixed.iter().map(|f| sarif_result(f, &self.root)));
            notifications = compare
                .gaps
                .iter()
                .map(|gap| json!({"level":"warning","message":{"text":gap}}))
                .collect();
        }
        let base = format!(
            "{}/",
            sarif::absolute_uri(&self.root, &self.root).trim_end_matches('/')
        );
        let mut log = json!({
            "version": "2.1.0",
            "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
            "runs": [{
                "tool": {"driver": {
                    "name": "ripbi lint", "version": env!("CARGO_PKG_VERSION"), "rules": rules
                }},
                "originalUriBaseIds": {"%SRCROOT%": {"uri": base}},
                "invocations": [{
                    "executionSuccessful": self.exit_code() != 2,
                    "toolExecutionNotifications": notifications
                }],
                "properties": {
                    "verdict": self.verdict, "suppressed": self.suppressed,
                    "failOn": self.fail_on, "strict": self.strict,
                    "duplicateGroups": self.duplicate_groups,
                },
                "results": results
            }]
        });
        if let Some(compare) = &self.compare {
            log["runs"][0]["properties"]["compare"] = json!(compare);
        }
        serde_json::to_writer_pretty(&mut writer, &log)?;
        writeln!(writer)
    }
}

fn sarif_result(f: &Finding, root: &Path) -> Value {
    let artifact = if let Some(uri) = sarif::relative_uri(&f.location.path, root) {
        json!({"uri":uri,"uriBaseId":"%SRCROOT%"})
    } else {
        json!({"uri":sarif::absolute_uri(&f.location.path,root)})
    };
    let mut physical = json!({"artifactLocation":artifact});
    if let Some(line) = f.location.line {
        physical["region"] = json!({"startLine":line});
    }
    let mut row = json!({
        "ruleId": f.rule_id,
        "level": level(f.severity),
        "message": {"text": format!("{}: {}", f.label, f.message)},
        "locations": [{
            "physicalLocation": physical,
            "logicalLocations": [{"fullyQualifiedName": f.owner}]
        }],
        "properties": {"member": f.location.member, "jsonPointer": f.location.pointer}
    });
    if let Some(state) = f.baseline_state {
        row["properties"]["comparison"] = json!(state);
        match state {
            BaselineState::New => row["baselineState"] = json!("new"),
            BaselineState::Existing => row["baselineState"] = json!("unchanged"),
            BaselineState::Fixed => {
                row["baselineState"] = json!("absent");
                row["level"] = json!("none");
            }
            BaselineState::Unverified => {}
        }
    }
    if let Some(size) = f.reclaimable {
        row["properties"]["reclaimable"] = json!(size);
    }
    if let Some(group) = f.duplicate_group {
        row["properties"]["duplicateGroup"] = json!(group);
    }
    if !f.suppressions.is_empty() {
        let suppressions: Vec<_> = f
            .suppressions
            .iter()
            .map(|source| {
                let kind = match source.as_str() {
                    "model annotation" | "object annotation" => "inSource",
                    _ => "external",
                };
                json!({"kind": kind, "justification": source})
            })
            .collect();
        row["suppressions"] = json!(suppressions);
    }
    row
}
