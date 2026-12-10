"""Compare two Observatory Bench runs.

    python -I bench/compare.py <results>/<run A> <results>/<run B>

Prints, per harness, model and suite, the pass rate, format errors, average time and tokens of
A and B with the change, then every task whose result flipped. Between single runs a change of
NOISE (2) tasks or fewer is marked "within noise"; repeated runs (`--repeat N`) show the
change in passing runs. Reads only results.json files.
"""

import json
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from bench import NOISE, summary_rows  # noqa: E402


def load(path: str) -> list[dict]:
    p = pathlib.Path(path)
    if p.is_dir():
        p = p / "results.json"
    return json.loads(p.read_text(encoding="utf-8"))["results"]


def delta(a, b, nd=1):
    if a is None or b is None:
        return "-"
    d = b - a
    return f"{'+' if d >= 0 else ''}{d:,.{nd}f}"


def change(x, y) -> str:
    """The pass-count change, marked when one run can't tell it from chance."""
    if not x or not y:
        return "-"
    if x["tasks"] != y["tasks"]:
        return "different tasks"
    d = y["passed"] - x["passed"]
    if x.get("repeats", 1) > 1 or y.get("repeats", 1) > 1:
        return f"{d:+d} passing runs"
    return f"{d:+d}" + (" (within noise)" if abs(d) <= NOISE else "")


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
            if c.get("format_error") != "unknown_tool":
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


def main() -> int:
    if len(sys.argv) != 3:
        print(__doc__)
        return 2
    a, b = load(sys.argv[1]), load(sys.argv[2])
    ra = {(r["harness"], r["model"], r["suite"]): r for r in summary_rows(a)}
    rb = {(r["harness"], r["model"], r["suite"]): r for r in summary_rows(b)}
    print(f"A = {sys.argv[1]}\nB = {sys.argv[2]}\n")
    print("| Harness | Model | Suite | Passed A | Passed B | Change | Format errors A -> B | Avg time A -> B (s) | Avg tokens out A -> B |")
    print("|---|---|---|---|---|---|---|---|---|")
    for key in sorted(set(ra) | set(rb)):
        x, y = ra.get(key), rb.get(key)
        pa = f"{x['passed']}/{x['tasks']}" if x else "-"
        pb = f"{y['passed']}/{y['tasks']}" if y else "-"
        fe = f"{x['format_errors'] if x else '-'} -> {y['format_errors'] if y else '-'}"
        t = (f"{x['avg_wall_s']:.1f} -> {y['avg_wall_s']:.1f} ({delta(x['avg_wall_s'], y['avg_wall_s'])})"
             if x and y else "-")
        tok = (f"{x['avg_tokens_out'] or 0:,.0f} -> {y['avg_tokens_out'] or 0:,.0f}" if x and y else "-")
        print(f"| {key[0]} | {key[1]} | {key[2]} | {pa} | {pb} | {change(x, y)} | {fe} | {t} | {tok} |")
    print("\nTool use (H1): per task run, A -> B\n")
    print("| Harness | Model | Suite | Calls to tools that don't exist | Calls after lookups ended | Answered without looking | Budget hits | Corrections | Avg prompt tokens |")
    print("|---|---|---|---|---|---|---|---|---|")
    ma, mb = tool_metrics(a), tool_metrics(b)
    for key in sorted(set(ma) | set(mb)):
        x, y = ma.get(key), mb.get(key)

        def both(k, fmt="{}"):
            return f"{fmt.format(x[k]) if x else '-'} -> {fmt.format(y[k]) if y else '-'}"
        print(f"| {key[0]} | {key[1]} | {key[2]} | {both('unknown_tool')} | {both('after_end')} | {both('no_look')} | "
              f"{both('budget_hits')} | {both('corrections')} | {both('avg_tokens_in', '{:,.0f}')} |")
    ta = {(r["harness"], r["model"], r["task"]): r for r in a}
    tb = {(r["harness"], r["model"], r["task"]): r for r in b}
    flips = [(k, ta[k]["passed"], tb[k]["passed"]) for k in sorted(set(ta) & set(tb))
             if ta[k]["passed"] != tb[k]["passed"]]
    print(f"\n{len(flips)} task(s) changed result:")
    for (h, m, t), pa, pb in flips:
        print(f"  {h} {m} {t}: {'pass' if pa else 'fail'} -> {'pass' if pb else 'fail'}")
    only_a = sorted(set(ta) - set(tb))
    only_b = sorted(set(tb) - set(ta))
    if only_a or only_b:
        print(f"\nonly in A: {len(only_a)} task runs; only in B: {len(only_b)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
