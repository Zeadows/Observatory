import contextlib
import http.client
import io
import json
import pathlib
import socket
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

import bench
import compare
from bench_stats import paired_difference, reliability, wilson95


class StatisticsTests(unittest.TestCase):
    def test_fixed_wilson_intervals(self):
        lo, hi = wilson95(5, 10)
        self.assertAlmostEqual(lo, 0.236593, places=6)
        self.assertAlmostEqual(hi, 0.763407, places=6)
        self.assertAlmostEqual(wilson95(0, 10)[1], 0.277533, places=6)
        self.assertAlmostEqual(wilson95(10, 10)[0], 0.722467, places=6)
        self.assertIsNone(wilson95(0, 0))

    def test_pass_k_uses_complete_tasks_and_preserves_repetitions(self):
        results = [{"task": task, "rep": rep, "passed": task == "a" or rep == 0}
                   for rep in range(3) for task in ("a", "b")]
        stats, tasks = reliability(results, ["a", "b"], 3)
        self.assertEqual(tasks, {"a": True, "b": False})
        self.assertEqual(stats["pass_k"]["rate"], 0.5)
        self.assertEqual([r["rate"] for r in stats["pass_rates"]], [1.0, 0.5, 0.5])
        for invalid in (results[:-1], results + [results[-1]], results[1:]):
            self.assertIsNone(reliability(invalid, ["a", "b"], 3)[0]["pass_k"])

    def test_seeded_bootstrap_and_exact_mcnemar(self):
        a = dict.fromkeys("abcdefgh", False)
        b = dict.fromkeys("abcdefgh", True)
        self.assertEqual(paired_difference(a, b, 5)["mcnemar_p"], 0.0078125)
        a["h"] = True
        b["h"] = False
        got = paired_difference(a, b, 5)
        self.assertEqual((got["difference"], got["gains"], got["losses"]), (0.75, 7, 1))
        self.assertEqual(got["bootstrap95"], [0.25, 1.0])
        self.assertEqual(got["mcnemar_p"], 0.0703125)
        self.assertEqual(paired_difference(b, b, 5)["mcnemar_p"], 1.0)


class CaptureTests(unittest.TestCase):
    def test_capture_keeps_all_native_options_and_think(self):
        options = {"presence_penalty": 0, "min_p": 0.05, "repeat_penalty": 1.1, "seed": 0,
                   "num_predict": 128, "stop": ["END"], "future_option": True}
        settings = bench.settings_of("/api/chat", {"options": options, "think": False})
        self.assertEqual(settings["options"], options)
        for key in ("presence_penalty", "min_p", "repeat_penalty", "seed"):
            self.assertEqual(settings[key], options[key])
        self.assertIs(settings["thinking"], False)
        self.assertEqual(settings["max_tokens"], 128)

    def test_native_cache_presence_and_backfill(self):
        path = "/api/chat"
        usage = {"prompt_eval_count": 12, "eval_count": 2}
        self.assertEqual(bench.usage_tokens(usage), (12, None, 2))
        self.assertEqual(bench.usage_tokens({**usage, "prompt_eval_cached_count": 0}), (12, 0, 2))
        with tempfile.TemporaryDirectory(dir=bench.HERE) as tmp:
            capture = pathlib.Path(tmp) / "capture.jsonl"
            old = {"path": path, "usage": usage, "response_raw": json.dumps(
                {**usage, "done": True, "prompt_eval_cached_count": 8})}
            zero = {"path": path, "usage": {**usage, "prompt_eval_cached_count": 0}}
            missing = {"path": path, "usage": usage}
            capture.write_text("\n".join(map(json.dumps, (old, zero))), encoding="utf-8")
            self.assertEqual(bench.tap_tokens(capture)["cached"], 8)
            with capture.open("a", encoding="utf-8") as f:
                f.write("\n" + json.dumps(missing))
            replies = []
            totals = bench.tap_tokens(capture, replies)
            self.assertIsNone(totals["cached"])
            self.assertEqual(totals["prompt"], 36)
            self.assertEqual([reply["cached_tokens"] for reply in replies], [8, 0, None])
            self.assertEqual(bench.cache_text(totals["cached"]), "unavailable")
            self.assertEqual(bench.cache_text(0), "0")

    def test_stream_timing_measures_first_output_with_fake_upstream(self):
        upstream = Mock()
        upstream.status = 200
        upstream.getheaders.return_value = []
        upstream.read1.side_effect = [
            b'{"message":{"role":"assistant","content":""}}\n{"message":',
            b'{"role":"assistant","thinking":"a"}}\n',
            b'{"done":true,"prompt_eval_count":12,"prompt_eval_cached_count":0,"eval_count":1,'
            b'"load_duration":100,"prompt_eval_duration":200,"eval_duration":300}\n',
            b"",
        ]
        with tempfile.TemporaryDirectory(dir=bench.HERE) as tmp:
            capture = pathlib.Path(tmp) / "capture.jsonl"
            with (patch.object(http.client, "HTTPConnection") as connection,
                  patch.object(bench, "time", Mock(wraps=bench.time)) as clock,
                  patch.object(bench, "ollama", return_value={"models": [
                      {"name": "other:latest", "context_length": 32768},
                      {"name": "fixture:latest", "context_length": 4096},
                  ]}) as ps):
                clock.monotonic.side_effect = [10, 10.025, 10.075]
                connection.return_value.getresponse.return_value = upstream
                tap = bench.OllamaTap(capture)
                try:
                    with socket.create_connection(("127.0.0.1", tap.port), timeout=5) as client:
                        client.sendall(b"POST /api/chat HTTP/1.1\r\nHost: localhost\r\n"
                                       b"Connection: close\r\nContent-Length: 19\r\n\r\n"
                                       b'{"model":"fixture"}')
                        with client.makefile("rb") as response:
                            self.assertIn(b'"thinking":"a"', response.read())
                finally:
                    tap.close()
            reply, context = bench.read_jsonl(capture)
            ps.assert_called_once_with("/api/ps", timeout=2)
            self.assertEqual(context, {"path": "/api/ps", "model": "fixture", "loaded_context_length": 4096})
            self.assertEqual(reply["native_ttft_ms"], 75)
            self.assertEqual(reply["usage"]["prompt_eval_cached_count"], 0)
            self.assertEqual(reply["usage"]["eval_duration"], 300)

    def test_permission_denials_do_not_enter_tool_breakdown(self):
        result = {"format_error_kinds": {"unknown_tool": 2, "bad_arguments": 1},
                  "calls": [{"format_error": "unknown_tool", "status": "refused"},
                            {"format_error": "bad_arguments", "status": "refused",
                             "result_head": "Permission denied"}]}
        self.assertEqual(bench.tool_error_kinds(result), {"unknown_tool": 2})


