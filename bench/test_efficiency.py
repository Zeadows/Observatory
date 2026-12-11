import json
import pathlib
import tempfile
import unittest

from bench import summary_rows, tap_tokens, usage_tokens


class EfficiencyTests(unittest.TestCase):
    def run_result(self, passed, prompt, output, wall_ms):
        return dict(harness="fake", model="sample:latest", suite="coding", passed=passed,
                    tap_tokens=dict(prompt=prompt, out=output, complete=True), wall_ms=wall_ms)

    def test_passes_divided_by_all_tokens_and_time(self):
        checked, = summary_rows([self.run_result(True, 500, 100, 1000),
                                 self.run_result(False, 1000, 400, 3000)])
        self.assertEqual(checked["success_per_1000_tokens"], 0.5)
        self.assertEqual(checked["success_per_second"], 0.25)
        self.assertEqual(checked["tokens_per_pass"], 2000)
        self.assertEqual(checked["seconds_per_pass"], 4)

    def test_missing_partial_and_zero_denominators(self):
        failed = self.run_result(False, 50, 2, 500)
        zero = self.run_result(True, 0, 0, 0)
        partial = self.run_result(True, 12, 0, None)
        partial["tap_tokens"]["complete"] = False
        for result in (zero, partial):
            row, = summary_rows([result])
            self.assertIsNone(row["success_per_1000_tokens"])
            self.assertIsNone(row["success_per_second"])
        row, = summary_rows([failed])
        self.assertEqual(row["success_per_1000_tokens"], 0)
        self.assertEqual(row["success_per_second"], 0)

    def test_capture_marks_any_missing_request_usage(self):
        records = [{"path": "/api/chat", "usage": {"prompt_eval_count": 45, "eval_count": 0,
                                                   "prompt_eval_cached_count": 0}},
                   {"path": "/v1/messages", "usage": {"input_tokens": 2, "cache_read_input_tokens": 3,
                                                       "output_tokens": 6}}]
        with tempfile.TemporaryDirectory() as tmp:
            capture = pathlib.Path(tmp) / "fake.jsonl"
            capture.write_text("\n".join(map(json.dumps, records)), encoding="utf-8")
            self.assertEqual(tap_tokens(capture), dict(requests=2, prompt=50, out=6, cached=3, complete=True))
            records.append({"path": "/api/chat", "usage": {"prompt_eval_count": 2}})
            capture.write_text("\n".join(map(json.dumps, records)), encoding="utf-8")
            self.assertFalse(tap_tokens(capture)["complete"])

    def test_one_schema_feeds_both_the_check_and_the_count(self):
        # A stray native field beside a complete OpenAI pair must not hide the OpenAI counts.
        mixed = {"eval_count": 5, "prompt_tokens": 100, "completion_tokens": 20}
        self.assertEqual(usage_tokens(mixed), (100, 0, 20))
        # Two complete pairs: the larger one, never the smaller.
        both = {"prompt_eval_count": 3, "eval_count": 1, "prompt_tokens": 100, "completion_tokens": 20}
        self.assertEqual(usage_tokens(both), (100, 0, 20))
        cases = [(mixed, True, 120), (both, True, 120),
                 # Halves of two schemas are not one complete count.
                 ({"prompt_eval_count": 8, "completion_tokens": 20}, False, 8),
                 ({"input_tokens": 2, "output_tokens": 6, "cache_read_input_tokens": "3"}, False, 8)]
        for usage, complete, total in cases:
            with self.subTest(usage=usage), tempfile.TemporaryDirectory() as tmp:
                capture = pathlib.Path(tmp) / "fake.jsonl"
                capture.write_text(json.dumps({"path": "/api/chat", "usage": usage}), encoding="utf-8")
                counted = tap_tokens(capture)
                self.assertEqual(counted["complete"], complete)
                self.assertEqual(counted["prompt"] + counted["out"], total)

    def test_an_invalid_or_truncated_record_makes_the_group_incomplete(self):
        good = json.dumps({"path": "/api/chat", "usage": {"prompt_eval_count": 45, "eval_count": 5}})
        for damaged in (good[:30], "not json", "12", '{"usage": {}}'):
            with self.subTest(damaged=damaged), tempfile.TemporaryDirectory() as tmp:
                capture = pathlib.Path(tmp) / "fake.jsonl"
                capture.write_text(f"{good}\n{damaged}\n", encoding="utf-8")
                counted = tap_tokens(capture)
                self.assertFalse(counted["complete"])
                broken = self.run_result(True, 0, 0, 1000)
                broken["tap_tokens"] = counted
                row, = summary_rows([self.run_result(True, 500, 100, 1000), broken])
                self.assertIsNone(row["success_per_1000_tokens"])
                self.assertEqual(row["success_per_second"], 1.0)


if __name__ == "__main__":
    unittest.main()
