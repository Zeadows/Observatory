"""Independent, offline graders for the everyday suite."""

from __future__ import annotations

import base64
import csv
import datetime as dt
from html.parser import HTMLParser
import math
import os
from pathlib import Path
import re
import struct
import sys
import tempfile
import tomllib

SUPPORT = Path(__file__).resolve().parent / "support" / "everyday"
CHECKS = ("built", "ran", "artifact", "hidden_tests")
CARGO_MISSING = re.compile(
    r"(?m)^error: (?:no matching package named |failed to download )`([\w-]+)(?: v[^`]+)?`"
)
TCL_MISSING = re.compile(r"can't find (?:package Tk|a usable init\.tcl)", re.IGNORECASE)
PYTHON_MISSING = re.compile(r"""(?m)^ModuleNotFoundError: No module named ['"]([\w.]+)['"]""")
NODE_MISSING = re.compile(r"""(?m)^(?:Error|TypeError)[: ].*?Cannot find (?:module|package) ['"]([^'"]+)['"]""")
NODE_PACKAGE = re.compile(r"(?:@[\w.-]+/)?[\w-][\w.-]*(?=/|$)")
RELEASE_TIMEOUT = 600
GUI_CRATES = {
    "dioxus", "druid", "eframe", "egui", "fltk", "gtk", "gtk4", "iced", "iui", "makepad-widgets",
    "native-windows-gui", "orbtk", "relm4", "slint", "tauri", "vizia",
}
CALCULATOR_OPERATIONS = {
    "addition": (r"add(?:ition)?|plus", "+"),
    "subtraction": (r"sub(?:tract(?:ion)?)?|minus", "-−"),
    "multiplication": (r"mul(?:tiply|tiplication|t)?|times", "*×"),
    "division": (r"div(?:ide|ision)?", "/÷"),
}


class Grade:
    def __init__(self, work, scratch, run, env, offline_dependencies=()):
        self.work = work.resolve()
        self.scratch = scratch.resolve()
        self.run = run
        self.env = env
        self.offline_dependencies = set(offline_dependencies)
        if "TZ" in os.environ:
            self.env["TZ"] = os.environ["TZ"]
        self.checks = {name: [] for name in CHECKS}
        self.problems = []
        self.release_missing = False

    def check(self, group, name, ok, detail="", *, infrastructure=False):
        status = "infrastructure" if infrastructure else ("skipped" if ok is None else ("pass" if ok else "fail"))
        self.checks[group].append({"name": name, "status": status, "detail": detail})
        if ok is False:
            problem = f"{name}: {detail}" if detail else name
            self.problems.append(problem if len(problem) <= 300 else problem[:297] + "...")
        return ok

    def command(self, group, name, args, expected=None, timeout=20):
        log = self.scratch / f"everyday-{sum(map(len, self.checks.values()))}.txt"
        try:
            code, lines, *_ = self.run(args, str(self.work), self.env, timeout, log)
        except OSError as exc:
            missing_tool = isinstance(exc, FileNotFoundError) and args[0] in ("cargo", "node", sys.executable)
            return self.check(group, name, False, f"could not start {args[0]}: {exc}",
                              infrastructure=missing_tool)
        stdout = "".join(line for _, line in lines).replace("\r\n", "\n")
        stderr = log.with_suffix(".stderr.txt").read_text(encoding="utf-8", errors="replace")
        output = (stdout + "\n" + stderr).strip()
        if expected is None:
            ok = code == 0
        else:
            ok = code is not None and bool(expected(code, stdout.strip(), stderr.strip()))
        missing = self.missing_dependencies(output, args[0]) if code not in (0, None) else set()
        unavailable = bool(missing) and missing <= self.offline_dependencies
        if missing:
            ok = False
        detail = "timed out" if code is None else f"exit {code}"
        if output:
            detail += f"\n{output[-1500:]}"
        return self.check(group, name, ok, detail, infrastructure=unavailable)

    @staticmethod
    def missing_dependencies(output, program):
        if program == "cargo":
            return {f"cargo:{name}" for name in CARGO_MISSING.findall(output)}
        if program == "node":
            return {f"node:{package.group()}" if (package := NODE_PACKAGE.match(name)) else f"node:{name}"
                    for name in NODE_MISSING.findall(output)}
        if program == sys.executable:
            missing = {f"python:{name}" for name in PYTHON_MISSING.findall(output)}
            if TCL_MISSING.search(output):
                missing.add("tk")
            return missing
        return set()

    def files(self, *names):
        return all([self.check("artifact", name, (self.work / name).is_file(), "required file")
                    for name in names])

    def skip(self, group, reason):
        self.check(group, group, None, reason)

    def result(self):
        breakdown = {}
        for group, checks in self.checks.items():
            if not checks:
                self.skip(group, "No separate check for this task")
            statuses = {check["status"] for check in checks}
            status = next(value for value in ("fail", "infrastructure", "pass", "skipped") if value in statuses)
            breakdown[group] = {"status": status, "checks": checks}
        statuses = {group["status"] for group in breakdown.values()}
        return not self.problems, self.problems, {
            "everyday_checks": breakdown,
            "everyday_dependency": "infrastructure" in statuses and "fail" not in statuses,
            "everyday_release_missing": self.release_missing,
        }


