"""Compare two Observatory Bench runs or the arms of an interleaved run.

    python -I bench/compare.py <results>/<run A> <results>/<run B>
    python -I bench/compare.py <results>/<interleaved run>

Uses each task's all-repetitions result for the paired comparison.
"""

import argparse
import json
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from bench import (  # noqa: E402
    fmt, infrastructure_outcome, paired_run, permission_denial, protocols, result_group,
    suite_task_ids, summary_rows,
)
from bench_stats import paired_difference, paired_text, rate, reliability, reliability_text  # noqa: E402


def load(path: pathlib.Path) -> tuple[list[dict], dict]:
    results_file = path / "results.json" if path.is_dir() else path
    manifest_file = results_file.with_name("manifest.json")
    if not manifest_file.is_file():
        raise ValueError(f"{path} has no manifest. A model digest and task IDs are required.")
    manifest = json.loads(manifest_file.read_text(encoding="utf-8"))
    return json.loads(results_file.read_text(encoding="utf-8"))["results"], manifest


OWN_TOOLS = ("list_folder", "read_file", "search_text", "find_files", "load_skill")


def tool_metrics(results: list[dict]) -> dict:
    """H1's counts per harness, model and suite: unknown-tool calls, read-only tasks answered
    with no tool call at all, task runs that hit the lookup budget, corrections sent, and the
    average prompt tokens per task run."""
    out: dict = {}
    for r in results:
        key = (r["harness"], r["model"], r["suite"])
        m = out.setdefault(key, {"runs": 0, "unknown_tool": 0, "after_end": 0, "no_look": 0, "budget_hits": 0,
                                 "corrections": 0, "tokens_in": 0})
        m["runs"] += 1
        # The bench's `unknown_tool` is any call to a tool not offered in that request: a name
        # Observatory doesn't have, or one of its own tools called after lookups ended.
        for c in r.get("calls") or []:
            if c.get("format_error") != "unknown_tool" or permission_denial(
                str(c.get("error") or c.get("result_head") or "")
            ):
                continue
            if c.get("name") in OWN_TOOLS:
                m["after_end"] += 1
            else:
                m["unknown_tool"] += 1
        if not r.get("writes") and not r.get("tool_calls"):
            m["no_look"] += 1
        # The same rule before and after H1: the lookups that ran (or were refused by the
        # permission engine) reached the reply's budget (10 before H1, the profile's after).
        # Refused unknown tools counted against it too, as the turn loop counts them.
        lookups = [c for c in r.get("calls") or []
                   if c.get("name") != "load_skill" and c.get("status") in ("done", "refused")]
        if r["harness"] == "observatory" and len(lookups) >= (r.get("tool_budget") or 10):
            m["budget_hits"] += 1
        m["corrections"] += r.get("corrections") or 0
        m["tokens_in"] += r.get("tokens_in") or 0
    for m in out.values():
        m["avg_tokens_in"] = m["tokens_in"] / m["runs"] if m["runs"] else 0
    return out


def groups(results: list[dict]) -> dict:
    grouped: dict = {}
    for result in results:
        if result["suite"] != "probe":
            grouped.setdefault(result_group(result)[:3], []).append(result)
    return grouped


