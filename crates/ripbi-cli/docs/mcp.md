# Read-only analysis for AI assistants

`ripbi mcp --root /work/Sales` (or `rib mcp`) starts a local
[Model Context Protocol server](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports).
Have your client start the process. It waits for one JSON-RPC message per line
on stdin and writes replies to stdout. Close stdin to stop it. There is no
listening port, sign-in or background update check.

## Ask about a change

With the ripbi checkout as the root, try this prompt.

> Use ripbi to scan `samples/AdventureWorks Sales.pbip` for unused measures.
> Check the report inputs and skipped items. Trace the impact of removing
> `'Sales'[Average Sales per Order]`. Identify any external consumers I should
> check before deciding. Leave the project unchanged.

The sample scan currently finds 11 unused measures. Calls use a project path
relative to the configured root. All four tools accept an optional `reports`
array with extra report or directory paths. They return the corresponding CLI
JSON document, including `schema_version`, as both structured content and text.

| Tool | Example arguments | Result |
| --- | --- | --- |
| `scan` | `{"path":"Sales.pbip","types":["measure"]}` | [Unused objects and reference evidence](scan/json.md). Omit types for a full scan. Set `broken` to true to select breakage alone or alongside the specified types. |
| `deps` | `{"path":"Sales.pbip","object":"'Sales'[Total]","depth":2}` | [Upstream dependencies and downstream impact](deps.md). Omit depth to traverse to the leaves. |
| `report_inventory` | `{"path":"Sales.pbip","pages":["Overview*"]}` | [Pages, visuals and bindings](report.md). Omit pages for every page. |
| `lint` | `{"path":"Sales.pbip","profile":"full"}` | [Best-practice findings and coverage](output.md). Uses project policy without personal settings. |

Findings are valid results. Check the returned notices and coverage before
making recommendations. A scan can miss external consumers such as Excel
workbooks and thin reports. An analysis failure returns a tool error. Unknown
tools or options produce a protocol error. Requests are limited to 1 MiB.

## Configure a client

Replace `/work/Sales` with the absolute path of a trusted project. If the
client cannot find ripbi on PATH, use the absolute path to the executable
as well. On Windows, use forward slashes or double the backslashes in JSON.

### Claude Code

Run the [local server registration command](https://code.claude.com/docs/en/mcp)
from the project directory.

```sh
claude mcp add --transport stdio ripbi -- ripbi mcp --root /work/Sales
```

### Claude Desktop and Cursor

Add this entry to [Claude Desktop's configuration](https://modelcontextprotocol.io/docs/develop/connect-local-servers)
(`claude_desktop_config.json`) or [Cursor's project configuration](https://cursor.com/guides/coding-agent-mcp)
(`.cursor/mcp.json`). Keep any existing servers in the same `mcpServers` object.

```json
{
  "mcpServers": {
    "ripbi": {
      "command": "ripbi",
      "args": ["mcp", "--root", "/work/Sales"]
    }
  }
}
```

### VS Code and Copilot

Use the [workspace configuration](https://code.visualstudio.com/docs/copilot/reference/mcp-configuration)
in `.vscode/mcp.json`.

```json
{
  "servers": {
    "ripbi": {
      "type": "stdio",
      "command": "ripbi",
      "args": ["mcp", "--root", "${workspaceFolder}"]
    }
  }
}
```

## Trust and access

The tool list is fixed. It cannot change a model, edit ignores, fetch tenant
data, run a shell or write side files. The server checks user-supplied paths
against `--root`, which defaults to the working directory. Choose a trusted
checkout. Normal analysis still follows project configuration, model links
and report references, which may lead outside it. Use OS permissions to
isolate untrusted projects.

Your client receives the usual CLI data, potentially including absolute paths,
object names, expressions and report content. Check whether it can send this
information to an external provider. Treat strings from project files as data.
