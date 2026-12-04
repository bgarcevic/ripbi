"""Compare authored PBIR object IDs with the pinned Fab Inspector captures."""

import hashlib
import json
import subprocess
from collections import Counter
from pathlib import Path


CAPTURES = {
    "fails": "66566b95568b208de1127d9feb7575f75ad777743be37f60461840e7436abe47",
    "passes": "e97b7ee495720bd1e7e198d947364ef7da058e7ddb20b3034812836a5c5022c2",
}


def _capture(path: Path, digest: str) -> dict:
    data = path.read_bytes().replace(b"\r\n", b"\n")
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(f"{path} differs from its pinned Fab Inspector capture")
    return json.loads(data)


def _owners(groups: dict) -> Counter:
    owners = Counter()
    for context, outcome in groups.items():
        if outcome["pass"]:
            continue
        actual = outcome["actual"]
        if actual is False:
            # Scalar checks fail on the report or page itself.
            owners[context] += 1
        elif context == "report":
            owners.update(actual)  # page IDs or declared custom visual types
        else:
            owners.update(f"{context}/{visual}" for visual in actual)
    return owners


def compare_reports(binary: Path, checkout: Path) -> bool:
    """Check all eleven rules, including empty expected sets in the passing sample."""
    expectations = checkout / "tests" / "expectations"
    captures = [
        _capture(expectations / f"base-rules-{case}.report.json", digest)
        for case, digest in CAPTURES.items()
    ]
    rule_ids = set(captures[0]["results"])
    if len(rule_ids) != 11:
        raise ValueError(f"Expected 11 Fab Inspector report rules, found {len(rule_ids)}")
    success = True
    for capture in captures:
        report = checkout / capture["fixture"] / capture["report"]
        run = subprocess.run(
            [str(binary), "lint", str(report), "--profile", "full", "--json", "--no-user-config", "--no-input"],
            capture_output=True, text=True, check=False,
        )
        if run.returncode not in (0, 1):
            raise ValueError(f"ripbi failed on {report.name} ({run.returncode}): {run.stderr}")
        result = json.loads(run.stdout)
        findings = result["findings"]
        covered = {r["rule_id"] for r in result["coverage"] if r["artifact_kind"] == "pbir" and r["status"] == "evaluated"}
        matched = total = 0
        for rule in sorted(rule_ids):
            expected = _owners(capture["results"].get(rule, {}))
            actual = Counter(f["owner"] for f in findings if f["rule_id"] == rule)
            if actual == expected and rule in covered:
                matched += 1
                total += sum(actual.values())
            else:
                print(f"{report.name} {rule}: missing={expected - actual} extra={actual - expected} "
                      f"coverage={rule in covered}")
                success = False
        print(f"{report.name}: {matched}/{len(rule_ids)} owner sets, {total} matched findings")
    return success
