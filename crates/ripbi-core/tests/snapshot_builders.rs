//! Model attribution and persisted query lineage through the same public reader as scan.

use std::{fs, path::Path};

use ripbi_core::ingest::{fabric_app_models, fabric_app_report, is_fabric_app};
use tempfile::tempdir;

fn write(root: &Path, path: &str, content: &str) {
    fs::write(root.join(path), content).unwrap();
}

#[test]
fn shared_transport_binds_each_request_and_only_accepts_submitted_payloads() {
    let dir = tempdir().unwrap();
    let app = dir.path();
    write(app, "pyproject.toml", "[project]\nname='publisher'\n");
    write(
        app,
        "catalog.json",
        r#"{"east_id":"11111111-2222-3333-4444-555555555555","east_name":"Books","west_id":"22222222-2222-3333-4444-555555555555","west_name":"Payroll"}"#,
    );
    write(
        app,
        "load.py",
        r#"
from requests import post as send
def submit(dataset, batch):
    url = f"https://api.powerbi.com/v1.0/myorg/datasets/{dataset}/executeQueries"
    return send(url, json={"queries": batch})
"#,
    );
    write(
        app,
        "jobs.py",
        r#"
from pathlib import Path as File
from json import load, dump
import load as api
with open("catalog.json") as catalog_file:
    catalog = load(catalog_file)
def pack(statement):
    return [{"query": statement}]
sales = api.submit(catalog["east_id"], pack(File("daily.dax").read_text()))
pay = api.submit(catalog["west_id"], pack('EVALUATE ROW("x", [Salary])'))
never_called = lambda: api.submit(catalog["east_id"], pack("EVALUATE Dead"))
help = "EVALUATE ROW('x', [Displayed Only])"
with open("dashboard.json","w") as output:
    dump([sales, pay], output)
"#,
    );
    write(app, "daily.dax", "EVALUATE VALUES(Orders[Number])");
    write(app, "unused.dax", "EVALUATE Unread");
    write(
        app,
        "diagnostic.py",
        r#"
import load as api
if __name__ == "__main__":
    print(api.submit("11111111-2222-3333-4444-555555555555", [{"query":"EVALUATE Unused"}]))
"#,
    );
    assert!(is_fabric_app(app));
    let models = fabric_app_models(app);
    assert!(models.aliases.iter().any(|a| a == "Books"));
    for (name, query) in [
        ("Books", "EVALUATE VALUES(Orders[Number])"),
        ("Payroll", r#"EVALUATE ROW("x", [Salary])"#),
    ] {
        let input = fabric_app_report(app, &[name], None).unwrap();
        assert!(input.skips.is_empty(), "{:?}", input.skips);
        assert!(input.value.code.is_empty());
        assert_eq!(input.value.queries.len(), 1);
        assert_eq!(input.value.queries[0].text, query);
    }
    let input = fabric_app_report(
        app,
        &["Books"],
        Some("22222222-2222-3333-4444-555555555555"),
    )
    .unwrap();
    assert_eq!(input.value.queries.len(), 1);
    assert!(input.value.queries[0].text.contains("[Salary]"));
}

#[test]
fn only_submitted_keys_from_the_written_dictionary_are_recovered() {
    let dir = tempdir().unwrap();
    let app = dir.path();
    write(app, "fabric.yml", "");
    write(
        app,
        "producer.py",
        r#"
import json, requests
from pathlib import Path
texts = {}
labels = {}
for entry in external_manifest():
    key = entry["command"].strip()
    reply = requests.post("https://api.powerbi.com/v1.0/myorg/datasets/11111111-2222-3333-4444-555555555555/executeQueries", json={"queries":[{"query":key}]})
    texts[key] = reply.json()
    labels[entry["title"]] = reply.json()
Path("built.json").write_text(json.dumps({"data":{"records":texts, "labels":labels}}))
"#,
    );
    write(
        app,
        "built.json",
        r#"{"data":{"records":{"EVALUATE Books":[]},"labels":{"EVALUATE Ignore":[]},"other":"EVALUATE IgnoreToo"}}"#,
    );
    write(
        app,
        "other.json",
        r#"{"data":{"records":{"EVALUATE Unrelated":[]}}}"#,
    );
    let read =
        || fabric_app_report(app, &[], Some("11111111-2222-3333-4444-555555555555")).unwrap();
    let input = read();
    assert_eq!(
        input
            .value
            .queries
            .iter()
            .map(|q| q.text.as_str())
            .collect::<Vec<_>>(),
        ["EVALUATE Books"]
    );
    assert!(
        input.value.queries[0]
            .connection
            .contains("built.json /data/records")
    );
    fs::remove_file(app.join("built.json")).unwrap();
    let input = read();
    assert!(input.value.queries.is_empty());
    assert!(
        input
            .skips
            .iter()
            .any(|n| n.detail.contains("could not resolve all DAX"))
    );
}

#[test]
fn shared_unknown_cache_keys_never_let_two_models_claim_the_same_map() {
    let dir = tempdir().unwrap();
    let app = dir.path();
    write(app, "fabric.yml", "");
    write(
        app,
        "build.py",
        r#"
from pathlib import Path
import httpx, json
batch = {}
for op in unknown_commands():
    statement = op["text"]
    client = httpx.Client()
    for model in ["11111111-2222-3333-4444-555555555555","22222222-2222-3333-4444-555555555555"]:
        endpoint = f"https://api.powerbi.com/v1.0/myorg/datasets/{model}/executeQueries"
        batch[statement] = client.post(endpoint, json={"queries":[{"query":statement}]}).json()
Path("metrics.json").write_text(json.dumps(batch))
"#,
    );
    write(app, "metrics.json", r#"{"EVALUATE Ambiguous":[]}"#);
    for id in [
        "11111111-2222-3333-4444-555555555555",
        "22222222-2222-3333-4444-555555555555",
    ] {
        let r = fabric_app_report(app, &[], Some(id)).unwrap();
        assert!(r.value.queries.is_empty());
        assert_eq!(r.skips.len(), 1);
    }
}

#[test]
fn a_snapshot_target_does_not_inherit_the_apps_only_live_connector() {
    let dir = tempdir().unwrap();
    let app = dir.path();
    fs::create_dir(app.join("rayfin")).unwrap();
    write(
        app,
        "rayfin/rayfin.yml",
        "connectors:\n  Sales:\n    connector: fabric-semanticmodel\n    config: {itemId: 11111111-2222-3333-4444-555555555555}\n",
    );
    write(
        app,
        "live.ts",
        r#"client.connectors.Sales.executeQuery({query:'EVALUATE ROW("x",[Live Sales])'});"#,
    );
    write(
        app,
        "build.py",
        r#"
import requests, json
from pathlib import Path
cfg = json.loads(Path("settings.json").read_text())
r = requests.post(f"https://api.powerbi.com/v1.0/myorg/datasets/{cfg['modelId']}/executeQueries",
    json={"queries":[{"query":'EVALUATE ROW("x",[Inventory])'}]})
Path("inventory.json").write_text(json.dumps(r.json()))
"#,
    );
    write(
        app,
        "settings.json",
        r#"{"modelId":"22222222-2222-3333-4444-555555555555","modelName":"Warehouse"}"#,
    );
    let read = |name| fabric_app_report(app, &[name], None).unwrap().value;
    assert!(read("Warehouse").code.is_empty());
    assert_eq!(read("Warehouse").queries.len(), 1);
    assert_eq!(read("Sales").code.len(), 1);
    assert!(read("Sales").queries.is_empty());
}

#[test]
fn node_builders_bind_shared_fetch_calls_and_only_recover_the_written_query_keys() {
    let dir = tempdir().unwrap();
    let app = dir.path();
    write(app, "package.json", "{}");
    write(
        app,
        "client.mjs",
        r#"
export async function send(model, query) {
    return fetch(`https://api.powerbi.com/v1.0/myorg/datasets/${model}/executeQueries`, {
        method:"POST", body:JSON.stringify({queries:[{query}]})
    });
}
"#,
    );
    write(
        app,
        "build.mjs",
        r#"
import {send as run} from "./client.mjs";
import {readFileSync as read, writeFileSync as save, renameSync} from "node:fs";
const conf = JSON.parse(read("deploy.json","utf8"));
await Promise.all([read(new URL("./books.dax", import.meta.url),"utf8")].map(q => run(conf.northId,q)));
const cached = {}, labels = {};
for (const row of unknownManifest()) {
    const key = row.dax.trim();
    const res = await run(conf.southId, key);
    cached[key] = res;
    labels[row.caption] = res;
}
save("pending.json", JSON.stringify({result:cached, labels}));
renameSync("pending.json","published.json");
const never = () => run(conf.northId,"EVALUATE Uncalled");
if (false) { await run(conf.northId,"EVALUATE DeadBranch"); }
"#,
    );
    write(
        app,
        "deploy.example.json",
        r#"{"northId":"","northName":"Books","southId":"","southName":"Returns"}"#,
    );
    write(
        app,
        "published.json",
        r#"{"result":{"EVALUATE Refunds":{}},"labels":{"EVALUATE Unrelated":{}}}"#,
    );
    write(app, "books.dax", "EVALUATE Books");
    assert!(is_fabric_app(app));
    for (model, expected) in [("Books", "EVALUATE Books"), ("Returns", "EVALUATE Refunds")] {
        let input = fabric_app_report(app, &[model], None).unwrap();
        assert!(input.skips.is_empty(), "{:?}", input.skips);
        assert!(input.value.code.is_empty());
        assert_eq!(
            input
                .value
                .queries
                .iter()
                .map(|q| q.text.as_str())
                .collect::<Vec<_>>(),
            [expected]
        );
    }
}

#[test]
fn commonjs_fetch_excludes_get_requests_and_ambiguous_cache_destinations() {
    let dir = tempdir().unwrap();
    let app = dir.path();
    write(app, "package.json", "{}");
    write(
        app,
        "bake.cjs",
        r#"
const {writeFileSync: save} = require("node:fs");
const records = {};
const base="https://api.powerbi.com/v1.0/myorg/datasets/";
for (const row of externalRows()) {
    for (const id of ["11111111-2222-3333-4444-555555555555","22222222-2222-3333-4444-555555555555"]) {
        const url=base+id+"/executeQueries";
        fetch(url, {method:"GET",body:JSON.stringify({queries:[{query:"EVALUATE Ignored"}]})});
        records[row.query] = fetch(url,{method:"POST",body:JSON.stringify({queries:[{query:row.query}]})});
    }
}
save("cache.json",JSON.stringify(records));
"#,
    );
    write(app, "cache.json", r#"{"EVALUATE Ambiguous":[]}"#);
    for id in [
        "11111111-2222-3333-4444-555555555555",
        "22222222-2222-3333-4444-555555555555",
    ] {
        let input = fabric_app_report(app, &[], Some(id)).unwrap();
        assert!(input.value.queries.is_empty());
        assert!(
            input
                .skips
                .iter()
                .any(|s| s.detail.contains("could not resolve all DAX"))
        );
    }
}

#[test]
fn the_same_written_cache_cannot_be_claimed_by_independent_builders() {
    let dir = tempdir().unwrap();
    let app = dir.path();
    write(app, "package.json", "{}");
    write(app, "cache.json", r#"{"EVALUATE Shared":[]}"#);
    for (script, id) in [
        ("one.mjs", "11111111-2222-3333-4444-555555555555"),
        ("two.mjs", "22222222-2222-3333-4444-555555555555"),
    ] {
        let builder=r#"
            import {writeFileSync} from "node:fs";
            const rows = {};
            for(const q of externalManifest()){
                rows[q] = await fetch("https://api.powerbi.com/v1.0/myorg/datasets/MODEL/executeQueries", {
                    method:"POST",body:JSON.stringify({queries:[{query:q}]})
                });
            }
            writeFileSync("cache.json",JSON.stringify(rows));
        "#.replace("MODEL",id);
        write(app, script, &builder);
    }
    for id in [
        "11111111-2222-3333-4444-555555555555",
        "22222222-2222-3333-4444-555555555555",
    ] {
        let result = fabric_app_report(app, &[], Some(id)).unwrap();
        assert!(result.value.queries.is_empty());
        assert!(
            result
                .skips
                .iter()
                .any(|s| s.detail.contains("multiple or unresolved"))
        );
    }
}
