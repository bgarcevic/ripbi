"""Run the CLI installed by this wheel and inspect its versioned JSON results."""

import json
import os
import subprocess
from dataclasses import dataclass
from importlib.metadata import distribution
from pathlib import Path
from tempfile import TemporaryDirectory


class RipbiError(RuntimeError):
    """The CLI could not complete the request or returned an incompatible result."""


def _binary():
    package = distribution("ripbi")
    name = "ripbi.exe" if os.name == "nt" else "ripbi"
    for entry in package.files or ():
        if entry.name == name and package.locate_file(entry).is_file():
            return package.locate_file(entry)
    raise RipbiError("The installed ripbi distribution is missing its CLI executable")


def _run(command, arguments, *, cwd=None, env=None):
    process = subprocess.run(
        [_binary(), command, *arguments],
        stdin=subprocess.DEVNULL, capture_output=True, encoding="utf-8",
        cwd=cwd, env=env,
    )
    if process.returncode != 0 and not (
        process.returncode == 1 and command in ("scan", "lint")
    ):
        raise RipbiError(process.stderr.strip() or f"ripbi {command} exited {process.returncode}")
    return process


@dataclass
class Result:
    """Full CLI result. Use frame(section) for any top-level array of records."""

    data: dict

    def frame(self, section):
        import pandas as pd

        rows = self.data[section]
        if not isinstance(rows, list):
            raise ValueError(f"{section!r} is not a table")
        return pd.DataFrame.from_records(rows)


class ScanResult(Result):
    def findings_df(self):
        """Unused objects, broken references and actionable auto date/time rows."""
        import pandas as pd

        rows = []
        for section in ("unused", "broken", "broken_artifacts", "auto_date_time"):
            for row in self.data.get(section, []):
                if section != "auto_date_time" or row["verdict"] != "in_use":
                    rows.append({"category": section, **row})
        return pd.DataFrame.from_records(rows) if rows else pd.DataFrame(columns=["category", "id"])


def _result(command, arguments, *, cwd=None):
    process = _run(command, ["--json", "--no-input", *arguments], cwd=cwd)
    if not process.stdout.strip():
        raise RipbiError(process.stderr.strip() or f"ripbi {command} produced no result")
    try:
        data = json.loads(process.stdout)
    except ValueError as error:
        raise RipbiError(f"Invalid JSON from ripbi {command}") from error
    if not isinstance(data, dict) or data.get("schema_version") != 1:
        raise RipbiError(f"Unsupported JSON schema from ripbi {command}")
    return ScanResult(data) if command == "scan" else Result(data)


def scan(path, *options):
    """Scan a local model and its reports. Pass extra CLI flags as separate arguments."""
    return _result("scan", [*options, "--", path])


def deps(object_name, *options, model=None):
    """Explore a model object. Use frame('edges') for its dependency edges."""
    arguments = ["--model", model] if model is not None else []
    return _result("deps", [*arguments, *options, "--", object_name])


def report(path, *options):
    """Inventory reports. Use frame('reports') for the inventories and nested pages."""
    return _result("report", [*options, "--", path])


def lint(path, *options):
    """Lint a project. Use frame('findings') for individual findings."""
    return _result("lint", [*options, "--", path])


def scan_fabric(link, *, allow_incomplete=False):
    """Fetch a Fabric model or report link and scan its consumer set in a temporary directory."""
    from notebookutils import credentials

    token = credentials.getToken("pbi")
    env = {**os.environ, "RIPBI_FABRIC_TOKEN": token, "RIPBI_POWERBI_TOKEN": token}
    with TemporaryDirectory() as directory:
        arguments = ["--auth", "env", "--no-input", "--out", directory]
        if allow_incomplete:
            arguments.append("--allow-incomplete")
        _run("fetch", [*arguments, "--", link], env=env)
        return _result("scan", [], cwd=Path(directory))
