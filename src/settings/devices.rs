//! Bluetooth, Network and Battery share one active pane and an asynchronous
//! system-bus helper. Requests carry the identities from the displayed snapshot.
mod scene;
#[cfg(test)]
mod tests;

use super::bridge::{Job, Worker};
use super::controls::device_view as view;
use super::{Hit, Page, Settings};
use crate::animation::ToggleMotion;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::mpsc::TryRecvError;
use std::time::{Duration, Instant};

#[derive(Deserialize, PartialEq)]
struct Peripheral {
    name: String,
    path: String,
    address: String,
    paired: bool,
    connected: bool,
    battery: Option<u8>,
}

#[derive(Deserialize, PartialEq)]
struct Profile {
    name: String,
    path: String,
    uuid: String,
}

#[derive(Deserialize, PartialEq)]
struct Service {
    name: String,
    interface: String,
    path: String,
    active: String,
    status: String,
    can_disconnect: bool,
    profiles: Vec<Profile>,
    details: Vec<(String, String)>,
}

#[derive(Deserialize, PartialEq)]
struct Battery {
    name: String,
    status: String,
    percent: Option<f64>,
    health: Option<f64>,
    cycles: Option<i64>,
    empty: Option<i64>,
    full: Option<i64>,
}

#[derive(Deserialize, PartialEq)]
#[serde(tag = "page", rename_all = "lowercase")]
enum Snapshot {
    Bluetooth {
        adapter: String,
        address: String,
        powered: bool,
        scanning: bool,
        devices: Vec<Peripheral>,
    },
    Network {
        services: Vec<Service>,
    },
    Battery {
        available: bool,
        batteries: Vec<Battery>,
        modes: Vec<String>,
        active: Option<String>,
    },
}

#[derive(Deserialize)]
struct Reply {
    snapshot: Option<Snapshot>,
    error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DeviceHit {
    Refresh,
    Power,
    Discovery,
    Peripheral(usize),
    Forget(usize),
    Details(usize),
    Ethernet(usize, usize),
    Disconnect(usize),
    Mode(usize),
    Cancel,
    Confirm,
}

use DeviceHit as D;

#[derive(Default)]
pub(super) struct Devices {
    snapshot: Option<Snapshot>,
    cards: Vec<scene::Card>,
    worker: Option<Worker<Value, Reply>>,
    job: Option<Job<Reply>>,
    action: Option<DeviceHit>,
    refresh: Option<Instant>,
    error: Option<String>,
    power: Option<ToggleMotion>,
    expanded: Option<String>,
    confirm: Option<DeviceHit>,
    pub(super) scroll: f32,
}

impl Page {
    fn device_key(self) -> Option<&'static str> {
        match self {
            Self::Bluetooth => Some("bluetooth"),
            Self::Network => Some("network"),
            Self::Battery => Some("battery"),
            _ => None,
        }
    }
}

impl Devices {
    fn powered(&self) -> Option<bool> {
        match self.snapshot {
            Some(Snapshot::Bluetooth { powered, .. }) => {
                Some(powered ^ (self.action == Some(D::Power)))
            }
            _ => None,
        }
    }

    pub(super) fn animating(&self) -> bool {
        self.power.as_ref().is_some_and(ToggleMotion::active)
    }

    fn send(&mut self, page: &str, action: Option<DeviceHit>, mut req: Value) {
        req["page"] = json!(page);
        // A foreground request can supersede an automatic read. The worker
        // serializes bus calls, and a late read has its own reply channel.
        let worker = self.worker.get_or_insert_with(|| {
            Worker::with_helper(include_str!("../../scripts/device-bridge.py"))
        });
        self.job = Some(worker.send(req));
        self.action = action;
        if action.is_some() {
            self.error = None;
        }
    }

    pub(super) fn cancel(&mut self) -> bool {
        let changed = self.confirm.take().is_some();
        if changed {
            self.rebuild();
        }
        changed
    }

    pub(super) fn activate(&mut self, page: Page, hit: DeviceHit) {
        self.apply(page, hit);
        self.rebuild();
    }

