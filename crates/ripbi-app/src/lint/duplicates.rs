use std::collections::BTreeSet;
use std::path::Path;

use super::{
    DuplicateGroup, DuplicateMember, Evidence, Finding, LintOutcome, LintRequest, LintSession,
    lint, report_kind, report_location,
};

impl LintOutcome {
    /// Findings for human readers, ordered by display artifact, rule ID and owner.
    /// Each shared expression appears once under the semantic model, or under a
    /// defining report when opened without a model. Its members retain their own locations.
    #[must_use]
    pub fn display_findings(&self) -> Vec<(&Path, &Finding)> {
        let mut rows = Vec::with_capacity(self.findings.len());
        let mut representatives: Vec<Option<&Finding>> = vec![None; self.duplicate_groups.len()];
        let model = self.model.as_deref();
        let rank = |f: &Finding| {
            (
                f.suppressions.is_empty(),
                Some(f.artifact.as_path()) == model,
            )
        };
        for finding in &self.findings {
            if let Some(slot) = finding
                .duplicate_group
                .and_then(|i| representatives.get_mut(i))
            {
                if slot.is_none_or(|current| rank(finding) > rank(current)) {
                    *slot = Some(finding);
                }
            } else {
                rows.push((finding.artifact.as_path(), finding));
            }
        }
        if !representatives.is_empty() {
            for (group, representative) in self.duplicate_groups.iter().zip(representatives) {
                if let Some(finding) = representative {
                    let artifact = model
                        .or_else(|| group.members.first().map(|m| m.artifact.as_path()))
                        .unwrap_or(&finding.artifact);
                    rows.push((artifact, finding));
                }
            }
            rows.sort_by_key(|(artifact, finding)| (*artifact, &finding.rule_id, &finding.owner));
        }
        rows
    }
}

