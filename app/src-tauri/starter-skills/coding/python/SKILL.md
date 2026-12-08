---
name: python
description: Use when writing, fixing or explaining Python code or Python project setup.
group: coding
---
# Python

## Modern Python 3
- Target the version the project uses. If unknown, write code that works on Python 3.10 and newer, and say so.
- f-strings for formatting: `f"{name} has {count} items"`. Not `%` or `.format()` in new code.
- `dataclasses` (or the project's existing models) for plain data, not dictionaries passed everywhere.
- `with` for anything that must be closed: files, locks, connections.

## Type hints
- Hint function parameters and return values. Use built-in generics: `list[str]`, `dict[str, int]`, `X | None`.
- Hints document intent. They don't check data at runtime, so still validate input from users, files and networks.

Bad:
```python
def load(p, opts={}):
```
Good:
```python
def load(path: Path, options: dict[str, str] | None = None) -> list[Record]:
```
(Never use a mutable default like `{}` or `[]`.)

## Files and paths with pathlib
- Use `pathlib.Path`, not string joining or `os.path` in new code.
- Always give an encoding for text: `path.read_text(encoding="utf-8")`.

Bad:
```python
f = open(folder + "/" + name)
data = f.read()
```
Good:
```python
from pathlib import Path
data = (Path(folder) / name).read_text(encoding="utf-8")
```

## Exceptions done right
- Catch the specific exception you expect, as close to the cause as makes sense.
- Never use a bare `except:` or `except Exception: pass`. That hides real bugs.
- Re-raise with context: `raise ConfigError("bad port") from err`.
- Use `try/except/else/finally` deliberately: `else` for the success path, `finally` (or `with`) for cleanup.

Bad:
```python
try:
    port = int(cfg["port"])
except:
    port = 8080
```
Good:
```python
try:
    port = int(cfg["port"])
except KeyError:
    port = 8080
except ValueError as err:
    raise ConfigError(f"port must be a number, got {cfg['port']!r}") from err
```

## Standard library first
- Before suggesting a package, check the standard library: `pathlib`, `json`, `csv`, `sqlite3`, `argparse`, `logging`, `datetime`, `zoneinfo`, `subprocess`, `urllib`, `itertools`, `functools`, `collections`, `dataclasses`, `unittest`.
- If a package really is needed, say which one, why, and that it must be installed. Don't add one silently.

## Virtual environments (advice for the user)
- Each project gets its own virtual environment, so packages don't clash. When you explain setup, tell the user to create one in the project folder (`python -m venv .venv`) and activate it before installing anything.
- Dependencies go in the file the project already uses (`requirements.txt` or `pyproject.toml`), with versions pinned.
- Never suggest installing packages globally or with admin rights.

## Small habits
- `if __name__ == "__main__":` for scripts that can also be imported.
- `logging` instead of `print` for anything beyond a quick script.
- Comprehensions for simple transforms; a normal loop when it needs more than one condition.