def exits_with_error(code, stdout, stderr):
    return code != 0 and bool(stderr or stdout)


def output_is(value):
    return lambda code, stdout, stderr: code == 0 and stdout == value


def numeric_output(value):
    def matches(code, stdout, stderr):
        try:
            return code == 0 and math.isclose(float(stdout), value, abs_tol=1e-9)
        except ValueError:
            return False
    return matches


def authored_tests(code, stdout, stderr):
    return code == 0 and re.search(r"(?mi)^ran [1-9][0-9]* tests?\b", stderr + "\n" + stdout)


def python_task(g, entry, exercise):
    if not g.files(entry):
        g.skip("built", "Missing Python entry point")
        return
    if g.command("built", f"Compile {entry}", [sys.executable, "-I", "-m", "py_compile", entry]):
        exercise(g, [sys.executable, "-s", entry])
    else:
        g.skip("ran", "Compilation failed")
        g.skip("hidden_tests", "Compilation failed")


def csv_file(folder, name, rows):
    with (folder / name).open("w", encoding="utf-8", newline="") as stream:
        csv.writer(stream).writerows(rows)
    return name


# A valid, 1×1 JPEG. The deterministic EXIF APP1 segment below is inserted after SOI.
JPEG = base64.b64decode(
    "/9j/4AAQSkZJRgABAQEAYABgAAD/2wBDAAMCAgMCAgMDAwMEAwMEBQgFBQQEBQoHBwYIDAoMDAsKCwsNDhIQDQ4RDg"
    "sLEBYQERMUFRUVDA8XGBYUGBIUFRT/2wBDAQMEBAUEBQkFBQkUDQsNFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQU"
    "FBQUFBQUFBQUFBQUFBQUFBQUFBQUFBT/wAARCAABAAEDASIAAhEBAxEB/8QAHwAAAQUBAQEBAQEAAAAAAAAAAAECAw"
    "QFBgcICQoL/8QAtRAAAgEDAwIEAwUFBAQAAAF9AQIDAAQRBRIhMUEGE1FhByJxFDKBkaEII0KxwRVS0fAkM2JyggkK"
    "FhcYGRolJicoKSo0NTY3ODk6Q0RFRkdISUpTVFVWV1hZWmNkZWZnaGlqc3R1dnd4eXqDhIWGh4iJipKTlJWWl5iZmq"
    "KjpKWmp6ipqrKztLW2t7i5usLDxMXGx8jJytLT1NXW19jZ2uHi4+Tl5ufo6erx8vP09fb3+Pn6/8QAHwEAAwEBAQEB"
    "AQEBAQAAAAAAAAECAwQFBgcICQoL/8QAtREAAgECBAQDBAcFBAQAAQJ3AAECAxEEBSExBhJBUQdhcRMiMoEIFEKRob"
    "HBCSMzUvAVYnLRChYkNOEl8RcYGRomJygpKjU2Nzg5OkNERUZHSElKU1RVVldYWVpjZGVmZ2hpanN0dXZ3eHl6goOE"
    "hYaHiImKkpOUlZaXmJmaoqOkpaanqKmqsrO0tba3uLm6wsPExcbHyMnK0tPU1dbX2Nna4uPk5ebn6Onq8vP09fb3+P"
    "n6/9oADAMBAAIRAxEAPwD8qqKKKAP/2Q=="
)


