"use strict";

const task = require("azure-pipelines-task-lib/task");
const tools = require("azure-pipelines-tool-lib/tool");
const { install } = require("./install");
const { reference, withBase } = require("./compare");
const { scan } = require("./scan");

function toggle(key) {
  const value = task.getInput(key);
  if (!value) return true;
  if (!/^(true|false)$/i.test(value)) throw new Error("Expected true or false for " + key);
  return value.toLowerCase() === "true";
}

async function main() {
  const options = {
    path: task.getInput("path") || "",
    failOn: task.getInput("failOn") || "auto",
    logIssues: toggle("logIssues"),
    publishSarif: toggle("publishSarif"),
    args: task.getInput("args") || "",
    cwd: task.getVariable("System.DefaultWorkingDirectory") || process.cwd(),
    temp: task.getVariable("Agent.TempDirectory"),
  };
  if (!options.temp) throw new Error("Agent.TempDirectory is required.");
  const compare = reference(task.getInput("compare") || "auto", task.getVariable("Build.Reason"),
    task.getVariable("System.PullRequest.TargetBranch"));
  const binary = await install(task.getInput("version") || "latest", options.temp, tools);
  const auth = compare && task.getVariable("Build.Repository.Provider") === "TfsGit" ? {
    repository: task.getVariable("Build.Repository.Uri"),
    token: task.getEndpointAuthorizationParameter("SystemVssConnection", "AccessToken", true),
  } : undefined;
  const pipeline = {
    issue: line => process.stdout.write(line + "\n"),
    setVariable: task.setVariable, uploadSummary: task.uploadSummary, uploadArtifact: task.uploadArtifact,
  };
  const verdict = withBase(options.cwd, options.temp, compare, auth,
    args => scan(binary, options, args, pipeline));
  task.setVariable("verdict", verdict, false, true);
  if (verdict === "pass") task.setResult(task.TaskResult.Succeeded, "ripbi gate passed.");
  else if (verdict === "fail") task.setResult(task.TaskResult.Failed, "ripbi findings failed the gate. See the run summary.");
  else task.setResult(task.TaskResult.Failed, "ripbi scan was incomplete. See the run summary.");
}

main().catch(error => {
  task.setVariable("verdict", "error", false, true);
  task.setSanitizedResult(task.TaskResult.Failed, "ripbi scan failed. " + error.message);
});
