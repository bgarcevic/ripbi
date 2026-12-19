"""Independent labels, graph normalization and per-tool scoring. No subprocesses."""
import json
from collections import defaultdict
from pathlib import Path


LABELS = Path(__file__).with_name("truth.json")
VERDICTS = ("confirmed", "possible", "unused", "unresolved", "unsupported")
SETS = ("consumers", "direct", "indirect", "possible_edges", "gaps")
COUNTS = (
    "correct", "false_unused", "false_usage", "missing", "uncertain",
    "semantic_differences", "mismatched", "unscored",
)


def indirect(edges):
    """Strictly indirect ordered pairs. Exclude self-pairs and direct pairs."""
    adjacent = defaultdict(set)
    for source, target in edges:
        adjacent[source].add(target)
    result = set()
    for source, direct in adjacent.items():
        seen = {source} | direct
        queue = list(direct)
        while queue:
            for target in adjacent.get(queue.pop(), ()):
                if target not in seen:
                    result.add((source, target))
                    seen.add(target)
                    queue.append(target)
    return result


def labels(path=LABELS):
    """Read hand labels. Closure is a consistency check, never the oracle."""
    data = json.loads(path.read_text(encoding="utf-8"))
    fields = set(data["columns"] + data["measures"])
    cases = {}
    for key, case in data["cases"].items():
        expected = {
            "why": case["why"], "consumers": set(case["consumers"]),
            "gaps": set(case.get("gaps", [])), "usage": {},
        }
        for kind in ("direct", "indirect", "possible_edges"):
            edges = data.get(kind, []) + case.get(kind, [])
            expected[kind] = {(src, dst) for src, dst in edges}
            if len(edges) != len(expected[kind]):
                raise ValueError(f"{key}: duplicate {kind} label")
            for src, dst in edges:
                if src not in fields | expected["consumers"] or dst not in fields:
                    raise ValueError(f"{key}: unknown endpoint {src} -> {dst}")
        for verdict in VERDICTS:
            for field in case.get(verdict, []):
                if field in expected["usage"]:
                    raise ValueError(f"{key}: duplicate verdict for {field}")
                expected["usage"][field] = verdict
        if set(expected["usage"]) != fields or indirect(expected["direct"]) != expected["indirect"]:
            raise ValueError(f"{key}: incomplete field or transitive labels")
        direct = expected["direct"]
        with_possible = direct | expected["possible_edges"]
        definite = {t for s, t in direct | expected["indirect"] if s.startswith("@")}
        retained = {t for s, t in with_possible | indirect(with_possible) if s.startswith("@")}
        if definite != set(case.get("confirmed", [])) or retained - definite != set(case.get("possible", [])):
            raise ValueError(f"{key}: consumer paths disagree with usage labels")
        cases[key] = expected
    return cases


def empty():
    return {
        **{kind: set() for kind in SETS}, "usage": {}, "status": "unsupported",
        "elapsed_ms": None, "peak_bytes": None, "notes": [],
    }


def ratio(numerator, denominator):
    return round(numerator / denominator, 6) if denominator else None


def metric(tp, fp, fn, unsupported=0):
    return {
        "true_positive": tp, "false_positive": fp, "false_negative": fn,
        "expected": tp + fn, "observed": tp + fp,
        "unsupported_expected": unsupported, "missed_in_scope": fn - unsupported,
        "precision": ratio(tp, tp + fp), "recall": ratio(tp, tp + fn),
        "accuracy_over_union": ratio(tp, tp + fp + fn),
    }


def assess(expected, observed, semantics):
    evidence = {k: [] for k in COUNTS}
    # A producer referenced only by another dead field is still dead under
    # consumer reachability. Flag the alternative convention explicitly.
    referenced = {dst for src, dst in expected["direct"] if not src.startswith("@")}
    for field, verdict in expected["usage"].items():
        actual = observed["usage"].get(field, "unsupported")
        if verdict in ("unresolved", "unsupported"):
            evidence["unscored"].append(field)
            continue
        if expected["consumers"] - observed["consumers"] and actual == "unused":
            # Missing input scope cannot prove a field is dead.
            actual = "unsupported"
        if actual == "unsupported":
            evidence["missing"].append(field)
        elif verdict == actual:
            evidence["correct"].append(field)
        elif actual == "unresolved" or "possible" in (verdict, actual):
            evidence["uncertain"].append(field)
        elif actual == "unused":
            evidence["false_unused"].append(field)
        elif semantics == "any_reference" and field in referenced:
            evidence["semantic_differences"].append(field)
        else:
            evidence["false_usage"].append(field)
        if verdict != actual:
            evidence["mismatched"].append(field)
    extra = set(observed["usage"]) - set(expected["usage"])
    evidence["mismatched"].extend(sorted(extra))
    metrics = {}
    for kind in SETS:
        truth, found = expected[kind], observed[kind]
        missing = truth - found
        # Keep unsupported cases in end-to-end recall without labelling the
        # missed pairs as parser errors in a supported case.
        unsupported = len(missing) if observed["status"] == "unsupported" else 0
        metrics[kind] = metric(len(found & truth), len(found - truth), len(missing), unsupported)
        evidence[kind] = {"missing": sorted(truth - found), "unexpected": sorted(found - truth)}
    passed = observed["status"] in ("observed", "partial") and not evidence["mismatched"]
    passed &= all(observed[k] == expected[k] for k in SETS)
    return {
        "expected": expected, "observed": observed, "evidence": evidence,
        "metrics": metrics, "matches_labels": passed,
    }


def compare(truth, observations, version, semantics):
    unexpected = set(observations) - set(truth)
    if unexpected:
        raise ValueError(f"unknown case/model identities: {sorted(unexpected)}")
    cases = {key: assess(expected, observations.get(key, empty()), semantics)
             for key, expected in sorted(truth.items())}
    summary = {}
    for kind in SETS:
        summary[kind] = metric(*(sum(c["metrics"][kind][k] for c in cases.values())
                                 for k in ("true_positive", "false_positive", "false_negative", "unsupported_expected")))
    counts = {name: sum(len(c["evidence"][name]) for c in cases.values()) for name in COUNTS}
    for verdict in VERDICTS:
        counts["expected_" + verdict] = sum(
            v == verdict for case in truth.values() for v in case["usage"].values()
        )
    counts["denominator"] = sum(counts["expected_" + v] for v in ("confirmed", "unused", "possible"))
    counts["false_unused_rate"] = ratio(counts["false_unused"], counts["expected_confirmed"])
    counts["false_usage_rate"] = ratio(counts["false_usage"], counts["expected_unused"])
    counts["accuracy"] = ratio(counts["correct"], counts["denominator"])
    summary["usage"] = counts
    for key, aggregate in (("elapsed_ms", sum), ("peak_bytes", max)):
        values = [c["observed"][key] for c in cases.values() if c["observed"][key] is not None]
        summary[key] = round(aggregate(values), 3) if values else None
        summary[key + "_cases"] = len(values)
    summary["unsupported_cases"] = [k for k, c in cases.items() if c["observed"]["status"] == "unsupported"]
    return {
        "version": version, "semantics": semantics, "summary": summary, "cases": cases,
        "matches_labels": all(c["matches_labels"] for c in cases.values()),
    }
