import subprocess
import sys

from render import render
from stock import select_rows


def run_cli(*args):
    return subprocess.run(
        [sys.executable, "cli.py", *args], capture_output=True, text=True
    )


def test_cli_without_filter():
    result = run_cli()
    assert result.returncode == 0, result.stderr
    assert result.stdout == "paper: 8\nink: 0\nlabels: 3\n"


def test_cli_threshold_and_empty_result():
    result = run_cli("--below", "3")
    assert result.returncode == 0, result.stderr
    assert result.stdout == "Stock below 3:\nink: 0\n"

    result = run_cli("--below", "0")
    assert result.returncode == 0, result.stderr
    assert result.stdout == "Stock below 0:\n(none)\n"


def test_cli_rejects_negative_threshold():
    result = run_cli("--below", "-1")
    assert result.returncode == 2
    assert "below" in result.stderr


def test_module_contracts():
    assert select_rows([("high", 4), ("low", 0)], below=2) == [("low", 0)]
    assert render([("ink", 0)], below=3) == "Stock below 3:\nink: 0"
