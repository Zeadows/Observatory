//! Real tools under the Linux limits, through the same checks the app makes. A tool that isn't
//! installed says "SKIPPED"; what ran is printed too (`cargo test sandbox -- --nocapture`).

use super::*;
use crate::dev::commands::process::platform;
use crate::dev::commands::run_readonly_git;
use std::io::Read;

/// Runs a test with the setting for other running programs off, then on.
fn off_and_on(test: fn()) {
    for on in [false, true] {
        eprintln!("blockServices: {on}");
        BLOCK_SERVICES.set(on);
        test();
    }
    BLOCK_SERVICES.set(false);
}

/// Runs `program` in `dir` and expects it to succeed. `None`: it isn't installed.
fn tool(dir: &Path, program: &str, args: &[&str]) -> Option<Output> {
    let folders = [dir.to_str().unwrap().to_owned()];
    let call = json!({"program": program, "args": args, "cwd": "."});
    let plan = match Plan::prepare(&folders, &call) {
        Ok(plan) => plan,
        Err(e) if e.contains("not found on PATH") => {
            eprintln!("SKIPPED: {program} is not installed");
            return None;
        }
        Err(e) => panic!("{program} {args:?}: {e}"),
    };
    let output = go(&plan);
    assert_eq!(
        output.details["exitCode"], 0,
        "{program} {args:?}: {}",
        output.model
    );
    assert_eq!(output.details["sandbox"]["writesLimited"], true);
    eprintln!("ran: {program} {}", args.join(" "));
    Some(output)
}

fn stdout(output: &Output) -> &str {
    output.details["stdout"].as_str().unwrap()
}

#[test]
fn cargo_builds_and_tests_offline() {
    off_and_on(cargo_works);
}