    fn apply(&mut self, page: Page, hit: DeviceHit) {
        let Some(key) = page.device_key() else { return };
        if self.action.is_some() {
            return;
        }
        let target = match (self.confirm, hit) {
            (Some(action), D::Confirm) => {
                self.confirm = None;
                action
            }
            (_, D::Cancel) => {
                self.confirm = None;
                return;
            }
            (Some(_), _) | (_, D::Confirm) => return,
            (None, D::Forget(_) | D::Disconnect(_)) => {
                // A background reply must not reorder the row being confirmed.
                self.job = None;
                self.confirm = Some(hit);
                return;
            }
            _ => hit,
        };
        let request = match (&self.snapshot, target) {
            (_, D::Refresh) => json!({"action":"read"}),
            (
                Some(Snapshot::Bluetooth {
                    adapter,
                    address,
                    powered,
                    scanning,
                    devices,
                }),
                hit,
            ) => {
                let mut req = match hit {
                    D::Power => {
                        self.scroll = 0.;
                        self.power
                            .get_or_insert_with(|| ToggleMotion::new(*powered))
                            .update(!powered, Instant::now());
                        json!({"action":"power", "enabled": !powered})
                    }
                    D::Discovery if *powered => json!({"action":"discovery","enabled":!scanning}),
                    D::Peripheral(i) | D::Forget(i) if *powered => {
                        let Some(device) = devices.get(i) else { return };
                        let action = if hit == D::Forget(i) {
                            "forget"
                        } else if device.connected {
                            "disconnect"
                        } else if device.paired {
                            "connect"
                        } else {
                            "pair"
                        };
                        json!({"action":action,"path":device.path,"device_address":device.address})
                    }
                    _ => return,
                };
                req["adapter"] = json!(adapter);
                req["address"] = json!(address);
                req
            }
            (Some(Snapshot::Network { services }), D::Details(i)) => {
                if let Some(service) = services.get(i) {
                    self.expanded = (self.expanded.as_ref() != Some(&service.path))
                        .then(|| service.path.clone());
                }
                return;
            }
            (Some(Snapshot::Network { services }), D::Ethernet(i, j)) => {
                let Some(s) = services.get(i) else { return };
                let Some(p) = s.profiles.get(j) else { return };
                json!({"action":"connect","path":s.path,"interface":s.interface,
                       "profile":p.path,"uuid":p.uuid})
            }
            (Some(Snapshot::Network { services }), D::Disconnect(i)) => {
                let Some(s) = services.get(i).filter(|s| s.can_disconnect) else {
                    return;
                };
                json!({"action":"disconnect","path":s.path,"interface":s.interface,"active":s.active})
            }
            (Some(Snapshot::Battery { modes, .. }), D::Mode(i)) => {
                let Some(mode) = modes.get(i) else { return };
                json!({"action":"mode","mode":mode})
            }
            _ => return,
        };
        self.send(key, Some(target), request);
    }

    fn poll(&mut self, key: &str) -> bool {
        let now = Instant::now();
        let mut changed = false;
        if let Some(job) = &self.job {
            let result = match job.reply.try_recv() {
                Ok(reply) => Some(reply),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    self.worker = None;
                    Some(Reply {
                        snapshot: None,
                        error: Some("Device service timed out or stopped.".into()),
                    })
                }
            };
            if let Some(reply) = result {
                self.job = None;
                let action = self.action.take();
                changed = action.is_some() || self.error != reply.error;
                self.error = reply.error;
                if reply.snapshot.is_some() || matches!(action, None | Some(D::Refresh)) {
                    changed |= self.snapshot != reply.snapshot;
                    self.snapshot = reply.snapshot;
                }
                if changed {
                    self.rebuild();
                }
                let delay = match &self.snapshot {
                    Some(Snapshot::Bluetooth { scanning: true, .. }) => 1,
                    Some(Snapshot::Network { services })
                        if services.iter().any(|s| {
                            matches!(s.status.as_str(), "Connecting" | "Disconnecting")
                        }) =>
                    {
                        1
                    }
                    _ if action.is_some_and(|a| a != D::Refresh) => 2,
                    Some(Snapshot::Battery { .. }) => 20,
                    _ => 5,
                };
                self.refresh = Some(now + Duration::from_secs(delay));
            }
        } else if self.confirm.is_none() && self.refresh.is_none_or(|t| t <= now) {
            self.send(key, None, json!({"action":"read"}));
        }
        if let Some(on) = self.powered() {
            changed |= self
                .power
                .get_or_insert_with(|| ToggleMotion::new(on))
                .update(on, now);
        } else {
            self.power = None;
        }
        changed
    }
}

impl Settings {
    pub(super) fn device_page(&self) -> bool {
        self.page.device_key().is_some()
    }

    pub fn bridge_active(&self) -> bool {
        self.wifi_active() || self.device_page()
    }

    pub fn bridge_ready(&self) -> Option<&std::io::PipeReader> {
        if self.device_page() {
            return self.devices.job.as_ref()?.ready.as_ref();
        }
        self.wifi_ready()
    }

    pub fn bridge_needs_fallback_poll(&self) -> bool {
        self.wifi_needs_fallback_poll()
            || self.devices.job.as_ref().is_some_and(|j| j.ready.is_none())
    }

    pub fn poll_bridge(&mut self) -> bool {
        let Some(key) = self.page.device_key() else {
            return self.poll_wifi();
        };
        let changed = self.devices.poll(key);
        if changed && matches!(self.hover, Some(Hit::Device(_))) {
            self.hover = None;
        }
        changed
    }
}
