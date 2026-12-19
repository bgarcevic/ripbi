"""Convert tool observations to the benchmark vocabulary without loading labels."""
import csv
import json
import math
import os
import re
import subprocess
import sys
import tempfile
import time
import unicodedata
from pathlib import Path

from score import VERDICTS, empty, indirect


IMPACT_REVISION = "d6babef23a506fa9ddca1d70c351b81e0b0dd9ca"


def folded(value):
    return unicodedata.normalize("NFC", value.strip()).casefold()


def field(name):
    """The corpus uses unambiguous Table.Field names with no literal dots."""
    name = folded(name)
    match = re.fullmatch(r"(?:'((?:[^']|'')+)'|([^'\[]+))\[((?:[^\]]|\]\])+)\]", name)
    if match:
        table = match[1].replace("''", "'") if match[1] else match[2].strip()
        name = table + "." + match[3].replace("]]", "]")
    if name.count(".") != 1 or any(not part for part in name.split(".")):
        raise ValueError(f"expected a qualified field, got {name!r}")
    return name


def consumer(path):
    name = folded(str(path).replace("\\", "/").rstrip("/").split("/")[-1])
    name = name.removesuffix(".report").removeprefix("@")
    if not name:
        raise ValueError("empty consumer identity")
    return "@" + name


def run_json(args, directory):
    # Regular files avoid pipe back-pressure while wait4 records this exact
    # child. RUSAGE_CHILDREN would carry previous fixtures' peaks forward.
    peak = None
    with tempfile.TemporaryFile() as stdout, tempfile.TemporaryFile() as stderr:
        start = time.perf_counter_ns()
        with subprocess.Popen(args, cwd=directory, stdin=subprocess.DEVNULL,
                              stdout=stdout, stderr=stderr) as child:
            if hasattr(os, "wait4") and sys.platform in ("linux", "darwin"):
                _, status, usage = os.wait4(child.pid, 0)
                child.returncode = os.waitstatus_to_exitcode(status)
                peak = int(usage.ru_maxrss) * (1 if sys.platform == "darwin" else 1024)
            else:
                child.wait()
        elapsed = (time.perf_counter_ns() - start) / 1e6
        stdout.seek(0)
        stderr.seek(0)
        accepted = (0, 1) if args[1] == "scan" else (0,)
        if child.returncode not in accepted:
            raise RuntimeError(f"{args[1]} exited {child.returncode}: {stderr.read().decode(errors='replace')}")
        payload = json.load(stdout)
        if payload["schema_version"] != 1:
            raise ValueError("unsupported ripbi JSON version")
        return payload, elapsed, peak


def ripbi(binary, model):
    directory = model.parent
    args = ["--model", model.name, "--report", "consumers", "--json", "--no-input"]
    scan, scan_ms, scan_peak = run_json([binary, "scan", *args], directory)
    deps, deps_ms, deps_peak = run_json([binary, "deps", "--type", "measure,column", *args], directory)
    if folded(Path(scan["target"]).name) != folded(model.name):
        raise ValueError(f"unexpected scan target for {model.name}")
    result = normalize(scan, deps)
    result["elapsed_ms"] = round(scan_ms + deps_ms, 3)
    if scan_peak is not None and deps_peak is not None:
        result["peak_bytes"] = max(scan_peak, deps_peak)
    return result


