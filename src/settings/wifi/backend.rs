//! One libnm connection per visible Wi-Fi page. Only the worker touches the child pipes.
use serde::{Deserialize, Serialize};

#[derive(Clone, Deserialize, Serialize, PartialEq)]
pub(super) struct Target {
    pub ssid: String,
    pub bssid: Option<String>,
    pub uuid: Option<String>,
    pub security: String,
}

#[derive(Deserialize, PartialEq)]
pub(super) struct Network {
    pub name: String,
    pub target: Target,
    pub connected: bool,
    pub auto_join: bool,
    pub strength: Option<u8>,
    pub frequency: Option<u32>,
}

impl Network {
    pub fn known(&self) -> bool {
        self.target.uuid.is_some()
    }

    pub fn can_join(&self) -> bool {
        !self.connected
            && self.target.bssid.is_some()
            && (self.known()
                || matches!(
                    self.target.security.as_str(),
                    "Open" | "Enhanced Open" | "WPA" | "WPA2" | "WPA2/WPA3" | "WPA3"
                ))
    }

    pub fn needs_password(&self) -> bool {
        !self.known()
            && self.can_join()
            && !matches!(self.target.security.as_str(), "Open" | "Enhanced Open")
    }
}

#[derive(Deserialize, PartialEq)]
pub(super) struct State {
    pub device: String,
    pub enabled: bool,
    pub ip: Option<String>,
    pub networks: Vec<Network>,
}

#[derive(Deserialize, PartialEq)]
pub(super) struct Reply {
    pub enabled: Option<bool>,
    pub state: Option<State>,
    pub error: Option<String>,
}

#[derive(Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(super) enum Action {
    Read,
    Probe,
    Scan,
    Power { enabled: bool },
    Join { target: Target, password: String },
    AutoJoin { target: Target, enabled: bool },
    Disconnect { target: Target },
    Forget { target: Target },
}

impl Action {
    pub fn progress(&self) -> Option<&'static str> {
        Some(match self {
            Self::Read | Self::Probe | Self::Power { .. } => return None,
            Self::Scan => "Looking for networks…",
            Self::Join { .. } => "Connecting…",
            Self::AutoJoin { .. } => "Saving Auto-Join…",
            Self::Disconnect { .. } => "Disconnecting…",
            Self::Forget { .. } => "Forgetting network…",
        })
    }
}

#[derive(Serialize)]
pub(super) struct Request {
    device: String,
    #[serde(flatten)]
    action: Action,
}

pub(super) type Job = super::super::bridge::Job<Reply>;
pub(super) type Worker = super::super::bridge::Worker<Request, Reply>;

impl Worker {
    pub fn new() -> Self {
        Self::with_helper(include_str!("../../../scripts/wifi-bridge.py"))
    }

    pub fn submit(&self, device: String, action: Action) -> Job {
        self.send(Request { device, action })
    }
}
