//! Whitelist, operators and bans of a local server: `whitelist.json`,
//! `ops.json`, `banned-players.json` and `banned-ips.json` in the server
//! folder.
//!
//! A running server keeps these lists in memory and overwrites the files, so
//! changes go through its console then. A stopped server reads them on the
//! next start, so the files are edited directly. A change made while the
//! server stops is written to the files once it has exited.
use super::{local_server_dir, properties, read_server_file};
use crate::ErrorKind;
use crate::State;
use crate::error::LabrinthError;
use crate::util::fetch;
use anyhow::{Context, anyhow, bail};
use md5::{Digest, Md5};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// How long a running server gets to rewrite a file after a console command.
pub(super) const CONSOLE_APPLY_TIMEOUT: Duration = Duration::from_secs(3);
/// How often a file is checked while waiting for the server.
pub(super) const CONSOLE_APPLY_POLL: Duration = Duration::from_millis(100);
/// How often a change is routed again when the server starts or stops while
/// it is applied.
const MAX_ROUTE_ATTEMPTS: usize = 3;
/// Longest key accepted for list entries that have no valid player name or
/// IP, such as entries written by other tools.
const MAX_LISTED_KEY_CHARS: usize = 64;
/// How long looking up a player's UUID may take, retries included.
const PLAYER_LOOKUP_TIMEOUT: Duration = Duration::from_secs(10);
const MOJANG_PROFILE_URL: &str =
    "https://api.mojang.com/users/profiles/minecraft/";
const MAX_PLAYER_NAME_CHARS: usize = 16;
const MAX_REASON_CHARS: usize = 256;
const DEFAULT_BAN_REASON: &str = "Banned by an operator.";
/// Fullwidth commercial at, which reads like `@` but starts no selector.
const SELECTOR_SAFE_AT: char = '\u{FF20}';
const BAN_SOURCE: &str = "Saikinth";
const BAN_EXPIRES_NEVER: &str = "forever";
/// Format of `created` in ban files, Java's `yyyy-MM-dd HH:mm:ss Z`.
const BAN_DATE_FORMAT: &str = "%Y-%m-%d %H:%M:%S %z";
const DEFAULT_OP_LEVEL: u8 = 4;
const OP_LEVELS: std::ops::RangeInclusive<u8> = 1..=4;
/// Prefix the server hashes a name with to get an offline player's UUID.
const OFFLINE_PLAYER_PREFIX: &str = "OfflinePlayer:";

/// Every access list of a server.
#[derive(Serialize, Clone, Debug)]
pub struct LocalServerAccessLists {
    pub whitelist: Vec<AccessPlayer>,
    pub ops: Vec<AccessOp>,
    pub banned_players: Vec<AccessBannedPlayer>,
    pub banned_ips: Vec<AccessBannedIp>,
    /// The change was sent to the running server, but it had not saved the
    /// list yet when these lists were read.
    pub pending: bool,
}

/// A whitelisted player.
#[derive(Serialize, Clone, Debug)]
pub struct AccessPlayer {
    pub uuid: String,
    pub name: String,
}

/// A server operator.
#[derive(Serialize, Clone, Debug)]
pub struct AccessOp {
    pub uuid: String,
    pub name: String,
    /// Permission level, 1 to 4.
    pub level: u8,
    /// Whether the operator can join a full server.
    pub bypasses_player_limit: bool,
}

/// A banned player.
#[derive(Serialize, Clone, Debug)]
pub struct AccessBannedPlayer {
    pub uuid: String,
    pub name: String,
    pub created: String,
    pub source: String,
    pub expires: String,
    pub reason: String,
}

/// A banned IP address.
#[derive(Serialize, Clone, Debug)]
pub struct AccessBannedIp {
    pub ip: String,
    pub created: String,
    pub source: String,
    pub expires: String,
    pub reason: String,
}

/// One of the four access lists of a server.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum AccessListKind {
    Whitelist,
    Ops,
    BannedPlayers,
    BannedIps,
}

impl AccessListKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Whitelist => "whitelist",
            Self::Ops => "ops",
            Self::BannedPlayers => "banned_players",
            Self::BannedIps => "banned_ips",
        }
    }

    fn file_name(self) -> &'static str {
        match self {
            Self::Whitelist => "whitelist.json",
            Self::Ops => "ops.json",
            Self::BannedPlayers => "banned-players.json",
            Self::BannedIps => "banned-ips.json",
        }
    }
}

/// Adds a player or IP to a list. Player lists need `name`, `banned_ips`
/// needs `ip`. `level` is only used by `ops` and `reason` only by bans.
#[derive(Deserialize, Clone, Debug)]
pub struct AccessListAdd {
    pub kind: AccessListKind,
    pub name: Option<String>,
    pub ip: Option<String>,
    pub level: Option<u8>,
    pub reason: Option<String>,
}

/// Removes a player or IP from a list. `key` is the player name or UUID, or
/// the IP for `banned_ips`. Entries without a valid player name or IP, as
/// other tools may write them, are matched by their UUID or stored value.
#[derive(Deserialize, Clone, Debug)]
pub struct AccessListRemove {
    pub kind: AccessListKind,
    pub key: String,
}

/// The lists of a server.
#[tracing::instrument]
pub async fn get_access_lists(
    instance_id: &str,
) -> crate::Result<LocalServerAccessLists> {
    let state = State::get().await?;
    let server_dir = local_server_dir(instance_id, &state).await?;
    Ok(AccessFiles::read(server_dir).await?.into_lists(false))
}

/// Adds a player or IP to a list. Adding an entry that is already listed
/// changes nothing.
#[tracing::instrument(skip(entry), fields(access_list = entry.kind.as_str()))]
pub async fn access_add(
    instance_id: &str,
    entry: AccessListAdd,
) -> crate::Result<LocalServerAccessLists> {
    let change = Change::from_add(entry).inspect_err(log_failure)?;
    apply(instance_id, &change).await.inspect_err(log_failure)
}

/// Removes a player or IP from a list. Removing an entry that is not listed
/// changes nothing.
#[tracing::instrument(skip(entry), fields(access_list = entry.kind.as_str()))]
pub async fn access_remove(
    instance_id: &str,
    entry: AccessListRemove,
) -> crate::Result<LocalServerAccessLists> {
    let change = Change::from_remove(entry).inspect_err(log_failure)?;
    apply(instance_id, &change).await.inspect_err(log_failure)
}