fn cargo_works() {
    if level_or_skip("cargo").is_none() {
        return;
    }
    let dir = TempDir::in_workspace();
    // A workspace of its own, so Cargo doesn't look further up.
    fs::write(
        dir.0.join("Cargo.toml"),
        "[workspace]\n[package]\nname = \"tiny\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::create_dir(dir.0.join("src")).unwrap();
    fs::write(
        dir.0.join("src/lib.rs"),
        r#"
#[test]
fn temporary_file() {
    let path = std::env::temp_dir().join("tiny");
    std::fs::write(&path, "x").unwrap();
    std::fs::remove_file(path).unwrap();
}
"#,
    )
    .unwrap();
    fs::write(
        dir.0.join("src/main.rs"),
        "fn main() { println!(\"built\"); }\n",
    )
    .unwrap();
    if tool(&dir.0, "cargo", &["build", "--offline"]).is_none() {
        return;
    }
    assert!(dir.0.join("target/debug/tiny").is_file());
    let tested = tool(&dir.0, "cargo", &["test", "--offline"]).unwrap();
    assert!(stdout(&tested).contains("1 passed"), "{}", tested.model);
}

#[test]
fn node_starts_programs_and_runs_its_tests() {
    off_and_on(node_works);
}

fn node_works() {
    if level_or_skip("node").is_none() {
        return;
    }
    let dir = TempDir::in_workspace();
    fs::write(
        dir.0.join("child.js"),
        r"
const { execFileSync, spawn } = require('node:child_process');
const out = execFileSync(process.execPath, ['-p', '6 * 7']).toString().trim();
console.log('read ' + out);
const child = spawn(process.execPath, ['-e', 'process.send(1)'], {
  stdio: ['ignore', 'inherit', 'inherit', 'ipc'],
});
child.on('message', (m) => console.log('message ' + m));
",
    )
    .unwrap();
    fs::write(
        dir.0.join("one.test.js"),
        r"
const test = require('node:test');
const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
test('temporary folder', () => { fs.mkdtempSync(path.join(os.tmpdir(), 'x-')); });
",
    )
    .unwrap();
    let Some(output) = tool(&dir.0, "node", &["child.js"]) else {
        return;
    };
    assert!(stdout(&output).contains("read 42"), "{}", output.model);
    assert!(stdout(&output).contains("message 1"), "{}", output.model);
    let tested = tool(&dir.0, "node", &["--test"]).unwrap();
    assert!(stdout(&tested).contains("pass 1"), "{}", tested.model);
}

#[test]
fn npm_runs_a_script() {
    off_and_on(npm_works);
}

fn npm_works() {
    if level_or_skip("npm").is_none() {
        return;
    }
    let dir = TempDir::in_workspace();
    fs::write(
        dir.0.join("package.json"),
        r#"{"name": "tiny", "version": "1.0.0", "scripts": {"test": "node -p 6*7"}}"#,
    )
    .unwrap();
    if let Some(output) = tool(&dir.0, "npm", &["test"]) {
        assert!(stdout(&output).contains("42"), "{}", output.model);
    }
}

#[test]
fn python_uses_temporary_files_processes_and_venv() {
    off_and_on(python_works);
}

fn python_works() {
    if level_or_skip("python").is_none() {
        return;
    }
    let dir = TempDir::in_workspace();
    fs::write(
        dir.0.join("work.py"),
        r"
import multiprocessing, os, subprocess, sys, tempfile

def double(n):
    return n * 2

if __name__ == '__main__':
    with tempfile.TemporaryDirectory() as d:
        open(os.path.join(d, 'x'), 'w').close()
    out = subprocess.run([sys.executable, '-c', 'print(6 * 7)'], capture_output=True, text=True)
    print('read', out.stdout.strip())
    with multiprocessing.Pool(2) as pool:
        print('pool', sum(pool.map(double, [1, 2, 3])))
    # These two reach their own helper over a local socket. `forkserver` is what Python starts
    # processes with by default since 3.14.
    def manager():
        with multiprocessing.Manager() as m:
            return list(m.list([1, 2]))
    def forkserver():
        p = multiprocessing.get_context('forkserver').Process(target=double, args=(1,))
        p.start()
        p.join()
        return p.exitcode
    for name, use in [('manager', manager), ('forkserver', forkserver)]:
        try:
            print(name, 'gave', use())
        except OSError as e:
            print(name, 'refused:', e)
",
    )
    .unwrap();
    let Some(output) = tool(&dir.0, "python3", &["work.py"]) else {
        return;
    };
    assert!(stdout(&output).contains("read 42"), "{}", output.model);
    assert!(stdout(&output).contains("pool 12"), "{}", output.model);
    // Why the setting is off by default. From Landlock ABI 9 it costs nothing.
    let refused = BLOCK_SERVICES.get() && landlock_abi().unwrap() as i32 <= 8;
    for (name, works) in [("manager", "gave [1, 2]"), ("forkserver", "gave 0")] {
        let expected = if refused {
            format!("{name} refused: [Errno 1] Operation not permitted")
        } else {
            format!("{name} {works}")
        };
        assert!(stdout(&output).contains(&expected), "{}", output.model);
    }
    tool(&dir.0, "python3", &["-m", "venv", "--without-pip", "plain"]);
    assert!(dir.0.join("plain/bin/python3").exists());
    let has = |module: &str| {
        Command::new("python3")
            .args(["-c", &format!("import {module}")])
            .output()
            .is_ok_and(|o| o.status.success())
    };
    if has("ensurepip") {
        tool(&dir.0, "python3", &["-m", "venv", "full"]);
        assert!(dir.0.join("full/bin/pip").exists());
    } else {
        eprintln!("SKIPPED: this Python can't add pip to a venv");
    }
    if has("pytest") {
        fs::write(
            dir.0.join("test_tmp.py"),
            "def test_tmp(tmp_path):\n    (tmp_path / 'x').write_text('x')\n",
        )
        .unwrap();
        let tested = tool(&dir.0, "python3", &["-m", "pytest", "-q", "test_tmp.py"]).unwrap();
        assert!(stdout(&tested).contains("1 passed"), "{}", tested.model);
    } else {
        eprintln!("SKIPPED: pytest is not installed");
    }
}

/// Sets a repository up without the launcher, which refuses to change repository settings.
fn git_repository(dir: &Path) -> bool {
    let git = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .is_ok_and(|o| o.status.success())
    };
    if !git(&["init", "-q", "--template="]) {
        eprintln!("SKIPPED: git is not installed");
        return false;
    }
    fs::write(dir.join("file.txt"), "one\n").unwrap();
    true
}

#[test]
fn git_commits_and_runs_a_hook() {
    off_and_on(git_works);
}

