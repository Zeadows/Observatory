//! Opening a link from a reply in the default browser (`open_external`).
//!
//! A model's reply is untrusted text, so the address is checked strictly before anything is
//! started: `http` or `https` only, at most [`MAX_URL_CHARS`], printable ASCII only (the page
//! sends `URL.href`, which is already percent-encoded and punycoded), no quotes, spaces,
//! backslashes or other characters URLs never need raw, no user name or password before the
//! host, a real host, a valid port and valid `%xx` escapes.
//!
//! The browser is started without any shell: `explorer.exe` from the Windows folder, with the
//! address as its one argument (`std::process::Command`, no `cmd /c start`). Explorer splits
//! its arguments at commas, so commas are sent as `%2C`.
//!
//! S9, Linux: the same checks, then `xdg-open` by its absolute path (`/usr/bin/xdg-open`, else
//! `/bin/xdg-open`; never looked up on `PATH`), again with the address as its one argument and
//! no shell. Inside the AppImage, the variables the AppImage sets for its own bundled libraries
//! are removed first so the browser starts with the system's.

/// The longest address the app will open.
pub const MAX_URL_CHARS: usize = 2000;

const NOT_WEB: &str = "Only web links (http or https) can be opened";
const TOO_LONG: &str = "That link is too long to open (max 2,000 characters)";
const UNSAFE: &str = "That link has characters that can't be opened safely";
const INVALID: &str = "That link is not a valid web address";

/// Characters a URL may contain outside the host: RFC 3986's unreserved and reserved sets plus
/// `%`, minus the apostrophe.
fn url_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&()*+,;=%".contains(&c)
}

fn is_host_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 63
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && !label.starts_with('-')
        && !label.ends_with('-')
}

fn check_port(port: &str) -> Result<(), &'static str> {
    let ok = !port.is_empty()
        && port.len() <= 5
        && port.bytes().all(|b| b.is_ascii_digit())
        && port.parse::<u32>().is_ok_and(|p| p <= 65_535);
    if ok { Ok(()) } else { Err(INVALID) }
}

fn check_authority(authority: &str) -> Result<(), &'static str> {
    if authority.is_empty() || authority.contains('@') {
        return Err(INVALID);
    }
    if let Some(rest) = authority.strip_prefix('[') {
        // An IPv6 address: [hex:hex::...], optionally followed by :port.
        let Some((ip, after)) = rest.split_once(']') else {
            return Err(INVALID);
        };
        let ip_ok = ip.contains(':')
            && ip
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.');
        if !ip_ok {
            return Err(INVALID);
        }
        return match after {
            "" => Ok(()),
            _ => check_port(after.strip_prefix(':').ok_or(INVALID)?),
        };
    }
    let (host, port) = match authority.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (authority, None),
    };
    if host.len() > 253 || !host.split('.').all(is_host_label) {
        return Err(INVALID);
    }
    port.map_or(Ok(()), check_port)
}

/// Checks a link from a reply. Returns it unchanged when it may be opened.
pub fn check_external_url(url: &str) -> Result<String, String> {
    check(url).map(str::to_owned).map_err(str::to_owned)
}

fn check(url: &str) -> Result<&str, &'static str> {
    if url.chars().count() > MAX_URL_CHARS {
        return Err(TOO_LONG);
    }
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &url[8..]
    } else if lower.starts_with("http://") {
        &url[7..]
    } else {
        return Err(NOT_WEB);
    };
    // Control characters, spaces, quotes, backslashes, <>^`{|} and anything beyond ASCII.
    if !url.bytes().all(|b| b.is_ascii_graphic()) || !rest.bytes().all(url_char) {
        return Err(UNSAFE);
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    check_authority(authority)?;
    if tail.matches('#').count() > 1 {
        return Err(INVALID);
    }
    let bytes = tail.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'%'
            && !(bytes.get(i + 1).is_some_and(u8::is_ascii_hexdigit)
                && bytes.get(i + 2).is_some_and(u8::is_ascii_hexdigit))
        {
            return Err(INVALID);
        }
    }
    Ok(url)
}

/// The argument given to Explorer: commas escaped, since Explorer treats them as separators.
pub fn explorer_argument(checked: &str) -> String {
    checked.replace(',', "%2C")
}

/// Opens a checked link in the default browser. Returns once the browser has been asked.
pub fn open_external(url: &str) -> Result<(), String> {
    let checked = check_external_url(url)?;
    launch(&explorer_argument(&checked))
}

fn launch(arg: &str) -> Result<(), String> {
    launch_explorer(arg).map_err(|e| format!("Could not open the browser: {e}"))
}

/// Starts the Windows folder's own `explorer.exe` (never one found beside the app or on PATH)
/// with `arg` as its one argument, without a shell. Also used by `data/folders.rs`.
#[cfg(windows)]
pub fn launch_explorer(arg: &str) -> std::io::Result<()> {
    let windows = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
    std::process::Command::new(windows.join("explorer.exe"))
        .arg(arg)
        .spawn()
        .map(drop)
}

