"""Regression gates and adapter behavior, using only the synthetic corpus."""
import copy
import tempfile
import unittest
from pathlib import Path

import adapters
import fixtures
import run
import score


class LineageTests(unittest.TestCase):
    def setUp(self):
        self.labels = score.labels()
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)

    def test_removing_a_live_reference_fails_the_actual_gate(self):
        fixtures.build(self.root)
        table = self.root / "pbir/Books.SemanticModel/definition/tables/Sales.tmdl"
        table.write_text(table.read_text().replace("[Gross] - discount", "0 - discount"))
        result = run.benchmark(self.root, run.BINARY)
        self.assertEqual(run.gate(result), 1)
        pb = result["tools"]["ripbi"]["cases"]["pbir/books"]["evidence"]
        self.assertEqual(set(pb["false_unused"]), {"sales.gross", "sales.amount"})
        self.assertIn(("sales.net", "sales.gross"), pb["direct"]["missing"])
        self.assertIn(("@cards", "sales.amount"), pb["indirect"]["missing"])

    def test_repeated_fixtures_are_byte_identical(self):
        for subdir in ["a", "b"]:
            fixtures.build(self.root / subdir)
        self.assertEqual(run.fingerprint(self.root / "a"), run.fingerprint(self.root / "b"))

    def test_closure_handles_diamonds_shortcuts_and_cycles(self):
        edges = {("a", "b"), ("a", "c"), ("b", "c"), ("c", "a"), ("c", "d")}
        self.assertEqual(score.indirect(edges), {("a", "d"), ("b", "a"), ("b", "d"), ("c", "b")})

    def test_no_tool_coverage_never_counts_as_correct(self):
        data = score.compare(self.labels, {}, "test", "unspecified")
        summary = data["summary"]
        self.assertFalse(data["matches_labels"])
        self.assertEqual(summary["usage"]["correct"], 0)
        self.assertEqual(summary["usage"]["denominator"], summary["usage"]["missing"])
        self.assertEqual(summary["consumers"]["accuracy_over_union"], 0)
        self.assertEqual(summary["direct"]["recall"], 0)
        self.assertIsNone(summary["direct"]["precision"])
        self.assertIsNone(summary["peak_bytes"])
        self.assertEqual(len(summary["unsupported_cases"]), len(self.labels))

    def test_absence_from_an_unused_list_cannot_prove_usage(self):
        data = adapters.normalize(
            {"reports": ["Cards.Report"], "unused": [], "skips": {"notices": []},
             "broken": [], "broken_artifacts": []},
            {"nodes": [{"type": "column", "id": "'Sales'[Amount]"}], "edges": [], "bindings": []},
        )
        self.assertEqual(data["usage"]["sales.amount"], "unsupported")

    def test_incomplete_scope_cannot_prove_an_unused_verdict(self):
        expected = self.labels["paired/east"]
        observed = copy.deepcopy(expected)
        observed["status"] = "partial"
        observed["consumers"].remove("@eastonly")
        assessment = score.assess(expected, observed, "unspecified")
        self.assertFalse(assessment["matches_labels"])
        self.assertIn("sales.archive", assessment["evidence"]["missing"])

    def test_any_reference_difference_is_distinct_from_false_usage(self):
        expected = self.labels["pbir/books"]
        observed = copy.deepcopy(expected)
        observed["status"] = "observed"
        observed["usage"]["sales.archive"] = "confirmed"
        observed["usage"]["sales.retired rollup"] = "confirmed"
        evidence = score.assess(expected, observed, "any_reference")["evidence"]
        self.assertEqual(evidence["semantic_differences"], ["sales.archive"])
        self.assertEqual(evidence["false_usage"], ["sales.retired rollup"])

    def test_optional_import_does_not_infer_absent_verdicts(self):
        path = self.root / "observations.csv"
        path.write_text(
            "case,model,kind,source,target,verdict\n"
            "PBIR,Books.SemanticModel,consumer,Cards.Report,,\n"
            "PBIR,books,field,'Sales'[Net],,confirmed\n"
            "PBIR,books,edge,@Cards,Sales[NET],confirmed\n"
            "PBIR,books,edge,sales.net,Sales[Gross],confirmed\n"
            "PBIR,books,timing,12.5,1024,\n"
            "legacy,books,unsupported,,,\n"
        )
        observations = adapters.impactiq(path)
        case = observations["pbir/books"]
        self.assertEqual(case["consumers"], {"@cards"})
        self.assertIn(("@cards", "sales.gross"), case["indirect"])
        result = score.compare(self.labels, observations, "test", "unspecified")
        self.assertEqual(result["summary"]["usage"]["correct"], 1)
        self.assertEqual(result["summary"]["peak_bytes"], 1024)
        self.assertFalse(result["matches_labels"])
        path.write_text(path.read_text() + "pbir,books,field,Sales[net],,unused\n")
        with self.assertRaisesRegex(ValueError, "conflicting verdict"):
            adapters.impactiq(path)

    def test_unexpected_identity_and_invalid_oracle_are_rejected(self):
        with self.assertRaisesRegex(ValueError, "unknown case"):
            score.compare(self.labels, {"bogus": score.empty()}, "test", "unspecified")
        invalid = self.root / "bad.json"
        invalid.write_text(score.LABELS.read_text().replace('["sales.net", "sales.amount"]', '["sales.net", "sales.retired"]'))
        with self.assertRaisesRegex(ValueError, "transitive labels"):
            score.labels(invalid)


if __name__ == "__main__":
    unittest.main()
