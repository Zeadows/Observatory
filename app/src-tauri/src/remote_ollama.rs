//! Address approval, model identities and Rust-side transport for another Ollama machine.
use crate::chat::service::check_model_name;
use crate::permissions::confirm::{ConfirmPrompt, Confirmation, RaiseAction, wrap_dialog_field};
use crate::permissions::model::Capability;
use observatory_chats::{JsonValue, Settings, SettingsStore, write_atomic};
use observatory_ollama::{
    CancelToken, ErrorKind, ModelSummary, OllamaClient, OllamaError, SelfHostedTransport,
};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::{Client, Method, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{self, Cursor, Read};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tauri::async_runtime::{JoinHandle, Receiver, channel};

pub const KEY: &str = "remoteOllama";
const PREFIX: &str = "@remote:";
const MODEL_ID_HASH_LEN: usize = 32;
const APPROVAL_LIMIT: u64 = 256 * 1024;
static SAVE_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug)]
pub struct Address {
    url: Url,
    private: bool,
}

impl Address {
    fn parse(input: &str) -> Result<Self, String> {
        let input = input.trim();
        if input.len() > 512 || input.chars().any(char::is_control) || input.contains('\\') {
            return Err("Enter an HTTP or HTTPS address for Ollama.".to_owned());
        }
        let (scheme, authority) = input.split_once("://").unwrap_or(("", ""));
        let scheme = scheme.to_ascii_lowercase();
        if !matches!(scheme.as_str(), "http" | "https") || authority.starts_with('/') {
            return Err("Start the Ollama address with http:// or https://.".to_owned());
        }
        // Reject credentials (including empty userinfo), and accept an origin only.
        if authority.contains(['@', '?', '#']) || authority.trim_end_matches('/').contains('/') {
            return Err("Use only the Ollama server address and port, without a path, login, query or fragment.".to_owned());
        }
        let url = Url::parse(input).map_err(|_| "This Ollama address is invalid.".to_owned())?;
        if url.host().is_none() || url.port() == Some(0) || url.path() != "/" {
            return Err("Enter an Ollama server and a valid port, with no path.".to_owned());
        }
        let host = url.host_str().unwrap_or_default();
        let ip = host.trim_matches(['[', ']']).parse::<IpAddr>().ok();
        if metadata_hostname(host) || ip.is_some_and(metadata_ip) {
            return Err("Cloud metadata addresses cannot be used for Ollama.".into());
        }
        let private = host == "localhost" || ip.is_some_and(private_ip);
        Ok(Self { url, private })
    }

    fn origin(&self) -> &str {
        self.url.as_str().trim_end_matches('/')
    }

    fn model_id(&self, name: &str) -> String {
        use std::fmt::Write;
        let digest = Sha256::digest(self.origin().as_bytes());
        let mut id = String::from(PREFIX);
        for byte in &digest[..MODEL_ID_HASH_LEN / 2] {
            let _ = write!(id, "{byte:02x}");
        }
        id.push(':');
        id.push_str(name);
        id
    }

    /// A plain-HTTP host name that could point to another machine later. `localhost` is not
    /// one: every client resolves it to this PC's loopback address (`client_builder`).
    fn http_hostname(&self) -> bool {
        self.url.scheme() == "http"
            && self.url.host_str().is_some_and(|host| {
                host != "localhost" && host.trim_matches(['[', ']']).parse::<IpAddr>().is_err()
            })
    }

    fn client_builder() -> reqwest::ClientBuilder {
        Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .dns_resolver(Arc::new(OllamaDns))
            // A localhost URL is classified private and pinned to loopback.
            // The request's own port overrides the resolver's port.
            .resolve("localhost", SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
            .connect_timeout(Duration::from_secs(3))
            .read_timeout(Duration::from_secs(120))
            .timeout(Duration::from_secs(30 * 60))
    }

    fn build(builder: reqwest::ClientBuilder) -> Result<Client, String> {
        builder
            .build()
            .map_err(|_| "Could not start the connection to the other Ollama server.".to_owned())
    }

    fn http_client() -> Result<Client, String> {
        static CLIENT: OnceLock<Result<Client, String>> = OnceLock::new();
        CLIENT
            .get_or_init(|| Self::build(Self::client_builder()))
            .clone()
    }

    /// H4: a plain-HTTP host name always connects to the machine approved for it, whatever
    /// its name resolves to later. The transport also checks the name before each request.
    fn pinned_client(&self, ip: IpAddr) -> Result<Client, String> {
        static LAST: Mutex<Option<(String, IpAddr, Client)>> = Mutex::new(None);
        let host = self.url.host_str().unwrap_or_default().to_owned();
        let mut last = LAST.lock().unwrap_or_else(|err| err.into_inner());
        if let Some((h, i, client)) = last.as_ref()
            && *h == host
            && *i == ip
        {
            return Ok(client.clone());
        }
        let client = Self::build(Self::client_builder().resolve(&host, SocketAddr::new(ip, 0)))?;
        *last = Some((host, ip, client.clone()));
        Ok(client)
    }

    /// The machine to approve for a plain-HTTP host name: the one that answers now, or else
    /// the address its name points to (IPv4 first).
    fn approval_peer(&self) -> Result<Option<IpAddr>, String> {
        if !self.http_hostname() {
            return Ok(None);
        }
        if let Some(ip) = self.probe_peer() {
            return Ok(Some(ip));
        }
        let host = self.url.host_str().unwrap_or_default();
        let ips = system_lookup(host).unwrap_or_default();
        ips.iter()
            .find(|ip| ip.is_ipv4())
            .or_else(|| ips.first())
            .copied()
            .map(Some)
            .ok_or_else(|| {
                "Could not find this computer on the network. Check the address and try again."
                    .to_owned()
            })
    }

    fn probe_peer(&self) -> Option<IpAddr> {
        let peer = Peer::default();
        let client = Transport {
            address: self.clone(),
            client: Self::http_client().ok()?,
            peer: peer.clone(),
            observe_path: "/api/version",
            // Only while approving: this finds which machine answers, and sends no chat data.
            pin: Pin::Unchecked,
        };
        let _ = OllamaClient::with_self_hosted_transport(client)
            .with_timeout(Duration::from_secs(2))
            .version();
        peer.take()
    }
}

fn metadata_hostname(host: &str) -> bool {
    host.trim_end_matches('.') == "metadata.google.internal"
}

fn canonical_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(ip) => ip.to_ipv4_mapped().map_or(IpAddr::V6(ip), IpAddr::V4),
        IpAddr::V4(_) => ip,
    }
}

fn metadata_ip(ip: IpAddr) -> bool {
    matches!(
        canonical_ip(ip),
        IpAddr::V4(ip) if ip == Ipv4Addr::new(169, 254, 169, 254)
    ) || ip == IpAddr::V6(Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x254))
}

/// The addresses a host name points to now, without the cloud metadata address.
fn system_lookup(host: &str) -> io::Result<Vec<IpAddr>> {
    if metadata_hostname(host) {
        return Err(io::Error::other("Cloud metadata address"));
    }
    Ok((host, 0)
        .to_socket_addrs()?
        .map(|addr| canonical_ip(addr.ip()))
        .filter(|ip| !metadata_ip(*ip))
        .collect())
}

type LookupFn = dyn Fn(&str) -> io::Result<Vec<IpAddr>> + Send + Sync;

/// How a plain-HTTP host name is checked before each request.
#[derive(Clone)]
enum Pin {
    /// HTTPS, an IP address, or the approval probe.
    Unchecked,
    /// The approved machine (None: an approval from before machines were recorded), and how
    /// the name is looked up now.
    Host(Option<IpAddr>, Arc<LookupFn>),
}

impl std::fmt::Debug for Pin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unchecked => f.write_str("Unchecked"),
            Self::Host(ip, _) => write!(f, "Host({ip:?})"),
        }
    }
}

fn refused(message: impl Into<String>) -> OllamaError {
    OllamaError::new(ErrorKind::RequestRefused, message)
}