def print_comparison(key: tuple, a: list[dict], b: list[dict], ma: dict, mb: dict, seed: int) -> None:
    diff = paired_run(a, b, ma, mb, key, seed)
    ra, = summary_rows(a)
    rb, = summary_rows(b)
    k = ra["repeats"]
    print(f"\n{' / '.join(key)} ({next(iter(protocols(a)))}, {ma['models'][key[1]]})")
    for label, row in (("A", ra), ("B", rb)):
        variants = " / ".join(filter(None, (row["mode"], row["effort"])))
        rates = ", ".join(f"r{r['rep']} {reliability_text(r)}" for r in row["pass_rates"])
        print(f"  {label} {variants} pass^{k} {reliability_text(row['pass_k'])}")
        print(f"    Pass rates {rates}")
        errors = ", ".join(f"{name}={count}" for name, count in row["tool_error_kinds"].items()) or "none"
        print(f"    Timeouts {row['timeouts']}, crashes {row['crashes']}, tool errors {errors}")
        print(f"    Mean wall {fmt(row['avg_wall_s'], ' s', 2)}, "
              f"first native token {fmt(row['avg_native_ttft_s'], ' s', 3)}, "
              f"native follow-up first token {fmt(row['avg_native_followup_ttft_s'], ' s', 3)}, "
              f"output {fmt(row['avg_ollama_out'])} tokens, "
              f"{fmt(row['tokens_per_pass'])} tokens/pass, "
              f"{fmt(row['seconds_per_pass'], nd=2)} s/pass")
    print("  Paired change B minus A " + paired_text(diff))
    flips = [f"{task} ({change})" for task, change in diff["flipped_tasks"].items()]
    print("  Flips " + (", ".join(flips) or "none"))
    print("  Tool use A -> B")
    xa, xb = tool_metrics(a)[key], tool_metrics(b)[key]
    for name, field in (("Unknown tools", "unknown_tool"), ("After lookups ended", "after_end"),
                        ("No lookup on read-only task", "no_look"), ("Budget hits", "budget_hits"),
                        ("Corrections", "corrections"), ("Mean prompt tokens", "avg_tokens_in")):
        print(f"    {name} {fmt(xa[field])} -> {fmt(xb[field])}")


def shared_outcomes(results: list[dict], k: int) -> dict[str, bool]:
    by_task: dict[str, list[dict]] = {}
    for result in results:
        by_task.setdefault(result["task"], []).append(result)
    outcomes = {}
    for task, attempts in by_task.items():
        if any(infrastructure_outcome(r) for r in attempts):
            continue
        _, complete = reliability(attempts, [task], k)
        if complete is not None:
            outcomes.update(complete)
    return outcomes


def arm_type(key: tuple, manifest: dict) -> str:
    options = manifest["options"]
    if key[-1] == "first-run" or options.get("first_run"):
        return "first-run"
    if key[-1] in ("A", "B") or options.get("against_effort"):
        return "interleaved"
    return "standard"