fn log_failure(error: &crate::Error) {
    tracing::warn!(
        error_kind = crate::error_code(error),
        %error,
        "changing local server access list failed."
    );
}

/// One change to one list, with its input validated so that it is safe to
/// send to the server console.
#[derive(Clone, Debug)]
enum Change {
    Whitelist(PlayerName),
    Unwhitelist(PlayerKey),
    Op { name: PlayerName, level: u8 },
    Deop(PlayerKey),
    Ban { name: PlayerName, reason: String },
    Pardon(PlayerKey),
    BanIp { ip: IpAddr, reason: String },
    PardonIp(IpKey),
}

impl Change {
    fn from_add(entry: AccessListAdd) -> crate::Result<Self> {
        let name = || PlayerName::parse(entry.name.as_deref().unwrap_or(""));
        Ok(match entry.kind {
            AccessListKind::Whitelist => Self::Whitelist(name()?),
            AccessListKind::Ops => {
                let level = entry.level.unwrap_or(DEFAULT_OP_LEVEL);
                if !OP_LEVELS.contains(&level) {
                    bail!(ErrorKind::InvalidOpLevel {
                        min: *OP_LEVELS.start(),
                        max: *OP_LEVELS.end(),
                    });
                }
                Self::Op {
                    name: name()?,
                    level,
                }
            }
            AccessListKind::BannedPlayers => Self::Ban {
                name: name()?,
                reason: sanitize_reason(entry.reason.as_deref()),
            },
            AccessListKind::BannedIps => Self::BanIp {
                ip: parse_ip(entry.ip.as_deref().unwrap_or(""))?,
                reason: sanitize_reason(entry.reason.as_deref()),
            },
        })
    }

    fn from_remove(entry: AccessListRemove) -> crate::Result<Self> {
        Ok(match entry.kind {
            AccessListKind::Whitelist => {
                Self::Unwhitelist(PlayerKey::parse(&entry.key)?)
            }
            AccessListKind::Ops => Self::Deop(PlayerKey::parse(&entry.key)?),
            AccessListKind::BannedPlayers => {
                Self::Pardon(PlayerKey::parse(&entry.key)?)
            }
            AccessListKind::BannedIps => {
                Self::PardonIp(IpKey::parse(&entry.key)?)
            }
        })
    }

    fn kind(&self) -> AccessListKind {
        match self {
            Self::Whitelist(_) | Self::Unwhitelist(_) => {
                AccessListKind::Whitelist
            }
            Self::Op { .. } | Self::Deop(_) => AccessListKind::Ops,
            Self::Ban { .. } | Self::Pardon(_) => AccessListKind::BannedPlayers,
            Self::BanIp { .. } | Self::PardonIp(_) => AccessListKind::BannedIps,
        }
    }

    /// The player added by this change, whose UUID has to be looked up.
    fn added_player(&self) -> Option<&PlayerName> {
        match self {
            Self::Whitelist(name)
            | Self::Op { name, .. }
            | Self::Ban { name, .. } => Some(name),
            Self::Unwhitelist(_)
            | Self::Deop(_)
            | Self::Pardon(_)
            | Self::BanIp { .. }
            | Self::PardonIp(_) => None,
        }
    }

    /// The vanilla console command making this change. The console cannot
    /// set an operator level, so `op` grants the server's default level.
    /// Listed keys are written as given; [`AccessFiles::console_change`]
    /// turns them into player names first.
    fn console_command(&self) -> String {
        match self {
            Self::Whitelist(name) => format!("whitelist add {}", name.0),
            Self::Unwhitelist(key) => format!("whitelist remove {key}"),
            Self::Op { name, .. } => format!("op {}", name.0),
            Self::Deop(key) => format!("deop {key}"),
            Self::Ban { name, reason } => format!("ban {} {reason}", name.0),
            Self::Pardon(key) => format!("pardon {key}"),
            Self::BanIp { ip, reason } => format!("ban-ip {ip} {reason}"),
            Self::PardonIp(key) => format!("pardon-ip {key}"),
        }
    }
}

/// A name that is valid for a Minecraft account: 1 to 16 ASCII letters,
/// digits or underscores.
#[derive(Clone, Debug)]
struct PlayerName(String);

impl PlayerName {
    fn parse(name: &str) -> crate::Result<Self> {
        let name = name.trim();
        if name.is_empty()
            || name.len() > MAX_PLAYER_NAME_CHARS
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            bail!(ErrorKind::InvalidPlayerName);
        }
        Ok(Self(name.to_string()))
    }

    fn matches(&self, name: &str) -> bool {
        self.0.eq_ignore_ascii_case(name)
    }
}

/// The key of an entry that has no valid player name or IP: its UUID or
/// stored value. One token without whitespace, control characters or `@`,
/// so it can't add console arguments or become a selector.
#[derive(Clone, Debug)]
struct ListedKey(String);

impl ListedKey {
    fn parse(key: &str) -> Option<Self> {
        let key = key.trim();
        (!key.is_empty()
            && key.chars().count() <= MAX_LISTED_KEY_CHARS
            && !key.chars().any(|character| {
                character.is_whitespace()
                    || character.is_control()
                    || character == '@'
            }))
        .then(|| Self(key.to_string()))
    }

    fn matches_player(&self, uuid: &str, name: &str) -> bool {
        let same_uuid = match (
            uuid::Uuid::try_parse(&self.0),
            uuid::Uuid::try_parse(uuid.trim()),
        ) {
            (Ok(key), Ok(uuid)) => key == uuid,
            (Ok(_) | Err(_), Ok(_) | Err(_)) => {
                self.0.eq_ignore_ascii_case(uuid.trim())
            }
        };
        same_uuid || self.0.eq_ignore_ascii_case(name.trim())
    }
}

/// A player to remove from a list.
#[derive(Clone, Debug)]
enum PlayerKey {
    Name(PlayerName),
    Listed(ListedKey),
}

impl PlayerKey {
    fn parse(key: &str) -> crate::Result<Self> {
        match PlayerName::parse(key) {
            Ok(name) => Ok(Self::Name(name)),
            Err(error) => ListedKey::parse(key).map(Self::Listed).ok_or(error),
        }
    }