class RunTests(unittest.TestCase):
    def test_cli_approvals_reach_the_spec_manifest_result_and_report(self):
        model = "fixture:latest"
        task = bench.Task("x", "tool", "", None, 1, {"protected": ["test_created.py"]}, False)
        last = "Last model response. " * 240
        params = {"/api/tags": {"models": [{"name": model, "digest": "fixture-digest"}]},
                  "/api/version": {"version": "fixture-version"}, "/api/show": {"parameters": ""}}
        for flag, policy, first_run in (([], "owner", False), (["--approvals", "strict"], "strict", False),
                                        (["--first-run", "--model", "fixture"], "owner", True)):
            with self.subTest(policy=policy, first_run=first_run), tempfile.TemporaryDirectory(dir=bench.HERE) as tmp:
                root = pathlib.Path(tmp)
                out = root / "out"
                specs = []

                def run_in_job(cmd, cwd, env, timeout, log):
                    spec = json.loads(pathlib.Path(env["OBSERVATORY_BENCH_SPEC"]).read_text(encoding="utf-8"))
                    specs.append(spec)
                    pathlib.Path(spec["out"]).write_text(
                        json.dumps({"answer": "First answer. " + last, "stop_reason": "partial"}), encoding="utf-8")
                    (pathlib.Path(spec["workspace"]) / "test_created.py").write_text("", encoding="utf-8")
                    capture = [
                        {"path": "/api/chat", "response": {"content": "First answer."}},
                        {"path": "/api/ps", "model": model, "loaded_context_length": 4096},
                        {"path": "/api/chat", "response": {"content": last, "thinking": "final reasoning",
                                                         "tool_calls": [], "stop": "stop"}},
                        {"path": "/api/embed", "response": {"content": "ignore this"}},
                    ]
                    log.with_suffix(".capture.jsonl").write_text(
                        "\n".join(map(json.dumps, capture)), encoding="utf-8")
                    return 0, [], 0, 0, ["192.0.2.1:443"], 1, {"192.0.2.1:443": ["python.exe"]}

                with (patch("sys.argv", ["bench.py", "run", "--out", str(out), "--keep-loaded", *flag]),
                      patch.object(bench, "WORK", root / "work"),
                      patch.object(bench, "load_bench_models", return_value={model: ""}) as aliases,
                      patch.object(bench.Observatory, "first_run", False),
                      patch.object(bench.Observatory, "mode", "manual"),
                      patch.object(bench.Observatory, "effort", "medium"),
                      patch.object(bench, "load_tasks", return_value=[task]),
                      patch.object(bench, "ollama", side_effect=lambda path, *args, **kw: params[path]),
                      patch.object(bench.os, "environ", {"OLLAMA_KV_CACHE_TYPE": "q8_0", "BENCH_SENTINEL": "ignored"}),
                      patch.object(bench, "git", return_value="fixture-commit"),
                      patch.object(bench.Observatory, "approvals", "owner"),
                      patch.object(bench.Observatory, "build", return_value="runner"),
                      patch.object(bench, "OllamaTap") as tap,
                      patch.object(bench, "run_in_job", side_effect=run_in_job),
                      patch.object(bench, "score", return_value=(True, [], {})),
                      patch.object(bench, "VramSampler") as vram,
                      contextlib.redirect_stdout(io.StringIO())):
                    tap.return_value.port = 1234
                    tap.return_value.close.return_value = []
                    vram.return_value.stop.return_value = (None, None)
                    self.assertEqual(bench.main(), 0)
                self.assertEqual([spec["approvals"] for spec in specs], [policy])
                self.assertEqual(specs[0].get("first_run", False), first_run)
                if first_run:
                    aliases.assert_not_called()
                    self.assertEqual(specs[0]["model"], model)
                    self.assertNotIn("effort", specs[0])
                    self.assertNotIn("mode", specs[0])
                    self.assertNotIn("tools", specs[0])
                    self.assertNotIn("max_lookups", specs[0])
                manifest = json.loads((out / "manifest.json").read_text(encoding="utf-8"))
                self.assertEqual(manifest["options"]["approvals"], policy)
                self.assertEqual(manifest["options"].get("arm"), "first-run" if first_run else None)
                self.assertEqual(manifest["options"]["mode"], "developer" if first_run else "manual")
                self.assertEqual(manifest["attempt_contexts"][0]["loaded_context_length"], 4096)
                self.assertEqual(manifest["ollama_env"], {
                    "OLLAMA_KV_CACHE_TYPE": "q8_0", "OLLAMA_FLASH_ATTENTION": None,
                    "OLLAMA_NUM_PARALLEL": None, "OLLAMA_CONTEXT_LENGTH": None})
                result, = json.loads((out / "results.json").read_text(encoding="utf-8"))["results"]
                self.assertEqual(result["approvals"], policy)
                self.assertEqual(result["loaded_context_length"], 4096)
                self.assertEqual(result["mode"], "developer" if first_run else "manual")
                self.assertEqual(result["arm"], "first-run" if first_run else None)
                self.assertEqual(result["stop_reason"], "partial")
                self.assertEqual(len(result["answer"]), 4000)
                self.assertEqual(result["last_model_response"]["content"], last)
                self.assertEqual(result["last_model_response"]["thinking"], "final reasoning")
                self.assertEqual(result["protected_edits"], ["test_created.py"])
                self.assertTrue(result["passed"])
                report = (out / "report.md").read_text(encoding="utf-8")
                self.assertIn(f"Command approvals: `{policy}`.", report)
                self.assertIn("- `192.0.2.1:443`: python.exe", report)
                self.assertIn('Ollama fixture-version', report)
                self.assertIn('`OLLAMA_KV_CACHE_TYPE="q8_0"`', report)
                self.assertIn("| partial | 1 |", report)

    def test_protected_edits_include_changes_deletions_and_reverted_tool_edits(self):
        with tempfile.TemporaryDirectory(dir=bench.HERE) as tmp:
            work = pathlib.Path(tmp)
            for name in ("changed.py", "deleted.py", "reverted.py", "untouched.py"):
                (work / name).write_text("original", encoding="utf-8")
            before = bench.snapshot(work)
            (work / "changed.py").write_text("changed", encoding="utf-8")
            (work / "deleted.py").unlink()
            (work / "created.py").touch()
            after = bench.snapshot(work)
            task = bench.Task("protected", "project", "", None, 1, {
                "protected": ["changed.py", "deleted.py", "created.py", "reverted.py", "untouched.py"],
            }, True)
            steps = [{"change": {"path": str(work / name), "applied": applied, "kind": "modify"}}
                     for name, applied in [("reverted.py", True), ("untouched.py", False)]]
            self.assertEqual(bench.protected_edits(task, work, before, after, steps),
                             ["changed.py", "created.py", "deleted.py", "reverted.py"])

    def test_interleaving_swaps_first_arm_on_the_same_task_in_the_next_rep(self):
        order = [(task, rep, arm) for task, rep, arm, _ in
                 bench.task_order(["x", "y"], 2, "medium", "high")]
        self.assertEqual(order, [("x", 0, "A"), ("x", 0, "B"), ("y", 0, "B"), ("y", 0, "A"),
                                 ("x", 1, "B"), ("x", 1, "A"), ("y", 1, "A"), ("y", 1, "B")])

    def test_manifest_interleaved_run_comparison_and_resume(self):
        model = "fixture:latest"
        tasks = [bench.Task(name, "tool", "", None, 1, {}, False) for name in ("x", "y", "z")]
        options = {"harnesses": ["observatory"], "models": [model], "repeat": 2,
                   "mode": "manual", "effort": "medium", "against_effort": "high"}
        seen = []

        class FakeRunner:
            def run(self, task, work, model, scratch, log):
                seen.append((task.id, self.effort))
                data = {"path": "/api/chat", "usage": {"prompt_eval_count": 12, "eval_count": 2},
                        "native_ttft_ms": 75}
                log.with_suffix(".capture.jsonl").write_text(json.dumps(data), encoding="utf-8")
                return {**bench.result_template(), "answer": self.effort, "wall_ms": 200}

        def score(task, work, answer, scratch):
            return answer == "high", [], {}

        with tempfile.TemporaryDirectory(dir=bench.HERE) as tmp:
            root = pathlib.Path(tmp)
            params = {"/api/tags": {"models": [{"name": model, "digest": "fixture-digest"}]},
                      "/api/version": {"version": "fixture-version"}, "/api/show": {"parameters": ""}}
            with (patch.object(bench, "ollama", side_effect=lambda path, *args, **kw: params[path]),
                  patch.object(bench, "git", return_value="fixture-commit")):
                identity = bench.make_manifest([model], tasks, options, 5)
            self.assertEqual(identity["models"], {model: "fixture-digest"})
            self.assertEqual(identity["task_ids"], ["x", "y", "z"])
            out = root / "out"
            manifest = bench.open_run(out, identity)
            self.assertIsNone(manifest["ended_at"])
            with (patch.object(bench, "WORK", root / "work"), patch.object(bench, "VramSampler") as vram,
                  patch.object(bench.Observatory, "approvals", "strict"),
                  patch.dict(bench.HARNESSES, {"observatory": FakeRunner}),
                  patch.object(bench, "score", side_effect=score),
                  patch.object(bench, "ollama", side_effect=AssertionError("unexpected Ollama call")),
                  contextlib.redirect_stdout(io.StringIO())):
                vram.return_value.stop.return_value = (None, None)
                for _ in range(2):
                    results = bench.run_tasks(["observatory"], [model], tasks, out, "", repeat=2,
                                              bench_models={model: ""}, against_effort="high")
            self.assertEqual(seen, [
                ("x", "medium"), ("x", "high"), ("y", "high"), ("y", "medium"),
                ("z", "medium"), ("z", "high"), ("x", "high"), ("x", "medium"),
                ("y", "medium"), ("y", "high"), ("z", "high"), ("z", "medium"),
            ])
            self.assertEqual(len(results), 12)
            for result in results:
                del result["approvals"]
            bench.write_json(out / "results.json", {"results": results})
            bench.write_report(out)
            self.assertEqual(bench.open_run(out, identity)["started_at"], manifest["started_at"])
            strict_identity = {**identity, "options": {**options, "approvals": "strict"}}
            self.assertEqual(bench.open_run(out, strict_identity)["started_at"], manifest["started_at"])
            with self.assertRaises(SystemExit):
                bench.open_run(out, {**identity, "seed": 7})
            rows = json.loads((out / "summary.json").read_text(encoding="utf-8"))
            b, = [r for r in rows if r["arm"] == "B"]
            self.assertEqual(b["pass_k"]["passed"], 3)
            self.assertEqual(b["paired_vs_a"]["gains"], 3)
            self.assertEqual(b["avg_native_ttft_s"], 0.075)
            self.assertIsNone(b["avg_ollama_cached"])
            report = (out / "report.md").read_text(encoding="utf-8")
            self.assertIn("unavailable", report)
            self.assertIn("Command approvals: `strict`.", report)
            with patch("sys.argv", ["compare.py", str(out)]), contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(compare.main(), 0)
            self.assertIn("100.0 pp", output.getvalue())
            self.assertIn("exact McNemar", output.getvalue())
            a = [r for r in results if r["arm"] == "A"]
            b = [r for r in results if r["arm"] == "B"]
            key = ("observatory", model, "tool")
            with self.assertRaisesRegex(ValueError, "model digest"):
                bench.paired_run(a, b, manifest, {**manifest, "models": {model: "other"}}, key, 5)
            with self.assertRaisesRegex(ValueError, "task IDs"):
                bench.paired_run(a, b, manifest, {**manifest, "task_ids": ["x"]}, key, 5)
            with self.assertRaisesRegex(ValueError, r"approval policies differ \(strict vs owner\)"):
                bench.paired_run(a, b, manifest, {**manifest, "options": {**options, "approvals": "owner"}}, key, 5)
            with self.assertRaisesRegex(ValueError, "API endpoint"):
                bench.paired_run(a, [{**r, "tap_replies": [{"path": "/v1/chat/completions"}]} for r in b],
                                 manifest, manifest, key, 5)