impl Pin {
    /// Nothing is sent unless the name still points to the approved machine. The client is
    /// pinned to that machine as well, so the check and the connection cannot differ.
    fn check(&self, host: &str) -> observatory_ollama::Result<()> {
        let Self::Host(approved, lookup) = self else {
            return Ok(());
        };
        let Some(approved) = *approved else {
            return Err(refused(
                "I could not confirm which computer answers at this address, so nothing was sent. Save the address again in Settings › Model to confirm it.",
            ));
        };
        match lookup(host) {
            Ok(ips) if ips.iter().any(|ip| canonical_ip(*ip) == approved) => Ok(()),
            Ok(_) => Err(refused(format!(
                "{host} now points to a different machine than the one you approved, so nothing was sent. If that computer moved, turn Ollama on another computer off and on again in Settings › Model."
            ))),
            Err(_) => Err(OllamaError::new(
                ErrorKind::NotRunning,
                format!("Could not find {host} on the network."),
            )),
        }
    }
}

struct OllamaDns;

impl Resolve for OllamaDns {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let addrs = tauri::async_runtime::spawn_blocking(move || {
                if metadata_hostname(name.as_str()) {
                    return Err(io::Error::other("Cloud metadata address"));
                }
                let addrs: Vec<_> = (name.as_str(), 0)
                    .to_socket_addrs()?
                    .filter(|addr| !metadata_ip(addr.ip()))
                    .collect();
                if addrs.is_empty() {
                    return Err(io::Error::other("No allowed Ollama address"));
                }
                Ok(addrs)
            })
            .await??;
            Ok(Box::new(addrs.into_iter()) as Addrs)
        })
    }
}

fn private_ip(ip: IpAddr) -> bool {
    let v4 = |ip: Ipv4Addr| ip.is_private() || ip.is_loopback();
    match ip {
        IpAddr::V4(ip) => v4(ip),
        IpAddr::V6(ip) => ip
            .to_ipv4_mapped()
            .map_or_else(|| ip.is_loopback() || ip.is_unique_local(), v4),
    }
}

pub fn check_model_id(name: &str) -> Result<(), String> {
    let Some(remote) = name.strip_prefix(PREFIX) else {
        return check_model_name(name);
    };
    let Some((hash, name)) = remote.split_once(':') else {
        return Err("Invalid model name".into());
    };
    if hash.len() != MODEL_ID_HASH_LEN || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid model name".into());
    }
    check_model_name(name)
}

pub fn model_name(id: &str) -> &str {
    id.strip_prefix(PREFIX)
        .and_then(|remote| remote.split_once(':'))
        .map_or(id, |(_, name)| name)
}

pub fn is_remote(id: &str) -> bool {
    id.starts_with(PREFIX)
}

pub struct Config {
    address: Address,
    only: bool,
}

impl Config {
    pub fn read(settings: &Settings) -> Option<Self> {
        let raw = settings.get(KEY)?.as_object()?;
        let address = Address::parse(raw.get("address")?.as_str()?).ok()?;
        Some(Self {
            address,
            only: raw.get("only").and_then(JsonValue::as_bool) == Some(true),
        })
    }

    pub fn public(settings: &Settings) -> Value {
        Self::read(settings).map_or(Value::Null, |config| json!({
            "address": config.address.origin(), "only": config.only, "private": config.address.private
        }))
    }

    pub fn includes_local(&self) -> bool {
        !self.only
    }

    /// Whether chats may go to this address. Home-network addresses need no network
    /// confirmation. Workspace access is separate (`workspace_status`) and always starts off.
    pub fn approved(&self, store: &SettingsStore) -> bool {
        self.address.private || Approval::read(store, self.address.origin()).is_some()
    }

    pub fn workspace_status(&self, store: &SettingsStore, settings: &Settings) -> Value {
        let folders = workspace(settings);
        let access = Approval::read(store, self.address.origin())
            .map_or_else(WorkspaceAccess::default, |approval| approval.workspace);
        let mut status = serde_json::Map::new();
        for cap in [Capability::Read, Capability::Write, Capability::Execute] {
            let count = folders.iter().filter(|f| access.includes(cap, f)).count();
            status.insert(
                cap.id().to_owned(),
                json!({"allowed": count, "total": folders.len(), "hasGrant": access.0.contains_key(cap.id())}),
            );
        }
        Value::Object(status)
    }

    fn destination(&self, store: &SettingsStore) -> Result<Destination, String> {
        let approval = Approval::current(store, &self.address);
        if !self.address.private && approval.is_none() {
            return Err("Confirm this Ollama address in Settings before using it.".into());
        }
        let peer = approval.as_ref().and_then(|approval| approval.peer_ip);
        let mut destination = if self.address.http_hostname() {
            let pin = Pin::Host(peer, Arc::new(system_lookup));
            let client = match peer {
                Some(ip) => self.address.pinned_client(ip)?,
                None => Address::http_client()?,
            };
            Destination::with_transport(&self.address, client, peer, pin)
        } else {
            Destination::remote(&self.address, peer)?
        };
        destination.address_id = approval
            .as_ref()
            .and_then(|approval| approval.address_id.clone());
        destination.connection_id = approval.and_then(|approval| approval.connection_id);
        Ok(destination)
    }
}

/// A restored settings file can turn off or replace the connection. Discard the old approval
/// before services start, after restore has settled on the settings that will be used.
/// An unreadable settings file is reported elsewhere and leaves the approval alone. Older
/// set-aside copies of a damaged file do not matter: only the current file is read.
pub fn forget_disconnected(store: &SettingsStore) -> Result<(), String> {
    if !store
        .file_state()
        .is_ok_and(|state| state.read_only.is_none() && state.problem.is_none())
    {
        return Ok(());
    }
    let Ok(settings) = store.get() else {
        return Ok(());
    };
    let current = Config::read(&settings)
        .is_some_and(|config| Approval::read(store, config.address.origin()).is_some());
    if !current {
        return Approval::forget(store);
    }
    prune_workspace(store)
}

/// Grants follow the workspace: a folder that leaves it loses its grants here, so adding it
/// again later starts with none. Called when a folder is removed or added, and at startup
/// (a restored settings file can drop folders).
pub fn prune_workspace(store: &SettingsStore) -> Result<(), String> {
    let _guard = SAVE_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let Ok(settings) = store.get() else {
        return Ok(());
    };
    let Some(config) = Config::read(&settings) else {
        return Ok(());
    };
    let Some(mut approval) = Approval::read(store, config.address.origin()) else {
        return Ok(());
    };
    let stored = crate::settings::service::stored_folders(&settings);
    let mut changed = false;
    for folders in approval.workspace.0.values_mut() {
        let before = folders.len();
        folders.retain(|folder| {
            stored
                .iter()
                .any(|kept| crate::dev::policy::same_folder_text(kept, folder))
        });
        changed |= folders.len() != before;
    }
    if changed {
        // F3: as with a direct toggle, a narrowed grant ends the scope of in-flight replies, so
        // a folder removed and added back mid-reply cannot send what was already read from it.
        approval.connection_id = Some(observatory_chats::new_message_id());
        approval.write(store)?;
    }
    Ok(())
}

/// Machine-local, approval-bound scopes. An omitted capability grants no folders.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(transparent)]
pub struct WorkspaceAccess(BTreeMap<String, Vec<String>>);

impl WorkspaceAccess {
    pub fn includes(&self, cap: Capability, folder: &str) -> bool {
        self.0.get(cap.id()).is_some_and(|folders| {
            folders
                .iter()
                .any(|saved| crate::dev::policy::same_folder_text(saved, folder))
        })
    }
}

fn workspace(settings: &Settings) -> Vec<String> {
    crate::dev::policy::usable_folders(&crate::settings::service::stored_folders(settings))
}

#[derive(Deserialize, Serialize)]
struct Approval {
    origin: String,
    peer_ip: Option<IpAddr>,
    #[serde(default)]
    connection_id: Option<String>,
    /// Stays the same while this address stays connected (grant changes keep it). Turning the
    /// connection off, or replacing the address, ends it, and with it every chat's saved
    /// history choice for this address: a reassigned home-network address cannot inherit them.
    #[serde(default)]
    address_id: Option<String>,
    #[serde(default)]
    workspace: WorkspaceAccess,
}