    fn matches(&self, uuid: &str, name: &str) -> bool {
        match self {
            Self::Name(player) => player.matches(name),
            Self::Listed(key) => key.matches_player(uuid, name),
        }
    }
}

impl std::fmt::Display for PlayerKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Name(name) => f.write_str(&name.0),
            Self::Listed(key) => f.write_str(&key.0),
        }
    }
}

/// An IP to remove from `banned_ips`.
#[derive(Clone, Debug)]
enum IpKey {
    Ip(IpAddr),
    Listed(ListedKey),
}

impl IpKey {
    fn parse(key: &str) -> crate::Result<Self> {
        match parse_ip(key) {
            Ok(ip) => Ok(Self::Ip(ip)),
            Err(error) => ListedKey::parse(key).map(Self::Listed).ok_or(error),
        }
    }

    fn matches(&self, listed: &str) -> bool {
        match self {
            Self::Ip(ip) => same_ip(*ip, listed),
            Self::Listed(key) => key.0 == listed.trim(),
        }
    }
}

impl std::fmt::Display for IpKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ip(ip) => ip.fmt(f),
            Self::Listed(key) => f.write_str(&key.0),
        }
    }
}

/// A removal key of a listed entry, as the console can address it: the
/// entry's player name when it has a valid one.
fn listed_player<'a>(
    key: &PlayerKey,
    mut entries: impl Iterator<Item = (&'a str, &'a str)>,
) -> Option<PlayerKey> {
    match key {
        PlayerKey::Name(_) => Some(key.clone()),
        PlayerKey::Listed(listed) => entries
            .find(|(uuid, name)| listed.matches_player(uuid, name))
            .and_then(|(_, name)| PlayerName::parse(name).ok())
            .map(PlayerKey::Name),
    }
}

fn parse_ip(ip: &str) -> crate::Result<IpAddr> {
    ip.trim().parse().map_err(|_| ErrorKind::InvalidIp.into())
}

fn same_ip(ip: IpAddr, listed: &str) -> bool {
    listed
        .trim()
        .parse::<IpAddr>()
        .map_or_else(|_| listed == ip.to_string(), |listed| listed == ip)
}

/// Drops control characters and newlines and caps the length, so that the
/// reason stays one console line. `@` becomes [`SELECTOR_SAFE_AT`], so the
/// console's `ban` / `ban-ip` do not expand `@a` / `@e` selectors and both
/// routes store the same text. Empty reasons become the server's default.
fn sanitize_reason(reason: Option<&str>) -> String {
    let reason = reason
        .unwrap_or_default()
        .chars()
        .filter(|character| !character.is_control())
        .map(|character| match character {
            '@' => SELECTOR_SAFE_AT,
            character => character,
        })
        .take(MAX_REASON_CHARS)
        .collect::<String>();
    match reason.trim() {
        "" => DEFAULT_BAN_REASON.to_string(),
        reason => reason.to_string(),
    }
}

async fn apply(
    instance_id: &str,
    change: &Change,
) -> crate::Result<LocalServerAccessLists> {
    let state = State::get().await?;
    let server_dir = local_server_dir(instance_id, &state).await?;
    let servers = &state.local_servers;
    let mut profile = None;

    for _ in 0..MAX_ROUTE_ATTEMPTS {
        if servers.is_active(instance_id) && !servers.is_stopping(instance_id) {
            tracing::info!(
                route = "console",
                "changing local server access list..."
            );
            if let Some(lists) = apply_through_console(
                instance_id,
                server_dir.clone(),
                change,
                &state,
            )
            .await?
            {
                tracing::info!(
                    pending = lists.pending,
                    "local server access list changed."
                );
                return Ok(lists);
            }
        }

        if !servers.wait_stopped(instance_id).await {
            bail!(ErrorKind::LauncherError(
                "the server did not stop in time; the change was not saved"
                    .to_string()
            ));
        }
        tracing::info!(route = "file", "changing local server access list...");
        if let Some(files) = apply_to_files(
            instance_id,
            server_dir.clone(),
            change,
            &mut profile,
            &state,
        )
        .await?
        {
            tracing::info!(
                pending = false,
                "local server access list changed."
            );
            return Ok(files.into_lists(false));
        }
    }
    Err(anyhow!(
        "the server kept starting and stopping while its access list was changed"
    ))
}

/// Sends the change to the running server and waits for it to save the
/// list. When it does not in time, the lists are returned as `pending`.
/// `None` when the server stopped or began stopping before saving it, so
/// the change has to go to the files.
async fn apply_through_console(
    instance_id: &str,
    server_dir: PathBuf,
    change: &Change,
    state: &State,
) -> crate::Result<Option<LocalServerAccessLists>> {
    let files = AccessFiles::read(server_dir.clone()).await?;
    if files.is_applied(change) {
        return Ok(Some(files.into_lists(false)));
    }
    let Some(console_change) = files.console_change(change) else {
        bail!(ErrorKind::LocalServerAlreadyRunning);
    };

    let path = server_dir.join(change.kind().file_name());
    let before = fingerprint(&path).await;
    match state
        .local_servers
        .send_command(instance_id, &console_change.console_command())
        .await
    {
        Ok(()) => {}
        Err(error)
            if crate::error::error_kinds(&error).any(|kind| {
                matches!(kind, ErrorKind::LocalServerNotRunning)
            }) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error),
    }

    let deadline = Instant::now() + CONSOLE_APPLY_TIMEOUT;
    let mut last_seen = before;
    while Instant::now() < deadline {
        tokio::time::sleep(CONSOLE_APPLY_POLL).await;
        let current = fingerprint(&path).await;
        if current != before && current == last_seen {
            match AccessFiles::read(server_dir.clone()).await {
                Ok(files) => return Ok(Some(files.into_lists(false))),
                Err(error) => tracing::debug!(
                    error_kind = crate::error_code(&error),
                    %error,
                    "reading access list rewritten by the server failed."
                ),
            }
        }
        last_seen = current;
    }

    if !state.local_servers.is_active(instance_id)
        || state.local_servers.is_stopping(instance_id)
    {
        return Ok(None);
    }
    tracing::warn!(
        error_kind = "launcher_error",
        timeout_ms = CONSOLE_APPLY_TIMEOUT.as_millis() as u64,
        "local server did not save the access list in time."
    );
    Ok(Some(AccessFiles::read(server_dir).await?.into_lists(true)))
}