def compare_shared(a: list[dict], b: list[dict], ma: dict, mb: dict, seed: int) -> int:
    ka, kb = ma["options"]["repeat"], mb["options"]["repeat"]
    if ka != kb:
        raise ValueError(f"repetition counts differ ({ka} vs {kb})")
    variants = []
    for results in (a, b):
        grouped: dict[tuple, list[dict]] = {}
        for result in results:
            if result["suite"] != "probe":
                grouped.setdefault(result_group(result), []).append(result)
        variants.append(grouped)
    ga, gb = variants
    compared = 0
    for harness, suite in sorted({(key[0], key[2]) for key in ga.keys() | gb.keys()}):
        keys_a = sorted(key for key in ga if (key[0], key[2]) == (harness, suite))
        keys_b = sorted(key for key in gb if (key[0], key[2]) == (harness, suite))
        if not keys_a or not keys_b:
            side, existing = ("A", keys_b) if not keys_a else ("B", keys_a)
            groups = gb if not keys_a else ga
            ids = sorted({r["task"] for key in existing for r in groups[key]})
            print(f"\n{harness} / {suite}\n  Missing from {side}: {', '.join(ids)}")
            continue
        if suite == "coding" and ma.get("polyglot_commit") != mb.get("polyglot_commit"):
            print(f"\n{harness} / {suite} skipped: Polyglot fixtures differ")
            continue
        for key_a in keys_a:
            for key_b in keys_b:
                ar, br = ga[key_a], gb[key_b]
                aa, bb = shared_outcomes(ar, ka), shared_outcomes(br, kb)
                tasks = set(suite_task_ids(ma, suite) or ()) | set(suite_task_ids(mb, suite) or ())
                tasks.update(r["task"] for r in ar + br)
                print(f"\n{harness} / {suite}")
                for name, left, right in (
                    ("Model digest", ma["models"].get(key_a[1]), mb["models"].get(key_b[1])),
                    ("Ollama version", ma.get("ollama_version"), mb.get("ollama_version")),
                    ("Permission policy", ma["options"].get("approvals", "strict"),
                     mb["options"].get("approvals", "strict")),
                    ("Arm type", arm_type(key_a, ma), arm_type(key_b, mb)),
                ):
                    if left != right:
                        print(f"  Warning: {name} differs (A {left or 'unknown'}, B {right or 'unknown'}).")
                blocked = {r["task"] for r in ar + br if infrastructure_outcome(r)}
                if blocked:
                    print(f"  Excluded from both sides for infrastructure: {', '.join(sorted(blocked))}")
                for label, key, manifest, results, outcomes in (
                    ("A", key_a, ma, ar, aa), ("B", key_b, mb, br, bb)
                ):
                    model = key[1]
                    settings = " / ".join(filter(None, (model, *key[3:])))
                    digest = manifest["models"].get(model) or "unknown digest"
                    print(f"  {label} {settings} ({digest})")
                    observed = {r["task"] for r in results}
                    infrastructure = {r["task"] for r in results if infrastructure_outcome(r)}
                    missing = ", ".join(sorted(tasks - observed)) or "none"
                    incomplete = ", ".join(sorted(observed - outcomes.keys() - infrastructure)) or "none"
                    print(f"    Missing from {label}: {missing}")
                    print(f"    Incomplete on {label}: {incomplete}")
                    print(f"    Infrastructure on {label}: {', '.join(sorted(infrastructure)) or 'none'}")
                common = aa.keys() & bb.keys()
                if not common:
                    print("  No shared tasks with complete, scored repetitions.")
                    continue
                pa = {task: aa[task] for task in sorted(common)}
                pb = {task: bb[task] for task in pa}
                for label, passes in (("A", pa), ("B", pb)):
                    print(f"  {label} shared pass^{ka} {reliability_text(rate(sum(passes.values()), len(common)))}")
                diff = paired_difference(pa, pb, seed)
                print("  Paired change B minus A " + paired_text(diff))
                interval_warnings = []
                if len(common) < 10:
                    interval_warnings.append(f"only {len(common)} shared tasks (fewer than 10)")
                if diff["gains"] + diff["losses"] == 0:
                    interval_warnings.append("all paired differences are zero")
                if interval_warnings:
                    print(f"  Warning: Paired bootstrap interval is unreliable ({'; '.join(interval_warnings)}).")
                for task in pa:
                    print(f"    {task}: {'pass' if pa[task] else 'fail'} -> {'pass' if pb[task] else 'fail'}")
                compared += 1
    return compared


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("a", type=pathlib.Path)
    parser.add_argument("b", type=pathlib.Path, nargs="?")
    parser.add_argument("--seed", type=int, help="bootstrap seed (default: A's manifest seed)")
    parser.add_argument("--shared-tasks", action="store_true",
                        help="pair complete shared tasks across different models or settings")
    args = parser.parse_args()
    try:
        a, ma = load(args.a)
        if args.b:
            b, mb = load(args.b)
        else:
            if not ma.get("options", {}).get("against_effort"):
                raise ValueError("a single input must be an interleaved A/B run")
            mb, b = ma, [r for r in a if r.get("arm") == "B"]
            a = [r for r in a if r.get("arm") == "A"]
    except (OSError, ValueError, KeyError) as e:
        parser.error(str(e))
    seed = args.seed if args.seed is not None else ma["seed"]
    print(f"A = {args.a} (Ollama {ma['ollama_version']})")
    print(f"B = {args.b or args.a} (Ollama {mb['ollama_version']})")
    if args.shared_tasks:
        try:
            return 0 if compare_shared(a, b, ma, mb, seed) else 1
        except ValueError as e:
            parser.error(str(e))
    ga, gb = groups(a), groups(b)
    compared = 0
    for key in sorted(ga.keys() | gb.keys()):
        if key not in ga or key not in gb:
            print(f"\n{' / '.join(key)} skipped: group missing from one side")
            continue
        try:
            print_comparison(key, ga[key], gb[key], ma, mb, seed)
        except ValueError as e:
            print(f"\n{' / '.join(key)} skipped: {e}")
        else:
            compared += 1
    if not compared:
        print("\nNo eligible matched groups.")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
