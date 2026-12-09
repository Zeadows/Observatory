//! S8b: Authenticode checks (Windows' `WinVerifyTrust`) for programs Observatory starts or runs:
//! the `ollama.exe` that Local AI On starts and Ollama's downloaded installer.
//!
//! [`verify_file`] asks Windows whether the file's embedded signature is valid (the file is
//! unchanged since it was signed and the certificate chains to a root this PC trusts), and
//! returns the signing certificate's subject. [`check_publisher`] then pins the subject's
//! organisation (O) and common name (CN). The issuer is not pinned: certificate authorities
//! renew their intermediate certificates.
//!
//! **No network.** Revocation is not checked and Windows is told to use only what it already
//! has (`WTD_CACHE_ONLY_URL_RETRIEVAL`), so a check never contacts the internet. A signature
//! whose chain Windows can't build offline is refused, not trusted.
//!
//! **No swapping the file.** The caller opens the file first, with sharing that lets others read
//! but never write, rename or delete it ([`open_locked`]), passes that handle here, and keeps it
//! open until the program has started. So the bytes that were checked are the bytes that run.

use std::fs::File;
use std::path::Path;

/// Who signed a file: the subject of the signing certificate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signer {
    /// The subject's organisation (O), when it has one.
    pub organization: Option<String>,
    /// The subject's common name (CN), when it has one.
    pub common_name: Option<String>,
}

impl Signer {
    /// The signer's name for a message: the organisation, else the common name.
    pub fn name(&self) -> &str {
        self.organization
            .as_deref()
            .or(self.common_name.as_deref())
            .unwrap_or("an unnamed publisher")
    }
}

/// The publisher a file must be signed by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Publisher {
    pub organization: &'static str,
    pub common_name: &'static str,
}

/// Ollama's signing identity, read by the lead from the signature on the owner's installed
/// `ollama.exe` (2026-12-09): subject `CN=Ollama Inc., O=Ollama Inc., L=Toronto, S=Ontario,
/// C=CA`, issuer `CN=DigiCert G5 CS ECC SHA384 2021 CA1` (not pinned).
pub const OLLAMA: Publisher = Publisher {
    organization: "Ollama Inc.",
    common_name: "Ollama Inc.",
};

/// Why a file's signature was not accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignatureError {
    /// The file has no signature at all.
    Unsigned,
    /// The file was changed after it was signed (the signature no longer matches).
    Changed,
    /// The signature is there but Windows does not trust it (expired, revoked, an unknown or
    /// distrusted root, a chain it can't build offline, or a policy that forbids it). The code
    /// is Windows' own (an HRESULT), for the log.
    Untrusted(u32),
    /// Signed and trusted, but by someone else.
    WrongPublisher(Signer),
    /// The file could not be read or Windows could not check it.
    Failed(String),
}

impl SignatureError {
    /// A short phrase for "…because the file <phrase>".
    pub fn phrase(&self) -> String {
        match self {
            Self::Unsigned => "has no signature".to_owned(),
            Self::Changed => {
                "was changed after it was signed (its signature no longer matches)".to_owned()
            }
            Self::Untrusted(code) => {
                format!("has a signature Windows does not trust (code 0x{code:08X})")
            }
            Self::WrongPublisher(s) => format!("is signed by {}", s.name()),
            Self::Failed(why) => format!("could not be checked ({why})"),
        }
    }
}

/// Opens `path` for reading so that, while the returned handle is open, nobody can write,
/// rename or delete the file (others may still read and run it).
pub fn open_locked(path: &Path) -> std::io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x0000_0001;
        options.share_mode(FILE_SHARE_READ);
    }
    options.open(path)
}

/// Checks `path`'s embedded Authenticode signature with Windows (through `file`, a handle from
/// [`open_locked`] on the same path) and returns the signer. Never contacts the network.
#[cfg(windows)]
pub fn verify_file(path: &Path, file: &File) -> Result<Signer, SignatureError> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Security::WinTrust::{
        WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_FILE_INFO,
        WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_FILE, WTD_REVOCATION_CHECK_NONE, WTD_REVOKE_NONE,
        WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE, WTD_UICONTEXT_EXECUTE,
        WinVerifyTrust,
    };

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: wide.as_ptr(),
        hFile: file.as_raw_handle(),
        pgKnownSubject: std::ptr::null_mut(),
    };
    let mut data = WINTRUST_DATA {
        cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE,
        dwUIContext: WTD_UICONTEXT_EXECUTE,
        ..Default::default()
    };
    data.Anonymous.pFile = &mut info;
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: `data` and `info` (and the path they point to) live until the CLOSE call below;
    // INVALID_HANDLE_VALUE as the window means "no UI".
    let status = unsafe {
        WinVerifyTrust(
            -1isize as _,
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        )
    };
    let result = if status == 0 {
        // SAFETY: the state data is valid until the CLOSE call.
        unsafe { signer_from_state(data.hWVTStateData) }
    } else {
        Err(error_from(status as u32))
    };
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: closes the state opened above; the structures are still alive.
    unsafe {
        WinVerifyTrust(
            -1isize as _,
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        );
    }
    result
}

