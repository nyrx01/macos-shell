//! Only the Full Shell runs this embedded libnm bridge. No subprocess survives
//! between refreshes and credentials never enter argv, logs or shell config.
use serde::{Deserialize, Serialize};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Target {
    pub ssid: String,
    pub bssid: Option<String>,
    pub uuid: Option<String>,
    pub security: String,
}

#[derive(Deserialize)]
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

#[derive(Deserialize)]
pub(super) struct State {
    pub device: String,
    pub enabled: bool,
    pub ip: Option<String>,
    pub networks: Vec<Network>,
}

#[derive(Deserialize)]
pub(super) struct Reply {
    pub state: Option<State>,
    pub error: Option<String>,
}

#[derive(Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(super) enum Action {
    Read,
    Scan,
    Power { enabled: bool },
    Join { target: Target, password: String },
    AutoJoin { target: Target, enabled: bool },
    Disconnect { target: Target },
    Forget { target: Target },
}

impl Action {
    pub fn progress(&self) -> &'static str {
        match self {
            Self::Read => "Checking Wi-Fi…",
            Self::Scan => "Looking for networks…",
            Self::Power { enabled: true } => "Turning Wi-Fi on…",
            Self::Power { enabled: false } => "Turning Wi-Fi off…",
            Self::Join { .. } => "Connecting…",
            Self::AutoJoin { .. } => "Saving Auto-Join…",
            Self::Disconnect { .. } => "Disconnecting…",
            Self::Forget { .. } => "Forgetting network…",
        }
    }
}

#[derive(Serialize)]
struct Request {
    device: String,
    #[serde(flatten)]
    action: Action,
}

fn request(request: Request) -> Option<Reply> {
    let mut child = Command::new("python3")
        .args([
            "-I",
            "-B",
            "-c",
            include_str!("../../../scripts/wifi-bridge.py"),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let written = serde_json::to_writer(child.stdin.take()?, &request);
    drop(request);
    let output = child.wait_with_output().ok()?;
    written.ok()?;
    if !output.status.success() {
        return None;
    }
    serde_json::from_slice(&output.stdout).ok()
}

pub(super) fn start(device: String, action: Action) -> Receiver<Reply> {
    let (send, receive) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("wifi-request".into())
        .spawn(move || {
            if let Some(reply) = request(Request { device, action }) {
                let _ = send.send(reply);
            }
        });
    receive
}