impl Approval {
    /// A fresh record: no workspace grants and a new connection id.
    fn new(address: &Address, peer_ip: Option<IpAddr>) -> Self {
        Self {
            origin: address.origin().into(),
            peer_ip,
            connection_id: Some(observatory_chats::new_message_id()),
            address_id: Some(observatory_chats::new_message_id()),
            workspace: WorkspaceAccess::default(),
        }
    }

    fn file(store: &SettingsStore) -> PathBuf {
        store.file().with_file_name("remote-ollama-approval.json")
    }

    fn read(store: &SettingsStore, origin: &str) -> Option<Self> {
        let mut bytes = Vec::new();
        std::fs::File::open(Self::file(store))
            .ok()?
            .take(APPROVAL_LIMIT)
            .read_to_end(&mut bytes)
            .ok()?;
        let record: Self = serde_json::from_slice(&bytes).ok()?;
        (record.origin == origin).then_some(record)
    }

    /// [`Self::read`], giving a record from an older version the ids history relies on (H7):
    /// a missing `address_id` or `connection_id` is created and saved once, and a home-network
    /// address saved before records existed gets an empty one. If that can't be saved, the
    /// record is used without ids, so earlier messages count as another machine's and no
    /// history choice can be kept.
    fn current(store: &SettingsStore, address: &Address) -> Option<Self> {
        let complete = |a: &Self| a.address_id.is_some() && a.connection_id.is_some();
        match Self::read(store, address.origin()) {
            Some(approval) if complete(&approval) => return Some(approval),
            None if !address.private => return None,
            _ => {}
        }
        let _guard = SAVE_LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let mut approval = match Self::read(store, address.origin()) {
            Some(approval) if complete(&approval) => return Some(approval),
            Some(approval) => approval,
            None if address.private => Self::new(address, None),
            None => return None,
        };
        let before = (approval.address_id.clone(), approval.connection_id.clone());
        approval
            .address_id
            .get_or_insert_with(observatory_chats::new_message_id);
        approval
            .connection_id
            .get_or_insert_with(observatory_chats::new_message_id);
        if approval.write(store).is_err() {
            (approval.address_id, approval.connection_id) = before;
        }
        Some(approval)
    }

    fn write(&self, store: &SettingsStore) -> Result<(), String> {
        let bytes = serde_json::to_vec(self).map_err(|err| err.to_string())?;
        write_atomic(&Self::file(store), &bytes).map_err(|err| err.to_string())
    }

    fn forget(store: &SettingsStore) -> Result<(), String> {
        match std::fs::remove_file(Self::file(store)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("Could not forget the Ollama approvals: {e}")),
        }
    }
}

/// The dedicated native-confirmed action is the only writer of the machine-local approval.
pub fn save(
    store: &SettingsStore,
    value: &Value,
    confirm: impl Fn(&ConfirmPrompt) -> Confirmation,
) -> Result<Settings, String> {
    let _guard = SAVE_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    if value.is_null() {
        Approval::forget(store)?;
        return store
            .update(|settings| settings.set(KEY, JsonValue::Null))
            .map_err(|err| err.to_string());
    }
    let fields = crate::settings::service::body_object(value)?;
    crate::settings::service::only_keys(fields, &["address", "only"])?;
    let input = fields
        .get("address")
        .and_then(Value::as_str)
        .ok_or("Enter the Ollama address.")?;
    let only = fields
        .get("only")
        .map(|v| crate::settings::service::boolean(v, "Use only the other machine"))
        .transpose()?
        .unwrap_or(false);
    let address = Address::parse(input)?;
    let before = store.get().map_err(|err| err.to_string())?;
    // An approval for a plain-HTTP name that never recorded its machine can't be used, so
    // saving the same address again confirms it afresh and records the machine.
    let already_confirmed = Config::read(&before).is_some_and(|config| {
        config.address.origin() == address.origin()
            && Approval::read(store, address.origin())
                .is_some_and(|approval| !address.http_hostname() || approval.peer_ip.is_some())
    });
    let approval = if already_confirmed {
        None
    } else if address.private {
        // A home-network address needs no network confirmation, but still gets its own
        // record so its workspace grants start empty and Reset forgets them.
        Some(Approval::new(&address, None))
    } else {
        let message = format!(
            "Computer:\n{}\n\nThis computer will receive chats and attachments sent to its models. Workspace access is approved separately. Ollama has no login. HTTP sends data without encryption.",
            wrap_dialog_field(address.origin())
        );
        match confirm(&ConfirmPrompt {
            title: "Use this Ollama address?".into(),
            message,
            confirm_label: "Use this address".into(),
        }) {
            Confirmation::Confirmed => Some(Approval::new(&address, address.approval_peer()?)),
            Confirmation::Declined => return Err("Ollama address was not changed.".into()),
            Confirmation::Unavailable(reason) => return Err(reason),
        }
    };
    // Two files: the approval (machine-local) and the address (settings). The approval is
    // written first, so every state a failure can leave is closed:
    // - the approval write fails: nothing changed;
    // - the address write fails after it: the old approval and its grants are already
    //   replaced by the new address's empty record, which the old address does not match.
    //   The old address then needs confirming again (a home-network one gets no grants), and
    //   saving again finishes the change.
    // Writing the address first could instead leave the old approval and its grants behind,
    // to come back without a dialog when that address was chosen again.
    // Only an approval that was there before can be "removed" by writing the new one.
    let replaced = approval.is_some() && Approval::file(store).exists();
    if let Some(approval) = &approval {
        approval
            .write(store)
            .map_err(|error| format!("Could not save the Ollama approval: {error}"))?;
    }
    let value = json!({ "address": address.origin(), "only": only });
    store
        .update(|settings| settings.set(KEY, value))
        .map_err(|err| {
            if replaced {
                format!(
                    "Could not save the Ollama address: {err}. The earlier approval was removed, so confirm the address again."
                )
            } else {
                format!("Could not save the Ollama address: {err}")
            }
        })
}

/// Only the native-confirmed Settings action can grant a workspace capability.
pub fn save_workspace(
    store: &SettingsStore,
    origin: &str,
    capability: Capability,
    allow: bool,
    confirm: impl Fn(&ConfirmPrompt) -> Confirmation,
) -> Result<Settings, String> {
    let _guard = SAVE_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    capability.available()?;
    let current = || {
        let settings = store.get().map_err(|err| err.to_string())?;
        if !Config::read(&settings).is_some_and(|c| c.address.origin() == origin) {
            return Err("The Ollama address changed. Check the address and try again.".into());
        }
        Ok(settings)
    };
    let settings = current()?;
    let mut approval = match Approval::read(store, origin) {
        Some(approval) => approval,
        // A home-network address saved by an older version has no record yet.
        None => match Config::read(&settings) {
            Some(config) if config.address.private => Approval::new(&config.address, None),
            _ => {
                return Err(
                    "Confirm this Ollama address before changing its workspace access.".into(),
                );
            }
        },
    };
    if allow {
        let folders = workspace(&settings);
        if folders.is_empty() {
            return Err("Add a workspace folder in Settings › Developer first.".into());
        }
        let prompt = RaiseAction::RemoteWorkspace {
            origin: origin.to_owned(),
            capability,
            folders: folders.clone(),
        }
        .prompt();
        match confirm(&prompt) {
            Confirmation::Confirmed => {}
            Confirmation::Declined => return Err(crate::permissions::engine::NOT_CONFIRMED.into()),
            Confirmation::Unavailable(reason) => return Err(reason),
        }
        if workspace(&current()?) != folders {
            return Err("Workspace folders changed. Review the folders and try again.".into());
        }
        approval
            .workspace
            .0
            .insert(capability.id().to_owned(), folders);
    } else {
        approval.workspace.0.remove(capability.id());
    }
    // In-flight replies keep the scope they started with. A changed grant ends that scope.
    approval.connection_id = Some(observatory_chats::new_message_id());
    approval.write(store)?;
    current()
}

