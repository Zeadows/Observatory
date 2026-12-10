"""Fetch the Aider polyglot benchmark, pinned, into bench/cache/ (gitignored).

    python -I bench/fetch_polyglot.py

Clones https://github.com/Aider-AI/polyglot-benchmark, checks out exactly PINNED_COMMIT and
verifies it. Nothing in the download is run here; the bench only copies exercises into
throw-away task folders and runs their tests there, after a harness has finished.
Licences: see docs/bench/README.md.
"""

import pathlib
import shutil
import subprocess
import sys

REPO = "https://github.com/Aider-AI/polyglot-benchmark"
PINNED_COMMIT = "7e0611e77b54e2dea774cdc0aa00cf9f7ed6144f"
HERE = pathlib.Path(__file__).resolve().parent
DEST = HERE / "cache" / "polyglot-benchmark"


def git(*args: str, cwd: pathlib.Path | None = None) -> str:
    out = subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True, text=True)
    return out.stdout.strip()


def main() -> int:
    if DEST.exists():
        try:
            head = git("rev-parse", "HEAD", cwd=DEST)
        except subprocess.CalledProcessError:
            head = ""
        if head == PINNED_COMMIT and not git("status", "--porcelain", cwd=DEST):
            print(f"ok: {DEST} is at {PINNED_COMMIT} and clean")
            return 0
        print(f"{DEST} is at {head or 'nothing'} or changed; fetching again")
        shutil.rmtree(DEST)
    DEST.parent.mkdir(parents=True, exist_ok=True)
    git("clone", "--quiet", "--no-checkout", REPO, str(DEST))
    git("-c", "advice.detachedHead=false", "checkout", "--quiet", PINNED_COMMIT, cwd=DEST)
    head = git("rev-parse", "HEAD", cwd=DEST)
    if head != PINNED_COMMIT:
        print(f"FAILED: expected {PINNED_COMMIT}, got {head}", file=sys.stderr)
        return 1
    print(f"ok: fetched {REPO} at {head} into {DEST}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