/// Last modification and size of a file, `None` while it is missing.
pub(super) async fn fingerprint(
    path: &Path,
) -> Option<(Option<SystemTime>, u64)> {
    tokio::fs::symlink_metadata(path)
        .await
        .ok()
        .map(|metadata| (metadata.modified().ok(), metadata.len()))
}

/// Edits the list file of a stopped server. An added player is looked up
/// once into `profile`, which is kept across attempts. `None` when the
/// server started meanwhile, so the change has to go through its console.
async fn apply_to_files(
    instance_id: &str,
    server_dir: PathBuf,
    change: &Change,
    profile: &mut Option<Profile>,
    state: &State,
) -> crate::Result<Option<AccessFiles>> {
    let files = AccessFiles::read(server_dir.clone()).await?;
    if files.is_applied(change) {
        return Ok(Some(files));
    }
    if profile.is_none()
        && let Some(name) = change.added_player()
    {
        *profile = Some(resolve_player(name, server_dir.clone(), state).await?);
    }

    let Some(_guard) =
        state.local_servers.lock_files_if_stopped(instance_id).await
    else {
        return Ok(None);
    };
    let mut files = AccessFiles::read(server_dir.clone()).await?;
    if files.apply(change, profile.take())? {
        files.write(&server_dir, change.kind(), state).await?;
    }
    Ok(Some(files))
}

/// A player's account as stored in the list files.
#[derive(Debug)]
struct Profile {
    uuid: String,
    name: String,
}

/// Finds the UUID the server would use for `name`: the Mojang account's in
/// online mode, the name-based one in offline mode.
async fn resolve_player(
    name: &PlayerName,
    server_dir: PathBuf,
    state: &State,
) -> crate::Result<Profile> {
    if online_mode(server_dir).await? {
        lookup_player(name, state).await
    } else {
        Ok(Profile {
            uuid: offline_uuid(&name.0),
            name: name.0.clone(),
        })
    }
}

/// Whether the server checks accounts with Mojang, its default.
async fn online_mode(server_dir: PathBuf) -> crate::Result<bool> {
    Ok(read_server_file(server_dir, properties::FILE_NAME)
        .await?
        .and_then(|contents| {
            properties::read(&contents)
                .into_iter()
                .find(|property| property.key == "online-mode")
        })
        .is_none_or(|property| {
            !property.value.trim().eq_ignore_ascii_case("false")
        }))
}

#[derive(Deserialize)]
struct MojangProfile {
    id: String,
    name: String,
}

async fn lookup_player(
    name: &PlayerName,
    state: &State,
) -> crate::Result<Profile> {
    tracing::info!("looking up minecraft player...");
    let url = format!("{MOJANG_PROFILE_URL}{}", name.0);
    let response = tokio::time::timeout(
        PLAYER_LOOKUP_TIMEOUT,
        fetch::fetch_with_client(
            &url,
            None,
            None,
            None,
            &state.fetch_semaphore,
            &state.pool,
            &fetch::REQWEST_CLIENT,
        ),
    )
    .await;
    let not_found = || ErrorKind::PlayerNotFound {
        name: name.0.clone(),
    };
    let bytes = match response {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(error)) if is_not_found(&error) => bail!(not_found()),
        Ok(Err(error)) => {
            return Err(error.context(ErrorKind::PlayerLookupFailed));
        }
        Err(elapsed) => {
            return Err(anyhow::Error::new(elapsed)
                .context(ErrorKind::PlayerLookupFailed));
        }
    };
    if bytes.is_empty() {
        bail!(not_found());
    }

    let profile = serde_json::from_slice::<MojangProfile>(&bytes)
        .context(ErrorKind::PlayerLookupFailed)?;
    let uuid = uuid::Uuid::try_parse(&profile.id)
        .context(ErrorKind::PlayerLookupFailed)?;
    let canonical = PlayerName::parse(&profile.name)
        .context(ErrorKind::PlayerLookupFailed)?;
    tracing::info!("minecraft player looked up.");
    Ok(Profile {
        uuid: uuid.hyphenated().to_string(),
        name: canonical.0,
    })
}

/// Mojang answers unknown names with 404, or 204 with an empty body.
fn is_not_found(error: &crate::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<reqwest::Error>()
            .and_then(reqwest::Error::status)
            .is_some_and(|status| status == reqwest::StatusCode::NOT_FOUND)
            || cause
                .downcast_ref::<LabrinthError>()
                .is_some_and(|error| error.status == Some(404))
    })
}

/// The UUID an offline-mode server gives a player, Java's
/// `UUID.nameUUIDFromBytes("OfflinePlayer:" + name)`.
fn offline_uuid(name: &str) -> String {
    let digest: [u8; 16] =
        Md5::digest(format!("{OFFLINE_PLAYER_PREFIX}{name}").as_bytes()).into();
    uuid::Builder::from_md5_bytes(digest)
        .into_uuid()
        .hyphenated()
        .to_string()
}

/// `whitelist.json` entry. Unknown fields are kept when the file is
/// rewritten.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct PlayerEntry {
    #[serde(default)]
    uuid: String,
    #[serde(default)]
    name: String,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

/// `ops.json` entry.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct OpEntry {
    #[serde(default)]
    uuid: String,
    #[serde(default)]
    name: String,
    #[serde(default = "default_op_level")]
    level: u8,
    #[serde(default)]
    bypasses_player_limit: bool,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

fn default_op_level() -> u8 {
    DEFAULT_OP_LEVEL
}

/// `banned-players.json` entry.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct BannedPlayerEntry {
    #[serde(default)]
    uuid: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    created: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    expires: String,
    #[serde(default)]
    reason: String,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

/// `banned-ips.json` entry.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct BannedIpEntry {
    #[serde(default)]
    ip: String,
    #[serde(default)]
    created: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    expires: String,
    #[serde(default)]
    reason: String,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

/// The list files as stored on disk.
struct AccessFiles {
    whitelist: Vec<PlayerEntry>,
    ops: Vec<OpEntry>,
    banned_players: Vec<BannedPlayerEntry>,
    banned_ips: Vec<BannedIpEntry>,
}

