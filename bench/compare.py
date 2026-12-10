"""Compare two Observatory Bench runs.

    python -I bench/compare.py bench/results/<run A> bench/results/<run B>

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
