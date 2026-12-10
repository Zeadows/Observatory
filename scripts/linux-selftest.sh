#!/usr/bin/env bash
# S9: both headless self-tests on Linux (the CI Linux job runs this; scripts/check.ps1 is the
# Windows equivalent). The app's window appears only on the virtual display xvfb-run gives it,
# which nobody sees (WebKitGTK pauses a page whose window was never shown, so the self-test
# asks for it there with OBSERVATORY_SELFTEST_SHOW_ON_VIRTUAL_DISPLAY=1). Never run this
# script outside xvfb-run's display. Each run uses a temporary data folder
# and the in-process fake Ollama (never real data, never a real Ollama).
#
#   bash scripts/linux-selftest.sh target/release/observatory-app
#
# Exit 0 when both pass; otherwise the failing report is printed.
set -euo pipefail

exe="${1:?usage: linux-selftest.sh <path to observatory-app>}"
exe="$(cd "$(dirname "$exe")" && pwd)/$(basename "$exe")"
idle="${OBSERVATORY_SELFTEST_IDLE_SECS:-10}"

run_one() {
  local name="$1" chat="$2"
  local dir
  dir="$(mktemp -d)"
  local out="$dir/$name.json"
  echo "== self-test ($name)"
  local code=0
  # The window is shown on xvfb's virtual display only (WebKitGTK pauses a never-shown page).
  env OBSERVATORY_SELFTEST_OUT="$out" OBSERVATORY_SELFTEST_IDLE_SECS="$idle" \
    OBSERVATORY_SELFTEST_SHOW_ON_VIRTUAL_DISPLAY=1 \
    ${chat:+OBSERVATORY_SELFTEST_CHAT=1} \
    xvfb-run -a -s "-screen 0 1280x1024x24" "$exe" || code=$?
  if [ "$code" -ne 0 ]; then
    echo "self-test '$name' exited $code"
    [ -f "$out" ] && cat "$out"
    return 1
  fi
  python3 - "$out" "$chat" <<'PY'
import json, sys
report = json.load(open(sys.argv[1], encoding="utf-8"))
seconds = report.get("seconds_to_report")
if seconds is not None:
    print(f"page reported after {seconds:.1f} s")
errors = (report.get("page") or {}).get("js_errors") or report.get("js_errors") or []
if errors:
    print("page errors:", errors)
if sys.argv[2]:
    v = report.get("chat_verification") or {}
    if not v.get("ok"):
        print("chat_verification.ok is false:", "; ".join(v.get("problems") or []))
        sys.exit(1)
    print("chat_verification.ok = true")
PY
  rm -rf "$dir"
}

run_one plain ""
run_one chat 1
echo "Both self-tests passed."
