//! Wi-Fi page state. Keep the network list stable while a dialog is open.
mod backend;
mod scene;
#[cfg(test)]
mod tests;

use super::{Hit, Page, Settings};
use crate::animation::ToggleMotion;
use crate::renderer::hierarchy::Rect;

use backend::{Action, Job, Network, Reply, State, Worker};
use std::sync::mpsc::TryRecvError;
use std::time::{Duration, Instant};

pub(super) fn view(c: Rect) -> Rect {
    let [x, y, w, h] = c.0;
    Rect([x, y + 110., w, (h - 110.).max(0.)])
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum WifiHit {
    Power,
    Scan,
    Other,
    Details(usize),
    Connect(usize),
    Password,
    AutoJoin,
    Disconnect,
    Forget,
    Confirm,
    Cancel,
}

enum Dialog {
    Details(usize),
    Join(usize, String),
    Forget(usize),
}

impl Dialog {
    fn index(&self) -> usize {
        match *self {
            Self::Details(i) | Self::Join(i, _) | Self::Forget(i) => i,
        }
    }
}

#[derive(Default)]
pub(super) struct Wifi {
    state: Option<State>,
    worker: Option<Worker>,
    job: Option<Job>,
    requested_power: Option<bool>,
    discovery_until: Option<Instant>,
    // Display names only. A remembered AP must never become a connection target.
    recent: Vec<String>,
    progress: Option<&'static str>,
    error: Option<String>,
    refresh: Option<Instant>,
    dialog: Option<Dialog>,
    collapsed: bool,
    power: Option<ToggleMotion>,
    pub(super) scroll: f32,
}

impl Wifi {
    pub(super) fn reset(&mut self) {
        // Dropping the sender closes this page's worker and its libnm session.
        *self = Self::default();
    }

    fn show_networks(&self) -> bool {
        self.requested_power
            .unwrap_or_else(|| self.state.as_ref().is_some_and(|s| s.enabled))
    }

    fn discovering(&self) -> bool {
        self.requested_power == Some(true) || self.discovery_until.is_some()
    }

    fn busy(&self) -> bool {
        self.job.is_some()
            && (self.requested_power.is_some() || self.progress.is_some() || self.state.is_none())
    }

    fn networks(&self) -> &[Network] {
        self.state.as_ref().map_or(&[], |s| &s.networks)
    }

    fn start(&mut self, action: Action) {
        if self.busy() {
            return;
        }
        let device = self
            .state
            .as_ref()
            .map_or_else(String::new, |s| s.device.clone());
        self.progress = action.progress();
        if let Action::Power { enabled } = action {
            self.requested_power = Some(enabled);
            if enabled {
                self.scroll = 0.0;
                self.collapsed = false;
            }
            self.power
                .get_or_insert_with(|| ToggleMotion::new(!enabled))
                .update(enabled, Instant::now());
        }
        if !matches!(action, Action::Read | Action::Probe) {
            self.error = None;
        }
        self.dialog = None;
        // A click can supersede an automatic read. Each request owns its
        // reply channel, so a late snapshot cannot overwrite the user's action.
        self.job = Some(
            self.worker
                .get_or_insert_with(Worker::new)
                .submit(device, action),
        );
    }

    fn poll(&mut self) -> bool {
        let Some(job) = &self.job else {
            if self.dialog.is_none() && self.refresh.is_none_or(|t| t <= Instant::now()) {
                let probing = self.discovery_until.is_some_and(|end| Instant::now() < end);
                self.start(if probing { Action::Probe } else { Action::Read });
                return self.state.is_none();
            }
            return false;
        };
        let reply = match job.reply.try_recv() {
            Ok(reply) => reply,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {
                self.worker = None;
                Reply {
                    enabled: None,
                    state: None,
                    error: Some("Wi-Fi helper unavailable or timed out.".into()),
                }
            }
        };
        self.job = None;
        let progress = self.progress.take();
        let requested = self.requested_power.take();
        let changed = progress.is_some() || self.error != reply.error || requested.is_some();
        self.error = reply.error;
        let now = Instant::now();
        self.refresh = Some(now + Duration::from_secs(15));
        if requested.is_some()
            && let Some(state) = self.state.as_mut()
        {
            // Keep the existing page mounted. The radio acknowledgement
            // changes only the switch. New APs arrive after NM's own scan.
            if let Some(enabled) = reply.enabled {
                state.enabled = enabled;
                if !enabled {
                    state.ip = None;
                    if self.discovery_until.is_none() {
                        self.recent = state
                            .networks
                            .iter()
                            .filter(|n| !n.known() && n.strength.is_some())
                            .map(|n| n.name.clone())
                            .collect();
                    }
                    state.networks.retain_mut(|network| {
                        network.connected = false;
                        network.strength = None;
                        network.frequency = None;
                        network.target.bssid = None;
                        network.known()
                    });
                }
            }
            self.discovery_until = None;
            if requested == Some(true) && state.enabled && self.error.is_none() {
                // Check the existing libnm cache immediately, without requesting
                // a scan or waiting a fixed second before showing its results.
                self.discovery_until = Some(now + Duration::from_secs(5));
                self.start(Action::Probe);
            } else if reply.enabled.is_none() {
                self.refresh = Some(now + Duration::from_millis(250));
            }
            return true;
        }
        if self.discovery_until.is_some() && reply.enabled == Some(true) && self.error.is_none() {
            // The adapter is up, but NetworkManager has no access points yet.
            self.refresh = Some(now + Duration::from_millis(200));
            return changed;
        }
        let was_discovering = self.discovery_until.take().is_some();
        if reply.state.as_ref().is_none_or(|next| {
            next.enabled
                || self
                    .state
                    .as_ref()
                    .is_none_or(|old| old.device != next.device)
        }) {
            self.recent.clear();
        }
        let changed = changed || was_discovering || self.state != reply.state;
        self.state = reply.state;
        changed
    }

    pub(super) fn is_modal(&self) -> bool {
        self.dialog.is_some()
    }

    pub(super) fn cancel(&mut self) -> bool {
        self.dialog.take().is_some()
    }

    fn password(&self) -> Option<&str> {
        if let Some(Dialog::Join(i, text)) = &self.dialog
            && self.networks()[*i].needs_password()
        {
            Some(text)
        } else {
            None
        }
    }

    pub(super) fn edit(&mut self, text: &str, backspace: bool, clear: bool) {
        if let Some(Dialog::Join(_, password)) = &mut self.dialog {
            if clear {
                password.clear();
            } else if backspace {
                password.pop();
            } else {
                for c in text.chars().filter(|c| !c.is_control()) {
                    if password.len() + c.len_utf8() > 64 {
                        break;
                    }
                    password.push(c);
                }
            }
        }
    }

    fn valid_password(&self) -> bool {
        let Some(password) = self.password() else {
            return true;
        };
        let sae = self
            .dialog
            .as_ref()
            .is_some_and(|d| self.networks()[d.index()].target.security == "WPA3");
        if sae {
            (1..=63).contains(&password.len())
        } else {
            (8..=63).contains(&password.len())
                || (password.len() == 64 && password.bytes().all(|b| b.is_ascii_hexdigit()))
        }
    }

    pub(super) fn activate(&mut self, hit: WifiHit) {
        if self.busy() {
            return;
        }
        if hit == WifiHit::Scan {
            self.start(if self.state.as_ref().is_some_and(|s| s.enabled) {
                Action::Scan
            } else {
                Action::Read
            });
            return;
        }
        let Some(state) = &self.state else { return };
        match hit {
            WifiHit::Power => self.start(Action::Power {
                enabled: !state.enabled,
            }),
            WifiHit::Other => self.collapsed = !self.collapsed,
            WifiHit::Details(i) if i < state.networks.len() => {
                self.dialog = Some(Dialog::Details(i))
            }
            WifiHit::Connect(i) if state.networks.get(i).is_some_and(Network::can_join) => {
                self.dialog = Some(Dialog::Join(i, String::new()));
            }
            WifiHit::Cancel => self.dialog = None,
            WifiHit::Confirm if !self.valid_password() => {}
            _ => {
                let Some(dialog) = &mut self.dialog else {
                    return;
                };
                let i = dialog.index();
                let row = &state.networks[i];
                let target = row.target.clone();
                let action = match (hit, dialog) {
                    (WifiHit::AutoJoin, Dialog::Details(_)) if row.known() => Action::AutoJoin {
                        target,
                        enabled: !row.auto_join,
                    },
                    (WifiHit::Disconnect, Dialog::Details(_)) if row.connected => {
                        Action::Disconnect { target }
                    }
                    (WifiHit::Forget, Dialog::Details(_)) if row.known() => {
                        self.dialog = Some(Dialog::Forget(i));
                        return;
                    }
                    (WifiHit::Confirm, Dialog::Forget(_)) => Action::Forget { target },
                    (WifiHit::Confirm, Dialog::Join(_, text)) => Action::Join {
                        target,
                        password: std::mem::take(text),
                    },
                    _ => return,
                };
                self.start(action);
            }
        }
    }
}

impl Settings {
    pub fn wifi_active(&self) -> bool {
        self.page == Page::Wifi && !self.wifi.is_modal()
    }

    pub fn wifi_ready(&self) -> Option<&std::io::PipeReader> {
        if !self.wifi_active() {
            return None;
        }
        self.wifi.job.as_ref()?.ready.as_ref()
    }

    pub fn wifi_needs_fallback_poll(&self) -> bool {
        self.wifi_active()
            && self
                .wifi
                .job
                .as_ref()
                .is_some_and(|job| job.ready.is_none())
    }

    pub(super) fn wifi_animating(&self) -> bool {
        self.wifi.power.as_ref().is_some_and(ToggleMotion::active)
    }

    pub fn poll_wifi(&mut self) -> bool {
        let changed = self.wifi_active() && self.wifi.poll();
        if changed && matches!(self.hover, Some(Hit::Wifi(_))) {
            self.hover = None;
        }
        let Some(state) = &self.wifi.state else {
            self.wifi.power = None;
            return changed;
        };
        let power = self
            .wifi
            .power
            .get_or_insert_with(|| ToggleMotion::new(state.enabled));
        power.update(
            self.wifi.requested_power.unwrap_or(state.enabled),
            Instant::now(),
        ) || changed
    }

    pub fn wifi_password_focused(&self) -> bool {
        self.wifi.password().is_some()
    }
}
