#!/usr/bin/env python3
"""Compare the full lint profile with pinned Tabular Editor and Fab Inspector results.

Pass the path to a local pbiplint checkout at 23965b72a42bc8e53a5822b7997d4540be5c1258.
The check reads the published inputs and snapshots in place. It runs offline.
"""

import argparse
from collections import Counter, defaultdict
from functools import lru_cache
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys


REVISION = "23965b72a42bc8e53a5822b7997d4540be5c1258"
PACK_DIGEST = "ddb9cff4c2a0611a6467e2559d38319d9867381998066473ffa1e11c2d360392"
MODEL_CAPTURES = {
    "custom-rules/custom-rules-model-ignore": "ab96a9a3ffb4e0e4c72046a24c681d6d1fa71ab16c5225be29acdfd6074ee46d",
    "custom-rules/custom-rules": "5137b231fa720a7466d09fd77cd34950514bbc4a70954ea65d3d43fbf5edc592",
    "data-sources": "437f4650df4e8bb8d3d88807c9ff3e27b7e8d1166cd4c882057d7b7fe1b47d6b",
    "kitchen-sink": "0de005fa076fee5ecc2992e6742f243ac80345f8d5d5078df19226062140ca5a",
    "m-zoo": "0edc097974b4cec5e3a7925ade7b688463f0182cfaf06633c6cf34de51fe0a01",
    "messy-sales": "5f8c3ef76747a859067a7d6ed305589c338a955a15501d88048ac4c370841075",
    "rule-zoo": "5d72207cfe83229c254fa5e154af6f3408560ff32723681150e32b974f871035",
    "te3-zoo": "299f055ae38a4ee45a3caacbf3a8e548f35351ec24b993bed45479e6b9f08175",
    "tvw-baseline": "88c4c795d3edd47b559250a74c534694b65705991b08f2648250fe238661b6c1",
    "udf-sales": "e4873b4a0a52c4800650da1c9d6c82528310083f19c5163759a8fda045f8d152",
    "untyped-columns": "83e7922164c32432854c8a0ce54ae87a8825218d5148eae349e1d7125dece593",
}

# The capture lists exact expected owner sets when the TMDL lacks engine-inferred
# column types. Require those owners *and* incomplete coverage for each rule.
INFERRED_TYPE_RULES = {
    "AVOID_FLOATING_POINT_DATA_TYPES", "DATECOLUMN_FORMATSTRING",
    "FORMAT_FLAG_COLUMNS_AS_YES/NO_VALUE_STRINGS", "HIDE_FACT_TABLE_COLUMNS",
    "MONTH_(AS_A_STRING)_MUST_BE_SORTED", "NUMERIC_COLUMN_SUMMARIZE_BY",
    "RELATIONSHIP_COLUMNS_SHOULD_BE_OF_INTEGER_DATA_TYPE",
}


def pinned_json(path, digest, *, catalog=False):
    data = path.read_bytes()
    # The catalog is published with CRLF; the captures are published with LF.
    # Allow either checkout newline setting without relaxing the content check.
    data = data.replace(b"\r\n", b"\n")
    if catalog:
        data = data.replace(b"\n", b"\r\n")
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(f"{path} differs from its capture at {REVISION}")
    return json.loads(data.decode("utf-8-sig"))


@lru_cache(maxsize=256)
def tmdl_lines(path):
    return Path(path).read_text(encoding="utf-8-sig").splitlines()


def te_owner(row):
    """Use the name shape emitted by the oracle for this TOM owner kind."""
    label = row["owner"]
    kind, _, name = label.partition(" ")
    if kind in {"table", "relationship"}:
        return name
    if kind == "Model":
        return "Model"
    if kind in {"role", "Perspective", "expression", "DataSource"}:
        return name.removeprefix("'").removesuffix("'").replace("''", "'")
    if kind in {"hierarchy", "partition", "calculation", "Level", "TablePermission", "KPI"}:
        return name.rsplit("[", 1)[1][:-1]
    if label.startswith("'"):
        # ripbi prints a fully qualified identity for measures and columns.
        # TE omits the home table for measures; distinguish them at the declaration.
        loc = row["location"]
        if loc["line"] and loc["path"].endswith(".tmdl"):
            line = tmdl_lines(loc["path"])[loc["line"] - 1]
            if line.lstrip().startswith("measure "):
                return "[" + label.rsplit("[", 1)[1]
    return label


