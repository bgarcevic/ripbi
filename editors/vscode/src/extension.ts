import * as vscode from "vscode";
import * as fs from "node:fs/promises";
import { watch } from "node:fs";
import * as path from "node:path";
import { ancestor, modelAt, relevant } from "./project";
import { Counts, countBindings, dependencies, fileKey, groupSites, lensTitle, Row, within } from "./results";
import { graph, Project, scan, visualBindings } from "./runner";

type Uri = vscode.Uri;
interface State {
  project: Project;
  controller: AbortController;
  timer?: NodeJS.Timeout;
  reports: string[];
  files: Map<string, Row[]>;
  counts?: Map<string, Counts>;
  partial: boolean;
}

const setting = (uri: Uri) => vscode.workspace.getConfiguration("ripbi", uri);
const automatic = (uri: Uri) => setting(uri).get<boolean>("scanOnSave", true);
const message = (error: unknown) => error instanceof Error ? error.message : String(error);

class Reviews implements vscode.CodeLensProvider, vscode.HoverProvider, vscode.Disposable {
  private projects = new Map<string, State>();
  private diagnostics = vscode.languages.createDiagnosticCollection("ripbi");
  private logs = vscode.window.createOutputChannel("ripbi");
  private changed = new vscode.EventEmitter<void>();
  readonly onDidChangeCodeLenses = this.changed.event;
  private disposed = false;

  dispose() {
    this.disposed = true;
    for (const state of this.projects.values()) this.remove(state);
    this.diagnostics.dispose();
    this.changed.dispose();
    this.logs.dispose();
  }

  private remove(state: State) {
    clearTimeout(state.timer);
    state.controller.abort();
    this.projects.delete(fileKey(state.project.model));
    for (const file of state.files.keys()) this.diagnostics.delete(vscode.Uri.file(file));
    this.changed.fire();
  }

  private state(uri: Uri) {
    const model = ancestor(uri.fsPath, ".SemanticModel");
    return model ? this.projects.get(fileKey(model)) : undefined;
  }

  async edited(uri: Uri, opening = false) {
    if (uri.scheme !== "file" || !vscode.workspace.isTrusted || !automatic(uri) || !relevant(uri.fsPath)) return;
    if (opening && (!/\.tmdl$/i.test(uri.fsPath) || this.state(uri))) return;
    const folder = vscode.workspace.getWorkspaceFolder(uri);
    if (!folder) return;
    const root = folder.uri.fsPath;
    const model = await modelAt(uri.fsPath, root);
    const targets = new Set<string>();
    if (model) targets.add(model);
    for (const { project, reports } of this.projects.values()) {
      if (project.cwd === root && (!model || reports.some(r => within(r, uri.fsPath)))) {
        targets.add(project.model);
      }
    }
    if (!targets.size && !opening) {
      // A connection-based binding has no local pointer to follow. Ask rib
      // to resolve it against the workspace models.
      for (const candidate of await this.candidates(folder)) targets.add(candidate);
    }
    for (const target of targets) this.schedule(target, root);
  }

  private async candidates(folder: vscode.WorkspaceFolder) {
    const files = await vscode.workspace.findFiles(
      new vscode.RelativePattern(folder, "**/*.SemanticModel/definition/model.tmdl"),
      "**/{node_modules,.git,target}/**");
    return files.map(uri => path.dirname(path.dirname(uri.fsPath))).sort();
  }

  private schedule(model: string, cwd: string) {
    if (this.disposed || !automatic(vscode.Uri.file(model))) return;
    const state = this.begin(model, cwd);
    state.timer = setTimeout(() => void this.refresh(state, false),
      setting(vscode.Uri.file(model)).get<number>("debounceMs", 500));
  }

  private begin(model: string, cwd: string): State {
    const old = this.projects.get(fileKey(model));
    if (old) this.remove(old);
    const executable = setting(vscode.Uri.file(model)).get<string>("executable", "rib");
    const state = {
      project: { model, cwd, executable }, controller: new AbortController(),
      files: new Map<string, Row[]>(), reports: old?.reports ?? [], partial: false,
    };
    this.projects.set(fileKey(model), state);
    return state;
  }

