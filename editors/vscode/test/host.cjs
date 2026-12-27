const assert = require("node:assert/strict");
const vscode = require("vscode");

async function waitFor(check, description) {
  const until = Date.now() + 25000;
  while (Date.now() < until) {
    const value = await check();
    if (value) return value;
    await new Promise(resolve => setTimeout(resolve, 120));
  }
  throw new Error("Timed out waiting for " + description);
}

exports.run = async function run() {
  const root = vscode.workspace.workspaceFolders[0].uri;
  const file = vscode.Uri.joinPath(root, "Mini.SemanticModel/definition/tables/Sales.tmdl");
  const visual = vscode.Uri.joinPath(root, "Mini.Report/definition/pages/P1/visuals/V1/visual.json");
  const original = await vscode.workspace.fs.readFile(visual);
  await vscode.extensions.getExtension("bgarcevic.ripbi").activate();
  const doc = await vscode.workspace.openTextDocument(file);
  await vscode.window.showTextDocument(doc);
  const diagnostics = () => vscode.languages.getDiagnostics(file).filter(d => d.source === "ripbi");
  const total = () => diagnostics().find(d => d.range.start.line === 4);
  const lenses = () => vscode.commands.executeCommand("vscode.executeCodeLensProvider", file);
  const count = async title => (await lenses()).some(lens =>
    lens.range.start.line === 4 && lens.command?.title === title);

  await vscode.commands.executeCommand("ripbi.scan", file);
  await waitFor(() => diagnostics().some(d => d.range.start.line === 9), "legacy measure finding");
  assert.equal(total(), undefined);
  await waitFor(() => count("Used by 1 visual on 1 page"), "one direct binding");
  console.log("Verified live Total and a diagnostic on Legacy Total.");

  await vscode.workspace.fs.delete(visual, { useTrash: false });
  const result = await waitFor(total, "unused measure after deleting the only visual");
  assert.deepEqual(result.tags, [vscode.DiagnosticTag.Unnecessary]);
  assert.match(result.message, /unreachable/);
  assert.match(doc.getText(result.range), /^measure Total =/);
  const hover = await vscode.commands.executeCommand("vscode.executeHoverProvider", file, result.range.start);
  assert.ok(hover.some(h => h.contents.some(c => String(c.value ?? c).includes("unreachable"))));
  // Removing only the file leaves a malformed visual folder. Expose that
  // coverage warning even though the last known binding is gone.
  assert.match(result.message, /incomplete/);
  await waitFor(() => count("Used by 0 visuals on 0 pages · partial coverage"), "empty visual count");
  console.log("Verified Unnecessary, hover and zero visual bindings after deletion.");

  await vscode.workspace.fs.writeFile(visual, original);
  await waitFor(async () => !total() && await count("Used by 1 visual on 1 page"), "restored binding");
  const folder = vscode.Uri.joinPath(visual, "..");
  await vscode.workspace.fs.delete(folder, { recursive: true, useTrash: false });
  await waitFor(async () => total() && await count("Used by 0 visuals on 0 pages"), "whole visual removal");
  await vscode.workspace.fs.createDirectory(folder);
  await vscode.workspace.fs.writeFile(visual, original);
  await waitFor(async () => !total() && await count("Used by 1 visual on 1 page"), "restored visual folder");
  console.log("Verified a complete visual folder deletion and recreation.");
  const report = await vscode.workspace.openTextDocument(visual);
  const edit = new vscode.WorkspaceEdit();
  edit.replace(visual, new vscode.Range(report.positionAt(0), report.positionAt(report.getText().length)),
    report.getText().replaceAll("Total", "Legacy Total"));
  assert.ok(await vscode.workspace.applyEdit(edit));
  assert.ok(await report.save());
  await waitFor(() => total() && !diagnostics().some(d => d.range.start.line === 9), "saved report changes");
  await vscode.commands.executeCommand("ripbi.dependencies", file, "'Sales'[Total]");
  await waitFor(() => vscode.window.tabGroups.all.some(group =>
    group.tabs.some(tab => tab.label.includes("ripbi") && tab.label.includes("Total"))), "dependency webview");
  console.log("Verified a saved report edit and the Show dependencies panel.");
};
