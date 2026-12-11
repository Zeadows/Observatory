import json
import pathlib
import tempfile
import unittest

from bench import summary_rows, tap_tokens


class EfficiencyTests(unittest.TestCase):
    def run_result(self, passed, prompt, output, wall_ms):
        return dict(harness="fake", model="sample:latest", suite="coding", passed=passed,
                    tap_tokens=dict(prompt=prompt, out=output, complete=True), wall_ms=wall_ms)

    def test_passes_divided_by_all_tokens_and_time(self):
        checked, = summary_rows([self.run_result(True, 500, 100, 1000),
                                 self.run_result(False, 1000, 400, 3000)])
        self.assertEqual(checked["success_per_1000_tokens"], 0.5)
        self.assertEqual(checked["success_per_second"], 0.25)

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
        records = [{"path": "/api/chat", "usage": {"prompt_eval_count": 45, "eval_count": 0}},
                   {"path": "/v1/messages", "usage": {"input_tokens": 2, "cache_read_input_tokens": 3,
                                                       "output_tokens": 6}}]
        with tempfile.TemporaryDirectory() as tmp:
            capture = pathlib.Path(tmp) / "fake.jsonl"
            capture.write_text("\n".join(map(json.dumps, records)), encoding="utf-8")
            self.assertEqual(tap_tokens(capture), dict(requests=2, prompt=50, out=6, cached=3, complete=True))
            records.append({"path": "/api/chat", "usage": {"prompt_eval_count": 2}})
            capture.write_text("\n".join(map(json.dumps, records)), encoding="utf-8")
            self.assertFalse(tap_tokens(capture)["complete"])


if __name__ == "__main__":
    unittest.main()