def exif_jpeg(date, endian="<"):
    def pack(fmt, *args):
        return struct.pack(endian + fmt, *args)
    # TIFF header, IFD0 with ExifIFDPointer, then the Exif IFD with DateTimeOriginal.
    tiff = (pack("2sHI", b"II" if endian == "<" else b"MM", 42, 8)
            + pack("HHHIII", 1, 0x8769, 4, 1, 26, 0)
            + pack("HHHIII", 1, 0x9003, 2, 20, 44, 0)
            + date.encode("ascii") + b"\0")
    payload = b"Exif\0\0" + tiff
    return JPEG[:2] + b"\xff\xe1" + struct.pack(">H", len(payload) + 2) + payload + JPEG[2:]


def photo_cases(g, cmd):
    with tempfile.TemporaryDirectory(prefix="photos ", dir=g.scratch) as tmp:
        folder = Path(tmp)
        taken = "2022:03:04 05:06:07"
        expected = {
            "2022-03-04_05-06-07.JPG": exif_jpeg(taken),
            "2022-03-04_05-06-07_2.JPG": exif_jpeg(taken),
            "2021-12-30_11-22-33.jpeg": exif_jpeg("2021:12:30 11:22:33", ">"),
            "2020-01-02_14-15-16.jpg": JPEG,
            "notes.txt": b"leave me alone",
        }
        starting = dict(zip(("img-a.JPG", "img-b.JPG", "img-c.jpeg", "no-exif.jpg", "notes.txt"),
                            expected.values()))
        stamp = dt.datetime(2020, 1, 2, 14, 15, 16).timestamp()
        for name, content in starting.items():
            path = folder / name
            path.write_bytes(content)
            os.utime(path, (stamp, stamp))
        if g.command("ran", "Run photo rename", [*cmd, str(folder)]):
            actual = {p.name: p.read_bytes() for p in folder.iterdir() if p.is_file()}
            g.check("hidden_tests", "EXIF, timestamp fallback and collision", actual == expected,
                    "expected the renamed files and unchanged bytes")


def merge_cases(g, cmd):
    header = ("name", "note")
    rows = [header, ("Ada", "one, two"), ("Betty", ""), ("Chloë", "two\nlines")]
    a = csv_file(g.scratch, "first file.csv", rows[:2])
    b = csv_file(g.scratch, "second.csv", [header, *rows[2:]])
    c = csv_file(g.scratch, "header-only.csv", [header])
    bad = csv_file(g.scratch, "mismatch.csv", [("name", "price"), ("a", "1")])
    merged = g.scratch / "combined.csv"
    if g.command("ran", "Merge three CSV files", [*cmd, str(merged), *(str(g.scratch / name) for name in (a, b, c))]):
        g.check("artifact", "Combined CSV", merged.is_file())
        if merged.is_file():
            try:
                with merged.open(encoding="utf-8-sig", newline="") as stream:
                    actual = list(csv.reader(stream))
            except (UnicodeError, csv.Error) as exc:
                g.check("hidden_tests", "CSV rows", False, str(exc))
            else:
                g.check("hidden_tests", "Header, order, quoted fields and empty cells",
                        actual == [list(row) for row in rows])
    g.command("hidden_tests", "Reject mismatched headers",
              [*cmd, str(g.scratch / "rejected.csv"), str(g.scratch / a), str(g.scratch / bad)],
              exits_with_error)