impl AccessFiles {
    async fn read(server_dir: PathBuf) -> crate::Result<Self> {
        let (whitelist, ops, banned_players, banned_ips) = tokio::try_join!(
            read_list(server_dir.clone(), AccessListKind::Whitelist),
            read_list(server_dir.clone(), AccessListKind::Ops),
            read_list(server_dir.clone(), AccessListKind::BannedPlayers),
            read_list(server_dir, AccessListKind::BannedIps),
        )?;
        Ok(Self {
            whitelist,
            ops,
            banned_players,
            banned_ips,
        })
    }

    /// Whether the lists already look as the change would leave them.
    fn is_applied(&self, change: &Change) -> bool {
        match change {
            Change::Whitelist(name) => {
                self.whitelist.iter().any(|entry| name.matches(&entry.name))
            }
            Change::Unwhitelist(key) => !self
                .whitelist
                .iter()
                .any(|entry| key.matches(&entry.uuid, &entry.name)),
            Change::Op { name, .. } => {
                self.ops.iter().any(|entry| name.matches(&entry.name))
            }
            Change::Deop(key) => !self
                .ops
                .iter()
                .any(|entry| key.matches(&entry.uuid, &entry.name)),
            Change::Ban { name, .. } => self
                .banned_players
                .iter()
                .any(|entry| name.matches(&entry.name)),
            Change::Pardon(key) => !self
                .banned_players
                .iter()
                .any(|entry| key.matches(&entry.uuid, &entry.name)),
            Change::BanIp { ip, .. } => {
                self.banned_ips.iter().any(|entry| same_ip(*ip, &entry.ip))
            }
            Change::PardonIp(key) => {
                !self.banned_ips.iter().any(|entry| key.matches(&entry.ip))
            }
        }
    }

    /// The change as the console can make it: a removal keyed by a listed
    /// entry's UUID or stored name uses that entry's player name. `None`
    /// when the entry has no valid player name, or for a banned value that
    /// is not an IP.
    fn console_change<'a>(
        &self,
        change: &'a Change,
    ) -> Option<Cow<'a, Change>> {
        Some(match change {
            Change::Unwhitelist(key @ PlayerKey::Listed(_)) => {
                Cow::Owned(Change::Unwhitelist(listed_player(
                    key,
                    self.whitelist.iter().map(|entry| {
                        (entry.uuid.as_str(), entry.name.as_str())
                    }),
                )?))
            }
            Change::Deop(key @ PlayerKey::Listed(_)) => {
                Cow::Owned(Change::Deop(listed_player(
                    key,
                    self.ops.iter().map(|entry| {
                        (entry.uuid.as_str(), entry.name.as_str())
                    }),
                )?))
            }
            Change::Pardon(key @ PlayerKey::Listed(_)) => {
                Cow::Owned(Change::Pardon(listed_player(
                    key,
                    self.banned_players.iter().map(|entry| {
                        (entry.uuid.as_str(), entry.name.as_str())
                    }),
                )?))
            }
            Change::PardonIp(IpKey::Listed(_)) => return None,
            Change::Whitelist(_)
            | Change::Unwhitelist(PlayerKey::Name(_))
            | Change::Op { .. }
            | Change::Deop(PlayerKey::Name(_))
            | Change::Ban { .. }
            | Change::Pardon(PlayerKey::Name(_))
            | Change::BanIp { .. }
            | Change::PardonIp(IpKey::Ip(_)) => Cow::Borrowed(change),
        })
    }

    /// Applies the change, with `profile` resolved for added players.
    /// Returns whether a list changed.
    fn apply(
        &mut self,
        change: &Change,
        profile: Option<Profile>,
    ) -> crate::Result<bool> {
        let listed = |profile: &Profile, uuid: &str, name: &str| {
            uuid.eq_ignore_ascii_case(&profile.uuid)
                || name.eq_ignore_ascii_case(&profile.name)
        };
        let profile = || {
            profile.ok_or_else(|| anyhow!("an added player was not resolved"))
        };
        Ok(match change {
            Change::Whitelist(_) => {
                let profile = profile()?;
                let new = !self
                    .whitelist
                    .iter()
                    .any(|entry| listed(&profile, &entry.uuid, &entry.name));
                if new {
                    self.whitelist.push(PlayerEntry {
                        uuid: profile.uuid,
                        name: profile.name,
                        extra: Map::new(),
                    });
                }
                new
            }
            Change::Op { level, .. } => {
                let profile = profile()?;
                let new = !self
                    .ops
                    .iter()
                    .any(|entry| listed(&profile, &entry.uuid, &entry.name));
                if new {
                    self.ops.push(OpEntry {
                        uuid: profile.uuid,
                        name: profile.name,
                        level: *level,
                        bypasses_player_limit: false,
                        extra: Map::new(),
                    });
                }
                new
            }
            Change::Ban { reason, .. } => {
                let profile = profile()?;
                let new = !self
                    .banned_players
                    .iter()
                    .any(|entry| listed(&profile, &entry.uuid, &entry.name));
                if new {
                    self.banned_players.push(BannedPlayerEntry {
                        uuid: profile.uuid,
                        name: profile.name,
                        created: ban_created(),
                        source: BAN_SOURCE.to_string(),
                        expires: BAN_EXPIRES_NEVER.to_string(),
                        reason: reason.clone(),
                        extra: Map::new(),
                    });
                }
                new
            }
            Change::BanIp { ip, reason } => {
                let new = !self
                    .banned_ips
                    .iter()
                    .any(|entry| same_ip(*ip, &entry.ip));
                if new {
                    self.banned_ips.push(BannedIpEntry {
                        ip: ip.to_string(),
                        created: ban_created(),
                        source: BAN_SOURCE.to_string(),
                        expires: BAN_EXPIRES_NEVER.to_string(),
                        reason: reason.clone(),
                        extra: Map::new(),
                    });
                }
                new
            }
            Change::Unwhitelist(key) => {
                remove_where(&mut self.whitelist, |entry| {
                    key.matches(&entry.uuid, &entry.name)
                })
            }
            Change::Deop(key) => remove_where(&mut self.ops, |entry| {
                key.matches(&entry.uuid, &entry.name)
            }),
            Change::Pardon(key) => {
                remove_where(&mut self.banned_players, |entry| {
                    key.matches(&entry.uuid, &entry.name)
                })
            }
            Change::PardonIp(key) => {
                remove_where(&mut self.banned_ips, |entry| {
                    key.matches(&entry.ip)
                })
            }
        })
    }

    async fn write(
        &self,
        server_dir: &Path,
        kind: AccessListKind,
        state: &State,
    ) -> crate::Result<()> {
        let contents = match kind {
            AccessListKind::Whitelist => {
                serde_json::to_vec_pretty(&self.whitelist)
            }
            AccessListKind::Ops => serde_json::to_vec_pretty(&self.ops),
            AccessListKind::BannedPlayers => {
                serde_json::to_vec_pretty(&self.banned_players)
            }
            AccessListKind::BannedIps => {
                serde_json::to_vec_pretty(&self.banned_ips)
            }
        }?;
        fetch::write_atomic(
            &server_dir.join(kind.file_name()),
            &contents,
            &state.io_semaphore,
        )
        .await
    }

    fn into_lists(self, pending: bool) -> LocalServerAccessLists {
        LocalServerAccessLists {
            whitelist: self
                .whitelist
                .into_iter()
                .map(|entry| AccessPlayer {
                    uuid: entry.uuid,
                    name: entry.name,
                })
                .collect(),
            ops: self
                .ops
                .into_iter()
                .map(|entry| AccessOp {
                    uuid: entry.uuid,
                    name: entry.name,
                    level: entry.level,
                    bypasses_player_limit: entry.bypasses_player_limit,
                })
                .collect(),
            banned_players: self
                .banned_players
                .into_iter()
                .map(|entry| AccessBannedPlayer {
                    uuid: entry.uuid,
                    name: entry.name,
                    created: entry.created,
                    source: entry.source,
                    expires: entry.expires,
                    reason: entry.reason,
                })
                .collect(),
            banned_ips: self
                .banned_ips
                .into_iter()
                .map(|entry| AccessBannedIp {
                    ip: entry.ip,
                    created: entry.created,
                    source: entry.source,
                    expires: entry.expires,
                    reason: entry.reason,
                })
                .collect(),
            pending,
        }
    }
}