  async manual(uri?: Uri) {
    const active = uri ?? vscode.window.activeTextEditor?.document.uri;
    if (!vscode.workspace.isTrusted || this.disposed) return;
    const folders = vscode.workspace.workspaceFolders ?? [];
    const selected = (active && vscode.workspace.getWorkspaceFolder(active)) ??
      (folders.length === 1 ? folders[0] : await vscode.window.showWorkspaceFolderPick());
    if (!selected || selected.uri.scheme !== "file") {
      void vscode.window.showInformationMessage("Open a local folder containing the semantic model and its reports.");
      return;
    }
    const root = selected.uri.fsPath;
    let model = active && await modelAt(active.fsPath, root);
    if (!model) {
      const choices = await this.candidates(selected);
      if (!choices.length) {
        void vscode.window.showInformationMessage("No .SemanticModel/definition/model.tmdl found in this workspace.");
        return;
      }
      model = choices.length === 1 ? choices[0] :
        await vscode.window.showQuickPick(choices, { title: "Choose a semantic model" });
    }
    if (model && !this.disposed) await this.refresh(this.begin(model, root), true);
  }

  // A workspace glob can miss a deletion just after activation, before
  // VS Code has started its recursive watcher. Subscribe to the actual PBIR
  // folders before advertising the scan as ready. Abort closes the handles
  // on refresh, workspace removal and extension shutdown.
  private watchReports(state: State) {
    const { project, controller: { signal } } = state;
    if (!automatic(vscode.Uri.file(project.model))) return;
    for (const report of new Set(state.reports)) {
      if (!/\.Report$/i.test(report) || !within(project.cwd, report)) continue;
      try {
        const watcher = watch(report, { recursive: true, persistent: false, signal }, (_, name) => {
          if (!signal.aborted) {
            void this.edited(vscode.Uri.file(name ? path.join(report, name) : report));
          }
        });
        watcher.on("error", err => {
          if (!signal.aborted) this.logs.appendLine("Report watcher · " + message(err));
        });
      } catch (err) {
        this.logs.appendLine("Using workspace events · " + message(err));
      }
    }
  }

  private async refresh(state: State, manual: boolean) {
    const { project, controller: { signal } } = state;
    try {
      const result = await scan(project, signal);
      if (signal.aborted) return;
      const files = groupSites(result, project.model, project.cwd);
      const diagnostics = new Map<string, vscode.Diagnostic[]>();
      for (const [file, rows] of files) {
        if (signal.aborted) return;
        if (!rows.some(row => row.message)) continue;
        const lines = (await fs.readFile(file, "utf8")).split(/\r\n?|\n/);
        const items: vscode.Diagnostic[] = [];
        for (const row of rows) {
          const index = row.line - 1;
          const line = lines[index];
          if (!line || !row.message) continue;
          const start = line.length - line.trimStart().length;
          const diagnostic = new vscode.Diagnostic(
            new vscode.Range(index, start, index, line.length),
            row.message, vscode.DiagnosticSeverity.Hint);
          diagnostic.source = "ripbi";
          diagnostic.code = "unused-" + row.type;
          diagnostic.tags = [vscode.DiagnosticTag.Unnecessary];
          items.push(diagnostic);
        }
        diagnostics.set(file, items);
      }
      if (signal.aborted) return;
      state.files = files;
      state.partial = result.skips.count > 0;
      state.reports = result.reports.map(r => path.resolve(project.cwd, r));
      this.watchReports(state);
      for (const [file, items] of diagnostics) {
        if (!vscode.workspace.textDocuments.some(d => d.isDirty && fileKey(d.fileName) === file)) {
          this.diagnostics.set(vscode.Uri.file(file), items);
        }
      }
      const summary = `${path.basename(project.model)} · ${result.unused.length} unused · ${result.reports.length} consumers · ${result.skips.count} notices`;
      this.logs.appendLine(summary);
      for (const notice of result.skips.notices ?? []) {
        this.logs.appendLine([notice.kind, notice.path, notice.location].filter(Boolean).join(" · "));
      }
      if (manual) void vscode.window.setStatusBarMessage("ripbi · " + summary, 7000);
      if (setting(vscode.Uri.file(project.model)).get<boolean>("codeLens", true)) {
        const bindings = await visualBindings(project, signal);
        if (signal.aborted) return;
        state.counts = countBindings(bindings);
      }
      this.changed.fire();
    } catch (error) {
      if (signal.aborted) return;
      this.logs.appendLine(`${path.basename(project.model)} · ${message(error)}`);
      if (manual) void vscode.window.showErrorMessage("ripbi · " + message(error));
      else void vscode.window.setStatusBarMessage("ripbi · Check the ripbi output channel", 7000);
    }
  }

  changedDocument(document: vscode.TextDocument) {
    if (document.isDirty && this.state(document.uri)) {
      this.diagnostics.delete(document.uri);
      this.changed.fire();
    }
  }

  reconfigure() {
    for (const state of [...this.projects.values()]) {
      this.remove(state);
      const uri = vscode.Uri.file(state.project.model);
      if (vscode.workspace.getWorkspaceFolder(uri) && automatic(uri)) {
        this.schedule(state.project.model, state.project.cwd);
      }
    }
    for (const doc of vscode.workspace.textDocuments) void this.edited(doc.uri, true);
  }

