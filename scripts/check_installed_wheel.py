"""Exercise the installed wheel and the public sample used in the Fabric notebook."""

import json
import subprocess
import tomllib
from importlib.metadata import version
from pathlib import Path

import ripbi

root = Path(__file__).resolve().parents[1]
expected = tomllib.loads((root / "Cargo.toml").read_text())["workspace"]["package"]["version"]
assert version("ripbi") == expected
assert subprocess.check_output([ripbi._binary(), "--version"], text=True).strip() == f"ripbi {expected}"

notebook = json.loads((root / "samples/fabric-scan.ipynb").read_text())
namespace = {"display": print}
for cell in notebook["cells"]:
    source = "".join(cell["source"])
    if cell["cell_type"] == "code" and not source.startswith("%pip"):
        exec(compile(source, "fabric-scan.ipynb", "exec"), namespace)

findings = namespace["findings"]
assert "'Account'[Account]" in set(findings.loc[findings["category"] == "unused", "id"])

fixture = root / "crates/ripbi-cli/tests/fixtures/mini-pbip"
model = fixture / "Mini.SemanticModel"
report = fixture / "Mini.Report"
expected_unused = set(ripbi.scan(fixture / "Mini.pbip").findings_df()["id"])
assert "'Sales'[Legacy Total]" in expected_unused
assert "'Sales'[Total]" not in expected_unused
assert set(ripbi.scan(model, reports=report).findings_df()["id"]) == expected_unused
assert Path(ripbi.report(model, reports=[report]).data["reports"][0]["path"]).name == report.name
assert "edges" in ripbi.deps("'Sales'[Total]", reports=report, model=model).data
assert "findings" in ripbi.lint(model, reports=report).data
hits = ripbi.search(r"SUM\(", "--dax", model=model, reports=report, regex=True).frame("hits")
assert set(hits["id"]) == {"'Sales'[Total]", "'Sales'[Legacy Total]"}
assert ripbi.search("sum(", model=model, case_sensitive=True).frame("hits").empty

retail = fixture.parent / "six-hop/Retail Sales.SemanticModel"
routes = ripbi.filter_paths("Region", "Sales", model=retail).data["paths"]
assert any(len(path) == 6 for path in routes)
page = ripbi.filter_paths(model=retail, long=True, include_inactive=True, limit=1, offset=0)
assert len(page.data["paths"]) == 1 and page.data["has_more"]
try:
    ripbi.scan(model / "missing.pbix")
except ripbi.RipbiError as error:
    assert str(error)
else:
    raise AssertionError("Invalid input should raise RipbiError")