/// A list file's entries; a missing or empty file is an empty list.
async fn read_list<T: DeserializeOwned>(
    server_dir: PathBuf,
    kind: AccessListKind,
) -> crate::Result<Vec<T>> {
    let file_name = kind.file_name();
    match read_server_file(server_dir, file_name).await? {
        Some(contents) if !contents.trim().is_empty() => {
            serde_json::from_str(&contents)
                .with_context(|| format!("reading {file_name}"))
        }
        Some(_) | None => Ok(Vec::new()),
    }
}

/// Removes matching entries and returns whether there were any.
fn remove_where<T>(entries: &mut Vec<T>, matches: impl Fn(&T) -> bool) -> bool {
    let before = entries.len();
    entries.retain(|entry| !matches(entry));
    entries.len() != before
}

/// Now, as the server writes ban dates.
fn ban_created() -> String {
    chrono::Local::now().format(BAN_DATE_FORMAT).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(
        kind: AccessListKind,
        name: Option<&str>,
        ip: Option<&str>,
    ) -> AccessListAdd {
        AccessListAdd {
            kind,
            name: name.map(str::to_string),
            ip: ip.map(str::to_string),
            level: None,
            reason: None,
        }
    }

    fn profile(name: &str) -> Profile {
        Profile {
            uuid: offline_uuid(name),
            name: name.to_string(),
        }
    }

    fn empty_files() -> AccessFiles {
        AccessFiles {
            whitelist: Vec::new(),
            ops: Vec::new(),
            banned_players: Vec::new(),
            banned_ips: Vec::new(),
        }
    }

    #[test]
    fn player_names_follow_minecraft_rules() {
        for valid in ["Notch", "a", "Steve_123", "ABCDEFGHIJKLMNOP"] {
            assert_eq!(PlayerName::parse(valid).unwrap().0, valid);
        }
        assert_eq!(PlayerName::parse("  Steve  ").unwrap().0, "Steve");
        for invalid in [
            "",
            "   ",
            "ABCDEFGHIJKLMNOPQ",
            "two words",
            "dash-name",
            "Ñame",
            "semi;colon",
        ] {
            let error = PlayerName::parse(invalid).unwrap_err();
            assert_eq!(
                crate::error_code(&error),
                "invalid_player_name",
                "{invalid:?}"
            );
        }
    }

    #[test]
    fn console_injection_is_rejected() {
        for name in ["Steve\nop Attacker", "Steve\rstop", "Steve stop"] {
            let error = Change::from_add(add(
                AccessListKind::Whitelist,
                Some(name),
                None,
            ))
            .unwrap_err();
            assert_eq!(crate::error_code(&error), "invalid_player_name");
            let error = Change::from_remove(AccessListRemove {
                kind: AccessListKind::Ops,
                key: name.to_string(),
            })
            .unwrap_err();
            assert_eq!(crate::error_code(&error), "invalid_player_name");
        }
        let error = Change::from_add(add(
            AccessListKind::BannedIps,
            None,
            Some("1.2.3.4\nstop"),
        ))
        .unwrap_err();
        assert_eq!(crate::error_code(&error), "invalid_ip");

        let change = Change::from_add(AccessListAdd {
            reason: Some("griefing\nop Attacker\u{0}\u{1b}[31m".to_string()),
            ..add(AccessListKind::BannedPlayers, Some("Steve"), None)
        })
        .unwrap();
        let command = change.console_command();
        assert!(!command.chars().any(char::is_control), "{command:?}");
        assert_eq!(command, "ban Steve griefingop Attacker[31m");
    }

    #[test]
    fn ips_are_parsed_and_compared_by_value() {
        assert_eq!(
            parse_ip(" 10.0.0.1 ").unwrap(),
            "10.0.0.1".parse::<IpAddr>().unwrap()
        );
        assert!(parse_ip("::1").is_ok());
        for invalid in ["", "localhost", "1.2.3", "1.2.3.4; stop"] {
            assert_eq!(
                crate::error_code(&parse_ip(invalid).unwrap_err()),
                "invalid_ip",
                "{invalid:?}"
            );
        }
        let loopback = parse_ip("::1").unwrap();
        assert!(same_ip(loopback, "0:0:0:0:0:0:0:1"));
        assert!(same_ip(loopback, " ::1 "));
        assert!(!same_ip(loopback, "127.0.0.1"));
        assert!(!same_ip(loopback, "not an ip"));
    }

    #[test]
    fn operator_levels_are_bounded_and_default_to_four() {
        let change =
            Change::from_add(add(AccessListKind::Ops, Some("Steve"), None))
                .unwrap();
        assert!(matches!(change, Change::Op { level: 4, .. }));
        for level in 1..=4 {
            let change = Change::from_add(AccessListAdd {
                level: Some(level),
                ..add(AccessListKind::Ops, Some("Steve"), None)
            })
            .unwrap();
            assert!(
                matches!(change, Change::Op { level: l, .. } if l == level)
            );
        }
        for level in [0, 5, u8::MAX] {
            assert!(
                Change::from_add(AccessListAdd {
                    level: Some(level),
                    ..add(AccessListKind::Ops, Some("Steve"), None)
                })
                .is_err(),
                "{level}"
            );
        }
    }

    #[test]
    fn missing_inputs_are_rejected() {
        assert!(
            Change::from_add(add(AccessListKind::Whitelist, None, None))
                .is_err()
        );
        assert!(
            Change::from_add(add(AccessListKind::BannedIps, Some("x"), None))
                .is_err()
        );
    }

    #[test]
    fn reasons_are_capped_and_default() {
        assert_eq!(sanitize_reason(None), DEFAULT_BAN_REASON);
        assert_eq!(sanitize_reason(Some(" \n\t ")), DEFAULT_BAN_REASON);
        assert_eq!(sanitize_reason(Some(" spam ")), "spam");
        let long = "é".repeat(MAX_REASON_CHARS + 10);
        assert_eq!(
            sanitize_reason(Some(&long)).chars().count(),
            MAX_REASON_CHARS
        );
    }

    #[test]
    fn console_commands_match_vanilla() {
        let cases = [
            (
                Change::from_add(add(
                    AccessListKind::Whitelist,
                    Some("Steve"),
                    None,
                )),
                "whitelist add Steve",
            ),
            (
                Change::from_remove(AccessListRemove {
                    kind: AccessListKind::Whitelist,
                    key: "Steve".to_string(),
                }),
                "whitelist remove Steve",
            ),
            (
                Change::from_add(add(AccessListKind::Ops, Some("Steve"), None)),
                "op Steve",
            ),
            (
                Change::from_remove(AccessListRemove {
                    kind: AccessListKind::Ops,
                    key: "Steve".to_string(),
                }),
                "deop Steve",
            ),
            (
                Change::from_add(add(
                    AccessListKind::BannedPlayers,
                    Some("Steve"),
                    None,
                )),
                "ban Steve Banned by an operator.",
            ),
            (
                Change::from_remove(AccessListRemove {
                    kind: AccessListKind::BannedPlayers,
                    key: "Steve".to_string(),
                }),
                "pardon Steve",
            ),
            (
                Change::from_add(add(
                    AccessListKind::BannedIps,
                    None,
                    Some("10.0.0.1"),
                )),
                "ban-ip 10.0.0.1 Banned by an operator.",
            ),
            (
                Change::from_remove(AccessListRemove {
                    kind: AccessListKind::BannedIps,
                    key: "10.0.0.1".to_string(),
                }),
                "pardon-ip 10.0.0.1",
            ),
        ];
        for (change, command) in cases {
            assert_eq!(change.unwrap().console_command(), command);
        }
    }

    #[test]
    fn offline_uuids_match_the_server() {
        assert_eq!(
            offline_uuid("Notch"),
            "b50ad385-829d-3141-a216-7e7d7539ba7f"
        );
        assert_ne!(offline_uuid("notch"), offline_uuid("Notch"));
    }

    #[test]
    fn list_files_keep_unknown_fields_and_minecraft_names() {
        let ops: Vec<OpEntry> = serde_json::from_value(serde_json::json!([{
            "uuid": "069a79f4-44e9-4726-a5be-fca90e38aaf5",
            "name": "Notch",
            "level": 2,
            "bypassesPlayerLimit": true,
            "addedBy": "plugin",
        }]))
        .unwrap();
        assert_eq!(ops[0].level, 2);
        assert!(ops[0].bypasses_player_limit);
        let written = serde_json::to_value(&ops).unwrap();
        assert_eq!(
            written,
            serde_json::json!([{
                "uuid": "069a79f4-44e9-4726-a5be-fca90e38aaf5",
                "name": "Notch",
                "level": 2,
                "bypassesPlayerLimit": true,
                "addedBy": "plugin",
            }])
        );

        let defaults: Vec<OpEntry> =
            serde_json::from_value(serde_json::json!([{"name": "Steve"}]))
                .unwrap();
        assert_eq!(defaults[0].level, DEFAULT_OP_LEVEL);
        assert!(!defaults[0].bypasses_player_limit);

        let bans = serde_json::json!([{
            "uuid": "u",
            "name": "Steve",
            "created": "2024-01-01 00:00:00 +0000",
            "source": "Server",
            "expires": "forever",
            "reason": "x",
            "custom": {"nested": [1, 2]},
        }]);
        let parsed: Vec<BannedPlayerEntry> =
            serde_json::from_value(bans.clone()).unwrap();
        assert_eq!(serde_json::to_value(&parsed).unwrap(), bans);

        let ips = serde_json::json!([{
            "ip": "10.0.0.1",
            "created": "c",
            "source": "s",
            "expires": "forever",
            "reason": "r",
            "extra": true,
        }]);
        let parsed: Vec<BannedIpEntry> =
            serde_json::from_value(ips.clone()).unwrap();
        assert_eq!(serde_json::to_value(&parsed).unwrap(), ips);
    }

    #[tokio::test]
    async fn list_files_are_read_from_the_server_folder() {
        let server = tempfile::tempdir().unwrap();
        let files = AccessFiles::read(server.path().to_path_buf())
            .await
            .unwrap();
        assert!(files.whitelist.is_empty() && files.ops.is_empty());

        std::fs::write(server.path().join("whitelist.json"), "  \n").unwrap();
        std::fs::write(
            server.path().join("ops.json"),
            r#"[{"uuid":"u","name":"Steve","level":3,"bypassesPlayerLimit":false}]"#,
        )
        .unwrap();
        let lists = AccessFiles::read(server.path().to_path_buf())
            .await
            .unwrap()
            .into_lists(true);
        assert!(lists.whitelist.is_empty());
        assert_eq!(lists.ops[0].name, "Steve");
        assert_eq!(lists.ops[0].level, 3);
        assert!(lists.pending);
        let json = serde_json::to_value(&lists).unwrap();
        assert!(json.get("banned_players").is_some());
        assert!(json["ops"][0].get("bypasses_player_limit").is_some());

        std::fs::write(server.path().join("banned-ips.json"), "{not json")
            .unwrap();
        assert!(
            AccessFiles::read(server.path().to_path_buf())
                .await
                .is_err()
        );
    }

    #[test]
    fn adding_and_removing_is_idempotent() {
        let mut files = empty_files();
        let whitelist = Change::from_add(add(
            AccessListKind::Whitelist,
            Some("Steve"),
            None,
        ))
        .unwrap();
        assert!(!files.is_applied(&whitelist));
        assert!(files.apply(&whitelist, Some(profile("Steve"))).unwrap());
        assert!(files.is_applied(&whitelist));
        assert!(!files.apply(&whitelist, Some(profile("Steve"))).unwrap());
        assert_eq!(files.whitelist.len(), 1);
        assert_eq!(files.whitelist[0].uuid, offline_uuid("Steve"));

        let lowercase = Change::from_add(add(
            AccessListKind::Whitelist,
            Some("steve"),
            None,
        ))
        .unwrap();
        assert!(files.is_applied(&lowercase));

        let remove = Change::from_remove(AccessListRemove {
            kind: AccessListKind::Whitelist,
            key: "STEVE".to_string(),
        })
        .unwrap();
        assert!(!files.is_applied(&remove));
        assert!(files.apply(&remove, None).unwrap());
        assert!(files.whitelist.is_empty());
        assert!(files.is_applied(&remove));
        assert!(!files.apply(&remove, None).unwrap());

        assert!(files.apply(&whitelist, None).is_err());
    }

    #[test]
    fn operators_get_the_requested_level() {
        let mut files = empty_files();
        let op = Change::from_add(AccessListAdd {
            level: Some(2),
            ..add(AccessListKind::Ops, Some("Steve"), None)
        })
        .unwrap();
        assert!(files.apply(&op, Some(profile("Steve"))).unwrap());
        assert_eq!(files.ops[0].level, 2);
        assert!(!files.ops[0].bypasses_player_limit);
        let json = serde_json::to_value(&files.ops).unwrap();
        assert_eq!(json[0]["bypassesPlayerLimit"], false);
    }

    #[test]
    fn bans_record_the_defaults_and_java_date_format() {
        let mut files = empty_files();
        let ban = Change::from_add(add(
            AccessListKind::BannedPlayers,
            Some("Steve"),
            None,
        ))
        .unwrap();
        assert!(files.apply(&ban, Some(profile("Steve"))).unwrap());
        let entry = &files.banned_players[0];
        assert_eq!(entry.source, "Saikinth");
        assert_eq!(entry.expires, "forever");
        assert_eq!(entry.reason, DEFAULT_BAN_REASON);
        chrono::DateTime::parse_from_str(&entry.created, BAN_DATE_FORMAT)
            .unwrap();

        let ban_ip = Change::from_add(AccessListAdd {
            reason: Some("spam".to_string()),
            ..add(AccessListKind::BannedIps, None, Some("::1"))
        })
        .unwrap();
        assert!(files.apply(&ban_ip, None).unwrap());
        assert!(!files.apply(&ban_ip, None).unwrap());
        let entry = &files.banned_ips[0];
        assert_eq!(entry.ip, "::1");
        assert_eq!(entry.reason, "spam");
        assert_eq!(entry.source, "Saikinth");
        assert_eq!(entry.expires, "forever");

        let pardon_ip = Change::from_remove(AccessListRemove {
            kind: AccessListKind::BannedIps,
            key: "0:0:0:0:0:0:0:1".to_string(),
        })
        .unwrap();
        assert!(files.apply(&pardon_ip, None).unwrap());
        assert!(files.banned_ips.is_empty());
    }

    #[test]
    fn a_listed_uuid_counts_as_listed_under_a_new_name() {
        let mut files = empty_files();
        files.whitelist.push(PlayerEntry {
            uuid: offline_uuid("Steve").to_uppercase(),
            name: "OldName".to_string(),
            extra: Map::new(),
        });
        let whitelist = Change::from_add(add(
            AccessListKind::Whitelist,
            Some("Steve"),
            None,
        ))
        .unwrap();
        assert!(!files.apply(&whitelist, Some(profile("Steve"))).unwrap());
        assert_eq!(files.whitelist.len(), 1);
    }

    #[tokio::test]
    async fn online_mode_defaults_to_on() {
        let server = tempfile::tempdir().unwrap();
        assert!(online_mode(server.path().to_path_buf()).await.unwrap());
        let path = server.path().join(properties::FILE_NAME);
        for (contents, online) in [
            ("online-mode=false\n", false),
            ("online-mode= FALSE \n", false),
            ("online-mode=true\n", true),
            ("motd=x\n", true),
            ("online-mode=no\n", true),
        ] {
            std::fs::write(&path, contents).unwrap();
            assert_eq!(
                online_mode(server.path().to_path_buf()).await.unwrap(),
                online,
                "{contents:?}"
            );
        }
    }

    #[test]
    fn list_kinds_name_their_files() {
        assert_eq!(AccessListKind::Whitelist.file_name(), "whitelist.json");
        assert_eq!(AccessListKind::Ops.file_name(), "ops.json");
        assert_eq!(
            AccessListKind::BannedPlayers.file_name(),
            "banned-players.json"
        );
        assert_eq!(AccessListKind::BannedIps.file_name(), "banned-ips.json");
        let kind: AccessListKind =
            serde_json::from_value(serde_json::json!("banned_ips")).unwrap();
        assert_eq!(kind, AccessListKind::BannedIps);
    }
}