#[derive(Clone, Debug)]
pub struct Destination {
    client: OllamaClient,
    peer: Peer,
    approved_peer: Option<IpAddr>,
    pub origin: String,
    pub remote: bool,
    connection_id: Option<String>,
    /// The connection's lasting id (see `Approval::address_id`): saved history choices name it.
    pub address_id: Option<String>,
}

impl Destination {
    pub fn local(client: &OllamaClient) -> Self {
        Self {
            client: client.clone(),
            peer: Peer::default(),
            approved_peer: None,
            origin: format!("http://{}", client.addr()),
            remote: false,
            connection_id: None,
            address_id: None,
        }
    }

    fn remote(address: &Address, approved_peer: Option<IpAddr>) -> Result<Self, String> {
        Ok(Self::with_transport(
            address,
            Address::http_client()?,
            approved_peer,
            Pin::Unchecked,
        ))
    }

    fn with_transport(
        address: &Address,
        client: Client,
        approved_peer: Option<IpAddr>,
        pin: Pin,
    ) -> Self {
        let peer = Peer::default();
        Self {
            client: OllamaClient::with_self_hosted_transport(Transport {
                address: address.clone(),
                client,
                peer: peer.clone(),
                observe_path: "/api/chat",
                pin,
            }),
            peer,
            approved_peer,
            origin: address.origin().to_owned(),
            remote: true,
            connection_id: None,
            address_id: None,
        }
    }

    /// H11: whether this destination is still the one Settings says, checked before each
    /// attempt of a request that has no workspace access (Side Chat, summaries): the same
    /// address and the same connection (turning it off, replacing it or confirming it again
    /// ends it), and for this PC, that local models are still on.
    pub fn still_current(&self, store: &SettingsStore, settings: &Settings) -> bool {
        let config = Config::read(settings);
        if !self.remote {
            return config.is_none_or(|config| config.includes_local());
        }
        let Some(config) = config else {
            return false;
        };
        if config.address.origin() != self.origin || self.address_id.is_none() {
            return false;
        }
        Approval::read(store, &self.origin)
            .is_some_and(|approval| approval.address_id == self.address_id)
    }

    pub fn take_peer(&self) -> (Option<IpAddr>, Option<IpAddr>) {
        let connected = self.peer.take();
        let changed_from = self
            .approved_peer
            .filter(|&approved| connected.is_some_and(|ip| ip != approved));
        (connected, changed_from)
    }

    pub fn client(&self) -> &OllamaClient {
        &self.client
    }

    /// None means the connection was removed or replaced, or its grants changed since this
    /// destination was chosen. A home-network address saved by an older version has no
    /// record and so no workspace grants.
    pub fn workspace_access(
        &self,
        store: &SettingsStore,
        settings: &Settings,
    ) -> Option<WorkspaceAccess> {
        let config = Config::read(settings)?;
        if config.address.origin() != self.origin {
            return None;
        }
        match Approval::read(store, &self.origin) {
            Some(a) if a.connection_id == self.connection_id => Some(a.workspace),
            None if config.address.private && self.connection_id.is_none() => {
                Some(WorkspaceAccess::default())
            }
            _ => None,
        }
    }

    pub fn from_id(
        store: &SettingsStore,
        settings: &Settings,
        local: &OllamaClient,
        id: &str,
    ) -> Result<Self, String> {
        check_model_id(id)?;
        let config = Config::read(settings);
        if is_remote(id) {
            let config =
                config.ok_or("Turn on Ollama on another computer and choose a model again.")?;
            if config.address.model_id(model_name(id)) != id {
                return Err(
                    "This model belongs to a different Ollama address. Choose a model again."
                        .into(),
                );
            }
            config.destination(store)
        } else if config.is_some_and(|c| !c.includes_local()) {
            Err("Only the other Ollama machine is enabled. Choose one of its models or turn local models back on.".into())
        } else {
            Ok(Self::local(local))
        }
    }

    pub fn details(&self, id: &str) -> Result<observatory_ollama::ModelDetails, String> {
        self.client
            .model_details(model_name(id))
            .map_err(|e| e.message)
    }
}

pub struct ListedModel {
    pub info: ModelSummary,
    pub id: String,
    pub machine: String,
    pub remote: bool,
}

pub struct Catalog {
    pub models: Vec<ListedModel>,
    pub reachable: bool,
    pub version: Option<String>,
    pub error: Option<String>,
    pub remote_error: Option<String>,
}

pub fn catalog(store: &SettingsStore, settings: &Settings, local: &OllamaClient) -> Catalog {
    let config = Config::read(settings);
    let include_local = config.as_ref().is_none_or(Config::includes_local);
    let mut result = Catalog {
        models: Vec::new(),
        reachable: false,
        version: None,
        error: None,
        remote_error: None,
    };
    if include_local {
        let local = local.clone().with_timeout(Duration::from_secs(4));
        match local.version() {
            Ok(version) => {
                result.version = version;
                result.reachable = true;
                match local.list_models() {
                    Ok(models) => {
                        result
                            .models
                            .extend(models.into_iter().map(|info| ListedModel {
                                id: info.name.clone(),
                                info,
                                machine: "This computer".to_owned(),
                                remote: false,
                            }))
                    }
                    Err(err) => result.error = Some(err.message),
                }
            }
            Err(err) => result.error = Some(err.message),
        }
    }
    if let Some(config) = config {
        let remote = remote_catalog(store, &config);
        match remote {
            Ok(models) => {
                result.reachable = true;
                result.models.extend(models);
            }
            Err(err) => result.remote_error = Some(err),
        }
    }
    result
}

pub fn remote_catalog(store: &SettingsStore, config: &Config) -> Result<Vec<ListedModel>, String> {
    config
        .destination(store)
        .and_then(|destination| {
            let client = destination.client.with_timeout(Duration::from_secs(5));
            let models = client.list_models().map_err(|e| e.message)?;
            Ok(models
                .into_iter()
                .filter(|model| check_model_name(&model.name).is_ok())
                .map(|info| ListedModel {
                    id: config.address.model_id(&info.name),
                    info,
                    machine: config.address.origin().to_owned(),
                    remote: true,
                })
                .collect::<Vec<_>>())
        })
        .map_err(|err| {
            format!(
                "Ollama on {} could not list models. {err}",
                config.address.origin()
            )
        })
}

fn default_model(
    settings: &Settings,
    local: &OllamaClient,
    cancel: &CancelToken,
) -> Result<String, String> {
    let saved = settings.model();
    // With only the other computer in use, this computer's Ollama is not asked anything.
    if Config::read(settings).is_some_and(|config| !config.includes_local()) {
        if saved.is_empty() {
            return Err("Choose a model for the other Ollama machine in Settings first.".into());
        }
        return Ok(saved.to_owned());
    }
    crate::settings::service::model_for_settings(
        settings,
        || local.list_models_cancellable(cancel),
        |name| local.model_details_cancellable(name, cancel),
    )
}

pub fn resolve_model(
    store: &SettingsStore,
    settings: &Settings,
    local: &OllamaClient,
    requested: &str,
) -> Result<(String, Destination), String> {
    resolve_model_cancellable(store, settings, local, requested, &CancelToken::new())
}

pub fn resolve_model_cancellable(
    store: &SettingsStore,
    settings: &Settings,
    local: &OllamaClient,
    requested: &str,
    cancel: &CancelToken,
) -> Result<(String, Destination), String> {
    let model = if requested.is_empty() {
        default_model(settings, local, cancel)?
    } else {
        requested.to_owned()
    };
    let destination = Destination::from_id(store, settings, local, &model)?;
    Ok((model, destination))
}

#[derive(Clone, Debug, Default)]
struct Peer(Arc<Mutex<Option<IpAddr>>>);

impl Peer {
    fn set(&self, addr: SocketAddr) {
        *self.0.lock().unwrap_or_else(|err| err.into_inner()) = Some(canonical_ip(addr.ip()));
    }

    fn take(&self) -> Option<IpAddr> {
        self.0.lock().unwrap_or_else(|err| err.into_inner()).take()
    }
}