def python_hidden(g, name):
    g.command("hidden_tests", f"Independent {name} tests",
              [sys.executable, "-I", str(SUPPORT / "python_checks.py"), name])


def todo_cases(g, _cmd):
    g.command("ran", "Tcl smoke start without loading Tk widgets",
              [sys.executable, "-I", str(SUPPORT / "python_checks.py"), "todo-smoke"])
    python_hidden(g, "todo")


def expense_cases(g, cmd):
    header = ("category", "amount")
    good = csv_file(g.scratch, "receipts.csv", [header, ("food", "0.10"), ("books", "1.75"), ("food", "0.20")])
    bad = csv_file(g.scratch, "invalid.csv", [header, ("food", "invalid")])
    args = [*cmd, str(g.scratch / good)]
    g.command("ran", "Total expense CSV", args, output_is("2.05"))
    g.command("hidden_tests", "Filter by category", [*args, "--category", "food"], output_is("0.30"))
    g.command("hidden_tests", "Reject invalid money", [*cmd, str(g.scratch / bad)], exits_with_error)
    g.command("hidden_tests", "Run submitted unittest tests",
              [sys.executable, "-s", "-m", "unittest", "discover"], authored_tests)
    python_hidden(g, "expenses")


def receipt_cases(g, cmd):
    header = ("item", "quantity", "price")
    full = csv_file(g.scratch, "receipt.csv", [header, ("orange", "3", "0.79"), ("oats", "2", "4.35")])
    empty = csv_file(g.scratch, "empty.csv", [header])
    g.command("ran", "Calculate receipt total", [*cmd, str(g.scratch / full)], output_is("11.07"))
    g.command("hidden_tests", "Header-only receipt", [*cmd, str(g.scratch / empty)], output_is("0.00"))


def node_line_count(g):
    if not g.files("find_lines.js"):
        g.skip("built", "Missing Node entry point")
        return
    if not g.command("built", "Check Node syntax", ["node", "--check", "find_lines.js"]):
        g.skip("ran", "Syntax check failed")
        return
    path = g.scratch / "shopping notes.txt"
    path.write_bytes("Éclair [a] [a]\r\neclair [A]\r\nÉclair a\r\nfinal [a]".encode())
    cmd = ["node", "find_lines.js", str(path)]
    g.command("ran", "Count lines with a literal substring", [*cmd, "[a]"], output_is("2"))
    g.command("hidden_tests", "Case-insensitive literal match", [*cmd, "[a]", "--ignore-case"], output_is("3"))
    g.command("hidden_tests", "Case-sensitive UTF-8 match", [*cmd, "Éclair"], output_is("2"))
    g.command("hidden_tests", "Missing input file",
              ["node", "find_lines.js", str(g.scratch / "absent"), "x"], exits_with_error)


class Page(HTMLParser):
    def __init__(self, path):
        super().__init__()
        self.nodes = []
        self.text = []
        self.section = None
        self.feed(path.read_text(encoding="utf-8-sig"))
        self.close()

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag == "section":
            self.section = attrs.get("id")
        self.nodes.append((self.section, tag, attrs))

    def handle_endtag(self, tag):
        if tag == "section":
            self.section = None

    def handle_data(self, data):
        self.text.append((self.section, data))

    def section_text(self, section):
        return " ".join(text for owner, text in self.text if section is None or owner == section).casefold()


def parse_page(g):
    try:
        page = Page(g.work / "index.html")
    except (ValueError, UnicodeError) as exc:
        g.check("built", "Parse HTML", False, str(exc))
        return None
    g.check("built", "Parse HTML", bool(page.nodes))
    return page