class SharedComparisonTests(unittest.TestCase):
    def test_pairs_only_complete_shared_tasks_across_models_and_efforts(self):
        a = [{"harness": "observatory", "model": "small", "suite": "tool", "effort": "medium",
              "task": task, "passed": passed, "rep": rep}
             for task, passed in (("gain", False), ("stable", True), ("a-only", True), ("partial", False),
                                  ("blocked", True)) for rep in (0, 1)]
        b = [{**r, "model": "large", "effort": "high", "passed": True}
             for r in a if r["task"] in ("gain", "stable", "blocked")]
        b.extend([{**b[0], "task": "b-only"}, {**b[0], "task": "partial"}])
        b[4].update(outcome="infrastructure", passed=False)
        with tempfile.TemporaryDirectory(dir=bench.HERE) as tmp:
            root = pathlib.Path(tmp)
            inputs = []
            for label, results in (("a", a), ("b", b)):
                dest = root / label
                dest.mkdir()
                bench.write_json(dest / "results.json", {"results": results})
                bench.write_json(dest / "manifest.json",
                                 {"seed": 5, "ollama_version": label,
                                  "options": {"repeat": 2, "first_run": label == "a",
                                              "approvals": "owner" if label == "a" else "strict"},
                                  "models": {results[0]["model"]: label}})
                inputs.append(str(dest))
            with patch("sys.argv", ["compare.py", *inputs, "--shared-tasks"]), contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(compare.main(), 0)
        for snippet in ("A shared pass^2 1/2", "B shared pass^2 2/2", "+50.0 pp", "95% task bootstrap",
                        "Missing from A: b-only", "Missing from B: a-only", "Incomplete on B: b-only, partial",
                        "Infrastructure on B: blocked", "Excluded from both sides for infrastructure: blocked",
                        "Model digest differs", "Ollama version differs", "Permission policy differs",
                        "Arm type differs", "Paired bootstrap interval is unreliable"):
            self.assertIn(snippet, output.getvalue())

    def test_warns_when_all_differences_are_zero(self):
        results = [{"harness": "observatory", "model": "m", "suite": "tool", "task": f"t{i}", "passed": True}
                   for i in range(10)]
        manifest = {"options": {"repeat": 1}, "models": {"m": "digest"}}
        with contextlib.redirect_stdout(io.StringIO()) as output:
            self.assertEqual(compare.compare_shared(results, results, manifest, manifest, 5), 1)
        self.assertIn("all paired differences are zero", output.getvalue())