#[derive(Debug)]
struct Transport {
    address: Address,
    client: Client,
    peer: Peer,
    observe_path: &'static str,
    pin: Pin,
}

impl SelfHostedTransport for Transport {
    fn send(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
    ) -> observatory_ollama::Result<Box<dyn Read + Send>> {
        let method = Method::from_bytes(method.as_bytes())
            .map_err(|_| OllamaError::new(ErrorKind::Protocol, "Invalid Ollama request method"))?;
        self.pin
            .check(self.address.url.host_str().unwrap_or_default())?;
        let mut url = self.address.url.clone();
        url.set_path(path);
        let mut request = self
            .client
            .request(method, url)
            .header("Accept", "application/json, application/x-ndjson");
        if let Some(body) = body {
            request = request
                .header("Content-Type", "application/json")
                .body(body.to_vec());
        }
        let peer = (path == self.observe_path).then(|| self.peer.clone());
        let (send, receive) = channel(2);
        let worker = tauri::async_runtime::spawn(async move {
            let send_response = async {
                let mut response = request.send().await.map_err(connection_error)?;
                if let (Some(peer), Some(addr)) = (peer, response.remote_addr()) {
                    peer.set(addr);
                }
                // reqwest has removed HTTP transfer framing. Give the Ollama parser a
                // close-delimited stream with the server's status and decoded body.
                let head = format!(
                    "HTTP/1.1 {} Remote Ollama\r\nConnection: close\r\n\r\n",
                    response.status().as_u16()
                );
                if send.send(Ok(head.into_bytes())).await.is_err() {
                    return Ok(());
                }
                while let Some(chunk) = response.chunk().await.map_err(connection_error)? {
                    if !chunk.is_empty() && send.send(Ok(chunk.to_vec())).await.is_err() {
                        break;
                    }
                }
                Ok(())
            };
            if let Err(err) = send_response.await {
                let _ = send.send(Err(err)).await;
            }
        });
        Ok(Box::new(ResponseReader {
            receive,
            worker,
            buffer: Cursor::new(Vec::new()),
        }))
    }
}

fn connection_error(err: reqwest::Error) -> io::Error {
    // Ollama's parser supplies the timeout message. Avoid echoing the URL or HTTP data
    // from reqwest in generic connection failures.
    if err.is_timeout() {
        io::Error::new(
            io::ErrorKind::TimedOut,
            "The other Ollama server took too long to respond",
        )
    } else {
        io::Error::other(
            "Could not reach the other Ollama server. Check its address and connection.",
        )
    }
}

struct ResponseReader {
    receive: Receiver<io::Result<Vec<u8>>>,
    worker: JoinHandle<()>,
    buffer: Cursor<Vec<u8>>,
}

impl Read for ResponseReader {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        if target.is_empty() {
            return Ok(0);
        }
        if self.buffer.position() == self.buffer.get_ref().len() as u64 {
            match self.receive.try_recv() {
                Ok(chunk) => self.buffer = Cursor::new(chunk?),
                Err(_) if self.receive.is_closed() && self.receive.is_empty() => return Ok(0),
                Err(_) => {
                    std::thread::sleep(Duration::from_millis(40));
                    return Err(io::ErrorKind::WouldBlock.into());
                }
            }
        }
        self.buffer.read(target)
    }
}

