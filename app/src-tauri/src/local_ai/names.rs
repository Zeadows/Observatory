//! S8a: which model names a pull may ask Ollama for. A whitelist, checked in Rust whatever the
//! page did first (`js/setup/modelref.js` turns a pasted Hugging Face link into one of these
//! shapes and shows the result; this is the check that counts):
//!
//! - an Ollama library name: `name`, `name:tag` or `namespace/name[:tag]`, lowercase, e.g.
//!   `llama3.2:3b` or `library/qwen3:8b`;
//! - a Hugging Face GGUF repository: `hf.co/<user>/<repo>` with an optional `:<quant>`, e.g.
//!   `hf.co/example-org/Llama-3.2-3B-Instruct-GGUF:Q4_K_M` (`huggingface.co/` is accepted and
//!   written as `hf.co/`, Ollama's own short form).
//!
//! Anything else is refused: a scheme, a query, spaces, backslashes, `..`, extra path parts,
//! cloud models, over-long names. The name only ever goes into the JSON body of a loopback
//! request to Ollama; it is never given to a shell or used as a path.

/// The longest name accepted.
pub const MAX_NAME_CHARS: usize = 200;

const REFUSED: &str = "That isn't a model name Observatory can download. Use an Ollama name such as llama3.2:3b, or a Hugging Face model as hf.co/<user>/<repo>:<quant>.";
const CLOUD: &str =
    "Cloud models run on someone else's computer, so Observatory never downloads or uses them.";

/// `[first][rest]{0,max-1}`: the first character from `first`, the others from `rest`.
fn part(s: &str, max: usize, first: fn(u8) -> bool, rest: fn(u8) -> bool) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= max
        && first(b[0])
        && b[1..].iter().all(|&c| rest(c))
        && !s.contains("..")
        && !s.ends_with('.')
}

fn lower_first(c: u8) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit()
}
fn lower_rest(c: u8) -> bool {
    lower_first(c) || b"._-".contains(&c)
}
fn any_first(c: u8) -> bool {
    c.is_ascii_alphanumeric()
}
fn any_rest(c: u8) -> bool {
    any_first(c) || b"._-".contains(&c)
}

/// `name[:tag]` with the name part checked by `name_ok`.
fn with_tag(s: &str, name_ok: impl Fn(&str) -> bool) -> bool {
    match s.split_once(':') {
        Some((name, tag)) => name_ok(name) && part(tag, 64, any_first, any_rest),
        None => name_ok(s),
    }
}

fn hf_repo(s: &str) -> bool {
    let repo = |n: &str| part(n, 96, any_first, any_rest);
    with_tag(s, repo)
        || s.split_once(':').is_some_and(|(name, file)| {
            repo(name)
                && file.to_ascii_lowercase().ends_with(".gguf")
                && part(file, 128, any_first, any_rest)
        })
}

/// True for an Ollama cloud model name (`…:cloud`, `…-cloud`), which would run off this PC.
pub fn is_cloud(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower.ends_with("-cloud") || lower.ends_with(":cloud") || lower == "cloud"
}

/// Checks `input` and returns the name to pull (`huggingface.co/` shortened to `hf.co/`).
pub fn pull_name(input: &str) -> Result<String, String> {
    let name = input.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS || !name.is_ascii() {
        return Err(REFUSED.to_owned());
    }
    if is_cloud(name) {
        return Err(CLOUD.to_owned());
    }
    let hf_rest = ["hf.co/", "huggingface.co/"]
        .iter()
        .find_map(|p| name.strip_prefix(p));
    if let Some(rest) = hf_rest {
        let ok = match rest.split_once('/') {
            Some((user, repo_tag)) => part(user, 96, any_first, any_rest) && hf_repo(repo_tag),
            None => false,
        };
        return if ok {
            Ok(format!("hf.co/{rest}"))
        } else {
            Err(REFUSED.to_owned())
        };
    }
    let library = |n: &str| part(n, 80, lower_first, lower_rest);
    let ok = match name.split_once('/') {
        Some((namespace, rest)) => {
            part(namespace, 40, lower_first, lower_rest) && with_tag(rest, library)
        }
        None => with_tag(name, library),
    };
    if ok {
        Ok(name.to_owned())
    } else {
        Err(REFUSED.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_and_hugging_face_names_pass() {
        for (input, want) in [
            ("llama3.2:3b", "llama3.2:3b"),
            ("qwen3:8b", "qwen3:8b"),
            ("gemma3", "gemma3"),
            ("  gemma3:4b  ", "gemma3:4b"),
            ("library/qwen3:14b", "library/qwen3:14b"),
            ("example-org/qwen3-custom:8b", "example-org/qwen3-custom:8b"),
            ("deepseek-r1:1.5b", "deepseek-r1:1.5b"),
            (
                "qwen2.5-coder:7b-instruct-q4_K_M",
                "qwen2.5-coder:7b-instruct-q4_K_M",
            ),
            (
                "hf.co/example-org/Llama-3.2-3B-Instruct-GGUF:Q4_K_M",
                "hf.co/example-org/Llama-3.2-3B-Instruct-GGUF:Q4_K_M",
            ),
            (
                "huggingface.co/example-org/Gemma-4-E4B-GGUF:Q4_K_S",
                "hf.co/example-org/Gemma-4-E4B-GGUF:Q4_K_S",
            ),
            ("hf.co/unsloth/Qwen3-8B-GGUF", "hf.co/unsloth/Qwen3-8B-GGUF"),
            ("hf.co/user/repo:IQ2_XXS", "hf.co/user/repo:IQ2_XXS"),
        ] {
            assert_eq!(pull_name(input).as_deref(), Ok(want), "{input}");
        }
    }

    #[test]
    fn hostile_and_odd_inputs_are_refused() {
        let long = format!("a{}", "b".repeat(MAX_NAME_CHARS));
        for input in [
            "",
            "   ",
            "https://huggingface.co/example-org/x-GGUF",
            "http://127.0.0.1:11434/api/pull",
            "hf.co/example-org",
            "hf.co/example-org/",
            "hf.co//repo",
            "hf.co/example-org/x-GGUF/blob/main/x.gguf",
            "hf.co/../../etc/passwd",
            "hf.co/user/repo:Q4_K_M:extra",
            "hf.co/user/re po",
            "hf.co/user/repo?x=1",
            "hf.co/user/repo#x",
            "hf.co/-user/repo",
            "hf.co/user/repo.",
            "hf.co/user/re..po",
            "example.com/user/repo",
            "Llama3.2",
            "llama3.2:",
            ":3b",
            "a/b/c",
            "../llama",
            "llama\\3",
            "llama;calc.exe",
            "llama && del *",
            "llama|calc",
            "llama`whoami`",
            "$(calc)",
            "llama\"x",
            "llama'x",
            "llama\n3",
            "llama\u{0}",
            "lláma",
            "llama\u{202e}3",
            "C:\\models\\x.gguf",
            "file:///C:/x.gguf",
            "%APPDATA%",
            "-rf",
            ".hidden",
            &long,
        ] {
            assert!(pull_name(input).is_err(), "{input:?} should be refused");
        }
    }

    #[test]
    fn cloud_models_are_refused_with_their_own_reason() {
        for input in [
            "gpt-oss:120b-cloud",
            "qwen3-coder:480b-cloud",
            "kimi-k2:cloud",
        ] {
            assert_eq!(pull_name(input), Err(CLOUD.to_owned()), "{input}");
        }
    }
}