/// Without Windows there is no Authenticode check: every file is refused.
#[cfg(not(windows))]
pub fn verify_file(_path: &Path, _file: &File) -> Result<Signer, SignatureError> {
    Err(SignatureError::Failed(
        "signature checks need Windows".to_owned(),
    ))
}

#[cfg(windows)]
fn error_from(code: u32) -> SignatureError {
    const TRUST_E_NOSIGNATURE: u32 = 0x800B_0100;
    const TRUST_E_SUBJECT_FORM_UNKNOWN: u32 = 0x800B_0003;
    const TRUST_E_PROVIDER_UNKNOWN: u32 = 0x800B_0001;
    const TRUST_E_BAD_DIGEST: u32 = 0x8009_6010;
    const CRYPT_E_FILE_ERROR: u32 = 0x8009_2003;
    match code {
        TRUST_E_NOSIGNATURE | TRUST_E_SUBJECT_FORM_UNKNOWN | TRUST_E_PROVIDER_UNKNOWN => {
            SignatureError::Unsigned
        }
        TRUST_E_BAD_DIGEST => SignatureError::Changed,
        CRYPT_E_FILE_ERROR => SignatureError::Failed("the file could not be read".to_owned()),
        other => SignatureError::Untrusted(other),
    }
}

/// The leaf signer's subject from a successful verification's state.
///
/// SAFETY: `state` must be the `hWVTStateData` of a successful `WTD_STATEACTION_VERIFY` that has
/// not been closed yet.
#[cfg(windows)]
unsafe fn signer_from_state(
    state: windows_sys::Win32::Foundation::HANDLE,
) -> Result<Signer, SignatureError> {
    use windows_sys::Win32::Security::Cryptography::{szOID_COMMON_NAME, szOID_ORGANIZATION_NAME};
    use windows_sys::Win32::Security::WinTrust::{
        WTHelperGetProvCertFromChain, WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData,
    };
    let missing = || SignatureError::Failed("Windows did not report the signer".to_owned());
    // SAFETY (all three): the pointers come from Windows for the open state and are checked for
    // null before use; index 0 is the primary signer and the leaf (signing) certificate.
    let provider = unsafe { WTHelperProvDataFromStateData(state) };
    if provider.is_null() {
        return Err(missing());
    }
    let signer = unsafe { WTHelperGetProvSignerFromChain(provider, 0, 0, 0) };
    if signer.is_null() {
        return Err(missing());
    }
    let cert = unsafe { WTHelperGetProvCertFromChain(signer, 0) };
    if cert.is_null() || unsafe { (*cert).pCert.is_null() } {
        return Err(missing());
    }
    let context = unsafe { (*cert).pCert };
    Ok(Signer {
        organization: unsafe { subject_attr(context, szOID_ORGANIZATION_NAME) },
        common_name: unsafe { subject_attr(context, szOID_COMMON_NAME) },
    })
}

/// One attribute of a certificate's subject (the first value, as Windows returns it).
///
/// SAFETY: `cert` must be a valid certificate context.
#[cfg(windows)]
unsafe fn subject_attr(
    cert: *const windows_sys::Win32::Security::Cryptography::CERT_CONTEXT,
    oid: windows_sys::core::PCSTR,
) -> Option<String> {
    use windows_sys::Win32::Security::Cryptography::{CERT_NAME_ATTR_TYPE, CertGetNameStringW};
    let mut buf = [0u16; 512];
    // SAFETY: `buf` is writable for its whole length, which is passed.
    let n = unsafe {
        CertGetNameStringW(
            cert,
            CERT_NAME_ATTR_TYPE,
            0,
            oid.cast(),
            buf.as_mut_ptr(),
            buf.len() as u32,
        )
    } as usize;
    // `n` counts the closing zero; 1 means the attribute is missing.
    (n > 1).then(|| String::from_utf16_lossy(&buf[..n - 1]))
}

/// Whether `signer` is `expected`: the organisation and the common name must both be exactly
/// the pinned ones.
pub fn is_publisher(signer: &Signer, expected: Publisher) -> bool {
    signer.organization.as_deref() == Some(expected.organization)
        && signer.common_name.as_deref() == Some(expected.common_name)
}