def expected_owners(sample, rule_id, capture):
    expected = list(capture["findings"].get(rule_id, []))
    if sample == "untyped-columns" and rule_id in INFERRED_TYPE_RULES:
        return capture["ours"][rule_id]
    if (sample, rule_id) == ("rule-zoo", "UNNECESSARY_COLUMNS"):
        # The calculation item 'Bare Ordinal' uses this column in MAX([Ordinal]).
        expected.remove("'Time Intelligence'[Ordinal]")
    if (sample, rule_id) == ("rule-zoo", "AVOID_DUPLICATE_MEASURES"):
        # Both formulas are the literal 1. ripbi groups expressions of four
        # or more tokens. The two SUM measures still have to match the capture.
        expected.remove("[Hidden Unused]")
        expected.remove("[Only Calc Item Uses Me]")
    if (sample, rule_id) == ("udf-sales", "USE_THE_TREATAS_FUNCTION_INSTEAD_OF_INTERSECT"):
        # Set.Intersect is a user-defined function distinct from INTERSECT.
        expected.remove("[Shared Customers]")
    return [re.sub(r" [1∞*][←↔→][1∞*] ", " -> ", owner) for owner in expected]


def compare_models(binary, checkout):
    tests = checkout / "tests"
    pack = pinned_json(tests / "rules/microsoft/BPARules.json", PACK_DIGEST, catalog=True)
    ids = {rule["ID"] for rule in pack}
    total = differences = documented = skipped = 0
    for sample, digest in MODEL_CAPTURES.items():
        capture = pinned_json(tests / "expectations" / f"{sample}.json", digest)
        model = checkout / capture["fixture"]
        run = subprocess.run(
            [binary, "lint", "--model", model, "--profile", "full", "--no-user-config",
             "--no-input", "--json"], capture_output=True, text=True,
        )
        if run.returncode not in (0, 1):
            raise ValueError(f"lint failed on {model} (exit {run.returncode}): {run.stderr}")
        output = json.loads(run.stdout)
        missing = ids - {rule["id"] for rule in output["rules"] if rule["enabled"]}
        if missing:
            raise ValueError(f"{sample} lacks rules in the full profile: {sorted(missing)}")
        actual = defaultdict(list)
        for row in output["findings"]:
            if row["rule_id"] in ids:
                actual[row["rule_id"]].append(te_owner(row))
        incomplete = {row["rule_id"] for row in output["coverage"] if row["status"] == "incomplete"}
        errors = 0
        for rule_id in sorted(ids):
            if rule_id in capture["skipRules"]:
                skipped += 1
                continue
            total += 1
            expected = Counter(expected_owners(sample, rule_id, capture))
            observed = Counter(actual[rule_id])
            oracle = Counter(re.sub(r" [1∞*][←↔→][1∞*] ", " -> ", o)
                             for o in capture["findings"].get(rule_id, []))
            if expected != oracle:
                documented += 1
            missing_evidence = sample == "untyped-columns" and rule_id in INFERRED_TYPE_RULES
            if expected == observed and (not missing_evidence or rule_id in incomplete):
                continue
            errors += 1
            print(f"  {sample} / {rule_id}: missing {list((expected-observed).elements())}, "
                  f"extra {list((observed-expected).elements())}", file=sys.stderr)
            if missing_evidence and rule_id not in incomplete:
                print("    Expected incomplete coverage for absent data types.", file=sys.stderr)
        print(f"{sample}: {errors} unexpected differences")
        differences += errors
    print(f"Models: {total} comparisons, {documented} documented differences from Tabular "
          f"Editor, {skipped} upstream skip, {differences} unexpected differences.")
    return differences == 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkout", type=Path, help="directory containing the pinned pbiplint checkout")
    parser.add_argument("--binary", type=Path, default=Path("target/debug/ripbi"), help="built ripbi executable")
    parser.add_argument("--only", choices=["models", "reports"], help="run one catalog's checks")
    args = parser.parse_args()
    binary, checkout = args.binary.resolve(), args.checkout.resolve()
    try:
        ok = True
        if args.only != "reports":
            ok = compare_models(binary, checkout)
        if args.only != "models":
            from verify_lint_reports import compare_reports
            ok = compare_reports(binary, checkout) and ok
    except (OSError, KeyError, ValueError) as error:
        print(error, file=sys.stderr)
        return 2
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
