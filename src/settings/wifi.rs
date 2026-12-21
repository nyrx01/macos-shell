//! Wi-Fi page state. Keep the network list stable while a dialog is open.
mod backend;
mod scene;
#[cfg(test)]
mod tests;

use super::{Hit, Page, Settings};
use crate::animation::ToggleMotion;
use crate::renderer::hierarchy::Rect;

use backend::{Action, Network, Reply, State};
use std::sync::mpsc::{Receiver, TryRecvError};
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
    job: Option<Receiver<Reply>>,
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
        self.scroll = 0.0;
        self.dialog = None;
        self.refresh = None;
        self.collapsed = false;
        self.power = None;
        self.error = None;
        self.state = None;
    }

    fn networks(&self) -> &[Network] {
        self.state.as_ref().map_or(&[], |s| &s.networks)
    }

    fn start(&mut self, action: Action) {
        if self.job.is_some() {
            return;
        }
        let device = self
            .state
            .as_ref()
            .map_or_else(String::new, |s| s.device.clone());
        // Periodic snapshots should not flash a busy message.
        self.progress = if matches!(action, Action::Read) && self.state.is_some() {
            None
        } else {
            Some(action.progress())
        };
        self.error = None;
        self.dialog = None;
        self.job = Some(backend::start(device, action));
    }

    fn poll(&mut self) -> bool {
        let Some(job) = &self.job else {
            if self.dialog.is_none() && self.refresh.is_none_or(|t| t <= Instant::now()) {
                self.start(Action::Read);
                return true;
            }
            return false;
        };
        let reply = match job.try_recv() {
            Ok(reply) => reply,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Reply {
                state: None,
                error: Some("Wi-Fi helper unavailable or timed out.".into()),
            },
        };
        self.job = None;
        self.progress = None;
        self.error = reply.error;
        self.state = reply.state;
        self.refresh = Some(Instant::now() + Duration::from_secs(15));
        true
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
        if self.job.is_some() {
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
        power.update(state.enabled, Instant::now()) || changed
    }

    pub fn wifi_password_focused(&self) -> bool {
        self.wifi.password().is_some()
    }
}
