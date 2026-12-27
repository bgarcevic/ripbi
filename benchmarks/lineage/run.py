#!/usr/bin/env python3
"""Run the offline corpus, optionally comparing locally mapped ImpactIQ exports."""
import argparse
import hashlib
import json
import os
import platform
import re
import subprocess
import sys
import tempfile
from pathlib import Path

import adapters
import fixtures
import score


REPO = Path(__file__).resolve().parents[2]
BINARY = REPO / "target/debug" / ("rib.exe" if os.name == "nt" else "rib")


def fingerprint(root):
    digest = hashlib.sha256()
    for path in sorted(p for p in root.rglob("*") if p.is_file()):
        digest.update(path.relative_to(root).as_posix().encode() + b"\0")
        digest.update(hashlib.sha256(path.read_bytes()).digest())
    return digest.hexdigest()


def command(args):
    return subprocess.check_output(args, cwd=REPO, text=True, stderr=subprocess.DEVNULL).strip()


def optional_command(args):
    try:
        return command(args)
    except (OSError, subprocess.CalledProcessError):
        return None


def analyze(root, binary):
    result = {}
    for model in sorted(root.glob("*/*.SemanticModel")):
        identity = adapters.folded(model.parent.name + "/" + model.stem)
        if identity in result:
            raise ValueError(f"duplicate model {identity}")
        result[identity] = adapters.ripbi(binary, model)
    return result


def benchmark(root, binary, external=None, semantics="unspecified"):
    labels = score.labels()
    version = command([binary, "--version"])
    manifest = (REPO / "Cargo.toml").read_text(encoding="utf-8")
    pin = re.search(r'^version\s*=\s*"([^"]+)"', manifest, re.MULTILINE)
    if not pin or version != "ripbi " + pin[1]:
        raise ValueError(f"binary does not match the checkout ({version}). Rebuild with --locked.")
    tools = {"ripbi": score.compare(labels, analyze(root, binary), version, "consumer_reachability")}
    if external is not None:
        tools["impactiq"] = score.compare(labels, adapters.impactiq(external),
                                         adapters.IMPACT_REVISION, semantics)
    return {
        "schema_version": 1, "tools": tools,
        "corpus_sha256": fingerprint(root),
        "labels_sha256": hashlib.sha256(score.LABELS.read_bytes()).hexdigest(),
        "environment": {
            "python": platform.python_version(), "system": platform.system(),
            "architecture": platform.machine(), "revision": optional_command(["git", "rev-parse", "HEAD"]),
            "rustc": optional_command(["rustc", "--version"]),
            "cargo_lock_sha256": hashlib.sha256((REPO / "Cargo.lock").read_bytes()).hexdigest(),
            "binary_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
        },
    }


def gate(result):
    return 0 if result["tools"]["ripbi"]["matches_labels"] else 1


def report(result):
    for name, tool in result["tools"].items():
        summary = tool["summary"]
        usage = summary["usage"]
        print(f"{name} ({tool['version']}) | {tool['semantics']}")
        print(f"  usage {usage['correct']}/{usage['denominator']} | "
              f"false unused {usage['false_unused']}/{usage['expected_confirmed']} | "
              f"false usage {usage['false_usage']}/{usage['expected_unused']} | "
              f"{usage['missing']} missing, {usage['unscored']} unscored")
        for kind in score.SETS:
            metric = summary[kind]
            print(f"  {kind} {metric['true_positive']}/{metric['expected']} | "
                  f"precision {metric['precision']} | recall {metric['recall']}")
        print(f"  elapsed ms {summary['elapsed_ms']} | peak bytes {summary['peak_bytes']}")
        for key, case in tool["cases"].items():
            if not case["matches_labels"]:
                print(f"  check {key} ({case['observed']['status']})")


def main(argv=None):
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--binary", default=BINARY, type=Path)
    cli.add_argument("--output", type=Path, default=REPO / "target/lineage-results.json")
    cli.add_argument("--emit-fixtures", type=Path, help="also retain the inputs in a NEW directory")
    cli.add_argument("--impactiq", type=Path, help="mapped CSV from the pinned Local Edition revision")
    cli.add_argument("--impactiq-revision", help="revision used to produce the workbook exports")
    cli.add_argument("--semantics", choices=["consumer_reachability", "any_reference", "unspecified"],
                     default="unspecified", help="usage convention for the optional external run")
    args = cli.parse_args(argv)
    if args.impactiq and args.impactiq_revision != adapters.IMPACT_REVISION:
        cli.error("Supply --impactiq-revision " + adapters.IMPACT_REVISION + " for the pinned comparison.")
    if not args.impactiq and (args.impactiq_revision or args.semantics != "unspecified"):
        cli.error("The external version and usage convention require --impactiq.")
    try:
        with tempfile.TemporaryDirectory(prefix="ripbi-labels-") as tmp:
            root = Path(tmp)
            if args.emit_fixtures:
                root = args.emit_fixtures.resolve()
                root.mkdir(parents=True, exist_ok=False)
            fixtures.build(root)
            result = benchmark(root, args.binary.resolve(), args.impactiq, args.semantics)
        args.output.parent.mkdir(exist_ok=True, parents=True)
        args.output.write_text(json.dumps(result, indent=2, sort_keys=True, default=sorted,
                                          allow_nan=False) + "\n", encoding="utf-8")
        report(result)
        print(f"Evidence written to {args.output}")
        return gate(result)
    except (KeyError, OSError, RuntimeError, subprocess.SubprocessError, ValueError) as error:
        cli.error(str(error))


if __name__ == "__main__":
    sys.exit(main())