impl LintSession {
    pub(super) fn record_duplicates(
        &self,
        request: &LintRequest,
        out: &mut LintOutcome,
        rule: &lint::Rule,
    ) {
        let reports: Vec<_> = self.reports.iter().map(|(_, data)| &data.value).collect();
        let evaluation = lint::evaluate_duplicate_measures(
            rule,
            self.model.as_ref().map(|(_, data)| &data.value),
            &reports,
        );
        let first = out.findings.len();
        if let Some((path, data)) = &self.model {
            out.record(
                request,
                Evidence {
                    storage: None,
                    path,
                    kind: "semantic_model",
                    skips: &data.skips,
                },
                rule,
                evaluation.model,
                |owner| self.model_location(path, owner),
            );
        }
        for ((path, data), report) in self.reports.iter().zip(evaluation.reports) {
            out.record(
                request,
                Evidence {
                    storage: None,
                    path,
                    kind: report_kind(&data.value),
                    skips: &data.skips,
                },
                rule,
                report,
                |owner| report_location(path, &data.value, owner, &rule.id),
            );
        }
        // Only publish evidence referenced by a finding visible under the requested
        // suppression policy. A visible member still identifies its complete group.
        let findings = &mut out.findings[first..];
        let visible: BTreeSet<_> = findings.iter().filter_map(|f| f.duplicate_group).collect();
        let mut published = vec![None; evaluation.groups.len()];
        for (index, group) in evaluation.groups.into_iter().enumerate() {
            if !visible.contains(&index) {
                continue;
            }
            let members = group
                .members
                .into_iter()
                .filter_map(|member| {
                    let artifact = match member.report_index {
                        Some(index) => &self.reports.get(index)?.0,
                        None => &self.model.as_ref()?.0,
                    };
                    Some(DuplicateMember {
                        artifact: artifact.clone(),
                        owner: member.id.to_string(),
                    })
                })
                .collect();
            published[index] = Some(out.duplicate_groups.len());
            out.duplicate_groups.push(DuplicateGroup {
                members,
                expression: group.expression,
            });
        }
        for finding in findings {
            finding.duplicate_group = finding.duplicate_group.and_then(|index| published[index]);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::lint::{CoverageStatus, IgnoreScope, LintRequest, Profile, run, set_ignore};
    use serde_json::{Value, json};
    use std::{
        fs,
        path::{Path, PathBuf},
    };

    const RULE: &str = "AVOID_DUPLICATE_MEASURES";

    fn report(root: &Path, label: &str, measures: Value) -> PathBuf {
        let path = root.join(format!("{label}.Report"));
        fs::create_dir_all(path.join("definition")).unwrap();
        fs::write(path.join("definition/report.json"), "{}").unwrap();
        let data = json!({"entities":[{}, {"measures":measures}]});
        fs::write(
            path.join("definition/reportExtensions.json"),
            data.to_string(),
        )
        .unwrap();
        path
    }

    fn request(root: &Path) -> LintRequest {
        LintRequest {
            cwd: root.into(),
            profile: Some(Profile::Essential),
            no_input: true,
            no_user_config: true,
            ..Default::default()
        }
    }

    #[test]
    fn model_and_report_members_share_group_evidence_and_keep_individual_suppressions() {
        let dir = tempfile::tempdir().unwrap();
        let model = dir.path().join("model.bim");
        let annotation =
            json!([{"name":"BestPracticeAnalyzer_IgnoreRules", "value":{"RuleIDs":[RULE]}}]);
        let model_data = json!({"model":{"tables":[{"name":"Sales", "measures":[
            {"name":"Ignored1","expression":"MAX(Sales[Qty])","annotations":annotation},
            {"name":"Ignored2","expression":"MAX(Sales[Qty])","annotations":annotation},
            {"name":"Total","expression":"SUM(Sales[Qty])"}
        ]}]}});
        fs::write(&model, model_data.to_string()).unwrap();
        let measures = json!([{"name":"Alias","expression":"[Total]"},
            {"name":"Local total","expression":"sum ( 'SALES'[Qty] ) /* copy */"}]);
        let first = report(dir.path(), "First", measures.clone());
        let second = report(dir.path(), "Second", measures);
        let mut req = request(dir.path());
        req.model = Some(model.clone());
        req.reports = vec![first.clone(), second.clone()];

        let result = run(&req, &mut ()).unwrap();
        assert_eq!(result.duplicate_groups.len(), 1);
        let group = &result.duplicate_groups[0];
        assert_eq!(group.expression, "SUM(Sales[Qty])");
        assert_eq!(group.members.len(), 3);
        assert_eq!(group.members[0].owner, "'Sales'[Total]");
        assert_eq!(group.members[1].owner, "report measure 'Local total'");
        assert_eq!(group.members[1].artifact, first);
        assert_eq!(group.members[2].artifact, second);
        let members: Vec<_> = result
            .findings
            .iter()
            .filter(|f| f.rule_id == RULE)
            .collect();
        assert_eq!(members.len(), 3);
        assert!(members.iter().all(|f| f.duplicate_group == Some(0)));
        let rows: Vec<_> = result
            .display_findings()
            .into_iter()
            .filter(|(_, f)| f.rule_id == RULE)
            .map(|(artifact, f)| (artifact, f.owner.as_str()))
            .collect();
        assert_eq!(rows, [(model.as_path(), "'Sales'[Total]")]);
        for f in members.iter().filter(|f| f.artifact != model) {
            assert!(
                f.location
                    .path
                    .ends_with("definition/reportExtensions.json")
            );
            assert_eq!(
                f.location.pointer.as_deref(),
                Some("/entities/1/measures/1/expression")
            );
        }

        req.show_suppressed = true;
        let result = run(&req, &mut ()).unwrap();
        assert_eq!(result.duplicate_groups.len(), 2);
        let ignored: Vec<_> = result
            .findings
            .iter()
            .filter(|f| f.rule_id == RULE && !f.suppressions.is_empty())
            .collect();
        assert_eq!(ignored.len(), 2);
        assert!(
            ignored
                .iter()
                .all(|f| f.duplicate_group == Some(0) && f.suppressions == ["object annotation"])
        );

        set_ignore(&req, RULE, &IgnoreScope::Model(model.clone()), true).unwrap();
        req.show_suppressed = false;
        let result = run(&req, &mut ()).unwrap();
        let active: Vec<_> = result
            .findings
            .iter()
            .filter(|f| f.rule_id == RULE)
            .collect();
        assert_eq!(active.len(), 2);
        let rows: Vec<_> = result
            .display_findings()
            .into_iter()
            .filter(|(_, f)| f.rule_id == RULE)
            .map(|(artifact, f)| (artifact, f.artifact.as_path()))
            .collect();
        assert_eq!(rows, [(model.as_path(), first.as_path())]);
        assert!(
            active
                .iter()
                .all(|f| f.owner == "report measure 'Local total'" && f.duplicate_group == Some(0))
        );
        let mut bytes = vec![];
        result.write_sarif(&mut bytes).unwrap();
        let sarif: Value = serde_json::from_slice(&bytes).unwrap();
        let run = &sarif["runs"][0];
        assert_eq!(
            run["properties"]["duplicateGroups"][0]["expression"],
            "SUM(Sales[Qty])"
        );
        assert_eq!(
            run["results"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| r["ruleId"] == RULE && r["properties"]["duplicateGroup"] == 0)
                .count(),
            2
        );
    }

    #[test]
    fn standalone_reports_compare_significant_dax_tokens_and_declare_unreadable_measures() {
        let dir = tempfile::tempdir().unwrap();
        let a = report(
            dir.path(),
            "A",
            json!([
                {"name":"Copy A","expression":"LOWER(\"x y\")"}, {"name":"Alias A","expression":"[Shared]"},
                {"name":"Distinct A","expression":"LOWER(\"xY\")"}, {"name":"Bad","expression":42}
            ]),
        );
        let b = report(
            dir.path(),
            "B",
            json!([
                {"name":"Copy B","expression":"lower( \"x y\" )"}, {"name":"Alias B","expression":"[Shared]"},
                {"name":"Distinct B","expression":"LOWER(\"xy\")"}
            ]),
        );
        let mut req = request(dir.path());
        req.path = Some(a.clone());
        req.reports = vec![b];
        let result = run(&req, &mut ()).unwrap();
        assert!(result.model.is_none());
        assert_eq!(result.duplicate_groups.len(), 1);
        let group = &result.duplicate_groups[0];
        assert_eq!(group.members.len(), 2);
        assert_eq!(group.members[0].owner, "report measure 'Copy A'");
        assert_eq!(group.members[1].owner, "report measure 'Copy B'");
        let rows: Vec<_> = result
            .display_findings()
            .into_iter()
            .filter(|(_, f)| f.rule_id == RULE)
            .map(|(artifact, _)| artifact)
            .collect();
        assert_eq!(rows, [a.as_path()]);
        let coverage = result
            .coverage
            .iter()
            .find(|c| c.rule_id == RULE && c.artifact == a)
            .unwrap();
        assert_eq!(coverage.status, CoverageStatus::Incomplete);
        assert_eq!(coverage.checked, 3);
        assert_eq!(coverage.unknown, 1);
        req.ignore_rules.push(RULE.to_owned());
        let suppressed = run(&req, &mut ()).unwrap();
        assert!(suppressed.duplicate_groups.is_empty());
        assert!(!suppressed.findings.iter().any(|f| f.rule_id == RULE));
    }
}