  provideCodeLenses(doc: vscode.TextDocument): vscode.CodeLens[] {
    const state = this.state(doc.uri);
    if (doc.isDirty || !state?.counts) return [];
    const result = [];
    for (const site of state.files.get(fileKey(doc.fileName)) ?? []) {
      if (!["measure", "column"].includes(site.type) || site.line > doc.lineCount) continue;
      const title = lensTitle(state.counts.get(site.id), state.partial);
      result.push(new vscode.CodeLens(doc.lineAt(site.line - 1).range, {
        title, command: "ripbi.dependencies", arguments: [doc.uri, site.id],
        tooltip: "Direct bindings only. Show dependencies and affected objects.",
      }));
    }
    return result;
  }

  provideHover(doc: vscode.TextDocument, position: vscode.Position) {
    if (doc.isDirty) return;
    const site = this.state(doc.uri)?.files.get(fileKey(doc.fileName))?.find(s => s.line === position.line + 1);
    if (site?.message) {
      return new vscode.Hover(new vscode.MarkdownString().appendText(site.message), doc.lineAt(position.line).range);
    }
    return undefined;
  }

  async dependencies(uri?: Uri, id?: string) {
    const active = vscode.window.activeTextEditor;
    const file = uri ?? active?.document.uri;
    if (!file || !vscode.workspace.isTrusted || this.disposed) return;
    if (!this.state(file)?.files.size) await this.manual(file);
    const state = this.state(file);
    if (!state) return;
    const rows = state.files.get(fileKey(file.fsPath)) ?? [];
    const line = (active?.selection.active.line ?? 0) + 1;
    const site = id ? rows.find(r => r.id === id) : rows.filter(r => r.line <= line).at(-1);
    if (!site || active?.document.isDirty) {
      void vscode.window.showInformationMessage("Save the TMDL file and place the cursor on a declaration.");
      return;
    }
    const { signal } = state.controller;
    try {
      const data = await graph(state.project, site.id, signal);
      if (signal.aborted) return;
      const panel = vscode.window.createWebviewPanel("ripbi.dependencies", "ripbi · " + site.id,
        vscode.ViewColumn.Beside, { enableScripts: false, localResourceRoots: [] });
      panel.webview.html = dependencies(site.id, data, state.partial);
    } catch (error) {
      if (!signal.aborted) void vscode.window.showErrorMessage("ripbi · " + message(error));
    }
  }
}

export function activate(context: vscode.ExtensionContext) {
  if (!vscode.workspace.isTrusted) return;
  const reviews = new Reviews();
  const selector = { scheme: "file", pattern: "**/*.tmdl" };
  // Recursive directory removal can produce only a parent event on some
  // filesystems. Catch report, page and visual directories independently.
  for (const pattern of [
    "**/*.{json,tmdl,pbip,pbir,toml,Report}",
    "**/*.Report/definition/pages/*",
    "**/*.Report/definition/pages/*/visuals/*",
  ]) {
    const watcher = vscode.workspace.createFileSystemWatcher(pattern);
    context.subscriptions.push(watcher,
      watcher.onDidCreate(uri => reviews.edited(uri)),
      watcher.onDidChange(uri => reviews.edited(uri)),
      watcher.onDidDelete(uri => reviews.edited(uri)));
  }
  context.subscriptions.push(
    reviews,
    vscode.commands.registerCommand("ripbi.scan", (uri?: Uri) => reviews.manual(uri)),
    vscode.commands.registerCommand("ripbi.dependencies", (uri?: Uri, id?: string) => reviews.dependencies(uri, id)),
    vscode.languages.registerCodeLensProvider(selector, reviews),
    vscode.languages.registerHoverProvider(selector, reviews),
    vscode.workspace.onDidOpenTextDocument(d => reviews.edited(d.uri, true)),
    vscode.workspace.onDidChangeTextDocument(e => reviews.changedDocument(e.document)),
    vscode.workspace.onDidSaveTextDocument(d => reviews.edited(d.uri)),
    vscode.workspace.onDidDeleteFiles(e => e.files.forEach(uri => void reviews.edited(uri))),
    vscode.workspace.onDidChangeConfiguration(e => { if (e.affectsConfiguration("ripbi")) reviews.reconfigure(); }),
    vscode.workspace.onDidChangeWorkspaceFolders(() => reviews.reconfigure()),
  );
  for (const doc of vscode.workspace.textDocuments) void reviews.edited(doc.uri, true);
}
