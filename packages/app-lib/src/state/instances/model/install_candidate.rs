use crate::state::{InstanceKind, ModLoader, ReleaseChannel};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct InstanceInstallTarget {
    pub game_version: String,
    pub loader: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct InstanceInstallCandidate {
    pub id: String,
    pub name: String,
    /// Whether the candidate is a client instance or a local server.
    pub kind: InstanceKind,
    pub icon_path: Option<String>,
    pub game_version: String,
    pub loader: ModLoader,
    pub update_channel: ReleaseChannel,
    pub installed: bool,
    pub compatible: bool,
}