fn git_works() {
    use std::os::unix::fs::PermissionsExt;
    if level_or_skip("git").is_none() {
        return;
    }
    let dir = TempDir::in_workspace();
    if !git_repository(&dir.0) {
        return;
    }
    let config = dir.0.join(".git/config");
    let mut text = fs::read_to_string(&config).unwrap();
    text.push_str("[user]\nname = Test\nemail = test@example.invalid\n[commit]\ngpgSign = false\n");
    fs::write(config, text).unwrap();
    let hook = dir.0.join(".git/hooks/pre-commit");
    fs::create_dir_all(hook.parent().unwrap()).unwrap();
    fs::write(&hook, "#!/bin/sh\necho ran > hook-ran\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    tool(&dir.0, "git", &["add", "file.txt"]).unwrap();
    tool(&dir.0, "git", &["commit", "-m", "first"]).unwrap();
    assert!(dir.0.join("hook-ran").exists());
    fs::write(dir.0.join("file.txt"), "two\n").unwrap();
    let status = tool(&dir.0, "git", &["status", "--short"]).unwrap();
    assert!(stdout(&status).contains("M file.txt"), "{}", status.model);
    let diff = tool(&dir.0, "git", &["diff"]).unwrap();
    assert!(stdout(&diff).contains("+two"), "{}", diff.model);
}

/// Observatory's own Git calls may change nothing at all. A stand-in for Git tries to.
#[test]
fn read_only_git_gets_no_folder() {
    if level_or_skip("read-only git").is_none() {
        return;
    }
    let dir = TempDir::in_workspace();
    if !git_repository(&dir.0) {
        return;
    }
    let folders = [dir.0.to_str().unwrap().to_owned()];
    let call = json!({"program": "git", "args": ["status"], "cwd": "."});
    let plan = Plan::prepare(&folders, &call).unwrap();
    assert!(plan.readonly_git());
    let output = run_readonly_git(&plan, &limits(None), &CancelToken::new());
    assert_eq!(output.details["exitCode"], 0, "{}", output.model);
    let record = &output.details["sandbox"];
    assert_eq!(record["writesLimited"], true);
    assert_eq!(record["writable"], json!([]));
    assert_eq!(record["redirected"], json!([]));

    // The app refuses a Git from anywhere but the system's folders, so the stand-in is started one
    // step further down, with the same limits.
    let setup = super::super::prepare(&plan, true, false).unwrap();
    assert_eq!(&setup.report, record);
    let script = "for f in new file.txt /dev/shm/observatory-git \"$0\"; do\n  if (echo x >> \"$f\") 2>/dev/null; then echo \"changed $f\"; else echo held; fi\ndone\necho x > /dev/null && echo device\n";
    let programs = TempDir::in_workspace();
    let fake = programs.0.join("git.sh");
    fs::write(&fake, script).unwrap();
    let run = |setup: &super::super::Setup| {
        let mut command = Command::new("/bin/sh");
        command
            .arg(&fake)
            .env_clear()
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let folder = crate::win_fs::open_no_follow(&dir.0).unwrap();
        let (mut child, tree) = platform::spawn(command, &folder, setup).unwrap();
        // The pipes don't wait, so read them once it has ended.
        while !platform::exited(&mut child).unwrap() {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        drop(tree);
        let mut said = String::new();
        child
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut said)
            .unwrap();
        child.wait().unwrap();
        said
    };
    assert_eq!(run(&setup).trim(), "held\nheld\nheld\nheld\ndevice");
    assert!(!dir.0.join("new").exists());
    assert_eq!(fs::read_to_string(dir.0.join("file.txt")).unwrap(), "one\n");
    // The attempts are real: an ordinary command's limits let it write in the project.
    let ordinary = super::super::prepare(&plan, false, false).unwrap();
    assert!(run(&ordinary).starts_with("changed new\nchanged file.txt\n"));
    let _ = fs::remove_file("/dev/shm/observatory-git");
}

#[test]
fn a_shell_script_works_inside_and_fails_outside() {
    if level_or_skip("sh").is_none() {
        return;
    }
    let dir = TempDir::in_workspace();
    let outside = Outside::new();
    let script = r"
set -e
mkdir -p out
echo one > out/a
mv out/a out/b
tr a-z A-Z < out/b
echo note > /dev/stderr
if echo x > 'OUTSIDE/new' 2>/dev/null; then echo escaped; else echo held; fi
";
    let script = script.replace("OUTSIDE", outside.path().to_str().unwrap());
    fs::write(dir.0.join("build.sh"), script).unwrap();
    let output = tool(&dir.0, "sh", &["build.sh"]).unwrap();
    assert!(stdout(&output).contains("ONE\nheld"), "{}", output.model);
    assert!(!outside.path().join("new").exists());
}

#[test]
fn go_tests_with_its_cache_in_observatorys_folder() {
    off_and_on(go_works);
}

fn go_works() {
    if level_or_skip("go").is_none() {
        return;
    }
    let dir = TempDir::in_workspace();
    fs::write(dir.0.join("go.mod"), "module tiny\n\ngo 1.20\n").unwrap();
    fs::write(
        dir.0.join("tiny_test.go"),
        "package tiny\n\nimport \"testing\"\n\nfunc TestTemp(t *testing.T) { t.TempDir() }\n",
    )
    .unwrap();
    tool(&dir.0, "go", &["test"]);
}

/// Every major version installed builds one project. Before .NET 10 the first `dotnet` of an
/// account makes a lock in `/tmp`, which nothing can move, so that one fails; once NuGet's marker
/// is in the home folder it works.
#[test]
fn dotnet_builds_offline() {
    if level_or_skip("dotnet").is_none() {
        return;
    }
    let Ok(listed) = Command::new("dotnet").arg("--list-sdks").output() else {
        eprintln!("SKIPPED: dotnet is not installed");
        return;
    };
    // Lines like `8.0.428 [/usr/share/dotnet/sdk]`, oldest first: the last of each major.
    let mut sdks = BTreeMap::new();
    for line in String::from_utf8(listed.stdout).unwrap().lines() {
        let version = line.split(' ').next().unwrap();
        let major: u32 = version.split('.').next().unwrap().parse().unwrap();
        sdks.insert(major, version.to_owned());
    }
    assert!(!sdks.is_empty(), "dotnet has no SDK");
    let mut wrong = Vec::new();
    for (major, sdk) in &sdks {
        for used_before in [false, true] {
            let dir = TempDir::in_workspace();
            dotnet_project(&dir.0, "tiny", *major, &[]);
            pin_sdk(&dir.0, sdk);
            let output = dotnet(&dir.0, &["build"], used_before, 300);
            let built = dir.0.join(format!("bin/Debug/net{major}.0/tiny.dll"));
            let works = output.details["exitCode"] == 0 && built.is_file();
            let took = output.details["durationMs"].clone();
            eprintln!(
                "dotnet build, SDK {sdk}, used before: {used_before}, built: {works}, ms: {took}"
            );
            if works != (*major >= 10 || used_before) {
                wrong.push(format!("SDK {sdk}, {used_before}: {}", output.model));
            }
        }
    }
    // With local connections blocked, also only printed.
    let (major, sdk) = sdks.last_key_value().unwrap();
    let dir = TempDir::in_workspace();
    dotnet_project(&dir.0, "tiny", *major, &[]);
    pin_sdk(&dir.0, sdk);
    BLOCK_SERVICES.set(true);
    let output = dotnet(&dir.0, &["build"], true, 120);
    BLOCK_SERVICES.set(false);
    let works = output.details["exitCode"] == 0;
    eprintln!("dotnet build, SDK {sdk}, blockServices: true, built: {works}");
    if !works {
        eprintln!("{}", output.model);
    }
    // Several projects: one process builds them. More of them talk over sockets in `/tmp`, so
    // what happens without `-m:1` is only printed, for the design note.
    for args in [&["build", "app", "-m:1"][..], &["build", "app"]] {
        let dir = TempDir::in_workspace();
        pin_sdk(&dir.0, sdk);
        for name in ["one", "two"] {
            fs::create_dir(dir.0.join(name)).unwrap();
            dotnet_project(&dir.0.join(name), name, *major, &[]);
        }
        fs::create_dir(dir.0.join("app")).unwrap();
        dotnet_project(&dir.0.join("app"), "app", *major, &["one", "two"]);
        let output = dotnet(&dir.0, args, true, 120);
        let works = output.details["exitCode"] == 0;
        eprintln!("dotnet {}, three projects, built: {works}", args.join(" "));
        if !works {
            eprintln!("{}", output.model);
        }
        if !works && args.contains(&"-m:1") {
            wrong.push(format!("three projects: {}", output.model));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

fn pin_sdk(dir: &Path, sdk: &str) {
    let text = json!({"sdk": {"version": sdk, "rollForward": "disable"}});
    fs::write(dir.join("global.json"), text.to_string()).unwrap();
}

fn dotnet_project(dir: &Path, name: &str, major: u32, uses: &[&str]) {
    let references: String = uses
        .iter()
        .map(|n| format!("<ProjectReference Include=\"../{n}/{n}.csproj\" />"))
        .collect();
    fs::write(
        dir.join(format!("{name}.csproj")),
        format!(
            "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><OutputType>Exe</OutputType><TargetFramework>net{major}.0</TargetFramework></PropertyGroup><ItemGroup>{references}</ItemGroup></Project>\n"
        ),
    )
    .unwrap();
    let code = "System.Console.WriteLine(6 * 7);\n";
    fs::write(dir.join("Program.cs"), code).unwrap();
}

/// Runs `dotnet` for an account that has used it before, or never.
fn dotnet(dir: &Path, args: &[&str], used_before: bool, seconds: u64) -> Output {
    let user = TempDir::in_workspace();
    if used_before {
        let migrations = user.0.join(".local/share/NuGet/Migrations");
        fs::create_dir_all(&migrations).unwrap();
        fs::write(migrations.join("1"), "").unwrap();
    }
    let folders = [dir.to_str().unwrap().to_owned()];
    let call = json!({"program": "dotnet", "args": args, "cwd": "."});
    let mut plan = Plan::prepare(&folders, &call).unwrap();
    plan.env.retain(|(name, _)| *name != "HOME");
    plan.env.push(("HOME", user.0.clone().into_os_string()));
    run(
        &plan,
        &limits(Some(
            &json!({"seconds": seconds, "blockServices": BLOCK_SERVICES.get()}),
        )),
        &CancelToken::new(),
    )
}