/// S9, Linux: `xdg-open` by its absolute path (never one found on PATH or beside the app), with
/// `arg` (a checked web address or an allowed folder) as its one argument, without a shell.
/// It is not one of Observatory's supervised children: the browser or file manager it opens
/// belongs to the owner and must keep running after Observatory closes. A thread waits for it
/// so it never stays behind as a finished process. Inside the AppImage, the variables that point
/// at the AppImage's own libraries are removed for it, so the owner's programs use their own.
#[cfg(target_os = "linux")]
pub fn launch_explorer(arg: &str) -> std::io::Result<()> {
    use std::process::{Command, Stdio};
    let tool = XDG_OPEN
        .iter()
        .map(std::path::Path::new)
        .find(|p| p.is_file())
        .ok_or_else(|| {
            std::io::Error::other("xdg-open was not found (it comes with the xdg-utils package)")
        })?;
    let mut command = Command::new(tool);
    command
        .arg(arg)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if std::env::var_os("APPIMAGE").is_some() {
        for var in APPIMAGE_ONLY_VARS {
            command.env_remove(var);
        }
    }
    let mut child = command.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Where `xdg-open` is on Linux systems, in order.
#[cfg(target_os = "linux")]
const XDG_OPEN: [&str; 2] = ["/usr/bin/xdg-open", "/bin/xdg-open"];

/// Variables the AppImage's start-up script sets for its own bundled GTK libraries.
#[cfg(target_os = "linux")]
const APPIMAGE_ONLY_VARS: [&str; 8] = [
    "LD_LIBRARY_PATH",
    "LD_PRELOAD",
    "GTK_PATH",
    "GTK_DATA_PREFIX",
    "GTK_EXE_PREFIX",
    "GTK_IM_MODULE_FILE",
    "GDK_PIXBUF_MODULE_FILE",
    "GIO_MODULE_DIR",
];

#[cfg(not(any(windows, target_os = "linux")))]
pub fn launch_explorer(_arg: &str) -> std::io::Result<()> {
    Err(std::io::Error::other("only available on Windows and Linux"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_links_pass_unchanged() {
        for ok in [
            "https://example.com",
            "https://example.com/",
            "http://localhost:11434/",
            "HTTPS://Example.com/a/b?c=1&d=2#top",
            "https://doc.rust-lang.org/book/ch04-01-what-is-ownership.html",
            "https://en.wikipedia.org/wiki/Rust_(programming_language)",
            "https://xn--bcher-kva.example/%C3%BC?q=a+b",
            "http://127.0.0.1:8080/x",
            "http://[::1]:3000/",
            "https://[2001:db8::1]/",
            "https://a.b/path;p=1/x,y?q=[1]&r=*~$!",
            "https://example.com:65535",
        ] {
            assert_eq!(check_external_url(ok).as_deref(), Ok(ok), "{ok}");
        }
    }

    #[test]
    fn other_schemes_are_refused() {
        for bad in [
            "javascript:alert(1)",
            "file:///C:/Windows/System32/calc.exe",
            "ms-settings:privacy",
            "mailto:a@b.c",
            "data:text/html,hi",
            "ftp://example.com",
            "//example.com",
            "example.com",
            "C:\\Windows\\System32\\calc.exe",
            "",
            "https:/example.com",
            "httpx://example.com",
            " https://example.com",
        ] {
            assert_eq!(check_external_url(bad), Err(NOT_WEB.to_owned()), "{bad}");
        }
    }

    #[test]
    fn unsafe_characters_are_refused() {
        for bad in [
            "https://example.com/a b",
            "https://example.com/\"onload",
            "https://example.com/it's",
            "https://example.com/\t",
            "https://example.com/\n",
            "https://example.com/\u{7f}",
            "https://example.com/\u{85}",
            "https://example.com/\\..\\x",
            "https://example.com/<script>",
            "https://example.com/a|b",
            "https://example.com/{x}",
            "https://example.com/^",
            "https://example.com/`",
            "https://exämple.com/",
            "https://example.com/ü",
            "https://example.com/%20 ",
        ] {
            assert_eq!(check_external_url(bad), Err(UNSAFE.to_owned()), "{bad:?}");
        }
    }

    #[test]
    fn malformed_addresses_are_refused() {
        for bad in [
            "https://",
            "https:///path",
            "https://user:pass@example.com/",
            "https://example.com@evil.com/",
            "https://.example.com/",
            "https://example..com/",
            "https://-example.com/",
            "https://example.com:/",
            "https://example.com:99999/",
            "https://example.com:12a/",
            "https://example.com:1:2/",
            "https://[::1/",
            "https://[zz::1]/",
            "https://[::1]x/",
            "https://example.com/%zz",
            "https://example.com/%4",
            "https://example.com/%windir%",
            "https://example.com/#a#b",
            "https://exa_mple.com/",
        ] {
            assert_eq!(check_external_url(bad), Err(INVALID.to_owned()), "{bad}");
        }
    }

    #[test]
    fn length_is_capped() {
        let base = "https://example.com/";
        let ok = format!("{base}{}", "a".repeat(MAX_URL_CHARS - base.len()));
        assert!(check_external_url(&ok).is_ok());
        let long = format!("{ok}a");
        assert_eq!(check_external_url(&long), Err(TOO_LONG.to_owned()));
    }

    #[test]
    fn commas_are_escaped_for_explorer() {
        assert_eq!(
            explorer_argument("https://a.b/x,/e,C:/y"),
            "https://a.b/x%2C/e%2CC:/y"
        );
        assert_eq!(explorer_argument("https://a.b/"), "https://a.b/");
    }
}
