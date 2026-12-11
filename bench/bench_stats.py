"""Task-level reliability and matched comparisons for Observatory Bench."""

import math
import random

DEFAULT_SEED = 5
BOOTSTRAP_SAMPLES = 10_000


def wilson95(passed: int, total: int) -> list[float] | None:
    if not total:
        return None
    z = 1.959963984540054
    rate = passed / total
    denominator = 1 + z**2 / total
    center = (rate + z**2 / (2 * total)) / denominator
    radius = z * math.sqrt((rate * (1 - rate) + z**2 / (4 * total)) / total) / denominator
    return [max(0.0, center - radius), min(1.0, center + radius)]


def rate(passed: int, total: int) -> dict:
    return {"passed": passed, "total": total, "rate": passed / total if total else None,
            "wilson95": wilson95(passed, total)}


def reliability(results: list[dict], task_ids: list[str] | None = None,
                repeats: int | None = None) -> tuple[dict, dict[str, bool] | None]:
    """Require exactly one result per expected task and repetition for pass^k."""
    if repeats is None:
        repeats = max((r.get("rep", 0) for r in results), default=0) + 1
    if task_ids is None:
        task_ids = sorted({r.get("task", str(i)) for i, r in enumerate(results)})
    by_rep = [{} for _ in range(repeats)]
    valid = True
    for i, r in enumerate(results):
        rep, task = r.get("rep", 0), r.get("task", str(i))
        if not 0 <= rep < repeats or task in by_rep[rep]:
            valid = False
            continue
        by_rep[rep][task] = bool(r["passed"])
    eligible = set(task_ids)
    per_rep = [
        {"rep": i + 1, **rate(sum(tasks.values()), len(tasks)),
         "complete": valid and set(tasks) == eligible}
        for i, tasks in enumerate(by_rep)
    ]
    always = None
    if task_ids and all(r["complete"] for r in per_rep):
        always = {task: all(tasks[task] for tasks in by_rep) for task in task_ids}
    return {"task_ids": task_ids, "repeats": repeats, "pass_rates": per_rep,
            "pass_k": rate(sum(always.values()), len(always)) if always is not None else None}, always


def reliability_text(counts: dict | None) -> str:
    if not counts or counts["rate"] is None:
        return "unavailable"
    lo, hi = counts["wilson95"]
    return f"{counts['passed']}/{counts['total']} ({counts['rate']:.1%}, 95% CI {lo:.1%} to {hi:.1%})"


def paired_difference(a: dict[str, bool], b: dict[str, bool], seed: int) -> dict:
    """B minus A in pass^k, percentile bootstrap over task pairs, exact McNemar test."""
    if not a or a.keys() != b.keys():
        raise ValueError("paired comparison requires identical, nonempty task IDs")
    differences = [int(b[t]) - int(a[t]) for t in sorted(a)]
    gains, losses = differences.count(1), differences.count(-1)
    n = len(differences)
    rng = random.Random(seed)
    boot = sorted(sum(rng.choices(differences, k=n)) / n for _ in range(BOOTSTRAP_SAMPLES))
    lo = boot[math.ceil(0.025 * len(boot)) - 1]
    hi = boot[math.ceil(0.975 * len(boot)) - 1]
    flips = gains + losses
    exact = min(1.0, 2 * sum(math.comb(flips, i) for i in range(min(gains, losses) + 1)) / 2**flips)
    return {"difference": (gains - losses) / n, "bootstrap95": [lo, hi], "seed": seed,
            "gains": gains, "losses": losses, "mcnemar_p": exact,
            "flipped_tasks": {t: "gained" if b[t] else "lost" for t in sorted(a) if a[t] != b[t]}}


def paired_text(diff: dict) -> str:
    lo, hi = diff["bootstrap95"]
    return (f"{100 * diff['difference']:+.1f} pp (95% task bootstrap {100 * lo:+.1f} to "
            f"{100 * hi:+.1f} pp, seed {diff['seed']}), exact McNemar p={diff['mcnemar_p']:.6g}, "
            f"{diff['gains']} gained, {diff['losses']} lost")
