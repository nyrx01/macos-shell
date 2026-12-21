//! One libnm connection per visible Wi-Fi page. Only the worker touches the child pipes.
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, PipeReader, PipeWriter, Write, pipe};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver};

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
struct Request {
    device: String,
    #[serde(flatten)]
    action: Action,
}

struct Session {
    child: Child,
    output: BufReader<ChildStdout>,
}

impl Session {
    fn open(script: &str) -> Option<Self> {
        let mut child = Command::new("python3")
            .args(["-I", "-B", "-c", script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let output = BufReader::new(child.stdout.take()?);
        Some(Self { child, output })
    }

    fn exchange(&mut self, request: Request) -> Option<Reply> {
        let input = self.child.stdin.as_mut()?;
        let mut line = serde_json::to_vec(&request).ok()?;
        drop(request);
        line.push(b'\n');
        input.write_all(&line).ok()?;
        drop(line);
        let mut response = String::new();
        self.output.read_line(&mut response).ok()?;
        serde_json::from_str(&response).ok()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(super) struct Job {
    pub reply: Receiver<Reply>,
    pub ready: Option<PipeReader>,
}

struct Work {
    request: Request,
    reply: mpsc::Sender<Reply>,
    done: Option<PipeWriter>,
}

pub(super) struct Worker(mpsc::Sender<Work>);

impl Worker {
    pub fn new() -> Self {
        Self::with_helper(include_str!("../../../scripts/wifi-bridge.py"))
    }

    pub(super) fn with_helper(script: &'static str) -> Self {
        let (send, inbox) = mpsc::channel::<Work>();
        let _ = std::thread::Builder::new()
            .name("wifi".into())
            .spawn(move || {
                let mut session = None;
                while let Ok(work) = inbox.recv() {
                    if session.is_none() {
                        session = Session::open(script);
                    }
                    if let Some(reply) = session.as_mut().and_then(|s| s.exchange(work.request)) {
                        let _ = work.reply.send(reply);
                    } else {
                        // Reopen on the next request. Never replay a mutation on failure.
                        session = None;
                    }
                    drop(work.reply);
                    // Closing the write end wakes the Wayland poll after the reply is ready.
                    drop(work.done);
                }
            });
        Self(send)
    }

    pub fn submit(&self, device: String, action: Action) -> Job {
        let (send, reply) = mpsc::channel();
        let (ready, done) = pipe().map(|(r, w)| (Some(r), Some(w))).unwrap_or_default();
        let _ = self.0.send(Work {
            request: Request { device, action },
            reply: send,
            done,
        });
        Job { reply, ready }
    }
}