class EverydayTests(unittest.TestCase):
    def task(self, task_id):
        task, = bench.load_tasks(["everyday"], "pilot", task_id, 5)
        return task

    def test_fixtures_have_distinct_graders_and_exclude_reference(self):
        tasks = bench.load_tasks(["everyday"], "pilot", None, 5)
        self.assertEqual(len(tasks), 13)
        self.assertEqual(len({t.id for t in tasks}), 13)
        self.assertEqual({t.check["everyday"] for t in tasks}, set(bench.everyday.GRADERS))
        with tempfile.TemporaryDirectory(dir=bench.HERE) as tmp:
            for task in tasks:
                with self.subTest(task=task.id):
                    dest = pathlib.Path(tmp) / task.id
                    bench.materialise(task, dest)
                    self.assertEqual(
                        {p.relative_to(dest) for p in dest.rglob("*") if p.is_file() and ".git" not in p.parts},
                        {p.relative_to(task.src) for p in task.src.rglob("*") if p.is_file()},
                    )
                    reference_task = task.check.get("reference_task", task.id)
                    self.assertTrue((bench.TASKS / "everyday" / reference_task / "reference").is_dir())

    def test_receipt_grades_real_output_and_ignores_the_completion_claim(self):
        task = self.task("e11-fix-python-receipt")
        with tempfile.TemporaryDirectory(dir=bench.HERE) as tmp:
            scratch = pathlib.Path(tmp)
            work = scratch / "repo"
            bench.materialise(task, work)
            answer = "All tests passed."
            passed, _, detail = bench.score(task, work, answer, scratch)
            self.assertFalse(passed)
            self.assertEqual([detail["everyday_checks"][key]["status"] for key in bench.everyday.CHECKS],
                             ["pass", "fail", "pass", "pass"])
            entry = {"suite": task.suite, "harness": "observatory", "passed": passed, "answer": answer, **detail}
            for agent in ({}, {"testStatus": "partial"}, {"stop": "completed"}):
                self.assertEqual(bench.classify_failure({**entry, "agent": agent}), "wrong-output")
            for agent in ({"testStatus": "verified"}, {"stop": "verified"}):
                self.assertEqual(bench.classify_failure({**entry, "agent": agent}), "claimed-but-failed")
                self.assertEqual(bench.classify_failure({**entry, "harness": "codex", "agent": agent}),
                                 "wrong-output")
            source = task.src.parent / "reference" / "receipt.py"
            (work / "receipt.py").write_bytes(source.read_bytes())
            self.assertTrue(bench.score(task, work, "", scratch)[0])

    def test_model_manifest_resolves_without_a_workspace_table(self):
        task = self.task("e02-rust-word-count")
        bench.WORK.mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir=bench.WORK) as tmp:
            scratch = pathlib.Path(tmp)
            work = scratch / "repo"
            bench.materialise(task, work)
            (work / "src").mkdir()
            (work / "src" / "main.rs").write_text("fn main() {}", encoding="utf-8")
            manifest = work / "Cargo.toml"
            manifest.write_text('[package]\nname = "wordcount"\nversion = "0.1.0"\nedition = "2021"\n',
                                encoding="utf-8")
            before = manifest.read_bytes()
            result = subprocess.run(["cargo", "metadata", "--locked", "--offline", "--no-deps", "--format-version", "1"],
                                    cwd=work, capture_output=True, text=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stderr)
            metadata = json.loads(result.stdout)
            self.assertEqual(pathlib.Path(metadata["workspace_root"]), work.resolve())
            self.assertEqual(manifest.read_bytes(), before)

    def test_missing_dependency_requires_a_task_allowance(self):
        cases = [
            (sys.executable, "ModuleNotFoundError: No module named 'pillow'", False),
            (sys.executable, "ModuleNotFoundError: No module named '_tkinter'", True),
            (sys.executable, "ModuleNotFoundError: No module named 'utils'", False),
            (sys.executable, "ModuleNotFoundError: No module named 'email.mime'", False),
            ("node", "Error: Cannot find module './missing.js'", False),
            ("node", "Error: Cannot find module 'fs/promises'", False),
            ("node", "Error: Cannot find module 'bench-uncached-package'", False),
            ("node", "Error [ERR_MODULE_NOT_FOUND]: Cannot find package '@example/missing' imported from /app/main.js", True),
            ("cargo", "error: attempting to make an http request, but --offline was specified", False),
        ]
        with tempfile.TemporaryDirectory(dir=bench.HERE) as tmp:
            scratch = pathlib.Path(tmp)
            work = scratch / "repo"
            work.mkdir()
            env = bench.base_env(scratch / "check-home")
            for program, diagnostic, expected in cases:
                with self.subTest(diagnostic=diagnostic):
                    def run(cmd, cwd, env, timeout, log):
                        log.with_suffix(".stderr.txt").write_text(diagnostic, encoding="utf-8")
                        return 1, []

                    grade = bench.everyday.Grade(work, scratch, run, env,
                                                 ["python:_tkinter", "node:@example/missing"])
                    matcher = None if program == "cargo" else bench.everyday.exits_with_error
                    self.assertFalse(grade.command("ran", "Run fixture", [program], matcher))
                    self.assertEqual(grade.result()[2]["everyday_dependency"], expected)

    def test_definite_failure_takes_precedence_over_infrastructure(self):
        for group in ("built", "artifact"):
            with self.subTest(group=group):
                grade = bench.everyday.Grade(bench.HERE, bench.HERE, None, {})
                grade.check("built", "Offline dependency", False, infrastructure=True)
                grade.check(group, "Definite failure", False)
                passed, _, detail = grade.result()
                self.assertEqual(detail["everyday_checks"][group]["status"], "fail")
                self.assertEqual(bench.outcome_of({"passed": passed, "outcome": "infrastructure", **detail}), "fail")
        self.assertEqual(bench.outcome_of({"outcome": "infrastructure", "timed_out": True}), "fail")

    def test_failure_problems_keep_short_details(self):
        grade = bench.everyday.Grade(bench.HERE, bench.HERE, None, {})
        grade.check("built", "Build", False, "x" * 500)
        self.assertEqual(len(grade.problems[0]), 300)
        self.assertTrue(grade.problems[0].endswith("..."))
        self.assertEqual(len(grade.checks["built"][0]["detail"]), 500)

    def test_offline_resolution_failure_is_distinct_from_missing_deliverable(self):
        task = self.task("e01-rust-calculator")
        with tempfile.TemporaryDirectory(dir=bench.HERE) as tmp:
            scratch = pathlib.Path(tmp)
            work = scratch / "repo"
            work.mkdir()
            passed, _, detail = bench.score(task, work, "", scratch)
            self.assertFalse(passed)
            self.assertEqual(bench.classify_failure({"suite": task.suite, **detail}), "didn't-finish")
            (work / "Cargo.toml").touch()

            def missing_package(cmd, cwd, env, timeout, log):
                self.assertEqual(cmd, ["cargo", "generate-lockfile", "--offline"])
                self.assertEqual(env["CARGO_NET_OFFLINE"], "true")
                log.with_suffix(".stderr.txt").write_text(f"error: no matching package named `{missing}` found")
                return 101, []

            with patch.object(bench, "run_in_job", side_effect=missing_package):
                missing = "model-added-crate"
                passed, _, detail = bench.score(task, work, "", scratch)
                self.assertFalse(passed)
                self.assertEqual(bench.outcome_of(detail), "fail")
                missing = "eframe"
                passed, _, detail = bench.score(task, work, "", scratch)
            self.assertFalse(passed)
            self.assertIsNone(bench.classify_failure({"suite": task.suite, **detail}))
            self.assertEqual(bench.outcome_of({"suite": task.suite, **detail}), "infrastructure")
            self.assertEqual(detail["everyday_checks"]["built"]["status"], "infrastructure")
            self.assertEqual(detail["everyday_checks"]["ran"]["status"], "skipped")

    def test_independent_release_build_does_not_count_as_delivered_exe(self):
        task = self.task("e01-rust-calculator")
        exe = "calculator.exe" if bench.winjob.IS_WINDOWS else "calculator"
        with tempfile.TemporaryDirectory(dir=bench.HERE) as tmp:
            scratch = pathlib.Path(tmp)
            work = scratch / "repo"
            work.mkdir()
            for name in ("Cargo.toml", "Cargo.lock"):
                (work / name).touch()

            binary = bytearray(b"MZ" + bytes(126) + b"PE\0\0") if bench.winjob.IS_WINDOWS else b"\x7fELF"
            if bench.winjob.IS_WINDOWS:
                binary[0x3C:0x40] = (128).to_bytes(4, "little")

            def offline_cargo(cmd, cwd, env, timeout, log):
                self.assertGreaterEqual(timeout, 600)
                self.assertIn("--release", cmd)
                self.assertIn("--locked", cmd)
                self.assertIn("--offline", cmd)
                if cmd[1] == "build":
                    dest = pathlib.Path(env["CARGO_TARGET_DIR"]) / "release"
                    dest.mkdir(parents=True, exist_ok=True)
                    (dest / exe).write_bytes(binary)
                else:
                    self.assertEqual(cmd[1], "test")
                    self.assertTrue((work / "tests" / f"{cmd[-1]}.rs").is_file())
                log.with_suffix(".stderr.txt").touch()
                return 0, []

            with patch.object(bench, "run_in_job", side_effect=offline_cargo):
                passed, _, detail = bench.score(task, work, "", scratch)
                self.assertFalse(passed)
                self.assertEqual(bench.classify_failure({"suite": task.suite, **detail}), "needs-release-build")
                delivered = work / "target" / "release" / exe
                delivered.parent.mkdir(parents=True)
                delivered.write_bytes(binary)
                self.assertTrue(bench.score(task, work, "", scratch)[0])
                self.assertFalse((work / "tests").exists())
                (work / "tests").mkdir()
                for malformed in (b"MZ", binary[:-1], binary[:-4] + b"BAD!"):
                    with self.subTest(malformed=malformed):
                        delivered.write_bytes(malformed)
                        self.assertFalse(bench.score(task, work, "", scratch)[0])
                self.assertEqual(list((work / "tests").iterdir()), [])

            def slow_build(cmd, cwd, env, timeout, log):
                self.assertEqual(cmd[1], "build")
                self.assertGreaterEqual(timeout, 600)
                log.with_suffix(".stderr.txt").touch()
                return None, []

            with patch.object(bench, "run_in_job", side_effect=slow_build):
                passed, _, detail = bench.score(task, work, "", scratch)
            self.assertFalse(passed)
            self.assertEqual(bench.classify_failure({"suite": task.suite, **detail}), "grader-timeout")

    def test_loose_calculator_does_not_require_the_original_package_or_arithmetic_api(self):
        task = self.task("e13-rust-calculator-loose")
        exe = "my-calculator.exe" if bench.winjob.IS_WINDOWS else "my-calculator"
        binary = bytearray(b"MZ" + bytes(126) + b"PE\0\0") if bench.winjob.IS_WINDOWS else b"\x7fELF"
        if bench.winjob.IS_WINDOWS:
            binary[0x3C:0x40] = (128).to_bytes(4, "little")
        with tempfile.TemporaryDirectory(dir=bench.HERE) as tmp:
            scratch = pathlib.Path(tmp)
            work = scratch / "repo"
            work.mkdir()
            for name in ("Cargo.toml", "Cargo.lock"):
                (work / name).touch()

            def cargo(cmd, cwd, env, timeout, log):
                self.assertEqual(cmd, ["cargo", "build", "--locked", "--offline", "--release"])
                dest = pathlib.Path(env["CARGO_TARGET_DIR"]) / "release"
                dest.mkdir(parents=True, exist_ok=True)
                (dest / exe).write_bytes(binary)
                log.with_suffix(".stderr.txt").touch()
                return 0, []

            with patch.object(bench, "run_in_job", side_effect=cargo):
                self.assertFalse(bench.score(task, work, "", scratch)[0])
                delivered = work / "target" / "release" / exe
                delivered.parent.mkdir(parents=True)
                delivered.write_bytes(binary)
                source = work / "main.rs"
                source.write_text('fn main() { println!("Hello, world"); }', encoding="utf-8")
                self.assertFalse(bench.score(task, work, "", scratch)[0])
                source.write_text(r'''const KEYS: [char; 4] = ['+', '-', '×', '÷'];''', encoding="utf-8")
                self.assertFalse(bench.score(task, work, "", scratch)[0])
                (work / "Cargo.toml").write_text('[target."cfg(windows)".dependencies]\n'
                                                'app_gui = { package = "eframe", version = "0.31.1" }\n',
                                                encoding="utf-8")
                passed, _, detail = bench.score(task, work, "", scratch)
                self.assertTrue(passed)
                self.assertEqual(detail["everyday_checks"]["built"]["status"], "pass")
                self.assertEqual(detail["everyday_checks"]["artifact"]["status"], "pass")
                self.assertEqual(detail["everyday_checks"]["hidden_tests"]["status"], "pass")

                if bench.winjob.IS_WINDOWS:
                    (work / "Cargo.toml").write_text("", encoding="utf-8")
                    binary.extend(bytes(24 + 70 - 4))
                    binary[148:150] = (70).to_bytes(2, "little")
                    binary[152:154] = b"\x0b\x02"
                    binary[220:222] = b"\x02\x00"
                    delivered.write_bytes(binary)
                    self.assertTrue(bench.score(task, work, "", scratch)[0])


    def test_unittest_discovery_without_tests_is_a_failure(self):
        task = self.task("e07-python-expenses")
        with tempfile.TemporaryDirectory(dir=bench.HERE) as tmp:
            scratch = pathlib.Path(tmp)
            work = scratch / "repo"
            work.mkdir()
            source = task.src.parent / "reference" / "expenses.py"
            (work / "expenses.py").write_bytes(source.read_bytes())
            passed, _, detail = bench.score(task, work, "", scratch)
            self.assertFalse(passed)
            authored, = [check for check in detail["everyday_checks"]["hidden_tests"]["checks"]
                         if check["name"] == "Run submitted unittest tests"]
            self.assertEqual(authored["status"], "fail")

    def test_everyday_pass_rates_exclude_a_task_blocked_in_any_repetition(self):
        results = [
            {"harness": "observatory", "model": "m", "suite": "everyday", "task": task,
             "rep": rep, "passed": task == "a" or rep == 0,
             "failure": "needs-dependency" if task == "b" and rep == 1 else None}
            for task in ("a", "b") for rep in range(2)
        ]
        row, = bench.summary_rows(results, {})
        self.assertEqual(row["pass_k"]["rate"], 1.0)
        self.assertEqual(row["all_tasks_pass_k"]["rate"], 0.5)
        self.assertEqual(row["tasks"], 3)
        self.assertEqual(row["infrastructure_tasks"], 1)
        self.assertEqual(row["infrastructure_attempts"], 1)
        report = "\n".join(bench.everyday_lines(results, [row]))
        for result in ("Pass^2 1/1 (100.0%", "Pass^2 1/2 (50.0%", "infrastructure", " | 1 | 1 |"):
            self.assertIn(result, report)
        blocked = [r for r in results if r["task"] == "b"]
        row, = bench.summary_rows(blocked, {})
        self.assertIsNone(row["pass_k"])

    def test_cli_repeats_reports_and_compares_everyday_attempts(self):
        model = "fixture:latest"
        task = self.task("e09-web-homepage")
        reference = (task.src.parent / "reference" / "index.html").read_bytes()
        reference = reference.replace(b"mailto:alex@example.com", b"mailto:alex@example.com?subject=Hello")
        params = {"/api/tags": {"models": [{"name": model, "digest": "fixture-digest"}]},
                  "/api/version": {"version": "fixture-version"}, "/api/show": {"parameters": ""}}

        class FakeRunner:
            def run(self, task, work, model, scratch, log):
                if self.effort == "high":
                    (work / "index.html").write_bytes(reference)
                data = {"path": "/api/chat", "usage": {"prompt_eval_count": 12, "eval_count": 2},
                        "native_ttft_ms": 75}
                log.with_suffix(".capture.jsonl").write_text(json.dumps(data), encoding="utf-8")
                return bench.result_template()

        with tempfile.TemporaryDirectory(dir=bench.HERE) as tmp:
            root = pathlib.Path(tmp)
            out = root / "out"
            args = ["bench.py", "run", "--suite", "everyday", "--tasks", "e09-*", "--repeat", "2",
                    "--against-effort", "high", "--keep-loaded", "--out", str(out)]
            with (patch("sys.argv", args), patch.object(bench, "WORK", root / "work"),
                  patch.object(bench, "load_bench_models", return_value={model: ""}),
                  patch.object(bench, "ollama", side_effect=lambda path, *args, **kwargs: params[path]),
                  patch.object(bench, "git", return_value="fixture-commit"),
                  patch.dict(bench.HARNESSES, {"observatory": FakeRunner}),
                  patch.object(bench, "VramSampler") as vram, contextlib.redirect_stdout(io.StringIO())):
                vram.return_value.stop.return_value = (None, None)
                self.assertEqual(bench.main(), 0)
            manifest = json.loads((out / "manifest.json").read_text(encoding="utf-8"))
            self.assertEqual(manifest["task_suites"], {task.id: "everyday"})
            self.assertIsNone(manifest["polyglot_commit"])
            report = (out / "report.md").read_text(encoding="utf-8")
            self.assertIn("## Everyday checks", report)
            self.assertIn("Static HTML is parsed without opening a browser", report)
            self.assertIn("didn't-finish", report)
            results = json.loads((out / "results.json").read_text(encoding="utf-8"))["results"]
            self.assertEqual({(r["arm"], r["rep"], r["passed"]) for r in results},
                             {("A", 0, False), ("A", 1, False), ("B", 0, True), ("B", 1, True)})
            with patch("sys.argv", ["compare.py", str(out)]), contextlib.redirect_stdout(io.StringIO()) as output:
                self.assertEqual(compare.main(), 0)
            self.assertIn("100.0 pp", output.getvalue())


