const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs/promises");
const os = require("node:os");
const path = require("node:path");
const results = require("../out/results.js");
const runner = require("../out/runner.js");
const { modelAt, relevant } = require("../out/project.js");

const root = path.resolve(__dirname, "../../../crates/ripbi-cli/tests/fixtures/mini-pbip");
const model = path.join(root, "Mini.SemanticModel");
const source = path.join(model, "definition/tables/Sales.tmdl");
const visual = path.join(root, "Mini.Report/definition/pages/P1/visuals/V1/visual.json");
const cli = path.resolve(__dirname, "../../../target/debug", process.platform === "win32" ? "rib.exe" : "rib");

test("grouped impact counts deduplicate role, bookmark and phone sites across reports", () => {
  const b = { object: "Total", page: "P", visual: "Card", report: "Sales" };
  const counts = results.countBindings({ bindings: [
    b, { ...b, binding: "Values" }, { ...b, bookmark: "reset" }, { ...b, mobile: true },
    { ...b, visual: "Table" }, { ...b, report: "Detail" }, { ...b, page: "Second" },
    { ...b, visual: null }, { ...b, page: null },
  ] });
  assert.equal(results.lensTitle(counts.get("Total"), false), "Used by 4 visuals on 3 pages");
  assert.equal(results.lensTitle(undefined, false), "Used by 0 visuals on 0 pages");
  assert.match(results.lensTitle(counts.get("Total"), true), /partial coverage/);
});

test("source locations are scoped to model, object kind and one-based lines", () => {
  const row = { path: source, id: "field", type: "measure", line: 12 };
  const scan = { target: model, reports: ["X", "Y"], skips: { count: 1 },
    unused: [{ ...row, used_by: [{ also_unused: true, id: "old" }] }],
    declarations: [row, { ...row, line: 0 }, { ...row, path: "../other.tmdl" },
      { ...row, type: "column", line: 2 }, { ...row, path: model + ".other/B.tmdl" }] };
  const sites = results.groupSites(scan, model, root).get(results.fileKey(source));
  assert.equal(sites.length, 2);
  assert.equal(sites[0].message, undefined);
  assert.equal(sites[1].line, 12);
  assert.match(sites[1].message, /old.*incomplete/);
  assert.throws(() => results.groupSites(scan, model + "Other", root), /different model/);
  assert.throws(() => results.readScan({ schema_version: 1, unused: [] }), /declarations/);
  assert.throws(() => results.readGraph({ schema_version: 2, bindings: [] }), /Unexpected/);
});

test("workspace association handles model, PBIP and report saves", async () => {
  for (const file of [source, visual, path.join(root, "Mini.pbip")]) {
    assert.ok(relevant(file));
    assert.equal(await modelAt(file, root), model);
  }
  assert.equal(await modelAt(visual, path.join(root, "Mini.Report")), undefined);
  assert.equal(relevant(path.join(root, "package.json")), false);
});

test("webview content renders user text without script or local file access", () => {
  const malicious = '<img src="file:///private"><script>alert(1)</script>';
  const html = results.dependencies(malicious, {
    edges: [{ from: "A", to: malicious, kind: "impact", provenance: "user & model" }],
    bindings: [{ object: "B", visual: malicious, kind: "visual" }],
  }, true);
  assert.ok(html.includes("default-src 'none'"));
  assert.ok(html.includes("&lt;script&gt;"));
  assert.ok(!html.includes("<script>") && !html.includes("<img"));
});

test("execution cannot use relative workspace commands or a shell pipeline", () => {
  for (const value of ["./rib", "cmd /c echo", "rib && true", ""]) {
    assert.throws(() => runner.binary(value), /absolute/);
  }
  assert.equal(runner.binary("ripbi"), "ripbi");
  assert.equal(runner.binary(cli), cli);
});

test("the built CLI drives diagnostics, counts and dependencies across binding changes", async t => {
  const cwd = await fs.mkdtemp(path.join(os.tmpdir(), "ripbi editor 'test' "));
  t.after(() => fs.rm(cwd, { force: true, recursive: true }));
  await fs.cp(root, cwd, { recursive: true });
  const project = { model: path.join(cwd, "Mini.SemanticModel"), cwd, executable: cli };
  const controller = new AbortController();
  const id = "'Sales'[Total]";
  const current = async () => {
    const scan = await runner.scan(project, controller.signal);
    const grouped = results.groupSites(scan, project.model, cwd);
    return [...grouped.values()].flat().find(r => r.id === id);
  };
  assert.equal((await current()).message, undefined);
  const counts = results.countBindings(await runner.visualBindings(project, controller.signal));
  assert.equal(results.lensTitle(counts.get(id), false), "Used by 1 visual on 1 page");
  const graph = await runner.graph(project, id, controller.signal);
  assert.ok(graph.edges.some(e => e.to === "'Sales'[Amount]"));
  await fs.unlink(path.join(cwd, path.relative(root, visual)));
  const dead = await current();
  assert.equal(dead.line, 5);
  assert.match(dead.message, /unreachable/);
  controller.abort();
  await assert.rejects(current());
});