def normalize(scan, deps):
    out = empty()
    out["consumers"] = {consumer(path) for path in scan["reports"]}
    out["status"] = "observed" if out["consumers"] else "unsupported"
    if out["status"] == "unsupported":
        return out
    fields = {n["id"]: field(n["id"]) for n in deps["nodes"] if n["type"] in ("column", "measure")}
    unused = {field(row["id"]) for row in scan["unused"] if row["type"] in ("measure", "column")}
    possible = {fields[v] for v in scan.get("possibly_used", []) if v in fields}
    if unused & possible:
        raise ValueError("conflicting unused and possible verdicts")
    for edge in deps["edges"]:
        src, dst = edge["from"], edge["to"]
        if edge["kind"] == "impact":
            src, dst = dst, src
        if src in fields and dst in fields:
            out["direct"].add((fields[src], fields[dst]))
    for binding in deps["bindings"]:
        if binding["object"] not in fields:
            continue
        target = fields[binding["object"]]
        key = "possible_edges" if target in possible else "direct"
        out[key].add((consumer(binding["report"] or "unattributed"), target))
    out["indirect"] = indirect(out["direct"])
    # Absence from the unused list alone cannot establish usage. Require a
    # field in the inventory and a path from an observed external consumer.
    reachable = {dst for src, dst in out["direct"] | out["indirect"] if src in out["consumers"]}
    for name in fields.values():
        if name in unused:
            out["usage"][name] = "unused"
        elif name in possible:
            out["usage"][name] = "possible"
        elif name in reachable:
            out["usage"][name] = "confirmed"
        else:
            out["usage"][name] = "unsupported"
    for row in scan["skips"]["notices"]:
        parts = row["path"].replace("\\", "/").split("/")
        owner = consumer(parts[parts.index("consumers") + 1]) if "consumers" in parts[:-1] else "@unknown-input"
        category = row["kind"]
        if category == "not_analyzed" and "dynamic" in row["detail"].lower():
            category = "dynamic"
        out["gaps"].add(category + ":" + owner)
    for row in scan["broken"]:
        target = row["target"]
        out["gaps"].add("missing:" + (folded(target) if target.startswith("[") else field(target)))
    for row in scan["broken_artifacts"]:
        out["gaps"].add("artifact:" + folded(row["id"]))
    if out["gaps"]:
        out["status"] = "partial"
    return out


def impactiq(path):
    """Load a user-mapped CSV from the pinned Local Edition workbook exports."""
    results = {}
    with path.open(encoding="utf-8-sig", newline="") as stream:
        rows = csv.DictReader(stream)
        if rows.fieldnames != ["case", "model", "kind", "source", "target", "verdict"]:
            raise ValueError("ImpactIQ import requires case,model,kind,source,target,verdict")
        for i, row in enumerate(rows, 2):
            if None in row or None in row.values():
                raise ValueError(f"invalid field count on CSV row {i}")
            case, model, kind, source, target, verdict = (folded(v) for v in row.values())
            key = case + "/" + model.removesuffix(".semanticmodel")
            record = results.setdefault(key, empty())
            if kind == "unsupported":
                if record["status"] != "unsupported":
                    raise ValueError(f"conflicting coverage for {key}")
                record["notes"].append("unsupported")
                continue
            if record["notes"]:
                raise ValueError(f"conflicting coverage for {key}")
            record["status"] = "observed"
            if kind == "field" and verdict in VERDICTS:
                name = field(source)
                if record["usage"].setdefault(name, verdict) != verdict:
                    raise ValueError(f"conflicting verdict for {key} {name}")
            elif kind == "consumer":
                record["consumers"].add(consumer(source))
            elif kind == "edge" and verdict in ("confirmed", "possible"):
                src = consumer(source) if source.startswith("@") else field(source)
                bucket = "direct" if verdict == "confirmed" else "possible_edges"
                record[bucket].add((src, field(target)))
            elif kind == "gap" and source:
                record["gaps"].add(source)
            elif kind == "timing":
                elapsed = float(source)
                peak = int(target) if target else None
                if not math.isfinite(elapsed) or elapsed < 0 or (peak is not None and peak < 0):
                    raise ValueError(f"invalid measurement on row {i}")
                record["elapsed_ms"] = elapsed
                record["peak_bytes"] = peak
            else:
                raise ValueError(f"unsupported import row {i}")
    for record in results.values():
        record["indirect"] = indirect(record["direct"])
        if record["gaps"]:
            record["status"] = "partial"
    return results