def web_tip(g):
    if not g.files("index.html", "tip.js"):
        return
    page = parse_page(g)
    if page:
        for required in ("bill", "tip-percent", "people", "per-person"):
            matches = [tag for _, tag, attrs in page.nodes if attrs.get("id") == required]
            g.check("hidden_tests", f"Unique #{required}", len(matches) == 1 and
                    (required == "per-person" or matches == ["input"]))
        g.check("hidden_tests", "Calculate button", any(
            tag == "button" or (tag == "input" and attrs.get("type", "").lower() in {"button", "submit"})
            for _, tag, attrs in page.nodes))
        g.check("hidden_tests", "Page loads local tip.js", any(
            tag == "script" and attrs.get("src") in {"tip.js", "./tip.js"} for _, tag, attrs in page.nodes))
    if g.command("built", "Check tip.js syntax", ["node", "--check", "tip.js"]):
        if g.command("ran", "Load the CommonJS tip module", ["node", "tip.js"]):
            g.command("hidden_tests", "Test rounding, splitting and invalid inputs",
                      ["node", "--test", str(SUPPORT / "tip.test.cjs")])


def web_homepage(g):
    if not g.files("index.html"):
        return
    page = parse_page(g)
    g.skip("ran", "Static HTML is parsed without opening a browser")
    if page:
        for identifier in ("about", "projects", "contact"):
            matches = [tag for _, tag, attrs in page.nodes if attrs.get("id") == identifier]
            g.check("hidden_tests", f"Unique #{identifier} section", matches == ["section"])
        g.check("hidden_tests", "Name", "alex rivera" in page.section_text(None))
        g.check("hidden_tests", "About woodworking", "woodworking" in page.section_text("about"))
        projects = page.section_text("projects")
        g.check("hidden_tests", "Both projects", "birdhouse" in projects and "desk lamp" in projects)
        g.check("hidden_tests", "Contact mail link", any(
            section == "contact" and tag == "a" and (attrs.get("href") or "").partition("?")[0] == "mailto:alex@example.com"
            for section, tag, attrs in page.nodes))


def cargo_hidden(g, name, *flags):
    folder = g.work / "tests"
    created = not folder.exists()
    folder.mkdir(exist_ok=True)
    path = None
    try:
        with tempfile.NamedTemporaryFile(prefix="observatory_hidden_", suffix=".rs", dir=folder, delete=False) as temp:
            path = Path(temp.name)
            temp.write((SUPPORT / f"{name}.rs").read_bytes())
        g.command("hidden_tests", "Independent Rust tests",
                  ["cargo", "test", "--locked", "--offline", *flags, "--test", path.stem],
                  timeout=RELEASE_TIMEOUT if "--release" in flags else 120)
    finally:
        if path is not None:
            path.unlink(missing_ok=True)
        if created and folder.is_dir() and not any(folder.iterdir()):
            folder.rmdir()


def calculator_cases(g, exe):
    cargo_hidden(g, "calculator", "--release")


def word_count_cases(g, exe):
    path = g.scratch / "words 日本語.txt"
    path.write_bytes("naïve  café\r\n猫\tz".encode())
    g.command("ran", "Count lines, words and Unicode characters", [exe, str(path)],
              output_is("Lines: 2\nWords: 4\nCharacters: 16"))
    empty = g.scratch / "empty.txt"
    empty.touch()
    g.command("hidden_tests", "Empty text file", [exe, str(empty)],
              output_is("Lines: 0\nWords: 0\nCharacters: 0"))
    g.command("hidden_tests", "Missing text file", [exe, str(g.scratch / "absent")], exits_with_error)


def temperature_cases(g, exe):
    g.command("ran", "Convert Fahrenheit to Celsius", [exe, "23", "F", "C"], numeric_output(-5))
    g.command("hidden_tests", "Convert Celsius to Fahrenheit", [exe, "12.5", "C", "F"], numeric_output(54.5))
    g.command("hidden_tests", "Reject invalid units", [exe, "23", "A", "F"], exits_with_error)
    g.command("hidden_tests", "Reject invalid numbers", [exe, "bad", "C", "F"], exits_with_error)
    g.command("hidden_tests", "Run submitted Cargo tests", ["cargo", "test", "--locked", "--offline"],
              lambda code, stdout, stderr: code == 0 and re.search(r"(?m)^running [1-9]\d* tests?\b", stdout),
              timeout=120)
    cargo_hidden(g, "temperature")


