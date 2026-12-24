//! Address approval, model identities and Rust-side transport for the connections a user can
//! add: Ollama on another computer, and (stage 7) a server that speaks the OpenAI chat API, on
//! this PC or another computer. Both follow the same consent rules, in this one place.
use crate::chat::service::check_model_name;
use crate::permissions::confirm::{ConfirmPrompt, Confirmation, RaiseAction, wrap_dialog_field};
use crate::permissions::model::Capability;
use observatory_chats::{JsonValue, Settings, SettingsStore, write_atomic};
use observatory_ollama::{
    COMPATIBLE_DEFAULT_CONTEXT, CancelToken, CompatibleProvider, ErrorKind, InferenceProvider,
    ModelSummary, OllamaClient, OllamaError, OllamaProvider, SelfHostedTransport, StreamConfig,
    compatible_quiet_limit,
};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::{Client, Method, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{self, Cursor, Read};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tauri::async_runtime::{JoinHandle, Receiver, channel};

pub const KEY: &str = "remoteOllama";
pub const SERVER_KEY: &str = "compatibleServer";
/// A model of the other computer's Ollama.
const PREFIX: &str = "@remote:";
/// A model of a compatible server on this PC, and of one on another computer.
const SERVER_PREFIX: &str = "@server:";
const REMOTE_SERVER_PREFIX: &str = "@remote-server:";
/// The "Context length" setting's range, used when a server does not report its own.
const CONTEXT_RANGE: std::ops::RangeInclusive<u64> = 512..=1_048_576;
/// The longest model name taken from a compatible server (llama-server's can be a file path).
const MAX_SERVER_MODEL_NAME: usize = 500;
const MODEL_ID_HASH_LEN: usize = 32;
const APPROVAL_LIMIT: u64 = 256 * 1024;
static SAVE_LOCK: Mutex<()> = Mutex::new(());

/// What a connection points at. Each kind has its own setting, approval file and model ids, so
/// allowing one never allows the other, even at the same address.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// Ollama on another computer.
    #[default]
    Ollama,
    /// A server that speaks the OpenAI chat API.
    Compatible,
}

impl Kind {
    pub const ALL: [Self; 2] = [Self::Ollama, Self::Compatible];

    pub fn key(self) -> &'static str {
        match self {
            Self::Ollama => KEY,
            Self::Compatible => SERVER_KEY,
        }
    }

    fn approval_file(self) -> &'static str {
        match self {
            Self::Ollama => "remote-ollama-approval.json",
            Self::Compatible => "compatible-server-approval.json",
        }
    }

    /// "the … address", "the … approval".
    fn noun(self) -> &'static str {
        match self {
            Self::Ollama => "Ollama",
            Self::Compatible => "server",
        }
    }

    /// The connection's name in Settings › Model.
    fn setting(self) -> &'static str {
        match self {
            Self::Ollama => "Ollama on another computer",
            Self::Compatible => "Your own server",
        }
    }

    /// The kind of connection a model id belongs to, or `None` for this PC's Ollama.
    fn of_id(id: &str) -> Option<Self> {
        if id.starts_with(PREFIX) {
            Some(Self::Ollama)
        } else if is_server(id) {
            Some(Self::Compatible)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug)]
pub struct Address {
    kind: Kind,
    url: Url,
    private: bool,
}

/// Hosts of well-known cloud model services, with everything under them.
const CLOUD_HOSTS: &[&str] = &[
    "ai21.com",
    "aliyuncs.com",
    "amazonaws.com",
    "anthropic.com",
    "anyscale.com",
    "azure.com",
    "cerebras.ai",
    "cloudflare.com",
    "cohere.ai",
    "cohere.com",
    "deepinfra.com",
    "deepseek.com",
    "fireworks.ai",
    "googleapis.com",
    "groq.com",
    "huggingface.co",
    "hyperbolic.xyz",
    "mistral.ai",
    "moonshot.ai",
    "moonshot.cn",
    "nvidia.com",
    "ollama.com",
    "openai.com",
    "openrouter.ai",
    "perplexity.ai",
    "replicate.com",
    "sambanova.ai",
    "together.ai",
    "together.xyz",
    "x.ai",
];

fn cloud_host(host: &str) -> bool {
    let host = host.trim_end_matches('.');
    CLOUD_HOSTS.iter().any(|cloud| {
        host.strip_suffix(cloud)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    })
}

const NOT_FOUND: &str =
    "Could not find this computer on the network. Check the address and try again.";
const PUBLIC_REFUSED: &str = "Observatory only connects to servers on this PC or your own network, so a public internet address can't be used.";

impl Address {
    fn parse(kind: Kind, input: &str) -> Result<Self, String> {
        let noun = kind.noun();
        let mut input = input.trim();
        if input.len() > 512 || input.chars().any(char::is_control) || input.contains('\\') {
            return Err(match kind {
                Kind::Ollama => "Enter an HTTP or HTTPS address for Ollama.".to_owned(),
                Kind::Compatible => "Enter an HTTP or HTTPS address for your server.".to_owned(),
            });
        }
        if kind == Kind::Compatible {
            // Other apps ask for this address with the API's own path on the end.
            let bare = input.trim_end_matches('/');
            input = bare.strip_suffix("/v1").unwrap_or(input);
        }
        let (scheme, authority) = input.split_once("://").unwrap_or(("", ""));
        let scheme = scheme.to_ascii_lowercase();
        if !matches!(scheme.as_str(), "http" | "https") || authority.starts_with('/') {
            return Err(format!(
                "Start the {noun} address with http:// or https://."
            ));
        }
        // Reject credentials (including empty userinfo), and accept an origin only.
        if authority.contains(['@', '?', '#']) || authority.trim_end_matches('/').contains('/') {
            return Err(match kind {
                Kind::Ollama => "Use only the Ollama server address and port, without a path, login, query or fragment.".to_owned(),
                Kind::Compatible => "Use only the server's address and port, without a path, login, query or fragment.".to_owned(),
            });
        }
        let mut url = Url::parse(input).map_err(|_| format!("This {noun} address is invalid."))?;
        if url.host().is_none() || url.port() == Some(0) || url.path() != "/" {
            return Err(match kind {
                Kind::Ollama => "Enter an Ollama server and a valid port, with no path.".to_owned(),
                Kind::Compatible => "Enter a server and a valid port, with no path.".to_owned(),
            });
        }
        if kind == Kind::Compatible && url.scheme() == "http" && url.host_str() == Some("localhost")
        {
            // One name for this PC, so its model ids don't depend on how it was typed. HTTPS
            // keeps the name: the server's certificate may be for `localhost` only.
            let _ = url.set_host(Some("127.0.0.1"));
        }
        let host = url.host_str().unwrap_or_default();
        let ip = host.trim_matches(['[', ']']).parse::<IpAddr>().ok();
        if metadata_hostname(host) || ip.is_some_and(metadata_ip) {
            return Err(match kind {
                Kind::Ollama => "Cloud metadata addresses cannot be used for Ollama.".into(),
                Kind::Compatible => "Cloud metadata addresses cannot be used.".into(),
            });
        }
        if kind == Kind::Compatible {
            if cloud_host(host) {
                return Err(format!(
                    "{host} is a cloud service. Observatory only uses models on your own computers, so it can't be added."
                ));
            }
            if ip.is_some_and(|ip| canonical_ip(ip).is_unspecified()) {
                return Err(
                    "Use 127.0.0.1 for a server on this PC, or the other computer's own address."
                        .into(),
                );
            }
            if ip.is_some_and(|ip| !own_network(ip)) {
                return Err(PUBLIC_REFUSED.into());
            }
        }
        let private = host == "localhost" || ip.is_some_and(private_ip);
        Ok(Self { kind, url, private })
    }

    fn ip(&self) -> Option<IpAddr> {
        let host = self.url.host_str()?;
        host.trim_matches(['[', ']']).parse().ok()
    }

    /// A compatible server on this PC: it is treated like this PC's own Ollama.
    fn this_pc(&self) -> bool {
        self.kind == Kind::Compatible
            && (self.url.host_str() == Some("localhost")
                || self.ip().is_some_and(|ip| canonical_ip(ip).is_loopback()))
    }

    /// Where such a server is reached directly, without the transport other computers need.
    fn direct(&self) -> Option<SocketAddr> {
        let port = self.url.port_or_known_default()?;
        (self.this_pc() && self.url.scheme() == "http")
            .then_some(SocketAddr::new(canonical_ip(self.ip()?), port))
    }

    fn origin(&self) -> &str {
        self.url.as_str().trim_end_matches('/')
    }