/// The whole check: `path` (opened as `file` with [`open_locked`]) must carry a valid signature
/// from `expected`. Returns the signer.
pub fn check_publisher(
    path: &Path,
    file: &File,
    expected: Publisher,
) -> Result<Signer, SignatureError> {
    let signer = verify_file(path, file)?;
    if is_publisher(&signer, expected) {
        Ok(signer)
    } else {
        Err(SignatureError::WrongPublisher(signer))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const MICROSOFT: Publisher = Publisher {
        organization: "Microsoft Corporation",
        common_name: "Microsoft Corporation",
    };

    /// A program with an embedded (not catalogue) Microsoft signature that every Windows 11 PC
    /// and CI runner has: Defender's stub, else Edge or the WebView2 runtime.
    fn microsoft_signed() -> PathBuf {
        let root = std::env::var_os("SystemRoot").map(PathBuf::from);
        let x86 = std::env::var_os("ProgramFiles(x86)").map(PathBuf::from);
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(r) = &root {
            candidates.push(r.join(r"System32\MpSigStub.exe"));
        }
        if let Some(p) = &x86 {
            candidates.push(p.join(r"Microsoft\Edge\Application\msedge.exe"));
            if let Ok(dirs) = std::fs::read_dir(p.join(r"Microsoft\EdgeWebView\Application")) {
                for d in dirs.flatten() {
                    candidates.push(d.path().join("msedgewebview2.exe"));
                }
            }
        }
        candidates
            .into_iter()
            .find(|c| {
                File::open(c)
                    .is_ok_and(|f| verify_file(c, &f).is_ok_and(|s| is_publisher(&s, MICROSOFT)))
            })
            .expect("no Microsoft-signed program with an embedded signature on this PC")
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "observatory-sig-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn check(path: &Path, expected: Publisher) -> Result<Signer, SignatureError> {
        let file = open_locked(path).unwrap();
        check_publisher(path, &file, expected)
    }

    #[test]
    fn a_valid_signature_from_the_pinned_publisher_passes() {
        let exe = microsoft_signed();
        let dir = temp_dir("valid");
        let copy = dir.join("signed.exe");
        std::fs::copy(&exe, &copy).unwrap();
        let signer = check(&copy, MICROSOFT).expect("a copy keeps its signature");
        assert_eq!(
            signer.organization.as_deref(),
            Some("Microsoft Corporation")
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_valid_signature_from_someone_else_is_the_wrong_publisher() {
        let exe = microsoft_signed();
        match check(&exe, OLLAMA) {
            Err(SignatureError::WrongPublisher(s)) => {
                assert_eq!(s.name(), "Microsoft Corporation");
                assert_eq!(
                    SignatureError::WrongPublisher(s).phrase(),
                    "is signed by Microsoft Corporation"
                );
            }
            other => panic!("expected the wrong publisher, got {other:?}"),
        }
    }

    #[test]
    fn an_unsigned_program_is_refused_as_unsigned() {
        // This test binary is unsigned.
        let me = std::env::current_exe().unwrap();
        let dir = temp_dir("unsigned");
        let copy = dir.join("ollama.exe");
        std::fs::copy(&me, &copy).unwrap();
        assert_eq!(check(&copy, OLLAMA), Err(SignatureError::Unsigned));
        // Not a program at all.
        let text = dir.join("notes.exe");
        std::fs::write(&text, b"not a program").unwrap();
        assert_eq!(check(&text, OLLAMA), Err(SignatureError::Unsigned));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_signed_program_changed_afterwards_is_refused() {
        let exe = microsoft_signed();
        let dir = temp_dir("tampered");
        let copy = dir.join("tampered.exe");
        let mut bytes = std::fs::read(&exe).unwrap();
        // A byte in the middle of the code, well away from the headers and the signature.
        let i = bytes.len() / 3;
        bytes[i] ^= 0xFF;
        std::fs::write(&copy, &bytes).unwrap();
        assert_eq!(check(&copy, MICROSOFT), Err(SignatureError::Changed));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_locked_handle_stops_the_file_being_replaced_while_it_is_checked() {
        let dir = temp_dir("locked");
        let file = dir.join("x.exe");
        std::fs::write(&file, b"MZ").unwrap();
        let held = open_locked(&file).unwrap();
        assert!(std::fs::OpenOptions::new().write(true).open(&file).is_err());
        assert!(std::fs::remove_file(&file).is_err());
        assert!(std::fs::rename(&file, dir.join("y.exe")).is_err());
        // Reading (and so running) still works.
        assert!(File::open(&file).is_ok());
        drop(held);
        std::fs::remove_file(&file).unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_pin_needs_both_the_organisation_and_the_common_name() {
        let both = Signer {
            organization: Some("Ollama Inc.".into()),
            common_name: Some("Ollama Inc.".into()),
        };
        assert!(is_publisher(&both, OLLAMA));
        for (o, cn) in [
            (Some("Ollama Inc."), None),
            (None, Some("Ollama Inc.")),
            (Some("Ollama Inc"), Some("Ollama Inc.")),
            (Some("ollama inc."), Some("Ollama Inc.")),
            (Some("Ollama Inc."), Some("Evil Ollama Inc.")),
            (Some("Not Ollama Inc."), Some("Ollama Inc.")),
        ] {
            let s = Signer {
                organization: o.map(str::to_owned),
                common_name: cn.map(str::to_owned),
            };
            assert!(!is_publisher(&s, OLLAMA), "{s:?}");
        }
    }

    /// Run by hand only: checks the real installed `ollama.exe` (read-only; it is never started)
    /// against the Ollama pin. `cargo test -p observatory-core -- --ignored installed_ollama`.
    #[test]
    #[ignore = "reads this PC's installed Ollama; run by hand"]
    fn installed_ollama_passes_the_pin() {
        let exe = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
            .join(r"Programs\Ollama\ollama.exe");
        let signer = check(&exe, OLLAMA).expect("the installed ollama.exe is signed by Ollama");
        eprintln!("installed ollama.exe signer: {signer:?}");
    }
}