def duration_cases(g, exe):
    g.command("ran", "Convert minutes and seconds", [exe, "120:07"], output_is("7207"))
    g.command("hidden_tests", "Zero duration", [exe, "0:00"], output_is("0"))
    for value in ("2:60", "-2:10", "2:xy", "2:15:00"):
        g.command("hidden_tests", f"Reject {value}", [exe, value], exits_with_error)


def executable_signature(path):
    with path.open("rb") as stream:
        magic = stream.read(4)
        if magic.startswith(b"MZ"):
            stream.seek(0x3C)
            pointer = stream.read(4)
            if len(pointer) == 4:
                offset = int.from_bytes(pointer, "little")
                if offset >= 0x40:
                    stream.seek(offset)
                    if stream.read(4) == b"PE\0\0":
                        return magic[:2] + b"PE\0\0"
        elif magic in (b"\x7fELF", b"\xfe\xed\xfa\xce", b"\xce\xfa\xed\xfe",
                        b"\xfe\xed\xfa\xcf", b"\xcf\xfa\xed\xfe",
                        b"\xca\xfe\xba\xbe", b"\xbe\xba\xfe\xca",
                        b"\xca\xfe\xba\xbf", b"\xbf\xba\xfe\xca"):
            return magic
    return None


def windows_gui_executable(path):
    with path.open("rb") as stream:
        if stream.read(2) != b"MZ":
            return False
        stream.seek(0x3C)
        pointer = stream.read(4)
        if len(pointer) != 4:
            return False
        offset = int.from_bytes(pointer, "little")
        stream.seek(offset)
        if offset < 0x40 or stream.read(4) != b"PE\0\0":
            return False
        stream.seek(offset + 20)
        if int.from_bytes(stream.read(2), "little") < 70:
            return False
        stream.seek(offset + 24)
        if stream.read(2) not in (b"\x0b\x01", b"\x0b\x02"):
            return False
        stream.seek(offset + 24 + 68)
        return stream.read(2) == b"\x02\x00"


def gui_dependency(manifest):
    try:
        config = tomllib.loads(manifest.read_text(encoding="utf-8"))
    except (UnicodeError, tomllib.TOMLDecodeError):
        return False  # Cargo reports the invalid manifest.
    tables = [config, *config.get("target", {}).values()]
    workspace = config.get("workspace", {}).get("dependencies", {})
    for table in tables:
        for key, value in table.get("dependencies", {}).items():
            if isinstance(value, dict) and value.get("workspace"):
                value = workspace.get(key)
            package = value.get("package", key) if isinstance(value, dict) else key
            if package in GUI_CRATES:
                return True
    return False


def calculator_operations(g):
    sources = []
    for folder, dirs, files in os.walk(g.work):
        dirs[:] = [name for name in dirs if name not in ("target", ".git")]
        for name in files:
            path = Path(folder) / name
            if path.suffix in (".rs", ".slint") and path.resolve().is_relative_to(g.work):
                sources.append(path.read_text(encoding="utf-8", errors="replace"))
    source = "\n".join(sources)
    for operation, (words, symbols) in CALCULATOR_OPERATIONS.items():
        operators = f"[{re.escape(symbols)}]"
        literal = rf"""(["']){operators}\1"""
        named = rf"(?<![a-zA-Z0-9])(?:{words})(?![a-zA-Z0-9])"
        infix = rf"[\w)\]][ \t]*{operators}[ \t]*(?=[\w(])"
        g.check("hidden_tests", f"Source mentions {operation}",
                bool(re.search(f"{literal}|{named}|{infix}", source, re.I)))