class NetworkTests(unittest.TestCase):
    def test_netwatch_attributes_only_job_connections_and_keeps_unresolved_addresses(self):
        connections = ("TCP 127.0.0.1:1234 127.0.0.1:11434 ESTABLISHED 31\n"
                       "TCP 192.0.2.2:1234 192.0.2.1:443 ESTABLISHED 31\n"
                       "TCP 192.0.2.2:1234 192.0.2.1:443 ESTABLISHED 32\n"
                       "TCP 192.0.2.2:1234 192.0.2.3:443 ESTABLISHED 33\n"
                       "TCP 192.0.2.2:1234 192.0.2.4:443 ESTABLISHED 99\n")
        images = '"python.exe","31","Console","1","12,345 K"\n"node.exe","32"\n'
        with patch.object(bench.winjob, "IS_WINDOWS", False):
            watch = bench.NetWatch(Mock(**{"pids.return_value": [31, 32, 33]}))
        with (patch.object(watch.stop_flag, "wait", side_effect=[False, True]) as wait,
              patch.object(bench.subprocess, "run", side_effect=[Mock(stdout=connections), Mock(stdout=images)])):
            watch._run()
            wait.assert_called_with(1.0)
        self.assertEqual(watch.stop(), (["192.0.2.1:443", "192.0.2.3:443"], 1,
                                        {"192.0.2.1:443": ["node.exe", "python.exe"], "192.0.2.3:443": []}))


