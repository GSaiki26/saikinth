use crate::state::{
    InstanceInstallStage, LauncherFeatureVersion, ReleaseChannel,
};
use anyhow::Context;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub use modrinth_content_management::icons::{IconBackground, IconConfig};

#[derive(
    Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize,
)]
pub struct InstanceSyncedOptions {
    #[serde(default)]
    pub game_options: bool,
    pub command_history: bool,
    pub multiplayer_servers: bool,
    pub creative_hotbars: bool,
    pub screenshots: bool,
    #[serde(default)]
    pub resource_packs: bool,
    #[serde(default)]
    pub data_packs: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncedOption {
    GameOptions,
    CommandHistory,
    MultiplayerServers,
    CreativeHotbars,
    Screenshots,
    ResourcePacks,
    DataPacks,
}

impl SyncedOption {
    pub const fn is_available(self) -> bool {
        !matches!(self, Self::DataPacks)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::GameOptions => "game_options",
            Self::CommandHistory => "command_history",
            Self::MultiplayerServers => "multiplayer_servers",
            Self::CreativeHotbars => "creative_hotbars",
            Self::Screenshots => "screenshots",
            Self::ResourcePacks => "resource_packs",
            Self::DataPacks => "data_packs",
        }
    }

    pub const ALL: [Self; 7] = [
        Self::GameOptions,
        Self::CommandHistory,
        Self::MultiplayerServers,
        Self::CreativeHotbars,
        Self::Screenshots,
        Self::ResourcePacks,
        Self::DataPacks,
    ];
}

pub type InstanceSyncedOption = SyncedOption;

/// What an instance runs: the game client, or a dedicated Minecraft server
/// process on this machine.
#[derive(
    Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum InstanceKind {
    /// Launches the Minecraft client. Instances created before local servers
    /// existed are clients.
    #[default]
    Client,
    /// Runs a dedicated server process in the instance folder.
    LocalServer,
}

impl InstanceKind {
    /// Value stored in the `instances.kind` column.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Client => "client",
            Self::LocalServer => "local_server",
        }
    }

    /// Parses a value of the `instances.kind` column.
    pub fn from_stored_str(value: &str) -> crate::Result<Self> {
        match value {
            "client" => Ok(Self::Client),
            "local_server" => Ok(Self::LocalServer),
            other => Err(super::unknown_value("instance kind", other)),
        }
    }

    /// Rejects local servers for actions only client instances support, such
    /// as sharing or duplicating them as a server.
    pub(crate) fn ensure_client(self) -> crate::Result<()> {
        match self {
            Self::Client => Ok(()),
            Self::LocalServer => {
                Err(crate::ErrorKind::NotSupportedForLocalServer.into())
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Instance {
    pub id: String,
    pub path: String,
    #[serde(default)]
    pub kind: InstanceKind,
    pub applied_content_set_id: Option<String>,
    pub install_stage: InstanceInstallStage,
    pub launcher_feature_version: LauncherFeatureVersion,
    pub update_channel: ReleaseChannel,
    pub name: String,
    pub icon_path: Option<String>,
    pub created: DateTime<Utc>,
    pub modified: DateTime<Utc>,
    pub last_played: Option<DateTime<Utc>>,
    pub submitted_time_played: u64,
    pub recent_time_played: u64,
}

pub(crate) fn playtime_to_storage(
    value: u64,
    column: &str,
) -> crate::Result<i64> {
    i64::try_from(value).context(crate::ErrorKind::InputError(format!(
        "expected {column} to fit in SQLite INTEGER"
    )))
}

#[cfg(test)]
mod kind_tests {
    use super::InstanceKind;

    #[test]
    fn kinds_round_trip_through_storage() {
        for kind in [InstanceKind::Client, InstanceKind::LocalServer] {
            assert_eq!(
                InstanceKind::from_stored_str(kind.as_str()).unwrap(),
                kind
            );
        }
        assert!(InstanceKind::from_stored_str("server").is_err());
        assert_eq!(InstanceKind::default(), InstanceKind::Client);
        assert_eq!(
            serde_json::to_value(InstanceKind::LocalServer).unwrap(),
            "local_server"
        );
    }

    #[tokio::test]
    async fn existing_instances_become_clients() {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!().run(&pool).await.unwrap();
        let (default, not_null): (String, i64) = sqlx::query_as(
            "SELECT dflt_value, \"notnull\" FROM pragma_table_info('instances') WHERE name = 'kind'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(default, "'client'");
        assert_eq!(not_null, 1);

        let schema: String = sqlx::query_scalar(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'instances'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(
            schema.contains("CHECK (kind IN ('client', 'local_server'))"),
            "{schema}"
        );
    }
}
