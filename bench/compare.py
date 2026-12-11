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
from bench import fmt, paired_run, permission_denial, protocols, result_group, summary_rows  # noqa: E402
from bench_stats import paired_text, reliability_text  # noqa: E402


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


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("a", type=pathlib.Path)
    parser.add_argument("b", type=pathlib.Path, nargs="?")
    parser.add_argument("--seed", type=int, help="bootstrap seed (default: A's manifest seed)")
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
