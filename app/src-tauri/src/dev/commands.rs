//! H3 command preparation and explicit project rules. Process control is in the runner.
mod git_read;
mod process;
mod safety;
pub mod sandbox;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub use process::run;
pub use process::{run_checked, run_readonly_git};

use super::policy::{self, Allowed};
use crate::win_fs::Opened;
use observatory_chats::{JsonValue, Settings};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

pub const NAME: &str = "run_command";
pub const RULES: &str = "commandRules";
pub const LIMITS: &str = "commandLimits";
pub const MAX_RULES: usize = 40;
pub const LIMIT_FIELDS: [(&str, u64, u64); 3] = [
    ("seconds", 120, 300),
    ("outputBytes", 8192, 10240),
    ("perReply", 20, 20),
];

/// In [`LIMITS`]: whether a command may not connect to other running programs. Only Linux can
/// refuse that (`sandbox/linux.rs`). Off by default, because it stops tools that talk to their
/// own helpers the same way (Python's `multiprocessing` since 3.14, .NET builds).
pub const BLOCK_SERVICES: &str = "blockServices";

pub fn limits(value: Option<&Value>) -> Value {
    let fields = LIMIT_FIELDS.into_iter().map(|(key, default, max)| {
        let n = value
            .and_then(|v| v[key].as_u64())
            .filter(|n| (1..=max).contains(n));
        (key.to_owned(), Value::from(n.unwrap_or(default)))
    });
    let block = value.is_some_and(|v| v[BLOCK_SERVICES] == true);
    let block = (BLOCK_SERVICES.to_owned(), Value::Bool(block));
    Value::Object(fields.chain([block]).collect())
}

pub fn validate_limits(value: &Value) -> Result<Value, String> {
    if value.is_null() {
        return Ok(limits(None));
    }
    let obj = value
        .as_object()
        .ok_or("Command limits must be an object.")?;
    for (key, n) in obj {
        if key == BLOCK_SERVICES {
            if !n.is_boolean() {
                return Err(format!("{key} must be true or false."));
            }
            continue;
        }
        let (_, _, max) = LIMIT_FIELDS
            .iter()
            .find(|(k, _, _)| k == key)
            .ok_or_else(|| format!("Unknown command limit: {key}"))?;
        if !n.as_u64().is_some_and(|n| (1..=*max).contains(&n)) {
            return Err(format!("{key} must be a whole number from 1 to {max}."));
        }
    }
    Ok(limits(Some(value)))
}

pub fn settings_limits(s: &Settings) -> Value {
    limits(s.get(LIMITS).map(JsonValue::to_serde_json).as_ref())
}

pub fn definition() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": NAME,
            "description": "Run a program from PATH without a shell and get its exit code and output.",
            "parameters": {
                "type": "object",
                "properties": {
                    "program": {"type": "string", "description": "Executable name only, e.g. cargo"},
                    "args": {"type": "array", "items": {"type": "string"}, "description": "Separate arguments without the executable name, e.g. [\"test\", \"--offline\"]"},
                    "cwd": {"type": "string", "description": "Use \".\" for the project root, or give a folder inside the workspace"}
                },
                "required": ["program", "args", "cwd"]
            }
        }
    })
}

const ENV: &[&str] = &[
    "PATH",
    "SystemRoot",
    "WINDIR",
    "SystemDrive",
    "TEMP",
    "TMP",
    "TMPDIR",
    "HOME",
    "USERPROFILE",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "RUSTUP_HOME",
    "CARGO_HOME",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramW6432",
];

fn environment() -> Vec<(&'static str, OsString)> {
    let mut vars: Vec<_> = ENV
        .iter()
        .filter_map(|&key| std::env::var_os(key).map(|v| (key, v)))
        .collect();
    vars.push(("CARGO_NET_OFFLINE", "true".into()));
    vars.push(("NO_PROXY", "localhost,127.0.0.1,::1".into()));
    #[cfg(windows)]
    vars.push(("NoDefaultCurrentDirectoryInExePath", "1".into()));
    // Best effort for clients that honor proxies. Programs can ignore these settings.
    for key in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
        vars.push((key, "http://127.0.0.1:9".into()));
    }
    #[cfg(not(windows))]
    for key in ["http_proxy", "https_proxy", "all_proxy"] {
        vars.push((key, "http://127.0.0.1:9".into()));
    }
    #[cfg(not(windows))]
    vars.push(("no_proxy", "localhost,127.0.0.1,::1".into()));
    vars
}