    fn model_id(&self, name: &str) -> String {
        use std::fmt::Write;
        let digest = Sha256::digest(self.origin().as_bytes());
        let mut id = String::from(match self.kind {
            Kind::Ollama => PREFIX,
            Kind::Compatible if self.this_pc() => SERVER_PREFIX,
            Kind::Compatible => REMOTE_SERVER_PREFIX,
        });
        for byte in &digest[..MODEL_ID_HASH_LEN / 2] {
            let _ = write!(id, "{byte:02x}");
        }
        id.push(':');
        id.push_str(name);
        id
    }

    /// A host name that could point to another machine later, and so is pinned to the machine
    /// approved for it. For Ollama that is a plain-HTTP one (HTTPS proves the name itself). A
    /// compatible server's is pinned either way: it must never reach a public address.
    /// `localhost` is not one: every client resolves it to this PC's loopback address
    /// (`client_builder`).
    fn pinned_name(&self) -> bool {
        (self.kind == Kind::Compatible || self.url.scheme() == "http")
            && self
                .url
                .host_str()
                .is_some_and(|host| host != "localhost" && self.ip().is_none())
    }

    fn client_builder(kind: Kind) -> reqwest::ClientBuilder {
        Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .dns_resolver(Arc::new(OllamaDns))
            // A localhost URL is classified private and pinned to loopback.
            // The request's own port overrides the resolver's port.
            .resolve("localhost", SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
            .connect_timeout(Duration::from_secs(3))
            .read_timeout(Self::read_timeout(kind))
            .timeout(Duration::from_secs(30 * 60))
    }

    fn build(builder: reqwest::ClientBuilder) -> Result<Client, String> {
        builder
            .build()
            .map_err(|_| "Could not start the connection to the other server.".to_owned())
    }

    /// The crate's own limits decide how long a reply may be quiet. This one is only a backstop,
    /// and a compatible server may be quiet for longer (`compatible_quiet_limit`).
    fn read_timeout(kind: Kind) -> Duration {
        match kind {
            Kind::Ollama => Duration::from_secs(120),
            Kind::Compatible => {
                compatible_quiet_limit(&StreamConfig::default()) + Duration::from_secs(60)
            }
        }
    }

    fn http_client(kind: Kind) -> Result<Client, String> {
        static CLIENTS: [OnceLock<Result<Client, String>>; 2] = [OnceLock::new(), OnceLock::new()];
        CLIENTS[usize::from(kind == Kind::Compatible)]
            .get_or_init(|| Self::build(Self::client_builder(kind)))
            .clone()
    }

    /// H4: a pinned host name always connects to the machine approved for it, whatever
    /// its name resolves to later. The transport also checks the name before each request.
    fn pinned_client(&self, ip: IpAddr) -> Result<Client, String> {
        static LAST: Mutex<Option<(Kind, String, IpAddr, Client)>> = Mutex::new(None);
        let host = self.url.host_str().unwrap_or_default().to_owned();
        let mut last = LAST.lock().unwrap_or_else(|err| err.into_inner());
        if let Some((k, h, i, client)) = last.as_ref()
            && *k == self.kind
            && *h == host
            && *i == ip
        {
            return Ok(client.clone());
        }
        let client =
            Self::build(Self::client_builder(self.kind).resolve(&host, SocketAddr::new(ip, 0)))?;
        *last = Some((self.kind, host, ip, client.clone()));
        Ok(client)
    }

    /// What a compatible server's host name points to, looked up before the user is asked, so
    /// a public one is refused without a question. This only looks the name up: nothing is
    /// contacted before the user says yes.
    fn own_addresses(&self, lookup: &LookupFn) -> Result<Vec<IpAddr>, String> {
        if self.kind != Kind::Compatible || !self.pinned_name() {
            return Ok(Vec::new());
        }
        let host = self.url.host_str().unwrap_or_default();
        let ips = lookup(host).unwrap_or_default();
        if ips.is_empty() {
            return Err(NOT_FOUND.into());
        }
        if ips.iter().all(|ip| own_network(*ip)) {
            return Ok(ips);
        }
        let own = ips.iter().find(|ip| own_network(**ip));
        Err(match own {
            // Home routers often give a computer a public IPv6 address as well as its own one.
            Some(ip) => format!(
                "{host} points to a public internet address as well as one on your own network, so Observatory can't be sure where it leads. Use the computer's number instead: {}://{}",
                self.url.scheme(),
                SocketAddr::new(*ip, self.url.port_or_known_default().unwrap_or(80))
            ),
            None => format!("{host} points to a public internet address. {PUBLIC_REFUSED}"),
        })
    }

    /// The machine to approve for a pinned host name, found once the user has said yes: the one
    /// that answers now, or else the address its name points to (IPv4 first). `checked` is what
    /// [`Self::own_addresses`] allowed; a compatible server is contacted at no other address.
    fn approval_peer(
        &self,
        checked: Vec<IpAddr>,
        lookup: &LookupFn,
    ) -> Result<Option<IpAddr>, String> {
        if !self.pinned_name() {
            return Ok(None);
        }
        let (answering, ips) = match self.kind {
            Kind::Ollama => match self.probe_peer() {
                Some(ip) => (Some(ip), Vec::new()),
                None => {
                    let host = self.url.host_str().unwrap_or_default();
                    (None, lookup(host).unwrap_or_default())
                }
            },
            Kind::Compatible => {
                let port = self.url.port_or_known_default().unwrap_or(80);
                let wait = Duration::from_secs(1);
                let answers = |ip: &&IpAddr| {
                    TcpStream::connect_timeout(&SocketAddr::new(**ip, port), wait).is_ok()
                };
                (checked.iter().find(answers).copied(), checked)
            }
        };
        answering
            .or_else(|| ips.iter().find(|ip| ip.is_ipv4()).copied())
            .or_else(|| ips.first().copied())
            .map(Some)
            .ok_or_else(|| NOT_FOUND.to_owned())
    }

    fn probe_peer(&self) -> Option<IpAddr> {
        let peer = Peer::default();
        let client = Transport {
            address: self.clone(),
            client: Self::http_client(self.kind).ok()?,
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

/// An address on this PC or the user's own network, the only ones a compatible server may have:
/// loopback, home-network, link-local and shared (100.64/10, which Tailscale uses).
fn own_network(ip: IpAddr) -> bool {
    let ip = canonical_ip(ip);
    !metadata_ip(ip)
        && (private_ip(ip)
            || match ip {
                IpAddr::V4(ip) => {
                    let [a, b, ..] = ip.octets();
                    ip.is_link_local() || (a == 100 && (64..128).contains(&b))
                }
                IpAddr::V6(ip) => ip.is_unicast_link_local(),
            })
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

/// The addresses where cloud machines hand out their own details and credentials. Some are in
/// ranges a home network or Tailscale uses, so they are refused by number.
fn metadata_ip(ip: IpAddr) -> bool {
    match canonical_ip(ip) {
        IpAddr::V4(ip) => [
            Ipv4Addr::new(169, 254, 169, 254), // AWS, Azure, Google and most others
            Ipv4Addr::new(169, 254, 170, 2),   // AWS containers
            Ipv4Addr::new(169, 254, 170, 23),  // AWS Kubernetes
            Ipv4Addr::new(100, 100, 100, 200), // Alibaba
        ]
        .contains(&ip),
        IpAddr::V6(ip) => [
            Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x254), // AWS
            Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x23),  // AWS Kubernetes
        ]
        .contains(&ip),
    }
}

/// The addresses a host name points to now, without the cloud metadata address.
fn system_lookup(host: &str) -> io::Result<Vec<IpAddr>> {
    // A name that stands for another computer: tests can't reach a real one.
    #[cfg(test)]
    if host == TEST_COMPUTER {
        return Ok(vec![Ipv4Addr::LOCALHOST.into()]);
    }
    if metadata_hostname(host) {
        return Err(io::Error::other("Cloud metadata address"));
    }
    Ok((host, 0)
        .to_socket_addrs()?
        .map(|addr| canonical_ip(addr.ip()))
        .filter(|ip| !metadata_ip(*ip))
        .collect())
}

#[cfg(test)]
pub const TEST_COMPUTER: &str = "other-computer.test";

type LookupFn = dyn Fn(&str) -> io::Result<Vec<IpAddr>> + Send + Sync;

/// How a pinned host name is checked before each request.
#[derive(Clone)]
enum Pin {
    /// An IP address, Ollama over HTTPS, or the approval probe.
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
    fn check(&self, kind: Kind, host: &str) -> observatory_ollama::Result<()> {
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
                "{host} now points to a different machine than the one you approved, so nothing was sent. If that computer moved, turn {} off and on again in Settings › Model.",
                kind.setting()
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

/// The parts of a connection's model id: the address's hash and the server's own model name.
fn split_id(id: &str) -> Option<(&str, &str)> {
    [PREFIX, SERVER_PREFIX, REMOTE_SERVER_PREFIX]
        .iter()
        .find_map(|prefix| id.strip_prefix(prefix))
        .and_then(|rest| rest.split_once(':'))
}

pub fn check_model_id(id: &str) -> Result<(), String> {
    let Some(kind) = Kind::of_id(id) else {
        return check_model_name(id);
    };
    match split_id(id) {
        Some((hash, name))
            if hash.len() == MODEL_ID_HASH_LEN && hash.bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            check_name(kind, name)
        }
        _ => Err("Invalid model name".into()),
    }
}

/// A compatible server names its models as it likes: often a file path, not Ollama's `name:tag`.
fn check_name(kind: Kind, name: &str) -> Result<(), String> {
    match kind {
        Kind::Ollama => check_model_name(name),
        Kind::Compatible
            if name.trim().is_empty()
                || name.len() > MAX_SERVER_MODEL_NAME
                || name.chars().any(char::is_control) =>
        {
            Err("Invalid model name".into())
        }
        Kind::Compatible => Ok(()),
    }
}

/// The name the model's own server knows it by.
pub fn model_name(id: &str) -> &str {
    split_id(id).map_or(id, |(_, name)| name)
}

/// Whether the model runs on another computer.
pub fn is_remote(id: &str) -> bool {
    id.starts_with(PREFIX) || id.starts_with(REMOTE_SERVER_PREFIX)
}

/// Whether the model belongs to a compatible server, which Observatory does not manage.
pub fn is_server(id: &str) -> bool {
    id.starts_with(SERVER_PREFIX) || id.starts_with(REMOTE_SERVER_PREFIX)
}

/// Whether this PC's Ollama has nothing to do with the model.
pub fn is_connected(id: &str) -> bool {
    Kind::of_id(id).is_some()
}

/// Why something Observatory does through Ollama can't be done with a compatible server's model.
pub fn server_refusal(id: &str, what: &str) -> Result<(), String> {
    if is_server(id) {
        return Err(format!(
            "{what} This model is on your own server, which Observatory doesn't manage."
        ));
    }
    Ok(())
}

/// A server's model name as people read it: a file path without its folders and `.gguf`.
pub fn server_display_name(name: &str) -> &str {
    let is_file = name.to_ascii_lowercase().ends_with(".gguf");
    if !is_file {
        return name;
    }
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    match file.len() - ".gguf".len() {
        0 => name,
        end => &file[..end],
    }
}

pub struct Config {
    address: Address,
    /// Ollama on another computer only: this PC's models are not used.
    only: bool,
    /// Compatible server only: the context assumed when the server does not report one.
    context: u64,
}

impl Config {
    /// Ollama on another computer.
    pub fn read(settings: &Settings) -> Option<Self> {
        Self::of(Kind::Ollama, settings)
    }

    pub fn of(kind: Kind, settings: &Settings) -> Option<Self> {
        let raw = settings.get(kind.key())?.as_object()?;
        let address = Address::parse(kind, raw.get("address")?.as_str()?).ok()?;
        let context = raw
            .get("contextLength")
            .and_then(|n| n.to_serde_json().as_u64())
            .filter(|n| CONTEXT_RANGE.contains(n))
            .unwrap_or(COMPATIBLE_DEFAULT_CONTEXT);
        Some(Self {
            only: kind == Kind::Ollama
                && raw.get("only").and_then(JsonValue::as_bool) == Some(true),
            address,
            context,
        })
    }

    pub fn public(kind: Kind, settings: &Settings) -> Value {
        let Some(config) = Self::of(kind, settings) else {
            return Value::Null;
        };
        let (address, private) = (config.address.origin(), config.address.private);
        match kind {
            Kind::Ollama => json!({
                "address": address, "only": config.only, "private": private
            }),
            Kind::Compatible => json!({
                "address": address, "private": private, "thisPc": config.address.this_pc(),
                "contextLength": config.context,
                "defaultContextLength": COMPATIBLE_DEFAULT_CONTEXT,
            }),
        }
    }

    pub fn includes_local(&self) -> bool {
        !self.only
    }

    /// Whether chats may go to this address. Home-network addresses need no network
    /// confirmation. Workspace access is separate (`workspace_status`) and always starts off.
    pub fn approved(&self, store: &SettingsStore) -> bool {
        self.address.private
            || Approval::read(self.address.kind, store, self.address.origin()).is_some()
    }

    pub fn workspace_status(&self, store: &SettingsStore, settings: &Settings) -> Value {
        let folders = workspace(settings);
        let access = Approval::read(self.address.kind, store, self.address.origin())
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
        let kind = self.address.kind;
        if self.address.this_pc() {
            return self.on_this_pc();
        }
        let approval = Approval::current(store, &self.address);
        if !self.address.private && approval.is_none() {
            return Err(format!(
                "Confirm this {} address in Settings before using it.",
                kind.noun()
            ));
        }
        let peer = approval
            .as_ref()
            .and_then(|approval| approval.peer_ip)
            // A public address is never contacted, whatever the approval file says.
            .filter(|ip| kind == Kind::Ollama || own_network(*ip));
        let mut destination = if self.address.pinned_name() {
            let pin = Pin::Host(peer, Arc::new(system_lookup));
            let client = match peer {
                Some(ip) => self.address.pinned_client(ip)?,
                None => Address::http_client(kind)?,
            };
            Destination::with_transport(&self.address, client, peer, pin)
        } else {
            Destination::remote(&self.address, peer)?
        };
        destination.server = destination.server.with_context(self.context);
        destination.address_id = approval
            .as_ref()
            .and_then(|approval| approval.address_id.clone());
        destination.connection_id = approval.and_then(|approval| approval.connection_id);
        Ok(destination)
    }

    /// A compatible server on this PC needs no approval, as this PC's Ollama needs none.
    fn on_this_pc(&self) -> Result<Destination, String> {
        let mut destination = match self.address.direct() {
            Some(addr) => Destination {
                server: Server::Compatible(
                    CompatibleProvider::new(addr, self.context).map_err(|e| e.message)?,
                ),
                kind: Kind::Compatible,
                peer: Peer::default(),
                approved_peer: None,
                origin: self.address.origin().to_owned(),
                remote: false,
                connection_id: None,
                address_id: None,
            },
            None => Destination::remote(&self.address, None)?,
        };
        destination.server = destination.server.with_context(self.context);
        destination.remote = false;
        Ok(destination)
    }
}

/// Whether any connection besides this PC's Ollama is set up.
pub fn any_connection(settings: &Settings) -> bool {
    Kind::ALL
        .into_iter()
        .any(|kind| Config::of(kind, settings).is_some())
}

/// Whether a compatible server on this PC is set up. Game mode can't free its memory.
pub fn server_on_this_pc(settings: &Settings) -> bool {
    Config::of(Kind::Compatible, settings).is_some_and(|config| config.address.this_pc())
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
    for kind in Kind::ALL {
        let current = Config::of(kind, &settings)
            .is_some_and(|config| Approval::read(kind, store, config.address.origin()).is_some());
        if !current {
            Approval::forget(kind, store)?;
        }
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
    for kind in Kind::ALL {
        prune_grants(kind, store, &settings)?;
    }
    Ok(())
}

fn prune_grants(kind: Kind, store: &SettingsStore, settings: &Settings) -> Result<(), String> {
    let Some(config) = Config::of(kind, settings) else {
        return Ok(());
    };
    let Some(mut approval) = Approval::read(kind, store, config.address.origin()) else {
        return Ok(());
    };
    let stored = crate::settings::service::stored_folders(settings);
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
    /// Which file it is in.
    #[serde(skip)]
    kind: Kind,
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
            kind: address.kind,
            origin: address.origin().into(),
            peer_ip,
            connection_id: Some(observatory_chats::new_message_id()),
            address_id: Some(observatory_chats::new_message_id()),
            workspace: WorkspaceAccess::default(),
        }
    }

    fn file(kind: Kind, store: &SettingsStore) -> PathBuf {
        store.file().with_file_name(kind.approval_file())
    }

    fn read(kind: Kind, store: &SettingsStore, origin: &str) -> Option<Self> {
        let mut bytes = Vec::new();
        std::fs::File::open(Self::file(kind, store))
            .ok()?
            .take(APPROVAL_LIMIT)
            .read_to_end(&mut bytes)
            .ok()?;
        let mut record: Self = serde_json::from_slice(&bytes).ok()?;
        record.kind = kind;
        (record.origin == origin).then_some(record)
    }

    /// [`Self::read`], giving a record from an older version the ids history relies on (H7):
    /// a missing `address_id` or `connection_id` is created and saved once, and a home-network
    /// address saved before records existed gets an empty one. If that can't be saved, the
    /// record is used without ids, so earlier messages count as another machine's and no
    /// history choice can be kept.
    fn current(store: &SettingsStore, address: &Address) -> Option<Self> {
        let complete = |a: &Self| a.address_id.is_some() && a.connection_id.is_some();
        match Self::read(address.kind, store, address.origin()) {
            Some(approval) if complete(&approval) => return Some(approval),
            None if !address.private => return None,
            _ => {}
        }
        let _guard = SAVE_LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let mut approval = match Self::read(address.kind, store, address.origin()) {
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
        write_atomic(&Self::file(self.kind, store), &bytes).map_err(|err| err.to_string())
    }

    fn forget(kind: Kind, store: &SettingsStore) -> Result<(), String> {
        match std::fs::remove_file(Self::file(kind, store)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!(
                "Could not forget the {} approvals: {e}",
                kind.noun()
            )),
        }
    }
}

/// Ollama on another computer. The dedicated native-confirmed action is the only writer of the
/// machine-local approval.
pub fn save(
    store: &SettingsStore,
    value: &Value,
    confirm: impl Fn(&ConfirmPrompt) -> Confirmation,
) -> Result<Settings, String> {
    save_connection(Kind::Ollama, store, value, &system_lookup, confirm)
}

/// A compatible server, the same way (stage 7).
pub fn save_server(
    store: &SettingsStore,
    value: &Value,
    confirm: impl Fn(&ConfirmPrompt) -> Confirmation,
) -> Result<Settings, String> {
    save_connection(Kind::Compatible, store, value, &system_lookup, confirm)
}

fn save_connection(
    kind: Kind,
    store: &SettingsStore,
    value: &Value,
    lookup: &LookupFn,
    confirm: impl Fn(&ConfirmPrompt) -> Confirmation,
) -> Result<Settings, String> {
    use crate::settings::service::{body_object, boolean, only_keys};
    let noun = kind.noun();
    let _guard = SAVE_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    if value.is_null() {
        Approval::forget(kind, store)?;
        return store
            .update(|settings| settings.set(kind.key(), JsonValue::Null))
            .map_err(|err| err.to_string());
    }
    let fields = body_object(value)?;
    let input = fields.get("address").and_then(Value::as_str);
    let input = input.ok_or_else(|| format!("Enter the {noun} address."))?;
    let address = Address::parse(kind, input)?;
    let saved = match kind {
        Kind::Ollama => {
            only_keys(fields, &["address", "only"])?;
            let only = fields
                .get("only")
                .map(|v| boolean(v, "Use only the other machine"))
                .transpose()?
                .unwrap_or(false);
            json!({ "address": address.origin(), "only": only })
        }
        Kind::Compatible => {
            only_keys(fields, &["address", "contextLength"])?;
            let mut saved = json!({ "address": address.origin() });
            // Left out (or null) is the default, so a later default applies to it too.
            if let Some(context) = fields.get("contextLength").filter(|v| !v.is_null()) {
                let context = context
                    .as_u64()
                    .filter(|n| CONTEXT_RANGE.contains(n))
                    .ok_or_else(|| {
                        format!(
                            "Context length must be a whole number between {} and {}.",
                            observatory_ollama::grouped(*CONTEXT_RANGE.start()),
                            observatory_ollama::grouped(*CONTEXT_RANGE.end())
                        )
                    })?;
                if context != COMPATIBLE_DEFAULT_CONTEXT {
                    saved["contextLength"] = json!(context);
                }
            }
            saved
        }
    };
    if address.this_pc() {
        // Nothing to approve, and an earlier address's approval must not outlive it.
        Approval::forget(kind, store)?;
        return store
            .update(|settings| settings.set(kind.key(), saved))
            .map_err(|err| format!("Could not save the {noun} address: {err}"));
    }
    let before = store.get().map_err(|err| err.to_string())?;
    // An approval for a pinned name that never recorded its machine can't be used, so saving
    // the same address again confirms it afresh and records the machine.
    let already_confirmed = Config::of(kind, &before).is_some_and(|config| {
        config.address.origin() == address.origin()
            && Approval::read(kind, store, address.origin())
                .is_some_and(|approval| !address.pinned_name() || approval.peer_ip.is_some())
    });
    let approval = if already_confirmed {
        None
    } else if address.private {
        // A home-network address needs no network confirmation, but still gets its own
        // record so its workspace grants start empty and Reset forgets them.
        Some(Approval::new(&address, None))
    } else {
        let checked = address.own_addresses(lookup)?;
        let (title, no_login) = match kind {
            Kind::Ollama => ("Use this Ollama address?", "Ollama has no login."),
            Kind::Compatible => ("Use this server?", "Observatory sends it no login or key."),
        };
        let message = format!(
            "Computer:\n{}\n\nThis computer will receive chats and attachments sent to its models. Workspace access is approved separately. {no_login} HTTP sends data without encryption.",
            wrap_dialog_field(address.origin())
        );
        match confirm(&ConfirmPrompt {
            title: title.into(),
            message,
            confirm_label: "Use this address".into(),
        }) {
            Confirmation::Confirmed => {
                let peer = address.approval_peer(checked, lookup)?;
                Some(Approval::new(&address, peer))
            }
            Confirmation::Declined => {
                return Err(match kind {
                    Kind::Ollama => "Ollama address was not changed.".into(),
                    Kind::Compatible => "The server address was not changed.".into(),
                });
            }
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
    let replaced = approval.is_some() && Approval::file(kind, store).exists();
    if let Some(approval) = &approval {
        approval
            .write(store)
            .map_err(|error| format!("Could not save the {noun} approval: {error}"))?;
    }
    store
        .update(|settings| settings.set(kind.key(), saved))
        .map_err(|err| {
            if replaced {
                format!(
                    "Could not save the {noun} address: {err}. The earlier approval was removed, so confirm the address again."
                )
            } else {
                format!("Could not save the {noun} address: {err}")
            }
        })
}

/// [`save_workspace_for`] Ollama on another computer.
#[cfg(test)]
pub fn save_workspace(
    store: &SettingsStore,
    origin: &str,
    capability: Capability,
    allow: bool,
    confirm: impl Fn(&ConfirmPrompt) -> Confirmation,
) -> Result<Settings, String> {
    save_workspace_for(Kind::Ollama, store, origin, capability, allow, confirm)
}

/// Only the native-confirmed Settings action can grant a workspace capability.
pub fn save_workspace_for(
    kind: Kind,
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
        if !Config::of(kind, &settings).is_some_and(|c| c.address.origin() == origin) {
            return Err(format!(
                "The {} address changed. Check the address and try again.",
                kind.noun()
            ));
        }
        Ok(settings)
    };
    let settings = current()?;
    if Config::of(kind, &settings).is_some_and(|config| config.address.this_pc()) {
        return Err(
            "A server on this PC has the same workspace access as this PC's Ollama.".into(),
        );
    }
    let mut approval = match Approval::read(kind, store, origin) {
        Some(approval) => approval,
        // A home-network address saved by an older version has no record yet.
        None => match Config::of(kind, &settings) {
            Some(config) if config.address.private => Approval::new(&config.address, None),
            _ => {
                return Err(format!(
                    "Confirm this {} address before changing its workspace access.",
                    kind.noun()
                ));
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

/// The server a request goes to.
#[derive(Clone, Debug)]
enum Server {
    Ollama(OllamaClient),
    Compatible(CompatibleProvider),
}

impl Server {
    fn with_context(self, context: u64) -> Self {
        match self {
            Self::Compatible(provider) => Self::Compatible(provider.with_fallback_context(context)),
            ollama => ollama,
        }
    }

    fn with_timeout(self, timeout: Duration) -> Self {
        match self {
            Self::Ollama(client) => Self::Ollama(client.with_timeout(timeout)),
            Self::Compatible(provider) => Self::Compatible(provider.with_timeout(timeout)),
        }
    }

    fn provider(&self) -> Arc<dyn InferenceProvider> {
        match self {
            // Neither kind of client declares itself a cloud one, so this cannot fail.
            Self::Ollama(client) => Arc::new(
                OllamaProvider::new(client.clone()).expect("Ollama is never a cloud provider"),
            ),
            Self::Compatible(provider) => Arc::new(provider.clone()),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Destination {
    server: Server,
    kind: Kind,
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
            server: Server::Ollama(client.clone()),
            kind: Kind::Ollama,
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
            Address::http_client(address.kind)?,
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
        let transport = Transport {
            address: address.clone(),
            client,
            peer: peer.clone(),
            observe_path: match address.kind {
                Kind::Ollama => "/api/chat",
                Kind::Compatible => "/v1/chat/completions",
            },
            pin,
        };
        Self {
            server: match address.kind {
                Kind::Ollama => Server::Ollama(OllamaClient::with_self_hosted_transport(transport)),
                Kind::Compatible => {
                    Server::Compatible(CompatibleProvider::with_self_hosted_transport(
                        transport,
                        COMPATIBLE_DEFAULT_CONTEXT,
                    ))
                }
            },
            kind: address.kind,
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
        let config = Config::of(self.kind, settings);
        if !self.remote {
            return match self.kind {
                Kind::Ollama => config.is_none_or(|config| config.includes_local()),
                Kind::Compatible => {
                    config.is_some_and(|config| config.address.origin() == self.origin)
                }
            };
        }
        let Some(config) = config else {
            return false;
        };
        if config.address.origin() != self.origin || self.address_id.is_none() {
            return false;
        }
        Approval::read(self.kind, store, &self.origin)
            .is_some_and(|approval| approval.address_id == self.address_id)
    }

    pub fn take_peer(&self) -> (Option<IpAddr>, Option<IpAddr>) {
        let connected = self.peer.take();
        let changed_from = self
            .approved_peer
            .filter(|&approved| connected.is_some_and(|ip| ip != approved));
        (connected, changed_from)
    }

    /// The model server, whichever kind it is.
    pub fn provider(&self) -> Arc<dyn InferenceProvider> {
        self.server.provider()
    }

    /// Whether this is a compatible server, not Ollama.
    pub fn is_server(&self) -> bool {
        self.kind == Kind::Compatible
    }

    /// A compatible server running on this PC.
    pub fn is_server_here(&self) -> bool {
        self.is_server() && !self.remote
    }

    /// The connection's name in Settings › Model.
    pub fn setting(&self) -> &'static str {
        self.kind.setting()
    }

    /// What messages call it.
    pub fn server_name(&self) -> &'static str {
        match self.kind {
            Kind::Ollama => "Ollama",
            Kind::Compatible => "Your server",
        }
    }

    /// None means the connection was removed or replaced, or its grants changed since this
    /// destination was chosen. A home-network address saved by an older version has no
    /// record and so no workspace grants.
    pub fn workspace_access(
        &self,
        store: &SettingsStore,
        settings: &Settings,
    ) -> Option<WorkspaceAccess> {
        let config = Config::of(self.kind, settings)?;
        if config.address.origin() != self.origin {
            return None;
        }
        match Approval::read(self.kind, store, &self.origin) {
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
        if let Some(kind) = Kind::of_id(id) {
            let config = Config::of(kind, settings).ok_or(match kind {
                Kind::Ollama => "Turn on Ollama on another computer and choose a model again.",
                Kind::Compatible => {
                    "Your own server is not connected any more. Add it in Settings › Model, or choose another model."
                }
            })?;
            if config.address.model_id(model_name(id)) != id {
                return Err(format!(
                    "This model belongs to a different {} address. Choose a model again.",
                    kind.noun()
                ));
            }
            config.destination(store)
        } else if Config::read(settings).is_some_and(|c| !c.includes_local()) {
            Err("Only the other Ollama machine is enabled. Choose one of its models or turn local models back on.".into())
        } else {
            Ok(Self::local(local))
        }
    }

    pub fn details(&self, id: &str) -> Result<observatory_ollama::ModelDetails, String> {
        self.provider()
            .model_details(model_name(id))
            .map_err(|e| e.message)
    }
}

pub struct ListedModel {
    pub info: ModelSummary,
    pub id: String,
    pub machine: String,
    pub remote: bool,
    /// From a compatible server (on this PC or another computer).
    pub server: bool,
}

impl ListedModel {
    /// The name to show, when it is not the id itself.
    pub fn display_name(&self) -> Option<&str> {
        if self.server {
            Some(server_display_name(&self.info.name))
        } else {
            self.remote.then_some(self.info.name.as_str())
        }
    }
}

pub struct Catalog {
    pub models: Vec<ListedModel>,
    pub reachable: bool,
    pub version: Option<String>,
    pub error: Option<String>,
    pub remote_error: Option<String>,
    /// Why the compatible server's models are missing.
    pub server_error: Option<String>,
}

/// Every model that can be chosen now. The servers are asked at the same time, so one that is
/// off does not hold up the others.
pub fn catalog(store: &SettingsStore, settings: &Settings, local: &OllamaClient) -> Catalog {
    let config = Config::read(settings);
    let include_local = config.as_ref().is_none_or(Config::includes_local);
    let server = Config::of(Kind::Compatible, settings);
    list_all(store, config, server, include_local.then_some(local))
}

/// The models on this PC only (S18a, quick ask). Another computer is not even contacted.
pub fn catalog_on_this_pc(
    store: &SettingsStore,
    settings: &Settings,
    local: &OllamaClient,
) -> Catalog {
    let include_local = Config::read(settings).is_none_or(|config| config.includes_local());
    let server = Config::of(Kind::Compatible, settings).filter(|config| config.address.this_pc());
    list_all(store, None, server, include_local.then_some(local))
}

fn list_all(
    store: &SettingsStore,
    config: Option<Config>,
    server: Option<Config>,
    local: Option<&OllamaClient>,
) -> Catalog {
    let (mut result, remote, server) = std::thread::scope(|scope| {
        let list = |config: Option<Config>| {
            config.map(|config| scope.spawn(move || remote_catalog(store, &config)))
        };
        let (remote, server) = (list(config), list(server));
        let local = local_catalog(local);
        // Listing does not panic; if it ever did, that server just has no models.
        let done = |handle: Option<std::thread::ScopedJoinHandle<'_, _>>| {
            handle.map(|h| {
                h.join()
                    .unwrap_or_else(|_| Err("Could not list models.".into()))
            })
        };
        (local, done(remote), done(server))
    });
    for (listed, error) in [
        (remote, &mut result.remote_error),
        (server, &mut result.server_error),
    ] {
        match listed {
            Some(Ok(models)) => {
                result.reachable = true;
                result.models.extend(models);
            }
            Some(Err(err)) => *error = Some(err),
            None => {}
        }
    }
    result
}

/// This PC's Ollama, or nothing when its models are off.
fn local_catalog(local: Option<&OllamaClient>) -> Catalog {
    let mut result = Catalog {
        models: Vec::new(),
        reachable: false,
        version: None,
        error: None,
        remote_error: None,
        server_error: None,
    };
    let Some(local) = local else {
        return result;
    };
    let local = local.clone().with_timeout(Duration::from_secs(4));
    match local.version() {
        Ok(version) => {
            result.version = version;
            result.reachable = true;
            match local.list_models() {
                Ok(models) => result
                    .models
                    .extend(models.into_iter().map(|info| ListedModel {
                        id: info.name.clone(),
                        info,
                        machine: "This computer".to_owned(),
                        remote: false,
                        server: false,
                    })),
                Err(err) => result.error = Some(err.message),
            }
        }
        Err(err) => result.error = Some(err.message),
    }
    result
}

/// The models of one connection.
pub fn remote_catalog(store: &SettingsStore, config: &Config) -> Result<Vec<ListedModel>, String> {
    let address = &config.address;
    config
        .destination(store)
        .and_then(|destination| {
            let server = destination.server.with_timeout(Duration::from_secs(5));
            let models = server.provider().list_models().map_err(|e| e.message)?;
            Ok(models
                .into_iter()
                .filter(|model| check_name(address.kind, &model.name).is_ok())
                .map(|info| ListedModel {
                    id: address.model_id(&info.name),
                    info,
                    machine: address.origin().to_owned(),
                    remote: !address.this_pc(),
                    server: address.kind == Kind::Compatible,
                })
                .collect::<Vec<_>>())
        })
        .map_err(|err| match address.kind {
            Kind::Ollama => format!(
                "Ollama on {} could not list models. {err}",
                address.origin()
            ),
            Kind::Compatible => err,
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
            .map_err(|_| OllamaError::new(ErrorKind::Protocol, "Invalid request method"))?;
        let kind = self.address.kind;
        self.pin
            .check(kind, self.address.url.host_str().unwrap_or_default())?;
        let mut url = self.address.url.clone();
        let (path, query) = path
            .split_once('?')
            .map_or((path, None), |(p, q)| (p, Some(q)));
        url.set_path(path);
        url.set_query(query);
        let mut request = self.client.request(method, url).header(
            "Accept",
            match kind {
                Kind::Ollama => "application/json, application/x-ndjson",
                Kind::Compatible => "application/json, text/event-stream",
            },
        );
        if let Some(body) = body {
            request = request
                .header("Content-Type", "application/json")
                .body(body.to_vec());
        }
        let peer = (path == self.observe_path).then(|| self.peer.clone());
        let (send, receive) = channel(2);
        let worker = tauri::async_runtime::spawn(async move {
            let send_response = async {
                let mut response = request
                    .send()
                    .await
                    .map_err(|e| connection_error(kind, e))?;
                if let (Some(peer), Some(addr)) = (peer, response.remote_addr()) {
                    peer.set(addr);
                }
                // reqwest has removed HTTP transfer framing. Give the crate's parser a
                // close-delimited stream with the server's status and decoded body.
                let head = format!(
                    "HTTP/1.1 {} Remote\r\nConnection: close\r\n\r\n",
                    response.status().as_u16()
                );
                if send.send(Ok(head.into_bytes())).await.is_err() {
                    return Ok(());
                }
                while let Some(chunk) = response
                    .chunk()
                    .await
                    .map_err(|e| connection_error(kind, e))?
                {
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

fn connection_error(kind: Kind, err: reqwest::Error) -> io::Error {
    // The crate's parser supplies the timeout message. Avoid echoing the URL or HTTP data
    // from reqwest in generic connection failures.
    if err.is_timeout() {
        io::Error::new(
            io::ErrorKind::TimedOut,
            "The other server took too long to respond",
        )
    } else {
        io::Error::other(match kind {
            Kind::Ollama => {
                "Could not reach the other Ollama server. Check its address and connection."
            }
            Kind::Compatible => "Check its address and connection.",
        })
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

    /// Past it, the crate's own wait for a server that writes its whole reply first is cut off.
    #[test]
    fn the_transport_outlasts_the_wait_for_a_quiet_server() {
        let wait = compatible_quiet_limit(&StreamConfig::default());
        assert_eq!(wait, Duration::from_secs(600));
        assert!(Address::read_timeout(Kind::Compatible) > wait);
        assert_eq!(
            Address::read_timeout(Kind::Ollama),
            Duration::from_secs(120)
        );
    }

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
            assert!(
                Address::parse(Kind::Ollama, address).unwrap().private,
                "{address}"
            );
        }
        assert_eq!(
            Address::parse(Kind::Ollama, " HTTPS://LOCALHOST:443/ ")
                .unwrap()
                .origin(),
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
            assert!(
                !Address::parse(Kind::Ollama, address).unwrap().private,
                "{address}"
            );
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
            assert!(Address::parse(Kind::Ollama, address).is_err(), "{address}");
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
        let id = Address::parse(Kind::Ollama, origin)
            .unwrap()
            .model_id("test");
        assert!(
            Destination::from_id(&store, &forged, &client, &id)
                .unwrap_err()
                .contains("Confirm")
        );
        assert!(super::save(&store, &value, |_| Confirmation::Declined).is_err());
        let file = Approval::file(Kind::Ollama, &store);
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
        let other_origin = Address::parse(Kind::Ollama, "https://other.example.com").unwrap();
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
            let address = Address::parse(Kind::Ollama, origin).unwrap();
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
            assert!(Approval::file(Kind::Ollama, &store).is_file());

            super::save(&store, &Value::Null, |_| {
                panic!("turning off does not need confirmation")
            })
            .unwrap();
            assert!(!Approval::file(Kind::Ollama, &store).exists());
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
                Approval::file(Kind::Ollama, &store).exists(),
                "restore only replaces settings"
            );
            forget_disconnected(&store).unwrap();
            assert!(!Approval::file(Kind::Ollama, &store).exists());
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
        let old_id = Address::parse(Kind::Ollama, old).unwrap().model_id("test");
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
            let _fault = fault::inject(
                &Approval::file(Kind::Ollama, &store),
                Fault::CrashBeforeRename,
            );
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
        assert!(Approval::read(Kind::Ollama, &store, old).is_none());
        let pending = Approval::read(Kind::Ollama, &store, new).unwrap();
        assert!(
            pending.workspace.0.is_empty(),
            "the new record has no grants"
        );
        // Choosing the old address again asks; declining changes nothing.
        assert!(save(&store, &json!({"address": old}), |_| Confirmation::Declined).is_err());
        assert!(Approval::read(Kind::Ollama, &store, old).is_none());

        // Saving again finishes the change, with no workspace grants for the new address.
        let saved = save(&store, &json!({"address": new}), |_| {
            Confirmation::Confirmed
        })
        .unwrap();
        assert_eq!(Config::read(&saved).unwrap().address.origin(), new);
        let new_id = Address::parse(Kind::Ollama, new).unwrap().model_id("test");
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
        assert!(!Approval::file(Kind::Ollama, &store).exists());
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
        let id = Address::parse(Kind::Ollama, origin)
            .unwrap()
            .model_id("test");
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
        let id = Address::parse(Kind::Ollama, &origin)
            .unwrap()
            .model_id("test");
        assert!(!Address::parse(Kind::Ollama, &origin).unwrap().pinned_name());
        for round in 0..2 {
            save(&store, &json!({"address": origin}), |_| {
                unreachable!("a home-network address needs no dialog")
            })
            .unwrap();
            let settings = store.get().unwrap();
            let destination = Destination::from_id(&store, &settings, &local, &id).unwrap();
            let outcome = destination.provider().chat_stream(
                &json!({"model": "test", "messages": [{"role": "user", "content": "hello"}]}),
                &CancelToken::new(),
                &StreamConfig::default(),
                &mut |_| {},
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
        let id = Address::parse(Kind::Ollama, origin)
            .unwrap()
            .model_id("test");
        store
            .update(|s| s.set(KEY, json!({"address": origin})))
            .unwrap();
        let ids = || {
            let settings = store.get().unwrap();
            let d = Destination::from_id(&store, &settings, &local, &id).unwrap();
            (d.address_id.clone(), d.connection_id.clone())
        };
        // No record at all (an older home-network save).
        assert!(!Approval::file(Kind::Ollama, &store).exists());
        let first = ids();
        assert!(first.0.is_some() && first.1.is_some());
        assert!(Approval::file(Kind::Ollama, &store).exists());
        assert_eq!(ids(), first, "created once");
        // A record without ids (an older version wrote it).
        std::fs::write(
            Approval::file(Kind::Ollama, &store),
            json!({"origin": origin, "peer_ip": null, "workspace": {"read": ["C:/x"]}}).to_string(),
        )
        .unwrap();
        let migrated = ids();
        assert!(migrated.0.is_some() && migrated.0 != first.0);
        assert_eq!(ids(), migrated, "saved, so it lasts");
        let record = Approval::read(Kind::Ollama, &store, origin).unwrap();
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
        let address = Address::parse(Kind::Ollama, origin).unwrap();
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
        let id = Address::parse(Kind::Ollama, origin)
            .unwrap()
            .model_id("test");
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
        let id = Address::parse(Kind::Ollama, origin)
            .unwrap()
            .model_id("test");
        save(&store, &json!({"address": origin}), |_| unreachable!()).unwrap();
        let granted = save_workspace(&store, origin, Capability::Read, true, |_| {
            Confirmation::Confirmed
        })
        .unwrap();
        let canonical = workspace(&granted)[0].clone();
        assert!(workspace_granted(&store, &id, &local, &canonical));
        let scope = |store: &SettingsStore| {
            Approval::read(Kind::Ollama, store, origin)
                .unwrap()
                .connection_id
        };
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
        assert!(Approval::file(Kind::Ollama, &store).exists());
        forget_disconnected(&store).unwrap();
        assert!(
            !Approval::file(Kind::Ollama, &store).exists(),
            "an old copy does not block cleanup"
        );

        // The current file unreadable: the approval is left alone.
        save(&store, &json!({"address": origin}), |_| unreachable!()).unwrap();
        std::fs::write(store.file(), "{").unwrap();
        forget_disconnected(&store).unwrap();
        assert!(Approval::file(Kind::Ollama, &store).exists());
    }

    #[test]
    fn a_remote_redirect_is_refused_without_contacting_its_target() {
        let target = FakeOllama::start(|_, stream| json_reply(stream, 200, &json!({"models":[] })));
        let origin = Address::parse(Kind::Ollama, &format!("http://{}", target.addr))
            .unwrap()
            .origin()
            .to_owned();
        let redirect = FakeOllama::start(move |_, stream| {
            use std::io::Write;
            write!(stream, "HTTP/1.1 302 Found\r\nLocation: {origin}/api/tags\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        });
        let address = Address::parse(Kind::Ollama, &format!("http://{}", redirect.addr)).unwrap();
        let destination = Destination::remote(&address, None).unwrap();
        let err = destination.provider().list_models().unwrap_err();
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
        let address = Address::parse(Kind::Ollama, &format!("http://{host}:{port}")).unwrap();
        assert!(address.pinned_name());
        let destination = |pinned: Option<IpAddr>, now: Vec<IpAddr>| {
            let client = address.pinned_client(approved_ip).unwrap();
            let lookup: Arc<LookupFn> = Arc::new(move |name: &str| {
                assert_eq!(name, host);
                Ok(now.clone())
            });
            Destination::with_transport(&address, client, pinned, Pin::Host(pinned, lookup))
        };
        let chat = |destination: &Destination| {
            destination.provider().chat_stream(
                &json!({"model": "test", "messages": [{"role": "user", "content": "C:/work"}]}),
                &CancelToken::new(),
                &StreamConfig::default(),
                &mut |_| {},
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

    fn server_store() -> (TempDir, SettingsStore) {
        let area = TempDir::new();
        let store = SettingsStore::open(&area.0).unwrap();
        (area, store)
    }

    fn no_lookup(host: &str) -> io::Result<Vec<IpAddr>> {
        panic!("{host} must not be looked up")
    }

    fn no_dialog(prompt: &ConfirmPrompt) -> Confirmation {
        panic!("no dialog expected: {}", prompt.message)
    }

    #[test]
    fn a_server_address_on_the_internet_is_refused_with_the_reason() {
        let (_area, store) = server_store();
        let save = |address: &str| {
            save_connection(
                Kind::Compatible,
                &store,
                &json!({"address": address}),
                &no_lookup,
                no_dialog,
            )
            .unwrap_err()
        };
        for address in [
            "http://8.8.8.8:8080",
            "https://1.1.1.1",
            "http://[2606:4700::1111]:8080",
            "http://[::ffff:8.8.8.8]:8080",
            "http://172.32.0.1:8080",
            "http://100.128.0.1:8080",
        ] {
            assert!(
                save(address).contains("public internet address"),
                "{address}"
            );
        }
        for address in [
            "https://api.openai.com/v1",
            "https://API.OpenAI.com",
            "https://api.openai.com.",
            "https://openrouter.ai",
            "https://my-resource.openai.azure.com",
            "http://generativelanguage.googleapis.com",
        ] {
            assert!(save(address).contains("is a cloud service"), "{address}");
        }
        for address in [
            "http://169.254.169.254",
            "http://[::ffff:169.254.169.254]",
            "http://169.254.170.2",
            "http://169.254.170.23",
            "http://100.100.100.200",
            "http://[fd00:ec2::254]",
            "http://[fd00:ec2::23]",
            "http://metadata.google.internal",
        ] {
            assert!(save(address).contains("metadata"), "{address}");
            assert!(Address::parse(Kind::Ollama, address).is_err(), "{address}");
        }
        assert!(save("http://0.0.0.0:8080").contains("127.0.0.1"));
        for address in [
            "127.0.0.1:8080",
            "ftp://127.0.0.1",
            "http://user:pw@127.0.0.1:8080",
            "http://127.0.0.1:8080/v1/chat",
            "http://127.0.0.1:8080/?key=1",
            "http://127.0.0.1:0",
            "",
        ] {
            save(address);
        }
        assert!(store.get().unwrap().get(SERVER_KEY).is_none());
        // A name that merely ends like a cloud host is not one.
        assert!(!cloud_host("notopenai.com"));
    }

    #[test]
    fn a_name_that_points_to_the_internet_is_refused_before_any_dialog_or_contact() {
        let (_area, store) = server_store();
        for (ips, advice) in [
            (vec!["93.184.216.34"], "can't be used"),
            (
                vec!["2606:4700::1111", "192.168.1.20"],
                "Use the computer's number instead: https://192.168.1.20:8443",
            ),
            (vec!["fd12::5", "93.184.216.34"], "https://[fd12::5]:8443"),
        ] {
            let ips: Vec<IpAddr> = ips.iter().map(|ip| ip.parse().unwrap()).collect();
            let lookup = move |_: &str| Ok(ips.clone());
            let error = save_connection(
                Kind::Compatible,
                &store,
                &json!({"address": "https://box.example:8443"}),
                &lookup,
                no_dialog,
            )
            .unwrap_err();
            assert!(
                error.contains("points to a public internet address") && error.contains(advice),
                "{error}"
            );
        }
        assert!(store.get().unwrap().get(SERVER_KEY).is_none());
        assert!(!Approval::file(Kind::Compatible, &store).exists());
    }

    /// The name is looked up before the question; the computer hears nothing until the answer.
    #[test]
    fn a_host_name_is_contacted_only_after_a_yes() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let contacted = || listener.accept().is_ok();
        let (_area, store) = server_store();
        let port = listener.local_addr().unwrap().port();
        let address = json!({"address": format!("http://{TEST_COMPUTER}:{port}")});
        for answer in [Confirmation::Declined, Confirmation::Confirmed] {
            let yes = matches!(answer, Confirmation::Confirmed);
            let saved = save_server(&store, &address, |_| {
                assert!(!contacted(), "contacted before the answer");
                answer.clone()
            });
            assert_eq!((saved.is_ok(), contacted()), (yes, yes));
        }
        // A name nobody knows is said at once, not after a question.
        let error = save_connection(
            Kind::Compatible,
            &store,
            &json!({"address": "http://nobody.example:8080"}),
            &|_| Err(io::Error::other("no such name")),
            no_dialog,
        )
        .unwrap_err();
        assert!(error.contains("Could not find this computer"), "{error}");
    }

    /// A certificate made for `localhost` does not cover 127.0.0.1, so HTTPS keeps the name. It
    /// is still this PC: nothing is looked up or approved, and it only connects to loopback.
    #[test]
    fn https_localhost_keeps_its_name_and_stays_on_this_pc() {
        let (_area, store) = server_store();
        let settings = save_connection(
            Kind::Compatible,
            &store,
            &json!({"address": "https://localhost:8443/v1"}),
            &no_lookup,
            no_dialog,
        )
        .unwrap();
        let public = Config::public(Kind::Compatible, &settings);
        assert_eq!(public["address"], "https://localhost:8443");
        assert_eq!(public["thisPc"], true);
        let config = Config::of(Kind::Compatible, &settings).unwrap();
        assert!(!config.address.pinned_name() && config.address.direct().is_none());
        assert!(!is_remote(&config.address.model_id("m")));
        assert!(!config.destination(&store).unwrap().remote);
        assert!(!Approval::file(Kind::Compatible, &store).exists());
    }

    /// Even an edited approval file cannot send a chat to a public address.
    #[test]
    fn an_edited_approval_cannot_name_a_public_machine() {
        let (_area, store) = server_store();
        let origin = "http://box.example:8080";
        store
            .update(|s| s.set(SERVER_KEY, json!({"address": origin})))
            .unwrap();
        let address = Address::parse(Kind::Compatible, origin).unwrap();
        Approval::new(&address, Some("93.184.216.34".parse().unwrap()))
            .write(&store)
            .unwrap();
        let settings = store.get().unwrap();
        let local = OllamaClient::new("127.0.0.1:9".parse().unwrap()).unwrap();
        let destination =
            Destination::from_id(&store, &settings, &local, &address.model_id("m")).unwrap();
        assert_eq!(destination.approved_peer, None);
        let error = destination.provider().list_models().unwrap_err();
        assert_eq!(error.kind, ErrorKind::RequestRefused, "{}", error.message);
    }

    #[test]
    fn a_server_on_this_pc_is_saved_as_typed_elsewhere_and_needs_no_approval() {
        let (_area, store) = server_store();
        let saved = |address: &str| {
            let settings = save_server(&store, &json!({"address": address}), no_dialog).unwrap();
            Config::public(Kind::Compatible, &settings)
        };
        for address in [
            "http://127.0.0.1:8080",
            "http://127.0.0.1:8080/",
            "http://localhost:8080/v1",
            "HTTP://LOCALHOST:8080/v1/",
        ] {
            let public = saved(address);
            assert_eq!(public["address"], "http://127.0.0.1:8080", "{address}");
            assert_eq!(public["thisPc"], true);
        }
        assert_eq!(saved("http://[::1]:8080")["thisPc"], true);
        assert!(!Approval::file(Kind::Compatible, &store).exists());
        let error = save_workspace_for(
            Kind::Compatible,
            &store,
            "http://[::1]:8080",
            Capability::Read,
            true,
            no_dialog,
        )
        .unwrap_err();
        assert!(error.contains("same workspace access"), "{error}");
    }

    #[test]
    fn the_context_length_has_a_range_a_default_and_a_reset() {
        let (_area, store) = server_store();
        let save = |context: Value| {
            save_server(
                &store,
                &json!({"address": "http://127.0.0.1:8080", "contextLength": context}),
                no_dialog,
            )
        };
        let context = |settings: &Settings| {
            Config::public(Kind::Compatible, settings)["contextLength"].clone()
        };
        assert_eq!(context(&save(json!(16384)).unwrap()), 16384);
        for bad in [
            json!(511),
            json!(1_048_577),
            json!(-1),
            json!(4096.5),
            json!("8192"),
        ] {
            let error = save(bad.clone()).unwrap_err();
            assert!(
                error.contains("between 512 and 1,048,576"),
                "{bad}: {error}"
            );
        }
        assert_eq!(
            context(&store.get().unwrap()),
            16384,
            "a refused value changes nothing"
        );
        let reset = save(Value::Null).unwrap();
        assert_eq!(context(&reset), COMPATIBLE_DEFAULT_CONTEXT);
        assert_eq!(
            reset.get(SERVER_KEY).unwrap().to_serde_json(),
            json!({"address": "http://127.0.0.1:8080"}),
            "the default is not written down"
        );
        // A hand-edited value out of range reads as the default.
        store
            .update(|s| {
                s.set(
                    SERVER_KEY,
                    json!({"address": "http://127.0.0.1:8080", "contextLength": 3}),
                )
            })
            .unwrap();
        assert_eq!(context(&store.get().unwrap()), COMPATIBLE_DEFAULT_CONTEXT);
        let off = save_server(&store, &Value::Null, no_dialog).unwrap();
        assert_eq!(Config::public(Kind::Compatible, &off), Value::Null);
    }

    /// The consent rules of Ollama on another computer, for a compatible server: a home-network
    /// address needs no network dialog, starts with no workspace access, and each grant asks.
    #[test]
    fn a_home_network_server_starts_without_workspace_access_and_asks_for_each_grant() {
        let area = TempDir::new();
        let project = TempDir::in_workspace();
        let folder = project.0.to_str().unwrap().to_owned();
        let store = SettingsStore::open(&area.0).unwrap();
        store
            .update(|s| s.set("allowedFolders", json!([folder.clone()])))
            .unwrap();
        let origin = "http://192.168.1.20:11434";
        // Ollama at the same address already has every grant.
        save(&store, &json!({"address": origin}), no_dialog).unwrap();
        for cap in [Capability::Read, Capability::Write, Capability::Execute] {
            save_workspace(&store, origin, cap, true, |_| Confirmation::Confirmed).unwrap();
        }
        let settings = save_server(&store, &json!({"address": origin}), no_dialog).unwrap();
        let config = Config::of(Kind::Compatible, &settings).unwrap();
        assert!(config.approved(&store));
        let status = |store: &SettingsStore| {
            Config::of(Kind::Compatible, &store.get().unwrap())
                .unwrap()
                .workspace_status(store, &store.get().unwrap())
        };
        for cap in ["read", "write", "execute"] {
            assert_eq!(
                status(&store)[cap]["allowed"],
                0,
                "{cap}: Ollama's grant is not shared"
            );
        }
        let grant = |cap, answer: Confirmation| {
            save_workspace_for(Kind::Compatible, &store, origin, cap, true, |prompt| {
                assert!(prompt.message.contains(origin), "{}", prompt.message);
                answer.clone()
            })
        };
        assert!(grant(Capability::Read, Confirmation::Declined).is_err());
        assert_eq!(status(&store)["read"]["allowed"], 0);
        grant(Capability::Read, Confirmation::Confirmed).unwrap();
        assert_eq!(status(&store)["read"]["allowed"], 1);
        assert_eq!(status(&store)["write"]["allowed"], 0);
        // Off and on again: the grants are gone, and Ollama's are untouched.
        save_server(&store, &Value::Null, no_dialog).unwrap();
        save_server(&store, &json!({"address": origin}), no_dialog).unwrap();
        assert_eq!(status(&store)["read"]["allowed"], 0);
        assert!(
            Approval::read(Kind::Ollama, &store, origin)
                .unwrap()
                .workspace
                .includes(Capability::Read, &folder)
        );
    }

    #[test]
    fn addresses_that_are_not_plain_home_network_ones_are_confirmed_first() {
        let lookup = |_: &str| Ok(vec!["192.168.1.30".parse().unwrap()]);
        for address in [
            "http://169.254.10.1:8080",
            "http://100.100.1.2:8080",
            "http://[fe80::1]:8080",
            "https://box.home:8443",
        ] {
            let (_area, store) = server_store();
            let value = json!({"address": address});
            let error = save_connection(Kind::Compatible, &store, &value, &lookup, |prompt| {
                assert!(
                    prompt
                        .message
                        .contains("HTTP sends data without encryption")
                );
                Confirmation::Declined
            })
            .unwrap_err();
            assert_eq!(error, "The server address was not changed.", "{address}");
            assert!(store.get().unwrap().get(SERVER_KEY).is_none());
            save_connection(Kind::Compatible, &store, &value, &lookup, |_| {
                Confirmation::Confirmed
            })
            .unwrap();
            // Settings copied to another PC, without the approval, cannot be used.
            Approval::forget(Kind::Compatible, &store).unwrap();
            let settings = store.get().unwrap();
            let config = Config::of(Kind::Compatible, &settings).unwrap();
            assert!(!config.approved(&store), "{address}");
            assert!(config.destination(&store).is_err(), "{address}");
        }
    }

    /// Turning it off, or pointing it elsewhere, ends the replies that were using it.
    #[test]
    fn a_reply_does_not_outlive_its_server() {
        let (_area, store) = server_store();
        let local = OllamaClient::new("127.0.0.1:9".parse().unwrap()).unwrap();
        for (origin, other) in [
            ("http://127.0.0.1:8080", "http://127.0.0.1:8081"),
            ("http://192.168.1.20:8080", "http://192.168.1.21:8080"),
        ] {
            let settings = save_server(&store, &json!({"address": origin}), no_dialog).unwrap();
            let id = Address::parse(Kind::Compatible, origin)
                .unwrap()
                .model_id("m");
            let destination = Destination::from_id(&store, &settings, &local, &id).unwrap();
            assert!(destination.still_current(&store, &settings), "{origin}");
            let moved = save_server(&store, &json!({"address": other}), no_dialog).unwrap();
            assert!(!destination.still_current(&store, &moved), "{origin}");
            assert!(Destination::from_id(&store, &moved, &local, &id).is_err());
            let off = save_server(&store, &Value::Null, no_dialog).unwrap();
            assert!(!destination.still_current(&store, &off), "{origin}");
            let error = Destination::from_id(&store, &off, &local, &id).unwrap_err();
            assert!(error.contains("not connected any more"), "{error}");
        }
    }

    #[test]
    fn model_ids_say_what_kind_of_connection_they_belong_to() {
        let id =
            |kind, origin: &str, name: &str| Address::parse(kind, origin).unwrap().model_id(name);
        let here = id(
            Kind::Compatible,
            "http://127.0.0.1:8080",
            "C:\\models\\a b.gguf",
        );
        let away = id(
            Kind::Compatible,
            "http://192.168.1.20:8080",
            "org/model:tag",
        );
        let ollama = id(Kind::Ollama, "http://192.168.1.20:8080", "org/model:tag");
        for (id, remote, server) in [
            (&here, false, true),
            (&away, true, true),
            (&ollama, true, false),
        ] {
            assert!(check_model_id(id).is_ok(), "{id}");
            assert_eq!((is_remote(id), is_server(id)), (remote, server), "{id}");
        }
        assert_ne!(away, ollama);
        assert_eq!(model_name(&here), "C:\\models\\a b.gguf");
        assert_eq!(server_display_name(model_name(&here)), "a b");
        assert_eq!(model_name(&away), "org/model:tag");
        assert_eq!(server_display_name(".gguf"), ".gguf");
        for bad in [
            "@server:abc:m",
            "@server:m",
            &format!("@server:{}:", "a".repeat(32)),
        ] {
            assert!(check_model_id(bad).is_err(), "{bad}");
        }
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
        let address = Address::parse(Kind::Ollama, &format!("http://{}", remote.addr)).unwrap();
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
