"""Hidden API checks. Run in the workspace with Python's isolated mode."""

from decimal import Decimal
from pathlib import Path
import runpy
import sys
import tempfile
import unittest


def load_todo():
    import _tkinter

    create = _tkinter.create
    started = []

    def headless_create(*args):
        if args[5]:
            raise RuntimeError("the headless check tried to initialize Tk widgets")
        interpreter = create(*args)
        started.append(True)
        return interpreter

    _tkinter.create = headless_create
    sys.path.insert(0, str(Path.cwd()))
    return started


class TodoTests(unittest.TestCase):
    def test_add_and_remove(self):
        load_todo()
        todo = runpy.run_path("todo.py")["TodoList"]()
        self.assertEqual(todo.items, [])
        for text in ("  apples  ", " \t ", "milk", "milk"):
            todo.add(text)
        self.assertEqual(todo.items, ["apples", "milk", "milk"])
        todo.remove(0)
        todo.remove(-1)
        todo.remove(20)
        self.assertEqual(todo.items, ["milk", "milk"])
        todo.remove(1)
        self.assertEqual(todo.items, ["milk"])


class ExpenseTests(unittest.TestCase):
    def test_decimal_and_category(self):
        sys.path.insert(0, str(Path.cwd()))
        total = runpy.run_path("expenses.py")["total"]
        with tempfile.TemporaryDirectory(dir=Path.cwd()) as tmp:
            path = Path(tmp) / "expenses.csv"
            path.write_text('category,amount\nfood,0.10\n"art, supplies",-1.15\nfood,0.20\n', encoding="utf-8")
            self.assertIsInstance(total(path), Decimal)
            self.assertEqual(total(path), Decimal("-0.85"))
            self.assertEqual(total(path, "food"), Decimal("0.30"))
            self.assertEqual(total(path, "absent"), Decimal("0"))


if __name__ == "__main__":
    kind = sys.argv.pop(1)
    if kind == "todo-smoke":
        started = load_todo()
        sys.argv.append("--headless")
        try:
            runpy.run_path("todo.py", run_name="__main__")
        except SystemExit as exc:
            if exc.code not in (None, 0):
                raise
        if not started:
            raise RuntimeError("--headless did not initialize Tcl")
    else:
        unittest.main(defaultTest={"todo": "TodoTests", "expenses": "ExpenseTests"}[kind])