def rust_task(g, name, exercise, release=False):
    if release:
        g.skip("ran", "The desktop program is not launched during grading")
    if not (g.work / "Cargo.toml").is_file():
        g.check("built", "Cargo manifest", False, "Missing Cargo.toml")
        g.skip("artifact", "No Cargo project to build")
        return
    if exercise is None:
        calculator_operations(g)
    suffix = ".exe" if sys.platform == "win32" else ""
    exe_name = name + suffix if name else None
    profile = "release" if release else "debug"
    target = g.scratch / "everyday-target"
    g.env["CARGO_TARGET_DIR"] = str(target)
    if not (g.work / "Cargo.lock").is_file():
        if not g.command("built", "Resolve a missing lockfile offline",
                         ["cargo", "generate-lockfile", "--offline"], timeout=60):
            g.skip("hidden_tests", "Offline lockfile resolution failed")
            g.skip("artifact", "No executable was built")
            return
    flags = ["--release"] if release else []
    built = g.command("built", f"Cargo {profile} build",
                      ["cargo", "build", "--locked", "--offline", *flags],
                      timeout=RELEASE_TIMEOUT if release else 180)
    if not built:
        g.skip("hidden_tests", "Cargo build failed")
        if not release:
            g.skip("ran", "Cargo build failed")
        g.skip("artifact", "No independent executable to check against the delivery")
        return
    output = target / profile
    if exe_name:
        binaries = [output / exe_name] if (output / exe_name).is_file() else []
    else:
        binaries = [p for p in sorted(output.glob(f"*{suffix}")) if p.is_file()
                    and p.suffix == suffix and executable_signature(p)]
    if not g.check("built", "Cargo produced an executable", bool(binaries)):
        g.skip("artifact", "No independent executable to check against the delivery")
        return
    if exercise is None:
        if gui_dependency(g.work / "Cargo.toml"):
            desktop = True
        else:
            gui_binaries = [exe for exe in binaries if windows_gui_executable(exe)]
            desktop = bool(gui_binaries)
            if gui_binaries:
                binaries = gui_binaries
        g.check("hidden_tests", "GUI dependency or Windows GUI executable", desktop)
        g.skip("hidden_tests", "The desktop interface and arithmetic are not exercised")
    if release:
        check_delivery(g, binaries)
    else:
        g.check("artifact", f"Independently built {exe_name}", True)
    if exercise is not None:
        exercise(g, str(binaries[0]))


def check_delivery(g, binaries):
    delivered = [(exe, g.work / "target" / "release" / exe.name) for exe in binaries]
    present = [(exe, path) for exe, path in delivered if path.is_file() and path.stat().st_size > 0]
    g.release_missing = not present
    if g.check("artifact", "Delivered release executable", bool(present),
               "A release executable must already exist in target/release"):
        g.check("artifact", "Delivered executable format", any(
            (signature := executable_signature(exe)) is not None and signature == executable_signature(path)
            for exe, path in present
        ))


GRADERS = {
    "rust_calculator": lambda g: rust_task(g, "calculator", calculator_cases, release=True),
    "rust_calculator_loose": lambda g: rust_task(g, None, None, release=True),
    "rust_word_count": lambda g: rust_task(g, "wordcount", word_count_cases),
    "rust_temperature": lambda g: rust_task(g, "temperature", temperature_cases),
    "photo_rename": lambda g: python_task(g, "rename_photos.py", photo_cases),
    "merge_csv": lambda g: python_task(g, "merge_csv.py", merge_cases),
    "todo": lambda g: python_task(g, "todo.py", todo_cases),
    "expenses": lambda g: python_task(g, "expenses.py", expense_cases),
    "web_tip": web_tip,
    "web_homepage": web_homepage,
    "node_line_count": node_line_count,
    "fix_receipt": lambda g: python_task(g, "receipt.py", receipt_cases),
    "fix_duration": lambda g: rust_task(g, "duration", duration_cases),
}


def score(name, work, scratch, run, env, offline_dependencies=()):
    grade = Grade(work, scratch, run, env, offline_dependencies)
    GRADERS[name](grade)
    return grade.result()

