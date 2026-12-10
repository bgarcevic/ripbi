"""Exercise the installed wheel and the same scan assertions as the Fabric notebook."""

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

model = namespace["model"]
report = namespace["report"]
assert ripbi.report(model, "--report", report).frame("reports").iloc[0]["name"] == "Sales.Report"
assert "edges" in ripbi.deps("'Sales'[Total]", "--report", report, model=model).data
assert "findings" in ripbi.lint(model, "--report", report).data
try:
    ripbi.scan(model / "missing.pbix")
except ripbi.RipbiError as error:
    assert str(error)
else:
    raise AssertionError("Invalid input should raise RipbiError")