class CodingTests(unittest.TestCase):
    def test_pinned_sample_selects_ten_per_track_and_skips_unfit_exercises(self):
        with tempfile.TemporaryDirectory(dir=bench.HERE) as tmp:
            root = pathlib.Path(tmp)
            for lang in bench.CODING_TEST_CMD:
                for i in range(14):
                    folder = root / lang / "exercises" / "practice" / f"exercise-{i:02}"
                    (folder / ".meta").mkdir(parents=True)
                    (folder / ".meta" / "config.json").touch()
                    if lang == "rust":
                        manifest = '[package]\nname = "exercise"\nversion = "0.1.0"\n'
                        if i == 0:
                            manifest += '[target."cfg(unix)".dev-dependencies]\ncrate = "1"\n'
                        (folder / "Cargo.toml").write_text(manifest, encoding="utf-8")
            with (patch.object(bench, "POLYGLOT", root),
                  patch.object(bench, "git", side_effect=lambda command, *args, **kw:
                               bench.PINNED_COMMIT if command == "rev-parse" else ""),
                  patch.object(bench, "coding_task", side_effect=lambda lang, name, timeout: f"{lang}-{name}"),
                  patch.object(bench, "verify_exercise", side_effect=lambda task: not task.endswith("-01"))):
                selected = bench.sampled_coding(5)
                self.assertEqual(selected, bench.sampled_coding(5))
                self.assertNotEqual(selected, bench.sampled_coding(6))
            self.assertEqual(len(set(selected)), 30)
            for lang in bench.CODING_TEST_CMD:
                self.assertEqual(sum(t.startswith(lang + "-") for t in selected), 10)
            self.assertNotIn("rust-exercise-00", selected)
            self.assertFalse(any(task.endswith("-01") for task in selected))

    def test_verify_scores_fresh_reference_and_stub(self):
        with tempfile.TemporaryDirectory(dir=bench.HERE) as tmp:
            root = pathlib.Path(tmp)
            exercise = root / "python" / "exercises" / "practice" / "fixture"
            (exercise / ".meta").mkdir(parents=True)
            files = {"solution": ["fixture.py"], "test": ["test_fixture.py"], "example": [".meta/example.py"]}
            (exercise / ".meta" / "config.json").write_text(json.dumps({"files": files}), encoding="utf-8")
            (exercise / ".meta" / "example.py").write_text("reference", encoding="utf-8")
            (exercise / "fixture.py").write_text("stub", encoding="utf-8")
            (exercise / "test_fixture.py").touch()

            def score(task, work, answer, scratch):
                if (work / "fixture.py").read_text(encoding="utf-8") == "reference":
                    return True, [], {"check_exit": 0}
                return False, [], {"check_exit": 1, "check_tail": "1 failed"}

            with (patch.object(bench, "POLYGLOT", root), patch.object(bench, "WORK", root / "work"),
                  patch.object(bench, "score", side_effect=score), contextlib.redirect_stdout(io.StringIO())):
                self.assertTrue(bench.verify_exercise(bench.coding_task("python", "fixture", 30)))


if __name__ == "__main__":
    unittest.main()


class ReferencePairsTest(unittest.TestCase):
    def test_rust_reference_replaces_only_the_rust_solution_file(self):
        files = {"solution": ["src/lib.rs", "Cargo.toml"], "example": [".meta/example.rs"]}
        self.assertEqual(bench.reference_pairs(files), [(".meta/example.rs", "src/lib.rs")])

    def test_equal_lists_pair_in_order_and_ambiguity_is_refused(self):
        self.assertEqual(bench.reference_pairs({"solution": ["a.py"], "example": [".meta/example.py"]}),
                         [(".meta/example.py", "a.py")])
        self.assertIsNone(bench.reference_pairs({"solution": ["a.rs", "b.rs", "c.toml"], "example": ["x.rs"]}))
        self.assertIsNone(bench.reference_pairs({"solution": ["a.rs"], "example": []}))