/// H5: the fast Python check writes bytecode under the app's own temp folder, never into a
/// `__pycache__` folder in the project. Only that exact check gets the extra variable.
fn add_check_environment(program: &str, args: &[String], env: &mut Vec<(&'static str, OsString)>) {
    if safety::name(Path::new(program)).starts_with("python")
        && args.starts_with(&super::code_checks::PY_COMPILE.map(str::to_owned))
    {
        env.push((
            "PYTHONPYCACHEPREFIX",
            super::code_checks::pycache_prefix().into_os_string(),
        ));
    }
}

fn resolve_program(program: &str, path: &OsStr) -> Result<PathBuf, String> {
    if program.is_empty()
        || program.len() > 128
        || matches!(program, "." | "..")
        || !program
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._+-".contains(&c))
    {
        return Err("Give a program name from PATH without a folder or shell syntax.".into());
    }
    #[cfg(windows)]
    let executable_name = match Path::new(program).extension() {
        Some(ext) if ext.eq_ignore_ascii_case("exe") => program.to_owned(),
        Some(_) => return Err("Use a native .exe program. Batch files require a shell.".into()),
        None => format!("{program}.exe"),
    };
    #[cfg(windows)]
    let program = executable_name.as_str();
    for dir in std::env::split_paths(path).filter(|p| p.is_absolute()) {
        let candidate = dir.join(program);
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::PermissionsExt;
            if !candidate
                .metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            {
                continue;
            }
        }
        if let Ok(real) = candidate.canonicalize()
            && (!cfg!(windows)
                || real
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")))
            && real.is_file()
            && real
                .to_str()
                .is_some_and(|p| p.len() <= 1200 && !p.chars().any(char::is_control))
        {
            // Resolve the PATH directory, but preserve the entry name. Multicall tools such
            // as rustup dispatch using argv[0] (cargo.exe is often a link to rustup.exe).
            let entry = dir
                .canonicalize()
                .map_err(|e| format!("Could not resolve PATH directory: {e}"))?
                .join(program);
            return Ok(entry);
        }
    }
    Err(format!("Program {program} was not found on PATH."))
}

/// A command as plain text, the way the model and the person read it. Arguments with spaces or
/// no text are quoted, so a single argument like `node run-tests.mjs` stays visible as one.
pub fn describe(command: &Value) -> String {
    let word = |text: &str| {
        if text.is_empty() || text.contains(char::is_whitespace) || text.contains('"') {
            format!("{text:?}")
        } else {
            text.to_owned()
        }
    };
    let mut parts = vec![word(command["program"].as_str().unwrap_or_default())];
    parts.extend(
        command["args"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(word),
    );
    let mut text = parts.join(" ");
    if let Some(cwd) = command["cwd"].as_str() {
        text.push_str(&format!(" (in {cwd})"));
    }
    text
}

/// Correct only known argv forms. The result still goes through regular command checks.
pub fn preflight(folders: &[String], args: Value) -> Value {
    let Some(program) = args["program"].as_str() else {
        return args;
    };
    let Some(mut argv) = args["args"]
        .as_array()
        .and_then(|items| items.iter().map(Value::as_str).collect::<Option<Vec<_>>>())
    else {
        return args;
    };
    if program.is_empty() || program.contains(['/', '\\', ':']) {
        return args;
    }
    let bare = program.strip_suffix(".exe").unwrap_or(program);
    if argv
        .first()
        .is_some_and(|arg| *arg == program || arg.strip_suffix(".exe").unwrap_or(arg) == bare)
    {
        argv.remove(0);
        // `python python` has nothing left to run. Leave it for the regular checks to refuse.
        if argv.is_empty() {
            return args;
        }
    }
    if bare == "python" && argv.first() == Some(&"pytest") {
        argv.insert(0, "-m");
    }
    if bare == "cargo" && argv.first() == Some(&"test") {
        let mut cargo = vec!["test"];
        let mut libtest = Vec::new();
        let mut separated = false;
        for arg in argv.into_iter().skip(1) {
            match (separated, arg) {
                (false, "--") => separated = true,
                (false, "-- --include-ignored") => {
                    separated = true;
                    libtest.push("--include-ignored");
                }
                (false, "-- --ignored") => {
                    separated = true;
                    libtest.push("--ignored");
                }
                (false, "--include-ignored" | "--ignored") => libtest.push(arg),
                (false, _) => cargo.push(arg),
                (true, _) => libtest.push(arg),
            }
        }
        if separated || !libtest.is_empty() {
            cargo.push("--");
            cargo.extend(libtest);
        }
        argv = cargo;
    }
    let argv = json!(argv);
    let cwd = args["cwd"].as_str().and_then(|cwd| {
        policy::redundant_root(folders, cwd, policy::PathTarget::Folder)
            .ok()
            .flatten()
    });
    let mut args = args;
    args["args"] = argv;
    if let Some(cwd) = cwd {
        args["cwd"] = json!(cwd.abs);
    }
    args
}

pub fn working_folder(folders: &[String], args: &Value) -> Result<Allowed, String> {
    let cwd = args["cwd"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("Give the working folder as text.")?;
    let place = policy::resolve_allowed(folders, cwd).map_err(|e| {
        format!(
            "{} Use `.` for the workspace root, or give an existing workspace folder.",
            e.0
        )
    })?;
    if std::fs::symlink_metadata(&place.abs).is_ok_and(|metadata| !metadata.is_dir()) {
        return Err("The working path must be a folder. Use `.` for the workspace root.".into());
    }
    Ok(place)
}

fn checked_folder(place: &Allowed) -> Result<Opened, String> {
    let folder =
        policy::open_allowed(place).map_err(|e| format!("Could not open working folder: {e:?}"))?;
    if !folder.dir {
        return Err("The working path must be a folder.".into());
    }
    Ok(folder)
}

pub struct Plan {
    pub program: String,
    pub executable: PathBuf,
    target: PathBuf,
    pub args: Vec<String>,
    pub place: Allowed,
    /// The workspace folders the command may change where the system can hold it to them
    /// (`sandbox.rs`). Always read with `place.root`, which it starts in.
    folders: Vec<PathBuf>,
    /// Asked for by a model on another computer.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    remote: bool,
    env: Vec<(&'static str, OsString)>,
}

impl Plan {
    pub fn prepare(folders: &[String], args: &Value) -> Result<Self, String> {
        let obj = args
            .as_object()
            .ok_or("Give the command as a JSON object.")?;
        if obj.len() != 3 {
            return Err("Give only program, args and cwd.".into());
        }
        let program = args["program"]
            .as_str()
            .ok_or("Give a program name as text.")?;
        let args_list: Vec<String> = serde_json::from_value(args["args"].clone())
            .map_err(|_| "Give args as a list of separate strings.")?;
        if !valid_args(&args_list) {
            return Err(
                "Arguments must fit in 2,048 bytes and 64 items, with no control or invisible format characters."
                    .into(),
            );
        }
        if let Some(reason) = safety::forbidden(&safety::name(Path::new(program)), &args_list) {
            return Err(reason.into());
        }
        let place = working_folder(folders, args)?;
        if [&place.abs, &place.root]
            .iter()
            .any(|p| !p.to_str().is_some_and(|s| s.len() <= 1200))
        {
            return Err("The command's working folder path is too long.".into());
        }
        checked_folder(&place)?;
        let mut env = environment();
        add_check_environment(program, &args_list, &mut env);
        let path = env
            .iter()
            .find(|(k, _)| *k == "PATH")
            .ok_or("PATH is unavailable.")?;
        let executable = resolve_program(program, &path.1)?;
        let target = executable
            .canonicalize()
            .map_err(|e| format!("Could not resolve the executable: {e}"))?;
        let plan = Self {
            program: program.to_owned(),
            executable,
            target,
            args: args_list,
            place,
            folders: folders.iter().map(PathBuf::from).collect(),
            remote: false,
            env,
        };
        safety::validate(&plan)?;
        Ok(plan)
    }

    /// The same command, held to the workspace as it is now: a folder that left while the
    /// command waited for an answer is no longer one it may change.
    /// `remote`: a model on another computer asked for it.
    pub fn within(mut self, folders: &[String], remote: bool) -> Self {
        self.remote = remote;
        self.folders = folders.iter().map(PathBuf::from).collect();
        self
    }

    pub fn requires_approval(&self) -> bool {
        [&self.executable, &self.target, Path::new(&self.program)]
            .into_iter()
            .any(|path| safety::needs_inline_approval(path, &self.args))
    }

    /// Exact offline project tasks. A workspace executable never inherits this trust.
    pub fn project_check(&self) -> Option<(&'static str, PathBuf)> {
        if !self.trusted_launcher() {
            return None;
        }
        self.project_runner(&safety::name(&self.executable))
    }

    /// A quick check that only reads source files and runs none of the project
    /// (`code_checks.rs`). It gets no caches kept from earlier commands, so nothing planted
    /// there can run in it.
    #[cfg(target_os = "linux")]
    fn syntax_check(&self) -> bool {
        let program = safety::name(&self.executable);
        program.starts_with("python")
            && self
                .args
                .starts_with(&super::code_checks::PY_COMPILE.map(str::to_owned))
            || program == "node" && self.args.first().is_some_and(|arg| arg == "--check")
    }

    /// The runner a recognised task is trusted under, and its project folder. Each runner is
    /// trusted separately: `javascript` (`node --check <file>`, a syntax check) never grants
    /// `node` (`node --test`, which runs the project's tests), nor the other way round.
    fn project_runner(&self, program: &str) -> Option<(&'static str, PathBuf)> {
        let args: Vec<_> = self.args.iter().map(String::as_str).collect();
        let (runner, manifests): (&str, &[&str]) = match (program, args.as_slice()) {
            ("cargo", ["test" | "build" | "check", "--offline"])
            | ("cargo", ["test" | "build" | "check", "--locked", "--offline"]) => {
                ("cargo", &["Cargo.toml"])
            }
            ("node", [script, "--noEmit", "--pretty", "false"])
                if *script == super::code_checks::LOCAL_TSC
                    && super::code_checks::plain_file(
                        &self.place.root,
                        &self.place.abs.join(script),
                    ) =>
            {
                ("typescript", &["tsconfig.json"])
            }
            ("node", ["--check", file])
                if super::code_checks::source_file(
                    &self.place.root,
                    &self.place.abs,
                    file,
                    &["js", "mjs", "cjs"],
                ) =>
            {
                ("javascript", &["package.json"])
            }
            (program, ["-P", "-s", "-S", "-m", "py_compile", files @ ..])
                if program.starts_with("python")
                    && !files.is_empty()
                    && files.iter().all(|file| {
                        super::code_checks::source_file(
                            &self.place.root,
                            &self.place.abs,
                            file,
                            &["py"],
                        )
                    }) =>
            {
                ("python", super::code_checks::PYTHON_MANIFESTS)
            }
            ("npm", ["test"] | ["run", "test" | "build"]) => ("npm", &["package.json"]),
            ("pnpm", ["test"] | ["run", "test" | "build"]) => ("pnpm", &["package.json"]),
            ("yarn", ["test"] | ["run", "test" | "build"]) => ("yarn", &["package.json"]),
            ("pytest", []) => (
                "pytest",
                &["pytest.ini", "pyproject.toml", "setup.cfg", "tox.ini"],
            ),
            ("node", ["--test"]) => ("node", &["package.json"]),
            ("go", ["test" | "build"] | ["test" | "build", "./..."]) => ("go", &["go.mod"]),
            ("dotnet", ["test" | "build", "--no-restore"]) => ("dotnet", &[]),
            ("gradle", ["--offline", "test" | "build"]) => {
                ("gradle", &["settings.gradle", "settings.gradle.kts"])
            }
            ("mvn", ["-o", "test" | "package"]) => ("mvn", &["pom.xml"]),
            ("make", ["test" | "build"]) => ("make", &["GNUmakefile", "makefile", "Makefile"]),
            (
                program,
                ["-m", "pytest"]
                | ["-m", "pytest", "-q"]
                | ["-m", "pytest", "-q", "-p", "no:cacheprovider"],
            ) if program.starts_with("python") => (
                "pytest",
                &["pytest.ini", "pyproject.toml", "setup.cfg", "tox.ini"],
            ),
            (program, ["-m", "unittest", "discover", "-s", "tests"])
                if program.starts_with("python") =>
            {
                ("unittest", &["pyproject.toml", "setup.cfg"])
            }
            _ => return None,
        };
        // Only grant persistent trust when a project boundary is explicit at the cwd.
        // Runners that can search above the cwd must never inherit a workspace-root grant.
        let folders = [self.place.root.to_str()?.to_owned()];
        let at = &self.place.abs;
        let is_manifest = |path: &Path| {
            policy::resolve_allowed(&folders, path.to_str().unwrap_or_default())
                .ok()
                .and_then(|place| policy::open_allowed(&place).ok())
                .is_some_and(|opened| !opened.dir && opened.links == 1)
        };
        let found = if runner == "dotnet" {
            std::fs::read_dir(at)
                .ok()?
                .filter_map(Result::ok)
                .any(|entry| {
                    entry
                        .path()
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| {
                            matches!(ext, "sln" | "slnx" | "csproj" | "fsproj" | "vbproj")
                        })
                        && is_manifest(&entry.path())
                })
        } else {
            manifests.iter().any(|name| is_manifest(&at.join(name)))
        };
        found
            .then(|| at.canonicalize().ok().map(|path| (runner, path)))
            .flatten()
    }

    fn trusted_launcher(&self) -> bool {
        let paths = [&self.executable, &self.target];
        if paths
            .iter()
            .any(|path| policy::is_within(path, &self.place.root))
        {
            return false;
        }
        let mut roots: Vec<PathBuf> = Vec::new();
        #[cfg(windows)]
        for var in [
            "SystemRoot",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramW6432",
        ] {
            roots.extend(std::env::var_os(var).map(PathBuf::from));
        }
        #[cfg(windows)]
        if let Some(path) = std::env::var_os("LOCALAPPDATA") {
            roots.push(PathBuf::from(path).join("Programs").join("Python"));
        }
        #[cfg(not(windows))]
        roots.extend(["/usr/bin", "/usr/local/bin", "/bin"].map(PathBuf::from));
        if safety::name(&self.executable) == "cargo" {
            if let Some(path) = std::env::var_os("CARGO_HOME") {
                roots.push(PathBuf::from(path).join("bin"));
            }
            let home_var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
            if let Some(path) = std::env::var_os(home_var) {
                roots.push(PathBuf::from(path).join(".cargo").join("bin"));
            }
        }
        let roots: Vec<_> = roots.iter().filter_map(|p| p.canonicalize().ok()).collect();
        paths
            .iter()
            .all(|path| roots.iter().any(|root| policy::is_within(path, root)))
    }

    pub fn readonly_git(&self) -> bool {
        git_read::arguments(self).is_some()
    }

    pub fn auto_ask(&self) -> bool {
        safety::auto_ask(&safety::name(&self.executable), &self.args)
            || safety::auto_ask(&safety::name(&self.target), &self.args)
    }

    pub fn details(&self) -> Value {
        json!({
            "program": self.program, "executable": self.executable, "target": self.target, "args": self.args,
            "cwd": self.place.abs, "project": self.place.root,
            "environment": self.env.iter().map(|(name, _)| name).collect::<Vec<_>>()
        })
    }
}

pub(super) fn valid_args(args: &[String]) -> bool {
    args.len() <= 64
        && args.iter().map(String::len).sum::<usize>() <= 2048
        && !args
            .iter()
            .any(|s| s.chars().any(|c| c.is_control() || is_format(c)))
}

// Unicode General Category Cf, including bidi controls and zero-width format characters.
fn is_format(c: char) -> bool {
    matches!(c,
        '\u{00ad}' | '\u{0600}'..='\u{0605}' | '\u{061c}' | '\u{06dd}' | '\u{070f}'
        | '\u{0890}'..='\u{0891}' | '\u{08e2}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
        | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}'
        | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{110bd}' | '\u{110cd}'
        | '\u{13430}'..='\u{1343f}' | '\u{1bca0}'..='\u{1bca3}'
        | '\u{1d173}'..='\u{1d17a}' | '\u{e0001}' | '\u{e0020}'..='\u{e007f}'
    )
}

fn same_executable(left: &Path, right: &Path) -> bool {
    #[cfg(windows)]
    {
        use crate::data::folders::explorer_path;
        policy::key(Path::new(&explorer_path(left)))
            == policy::key(Path::new(&explorer_path(right)))
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Rule {
    pub project: String,
    pub executable: String,
    pub arg_prefix: Vec<String>,
}

impl Rule {
    fn valid(&self) -> bool {
        let exe = Path::new(&self.executable);
        Path::new(&self.project).is_absolute()
            && self.project.len() <= 4000
            && !self.project.chars().any(char::is_control)
            && exe.is_absolute()
            && self.executable.len() <= 4000
            && !self.executable.chars().any(char::is_control)
            && !is_shell(exe)
            && !inline_code(exe, &self.arg_prefix)
            && valid_args(&self.arg_prefix)
    }

    pub fn matches(&self, plan: &Plan) -> bool {
        let path = Path::new(&self.executable);
        same_executable(path, &plan.executable)
            && policy::key(Path::new(&self.project)) == policy::key(&plan.place.root)
            && plan.args.starts_with(&self.arg_prefix)
            && [path, &plan.target, Path::new(&plan.program)]
                .into_iter()
                .all(|exe| {
                    !is_shell(exe)
                        && !inline_code(exe, &plan.args)
                        && !changes_command_scope(exe, &plan.args)
                })
            && args_stay_in_project(plan)
    }
}

fn program_name(path: &Path) -> String {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    name.strip_suffix(".exe").unwrap_or(&name).to_owned()
}

/// Inline interpreter switches and launcher subcommands always need a fresh approval.
pub(crate) fn inline_code(path: &Path, args: &[String]) -> bool {
    let name = program_name(path);
    let has = |word: &str| args.iter().any(|arg| arg == word);
    let short = |switches: &[char]| {
        args.iter().any(|arg| {
            arg.strip_prefix('-')
                .is_some_and(|flags| !flags.starts_with('-') && flags.contains(switches))
        })
    };
    match name.as_str() {
        "node" | "nodejs" => args.iter().enumerate().any(|(i, arg)| {
            let (flag, value) = arg
                .split_once('=')
                .map_or((arg.as_str(), None), |(flag, value)| (flag, Some(value)));
            matches!(flag, "--eval" | "--print")
                || flag
                    .strip_prefix('-')
                    .is_some_and(|flags| flags.starts_with(['e', 'p']))
                || flag == "--import"
                    && value
                        .or_else(|| args.get(i + 1).map(String::as_str))
                        .is_some_and(|module| {
                            module
                                .get(..5)
                                .is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:"))
                        })
        }),
        "ruby" => short(&['e']),
        "perl" => short(&['e', 'E']),
        "php" => short(&['r']),
        "deno" => has("eval"),
        "uv" | "poetry" | "pipx" => has("run"),
        "pnpm" | "yarn" => has("dlx"),
        "npx" | "bunx" => true,
        _ => {
            let family =
                name.trim_end_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | 't' | 'w'));
            matches!(family, "python" | "pypy" | "py")
                && args.iter().any(|arg| {
                    arg.strip_prefix('-').is_some_and(|flags| {
                        !flags.starts_with('-')
                            && flags
                                .chars()
                                .take_while(|c| !matches!(c, 'm' | 'W' | 'X'))
                                .any(|c| c == 'c')
                    })
                })
        }
    }
}

fn changes_command_scope(path: &Path, args: &[String]) -> bool {
    match program_name(path).as_str() {
        "cargo" => args.iter().any(|arg| {
            arg.starts_with('+')
                || arg.starts_with("-Z")
                || arg == "--config"
                || arg.starts_with("--config=")
        }),
        "npm" | "pnpm" | "yarn" => args.iter().any(|arg| {
            let flag = arg.split_once('=').map_or(arg.as_str(), |(flag, _)| flag);
            matches!(
                flag,
                "--" | "--prefix" | "--dir" | "--cwd" | "--workspace-root"
            ) || flag.starts_with("-C")
                || flag.len() > 2 && (flag.starts_with("-w") || flag.starts_with("-F"))
        }),
        _ => false,
    }
}

fn args_stay_in_project(plan: &Plan) -> bool {
    plan.args.iter().enumerate().all(|(i, arg)| {
        let (flag, candidate) = if arg.starts_with('-') {
            arg.split_once('=').unwrap_or(("", arg))
        } else {
            ("", arg.as_str())
        };
        let path = Path::new(candidate);
        let explicit_path = i.checked_sub(1).is_some_and(|prev| {
            matches!(
                plan.args[prev].as_str(),
                "--manifest-path" | "--target-dir" | "--workspace" | "-w" | "--filter" | "-F"
            )
        }) || matches!(
            flag,
            "--manifest-path" | "--target-dir" | "--workspace" | "-w" | "--filter" | "-F"
        );
        if !explicit_path
            && !path.has_root()
            && !matches!(
                path.components().next(),
                Some(std::path::Component::Prefix(_))
            )
            && !path
                .components()
                .any(|part| part == std::path::Component::ParentDir)
            && !candidate.contains('/')
            && !(cfg!(windows) && candidate.contains('\\'))
        {
            return true;
        }
        // A drive-relative Windows path depends on the child's per-drive working directory.
        if matches!(
            path.components().next(),
            Some(std::path::Component::Prefix(_))
        ) && !path.is_absolute()
        {
            return false;
        }
        let joined = plan.place.abs.join(path);
        if !policy::is_within(&joined, &plan.place.root) {
            return false;
        }
        // New output files may not exist. Check the nearest existing ancestor, so a link
        // inside the project cannot make an outside path look eligible for saved approval.
        joined
            .ancestors()
            .find_map(|ancestor| match ancestor.canonicalize() {
                Ok(real) => Some(policy::is_within(
                    Path::new(&crate::data::folders::explorer_path(&real)),
                    &plan.place.root,
                )),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound && !ancestor.is_symlink() => {
                    None
                }
                Err(_) => Some(false),
            })
            .unwrap_or(false)
    })
}

fn is_shell(path: &Path) -> bool {
    let name = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    matches!(
        name.as_str(),
        "cmd"
            | "powershell"
            | "pwsh"
            | "sh"
            | "bash"
            | "dash"
            | "ash"
            | "busybox"
            | "zsh"
            | "fish"
            | "ksh"
            | "csh"
            | "tcsh"
            | "nu"
            | "wsl"
    )
}

pub fn rules(s: &Settings) -> Vec<Rule> {
    s.get(RULES)
        .and_then(JsonValue::as_array)
        .into_iter()
        .flatten()
        .take(MAX_RULES)
        .filter_map(|v| serde_json::from_value::<Rule>(v.to_serde_json()).ok())
        .filter(Rule::valid)
        .collect()
}

pub fn check_rules(value: Value, resolve_names: bool) -> Result<Vec<Rule>, String> {
    let mut list: Vec<Rule> = serde_json::from_value(value)
        .map_err(|_| "Give command rules with a project, executable and argument prefix.")?;
    if list.len() > MAX_RULES {
        return Err(format!("Use at most {MAX_RULES} command approvals."));
    }
    if resolve_names && list.iter().any(|r| !Path::new(&r.executable).is_absolute()) {
        let path = std::env::var_os("PATH").ok_or("PATH is unavailable.")?;
        for rule in &mut list {
            if !Path::new(&rule.executable).is_absolute() {
                if is_shell(Path::new(&rule.executable)) {
                    return Err("Shell rules are unavailable.".into());
                }
                rule.executable = resolve_program(&rule.executable, &path)?
                    .to_string_lossy()
                    .into_owned();
            }
        }
    }
    if list.iter().any(|r| !r.valid()) {
        return Err("Use full local project and executable paths and valid argument lists. Shell and inline code rules are unavailable.".into());
    }
    Ok(list)
}

pub fn resolve_rule(rule: &Rule, folders: &[String]) -> Result<(), String> {
    let project = working_folder(folders, &json!({ "cwd": rule.project }))?;
    checked_folder(&project)?;
    // Use the workspace root associated with the call, so overlapping roots can't grant
    // authority over a different project.
    if policy::key(&project.abs) != policy::key(&project.root) {
        return Err("Choose a workspace folder as the project.".into());
    }
    let exe = Path::new(&rule.executable);
    let canonical_parent = exe.parent().and_then(|p| p.canonicalize().ok());
    if !exe.is_file()
        || !canonical_parent
            .as_deref()
            .zip(exe.parent())
            .is_some_and(|(real, parent)| same_executable(real, parent))
        || exe.canonicalize().map_or(true, |path| {
            is_shell(&path) || inline_code(&path, &rule.arg_prefix)
        })
    {
        return Err("Use the resolved executable path shown on the command card.".into());
    }
    Ok(())
}