impl Drop for ResponseReader {
    fn drop(&mut self) {
        self.worker.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{FakeOllama, TempDir, json_reply};

    #[test]
    fn addresses_are_normalised_and_classified_before_approval() {
        for address in [
            "HTTP://127.0.0.1:11434/",
            "http://localhost",
            "http://192.168.1.2",
            "http://[::1]",
            "https://[fd00::1]",
            "http://[::ffff:10.0.0.1]",
        ] {
            assert!(Address::parse(address).unwrap().private, "{address}");
        }
        assert_eq!(
            Address::parse(" HTTPS://LOCALHOST:443/ ").unwrap().origin(),
            "https://localhost"
        );
        for address in [
            "http://169.254.0.1",
            "http://[fe80::1]",
            "http://[::ffff:169.254.1.1]",
            "http://100.64.0.1",
            "https://example.com",
            "http://172.32.0.1",
            "http://[2001:db8::1]",
        ] {
            assert!(!Address::parse(address).unwrap().private, "{address}");
            let area = TempDir::new();
            let store = SettingsStore::open(&area.0).unwrap();
            assert!(
                save(&store, &json!({ "address": address }), |_| {
                    Confirmation::Declined
                })
                .is_err()
            );
            assert!(store.get().unwrap().get(KEY).is_none());
        }
        for address in [
            "http://169.254.169.254",
            "http://[::ffff:169.254.169.254]",
            "http://[fd00:ec2::254]",
            "http://metadata.google.internal",
            "http://METADATA.GOOGLE.INTERNAL.",
            "file:///tmp/a",
            "http://@localhost",
            "http://user@localhost",
            "http://localhost/api",
            "http://localhost?q=x",
            "http:///localhost",
            "http://localhost:0",
            "http://local\r\nhost",
            "http://local\\host",
        ] {
            assert!(Address::parse(address).is_err(), "{address}");
        }
    }

    #[test]
    fn edited_or_restored_settings_cannot_approve_an_origin() {
        let area = TempDir::new();
        let store = SettingsStore::open(&area.0).unwrap();
        let origin = "https://example.com";
        let value = json!({"address": origin, "only": true});
        let forged = store
            .update(|s| {
                s.set(
                    KEY,
                    json!({"address": origin, "approvedOrigin": origin, "only": true}),
                );
            })
            .unwrap();
        let client = OllamaClient::new("127.0.0.1:9".parse().unwrap()).unwrap();
        let id = Address::parse(origin).unwrap().model_id("test");
        assert!(
            Destination::from_id(&store, &forged, &client, &id)
                .unwrap_err()
                .contains("Confirm")
        );
        assert!(super::save(&store, &value, |_| Confirmation::Declined).is_err());
        let file = Approval::file(&store);
        assert!(!file.exists());
        assert!(
            crate::data::layout::check_rel_path(file.file_name().unwrap().to_str().unwrap())
                .is_err()
        );

        let saved = super::save(&store, &value, |_| Confirmation::Confirmed).unwrap();
        assert_eq!(saved.get(KEY).unwrap().to_serde_json(), value);
        assert!(Destination::from_id(&store, &saved, &client, &id).is_ok());
        let other_area = TempDir::new();
        let other_store = SettingsStore::open(&other_area.0).unwrap();
        assert!(Destination::from_id(&other_store, &saved, &client, &id).is_err());
        let other_origin = Address::parse("https://other.example.com").unwrap();
        let mut changed = saved.clone();
        changed.set(KEY, json!({"address": other_origin.origin(), "only": true}));
        assert!(
            Destination::from_id(&store, &changed, &client, &other_origin.model_id("test"))
                .is_err()
        );

        let settings_ipc = crate::settings::service::SettingsService::new(Arc::new(store), client);
        assert!(
            settings_ipc
                .save(&json!({"remoteOllama": {"address": other_origin.origin()}}))
                .is_err()
        );
    }

    fn workspace_granted(
        store: &SettingsStore,
        id: &str,
        local: &OllamaClient,
        folder: &str,
    ) -> bool {
        let settings = store.get().unwrap();
        Destination::from_id(store, &settings, local, id)
            .unwrap()
            .workspace_access(store, &settings)
            .is_some_and(|access| access.includes(Capability::Read, folder))
    }

    #[test]
    fn off_forgets_network_and_workspace_approval_even_if_settings_are_restored() {
        let area = TempDir::new();
        let project = TempDir::in_workspace();
        let store = SettingsStore::open(&area.0).unwrap();
        let folders = [project.0.to_str().unwrap()];
        store
            .update(|s| s.set("allowedFolders", json!(folders)))
            .unwrap();
        let local = OllamaClient::new("127.0.0.1:9".parse().unwrap()).unwrap();
        for origin in ["https://example.com", "http://192.168.1.20:11434"] {
            let address = Address::parse(origin).unwrap();
            let id = address.model_id("test");
            let value = json!({"address": origin});
            super::save(&store, &value, |_| Confirmation::Confirmed).unwrap();
            let backed_up = save_workspace(&store, origin, Capability::Read, true, |_| {
                Confirmation::Confirmed
            })
            .unwrap();
            let destination = Destination::from_id(&store, &backed_up, &local, &id).unwrap();
            let canonical = workspace(&backed_up);
            assert!(
                destination
                    .workspace_access(&store, &backed_up)
                    .unwrap()
                    .includes(Capability::Read, &canonical[0])
            );
            assert!(Approval::file(&store).is_file());

            super::save(&store, &Value::Null, |_| {
                panic!("turning off does not need confirmation")
            })
            .unwrap();
            assert!(!Approval::file(&store).exists());
            assert!(Config::read(&store.get().unwrap()).is_none());
            assert!(destination.workspace_access(&store, &backed_up).is_none());
            if address.private {
                // A home-network address needs no network confirmation, but it comes back
                // with a fresh record and no workspace grants.
                super::save(&store, &value, |_| panic!("private address prompted")).unwrap();
                assert!(!workspace_granted(&store, &id, &local, &canonical[0]));
                super::save(&store, &Value::Null, |_| unreachable!()).unwrap();
            } else {
                // Re-entering the same public address asks again.
                assert!(super::save(&store, &value, |_| Confirmation::Declined).is_err());
            }

            // This is the permissions portion of settings restored from the old backup.
            // Neither its remote address nor its local grants restores the machine approval.
            let kept = crate::permissions::restore::keep(&backed_up);
            let restored = store
                .update(|s| crate::permissions::restore::put_back(s, &kept))
                .unwrap();
            if address.private {
                // Chats can go to a home-network address, but with no workspace grants.
                assert!(!workspace_granted(&store, &id, &local, &canonical[0]));
            } else {
                assert!(Destination::from_id(&store, &restored, &local, &id).is_err());
            }
            let reconnected = super::save(&store, &value, |_| Confirmation::Confirmed).unwrap();
            let new = Destination::from_id(&store, &reconnected, &local, &id).unwrap();
            assert!(
                !new.workspace_access(&store, &reconnected)
                    .unwrap()
                    .includes(Capability::Read, &canonical[0])
            );
            assert!(destination.workspace_access(&store, &reconnected).is_none());
            store.update(|s| s.set(KEY, JsonValue::Null)).unwrap();
            assert!(
                Approval::file(&store).exists(),
                "restore only replaces settings"
            );
            forget_disconnected(&store).unwrap();
            assert!(!Approval::file(&store).exists());
        }
    }

    /// Review step 3: the address and its approval are two files. A failed write of either
    /// leaves no grants without their own confirmed approval, and saving again recovers.
    #[test]
    fn a_failed_two_file_save_never_leaves_grants_without_their_approval() {
        use observatory_chats::fault::{self, Fault};
        let area = TempDir::new();
        let project = TempDir::in_workspace();
        let store = SettingsStore::open(&area.0).unwrap();
        store
            .update(|s| s.set("allowedFolders", json!([project.0.to_str().unwrap()])))
            .unwrap();
        let local = OllamaClient::new("127.0.0.1:9".parse().unwrap()).unwrap();
        let (old, new) = ("https://example.com", "https://other.example.com");
        let old_id = Address::parse(old).unwrap().model_id("test");
        save(&store, &json!({"address": old}), |_| {
            Confirmation::Confirmed
        })
        .unwrap();
        let granted = save_workspace(&store, old, Capability::Read, true, |_| {
            Confirmation::Confirmed
        })
        .unwrap();
        let folder = workspace(&granted)[0].clone();
        assert!(workspace_granted(&store, &old_id, &local, &folder));
        let address = || Config::read(&store.get().unwrap()).map(|c| c.address.origin().to_owned());

        // The approval cannot be written: nothing changes, the old grants stay with it.
        {
            let _fault = fault::inject(&Approval::file(&store), Fault::CrashBeforeRename);
            let error = save(&store, &json!({"address": new}), |_| {
                Confirmation::Confirmed
            })
            .unwrap_err();
            assert!(error.contains("approval"), "{error}");
        }
        assert_eq!(address().as_deref(), Some(old));
        assert!(workspace_granted(&store, &old_id, &local, &folder));

        // The address cannot be written after the new approval: the old approval and its
        // grants are gone, so the old address can neither send nor read until confirmed again.
        {
            let _fault = fault::inject(store.file(), Fault::CrashBeforeRename);
            let error = save(&store, &json!({"address": new}), |_| {
                Confirmation::Confirmed
            })
            .unwrap_err();
            assert!(error.contains("confirm the address again"), "{error}");
        }
        assert_eq!(address().as_deref(), Some(old));
        let settings = store.get().unwrap();
        assert!(Destination::from_id(&store, &settings, &local, &old_id).is_err());
        assert!(Approval::read(&store, old).is_none());
        let pending = Approval::read(&store, new).unwrap();
        assert!(
            pending.workspace.0.is_empty(),
            "the new record has no grants"
        );
        // Choosing the old address again asks; declining changes nothing.
        assert!(save(&store, &json!({"address": old}), |_| Confirmation::Declined).is_err());
        assert!(Approval::read(&store, old).is_none());

        // Saving again finishes the change, with no workspace grants for the new address.
        let saved = save(&store, &json!({"address": new}), |_| {
            Confirmation::Confirmed
        })
        .unwrap();
        assert_eq!(Config::read(&saved).unwrap().address.origin(), new);
        let new_id = Address::parse(new).unwrap().model_id("test");
        assert!(!workspace_granted(&store, &new_id, &local, &folder));
        // And confirming the old address again brings back the connection, not its grants.
        save(&store, &json!({"address": old}), |_| {
            Confirmation::Confirmed
        })
        .unwrap();
        assert!(!workspace_granted(&store, &old_id, &local, &folder));
    }

    /// Review follow-up 6: a first address has no earlier approval, so a failed address
    /// write does not claim one was removed.
    #[test]
    fn a_failed_first_save_does_not_mention_an_earlier_approval() {
        use observatory_chats::fault::{self, Fault};
        let area = TempDir::new();
        let store = SettingsStore::open(&area.0).unwrap();
        store.update(|s| s.set("theme", "dark")).unwrap();
        assert!(!Approval::file(&store).exists());
        let error = {
            let _fault = fault::inject(store.file(), Fault::CrashBeforeRename);
            save(&store, &json!({"address": "https://example.com"}), |_| {
                Confirmation::Confirmed
            })
            .unwrap_err()
        };
        assert!(
            error.starts_with("Could not save the Ollama address"),
            "{error}"
        );
        assert!(!error.contains("earlier approval"), "{error}");
        assert!(Config::read(&store.get().unwrap()).is_none());
    }

    /// Review follow-up 2: the connection's lasting id survives grant changes and ends when
    /// the connection is turned off, so saved history choices end with it.
    #[test]
    fn the_address_id_lasts_while_connected_and_ends_when_turned_off() {
        let area = TempDir::new();
        let project = TempDir::in_workspace();
        let store = SettingsStore::open(&area.0).unwrap();
        store
            .update(|s| s.set("allowedFolders", json!([project.0.to_str().unwrap()])))
            .unwrap();
        let local = OllamaClient::new("127.0.0.1:9".parse().unwrap()).unwrap();
        let origin = "http://192.168.1.20:11434";
        let id = Address::parse(origin).unwrap().model_id("test");
        let address_id = || {
            let settings = store.get().unwrap();
            Destination::from_id(&store, &settings, &local, &id)
                .unwrap()
                .address_id
        };
        save(&store, &json!({"address": origin}), |_| unreachable!()).unwrap();
        let first = address_id();
        assert!(first.is_some());
        save_workspace(&store, origin, Capability::Read, true, |_| {
            Confirmation::Confirmed
        })
        .unwrap();
        assert_eq!(address_id(), first, "a grant change keeps it");
        save(&store, &json!({"address": origin}), |_| unreachable!()).unwrap();
        assert_eq!(address_id(), first, "saving the same address keeps it");
        save(&store, &Value::Null, |_| unreachable!()).unwrap();
        save(&store, &json!({"address": origin}), |_| unreachable!()).unwrap();
        assert_ne!(address_id(), first, "off and on again: a new one");
    }

    /// Plain-HTTP `localhost` is this PC's loopback: saved with no dialog and no recorded
    /// machine, it reaches the server on every request, also after off and on again.
    #[test]
    fn plain_http_localhost_is_saved_and_answers_from_save_to_request() {
        use observatory_ollama::{FinishReason, StreamConfig};
        let fake = FakeOllama::start(|_, stream| {
            crate::test_support::stream_lines(
                stream,
                &[json!({"message": {"role": "assistant", "content": "hi"}})],
            )
        });
        let area = TempDir::new();
        let store = SettingsStore::open(&area.0).unwrap();
        let local = OllamaClient::new("127.0.0.1:9".parse().unwrap()).unwrap();
        let origin = format!("http://localhost:{}", fake.addr.port());
        let id = Address::parse(&origin).unwrap().model_id("test");
        assert!(!Address::parse(&origin).unwrap().http_hostname());
        for round in 0..2 {
            save(&store, &json!({"address": origin}), |_| {
                unreachable!("a home-network address needs no dialog")
            })
            .unwrap();
            let settings = store.get().unwrap();
            let destination = Destination::from_id(&store, &settings, &local, &id).unwrap();
            let outcome = destination.client().stream_chat(
                &json!({"model": "test", "messages": [{"role": "user", "content": "hello"}]}),
                &CancelToken::new(),
                &StreamConfig::default(),
                |_| {},
            );
            assert_eq!(
                outcome.reason,
                FinishReason::Completed,
                "round {round}: {:?}",
                outcome.error
            );
            let bodies: Vec<_> = fake
                .requests
                .lock()
                .unwrap()
                .iter()
                .filter(|(path, _)| path == "/api/chat")
                .map(|(_, body)| body.clone())
                .collect();
            assert_eq!(bodies.len(), round + 1);
            assert_eq!(bodies[round]["messages"][0]["content"], "hello");
            save(&store, &Value::Null, |_| unreachable!()).unwrap();
        }
    }

    /// H7 migration: a record saved before connections had ids gets them once, and keeps them.
    /// A home-network address saved before records existed gets an empty record.
    #[test]
    fn older_approval_records_get_connection_ids_once() {
        let area = TempDir::new();
        let store = SettingsStore::open(&area.0).unwrap();
        let local = OllamaClient::new("127.0.0.1:9".parse().unwrap()).unwrap();
        let origin = "http://192.168.1.20:11434";
        let id = Address::parse(origin).unwrap().model_id("test");
        store
            .update(|s| s.set(KEY, json!({"address": origin})))
            .unwrap();
        let ids = || {
            let settings = store.get().unwrap();
            let d = Destination::from_id(&store, &settings, &local, &id).unwrap();
            (d.address_id.clone(), d.connection_id.clone())
        };
        // No record at all (an older home-network save).
        assert!(!Approval::file(&store).exists());
        let first = ids();
        assert!(first.0.is_some() && first.1.is_some());
        assert!(Approval::file(&store).exists());
        assert_eq!(ids(), first, "created once");
        // A record without ids (an older version wrote it).
        std::fs::write(
            Approval::file(&store),
            json!({"origin": origin, "peer_ip": null, "workspace": {"read": ["C:/x"]}}).to_string(),
        )
        .unwrap();
        let migrated = ids();
        assert!(migrated.0.is_some() && migrated.0 != first.0);
        assert_eq!(ids(), migrated, "saved, so it lasts");
        let record = Approval::read(&store, origin).unwrap();
        assert_eq!(record.address_id, migrated.0);
        assert!(record.workspace.0.contains_key("read"), "grants are kept");
    }

    /// Saving the same plain-HTTP name again confirms it afresh when its record never stored
    /// the machine, so the machine can be recorded. A record with a machine is kept.
    #[test]
    fn saving_a_pinless_http_name_again_confirms_it_afresh() {
        let area = TempDir::new();
        let store = SettingsStore::open(&area.0).unwrap();
        let origin = "http://ollama-box.invalid:11434";
        store
            .update(|s| s.set(KEY, json!({"address": origin})))
            .unwrap();
        let address = Address::parse(origin).unwrap();
        Approval::new(&address, None).write(&store).unwrap();
        let asked = std::cell::Cell::new(0);
        let error = save(&store, &json!({"address": origin}), |_| {
            asked.set(asked.get() + 1);
            Confirmation::Declined
        })
        .unwrap_err();
        assert_eq!(asked.get(), 1, "{error}");
        Approval::new(&address, Some("192.168.1.30".parse().unwrap()))
            .write(&store)
            .unwrap();
        save(&store, &json!({"address": origin}), |_| unreachable!()).unwrap();
    }

    /// H11: a destination stops being current when the connection is turned off, replaced or
    /// turned on again, and this PC's when only the other computer is in use.
    #[test]
    fn a_destination_is_current_only_while_its_connection_lasts() {
        let area = TempDir::new();
        let store = SettingsStore::open(&area.0).unwrap();
        let local = OllamaClient::new("127.0.0.1:9".parse().unwrap()).unwrap();
        let origin = "http://192.168.1.20:11434";
        let id = Address::parse(origin).unwrap().model_id("test");
        save(&store, &json!({"address": origin}), |_| unreachable!()).unwrap();
        let settings = store.get().unwrap();
        let remote = Destination::from_id(&store, &settings, &local, &id).unwrap();
        let here = Destination::from_id(&store, &settings, &local, "test").unwrap();
        assert!(remote.still_current(&store, &store.get().unwrap()));
        assert!(here.still_current(&store, &store.get().unwrap()));
        save(&store, &Value::Null, |_| unreachable!()).unwrap();
        assert!(!remote.still_current(&store, &store.get().unwrap()));
        save(&store, &json!({"address": origin}), |_| unreachable!()).unwrap();
        assert!(
            !remote.still_current(&store, &store.get().unwrap()),
            "a new connection"
        );
        save(
            &store,
            &json!({"address": origin, "only": true}),
            |_| unreachable!(),
        )
        .unwrap();
        assert!(!here.still_current(&store, &store.get().unwrap()));
    }

    #[test]
    fn a_removed_folder_loses_its_grant_and_comes_back_without_it() {
        let area = TempDir::new();
        let project = TempDir::in_workspace();
        let store = SettingsStore::open(&area.0).unwrap();
        let folder = project.0.to_str().unwrap();
        let path = json!({"path": folder});
        crate::dev::service::folder_add(&store, &path).unwrap();
        let local = OllamaClient::new("127.0.0.1:9".parse().unwrap()).unwrap();
        let origin = "http://192.168.1.20:11434";
        let id = Address::parse(origin).unwrap().model_id("test");
        save(&store, &json!({"address": origin}), |_| unreachable!()).unwrap();
        let granted = save_workspace(&store, origin, Capability::Read, true, |_| {
            Confirmation::Confirmed
        })
        .unwrap();
        let canonical = workspace(&granted)[0].clone();
        assert!(workspace_granted(&store, &id, &local, &canonical));
        let scope = |store: &SettingsStore| Approval::read(store, origin).unwrap().connection_id;
        let started = scope(&store);
        // Adding a folder that narrows nothing keeps in-flight replies going.
        crate::dev::service::folder_add(&store, &path).unwrap();
        assert_eq!(scope(&store), started);

        crate::dev::service::folder_remove(&store, &json!({"path": canonical})).unwrap();
        // F3: a narrowed grant ends the scope of in-flight replies, as a direct toggle does.
        assert_ne!(scope(&store), started);
        crate::dev::service::folder_add(&store, &path).unwrap();
        assert!(!workspace_granted(&store, &id, &local, &canonical));
        let status = Config::read(&store.get().unwrap())
            .unwrap()
            .workspace_status(&store, &store.get().unwrap());
        assert_eq!(status["read"]["allowed"], 0);
    }

    #[test]
    fn startup_cleanup_ignores_old_damaged_copies_but_not_a_damaged_file() {
        let area = TempDir::new();
        let store = SettingsStore::open(&area.0).unwrap();
        let origin = "http://192.168.1.20:11434";
        save(&store, &json!({"address": origin}), |_| unreachable!()).unwrap();
        // The connection is switched off by a restore, which leaves the approval behind.
        store.update(|s| s.set(KEY, JsonValue::Null)).unwrap();
        let dir = store.file().parent().unwrap().to_owned();
        std::fs::write(dir.join("settings.damaged-2026-01-01.json"), "{").unwrap();
        assert!(!store.file_state().unwrap().is_fine());
        assert!(Approval::file(&store).exists());
        forget_disconnected(&store).unwrap();
        assert!(
            !Approval::file(&store).exists(),
            "an old copy does not block cleanup"
        );

        // The current file unreadable: the approval is left alone.
        save(&store, &json!({"address": origin}), |_| unreachable!()).unwrap();
        std::fs::write(store.file(), "{").unwrap();
        forget_disconnected(&store).unwrap();
        assert!(Approval::file(&store).exists());
    }

    #[test]
    fn a_remote_redirect_is_refused_without_contacting_its_target() {
        let target = FakeOllama::start(|_, stream| json_reply(stream, 200, &json!({"models":[] })));
        let origin = Address::parse(&format!("http://{}", target.addr))
            .unwrap()
            .origin()
            .to_owned();
        let redirect = FakeOllama::start(move |_, stream| {
            use std::io::Write;
            write!(stream, "HTTP/1.1 302 Found\r\nLocation: {origin}/api/tags\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        });
        let address = Address::parse(&format!("http://{}", redirect.addr)).unwrap();
        let destination = Destination::remote(&address, None).unwrap();
        let err = destination.client().list_models().unwrap_err();
        assert!(err.message.contains("redirect"), "{}", err.message);
        assert!(target.requests.lock().unwrap().is_empty());
    }

    #[test]
    fn an_http_host_that_now_points_elsewhere_is_refused_before_anything_is_sent() {
        use observatory_ollama::{FinishReason, StreamConfig};
        let approved =
            FakeOllama::start(|_, stream| crate::test_support::stream_lines(stream, &[]));
        let port = approved.addr.port();
        // Another machine listening on the same port, where a changed name would lead.
        let other = FakeOllama::start_at(&format!("127.0.0.2:{port}"), |_, stream| {
            crate::test_support::stream_lines(stream, &[])
        });
        let other_ip: IpAddr = "127.0.0.2".parse().unwrap();
        let approved_ip = approved.addr.ip();
        let host = "ollama.test";
        let address = Address::parse(&format!("http://{host}:{port}")).unwrap();
        assert!(address.http_hostname());
        let destination = |pinned: Option<IpAddr>, now: Vec<IpAddr>| {
            let client = address.pinned_client(approved_ip).unwrap();
            let lookup: Arc<LookupFn> = Arc::new(move |name: &str| {
                assert_eq!(name, host);
                Ok(now.clone())
            });
            Destination::with_transport(&address, client, pinned, Pin::Host(pinned, lookup))
        };
        let chat = |destination: &Destination| {
            destination.client().stream_chat(
                &json!({"model": "test", "messages": [{"role": "user", "content": "C:/work"}]}),
                &CancelToken::new(),
                &StreamConfig::default(),
                |_| {},
            )
        };
        let sent = |server: &FakeOllama| server.requests.lock().unwrap().len();

        // The name now points to the other machine: refused, and neither machine hears it.
        let outcome = chat(&destination(Some(approved_ip), vec![other_ip]));
        assert_ne!(outcome.reason, FinishReason::Completed);
        let error = outcome.error.unwrap();
        assert_eq!(error.kind, ErrorKind::RequestRefused);
        assert!(
            error.message.contains("different machine"),
            "{}",
            error.message
        );
        assert_eq!((sent(&approved), sent(&other)), (0, 0));

        // An approval without a recorded machine cannot prove anything either.
        let outcome = chat(&destination(None, vec![approved_ip]));
        assert_eq!(outcome.error.unwrap().kind, ErrorKind::RequestRefused);
        assert_eq!((sent(&approved), sent(&other)), (0, 0));

        // Review step 3: a raw listener where the changed name leads counts every byte that
        // reaches it, headers and body alike. None may arrive.
        let changed = std::net::TcpListener::bind(("127.0.0.3", port)).unwrap();
        changed.set_nonblocking(true).unwrap();
        let changed_ip: IpAddr = "127.0.0.3".parse().unwrap();
        let outcome = chat(&destination(Some(approved_ip), vec![changed_ip]));
        assert_eq!(outcome.error.unwrap().kind, ErrorKind::RequestRefused);
        let mut received = 0usize;
        while let Ok((mut stream, _)) = changed.accept() {
            let mut bytes = Vec::new();
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_millis(200)))
                .unwrap();
            let _ = stream.read_to_end(&mut bytes);
            received += 1 + bytes.len();
        }
        assert_eq!(
            received, 0,
            "no connection and no byte reach the changed peer"
        );
        assert_eq!((sent(&approved), sent(&other)), (0, 0));

        // Back on the approved machine, the reply comes from it alone.
        let pinned = destination(Some(approved_ip), vec![approved_ip]);
        assert_eq!(chat(&pinned).reason, FinishReason::Completed);
        assert_eq!(pinned.take_peer(), (Some(approved_ip), None));
        // A name with several addresses still connects only to the approved machine.
        let both = destination(Some(approved_ip), vec![other_ip, approved_ip]);
        assert_eq!(chat(&both).reason, FinishReason::Completed);
        assert_eq!((sent(&approved), sent(&other)), (2, 0));
    }

    #[test]
    fn a_missing_default_never_chooses_a_remote_machine_implicitly() {
        let local = FakeOllama::start(|_, stream| json_reply(stream, 200, &json!({"models": []})));
        let remote = FakeOllama::start(|_, stream| {
            json_reply(stream, 200, &json!({"models": [{"name": "remote"}]}))
        });
        let area = TempDir::new();
        let store = SettingsStore::open(&area.0).unwrap();
        let client = OllamaClient::new(local.addr).unwrap();
        for only in [false, true] {
            let settings = save(
                &store,
                &json!({"address": format!("http://{}", remote.addr), "only": only}),
                |_| panic!("loopback prompted"),
            )
            .unwrap();
            assert!(resolve_model(&store, &settings, &client, "").is_err());
        }
        assert!(remote.requests.lock().unwrap().is_empty());
    }

    #[test]
    fn duplicate_model_names_stay_on_the_selected_fake_server() {
        let local = FakeOllama::start(|req, stream| {
            assert_eq!(req.path, "/api/show");
            json_reply(stream, 200, &crate::diag::fake_ollama::show_reply_with(&[]));
        });
        let remote = FakeOllama::start(|req, stream| {
            assert_eq!(req.path, "/api/show");
            assert_eq!(req.body["model"], "same:latest");
            json_reply(
                stream,
                200,
                &crate::diag::fake_ollama::show_reply_with(&["tools"]),
            );
        });
        let client = OllamaClient::new(local.addr).unwrap();
        let area = TempDir::new();
        let store = SettingsStore::open(&area.0).unwrap();
        let address = Address::parse(&format!("http://{}", remote.addr)).unwrap();
        let mut settings = save(&store, &json!({"address": address.origin()}), |_| {
            panic!("private address prompted")
        })
        .unwrap();
        let remote_id = address.model_id("same:latest");
        assert!(
            Destination::from_id(&store, &settings, &client, &remote_id)
                .unwrap()
                .details(&remote_id)
                .unwrap()
                .tools
        );
        assert!(
            !Destination::from_id(&store, &settings, &client, "same:latest")
                .unwrap()
                .details("same:latest")
                .unwrap()
                .tools
        );
        settings.set(KEY, JsonValue::Null);
        assert!(Destination::from_id(&store, &settings, &client, &remote_id).is_err());
    }
}
