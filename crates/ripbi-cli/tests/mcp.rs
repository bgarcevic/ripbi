//! Stdio, schema and read-only boundary tests against the actual binaries.
#[expect(dead_code, reason = "other test binaries use these helpers")]
mod common;

use assert_cmd::Command;
use common::{TempDir, mini_pbip};
use serde_json::{Value, json};
use std::path::Path;

fn initialize() -> Value {
    json!({"jsonrpc":"2.0","id":"hello","method":"initialize","params":{
        "protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"qa","version":"1"}
    }})
}

fn ready() -> Value {
    json!({"jsonrpc":"2.0","method":"notifications/initialized"})
}

fn call(id: usize, tool: &str, args: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":tool,"arguments":args}})
}

fn run(root: &Path, input: String) -> Vec<Value> {
    let output = Command::new(env!("CARGO_BIN_EXE_rib"))
        .args(["mcp", "--root"])
        .arg(root)
        .write_stdin(input)
        .assert()
        .success()
        .stderr("")
        .get_output()
        .stdout
        .clone();
    String::from_utf8(output)
        .expect("UTF-8")
        .lines()
        .map(|s| serde_json::from_str(s).expect("one JSON message per line"))
        .collect()
}

fn messages(root: &Path, input: &[Value]) -> Vec<Value> {
    let text = input
        .iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    run(root, text + "\n")
}

#[test]
fn the_only_tools_are_the_read_only_golden_set() {
    let output = messages(
        &mini_pbip(),
        &[
            initialize(),
            ready(),
            json!({"jsonrpc":"2.0","id":0,"method":"tools/list"}),
        ],
    );
    assert_eq!(output.len(), 2);
    assert_eq!(output[0]["id"], "hello");
    assert_eq!(output[0]["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(
        output[0]["result"]["capabilities"],
        json!({"tools":{"listChanged":false}})
    );
    let golden: Value =
        serde_json::from_str(include_str!("fixtures/mcp-tools.json")).expect("golden");
    assert_eq!(output[1]["result"]["tools"], golden);
}

#[test]
fn tools_reuse_cli_json_even_when_the_scan_finds_unused_objects() {
    let mut input = vec![initialize(), ready()];
    let cases: [(&str, Value, &[&str]); 4] = [
        (
            "scan",
            json!({"path":"Mini.pbip","types":["measure"]}),
            &["scan", "Mini.pbip", "--type", "measure"],
        ),
        (
            "deps",
            json!({"path":"Mini.pbip","object":"'Sales'[Legacy]","depth":1}),
            &[
                "deps",
                "--model",
                "Mini.pbip",
                "'Sales'[Legacy]",
                "--depth",
                "1",
            ],
        ),
        (
            "report_inventory",
            json!({"path":"Mini.pbip"}),
            &["report", "Mini.pbip"],
        ),
        (
            "lint",
            json!({"path":"Mini.pbip","profile":"full"}),
            &["lint", "Mini.pbip", "--profile", "full", "--no-user-config"],
        ),
    ];
    for (i, (tool, args, _)) in cases.iter().enumerate() {
        input.push(call(i, tool, args.clone()));
    }
    let root = mini_pbip().canonicalize().expect("fixture");
    let output = messages(&root, &input);
    assert_eq!(output.len(), 5);
    for (i, (_, _, args)) in cases.iter().enumerate() {
        let response = &output[i + 1];
        assert_eq!(response["id"], i);
        let result = &response["result"];
        assert_eq!(result["isError"], false, "{response}");
        let bytes = std::process::Command::new(env!("CARGO_BIN_EXE_ripbi"))
            .current_dir(&root)
            .args(args.iter().map(|arg| {
                if *arg == "Mini.pbip" {
                    root.join(arg)
                } else {
                    std::path::PathBuf::from(arg)
                }
            }))
            .args(["--json", "--no-input"])
            .output()
            .expect("command")
            .stdout;
        let cli: Value = serde_json::from_slice(&bytes).expect("command JSON");
        let text: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().expect("fallback"))
                .expect("JSON text");
        assert_eq!(result["structuredContent"], text);
        assert_eq!(text, cli);
        assert_eq!(text["schema_version"], 1);
    }
    let unused = &output[1]["result"]["structuredContent"]["unused"];
    assert_eq!(unused.as_array().expect("findings").len(), 1);
    assert_eq!(unused[0]["id"], "'Sales'[Legacy Total]");
}

#[test]
fn rejects_mutations_unknown_options_and_paths_outside_root() {
    let temp = TempDir::new("mcp");
    temp.copy_tree(&mini_pbip());
    let mut input = vec![
        initialize(),
        ready(),
        call(1, "fetch", json!({"path":"."})),
        call(
            2,
            "scan",
            json!({"path":"Mini.pbip","html_file":"out.html"}),
        ),
        call(3, "lint", json!({"path":".","action":"ignore"})),
        call(4, "deps", json!({"path":".","object":"../report.rdl"})),
        call(5, "scan", json!({"path":"../"})),
        call(6, "scan", json!({"path":".","reports":["../"]})),
        call(7, "deps", json!({"path":".","object":"Sales","depth":0})),
    ];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(mini_pbip(), temp.0.join("external")).expect("link");
        input.push(call(8, "scan", json!({"path":"external"})));
    }
    input.push(call(9, "scan", json!({"path":"does-not-exist.pbip"})));
    input.push(json!({"jsonrpc":"2.0","method":"ping","id":10}));
    let output = messages(&temp.0, &input);
    let count = output.len();
    assert_eq!(count, input.len() - 1);
    for response in &output[1..count - 2] {
        assert_eq!(response["error"]["code"], -32602, "{response}");
    }
    assert_eq!(output[count - 2]["result"]["isError"], true);
    assert_eq!(output[count - 1]["result"], json!({}));
    assert!(!temp.0.join("out.html").exists());
    assert!(!temp.0.join("ripbi.toml").exists());
}

#[test]
fn malformed_and_oversize_requests_do_not_desynchronize_the_session() {
    let mut hello = initialize();
    hello["params"]["protocolVersion"] = json!("unknown");
    let early = call(0, "scan", json!({"path":"."}));
    let input = format!(
        "{{\n{}\n{early}\n{hello}\n{}\n{}\n",
        "a".repeat(1_048_581),
        ready(),
        json!({"jsonrpc":"2.0","method":"ping","id":"done"})
    );
    let output = run(&mini_pbip(), input);
    assert_eq!(output.len(), 5);
    assert_eq!(output[0]["error"]["code"], -32700);
    assert_eq!(output[1]["error"]["code"], -32600);
    assert_eq!(output[2]["error"]["code"], -32002);
    assert_eq!(output[3]["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(output[4]["id"], "done");
}
