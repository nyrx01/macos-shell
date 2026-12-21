//! Use the same clipped row and dialog geometry for rendering and input.
use super::{Dialog, Network, Wifi, WifiHit, view};
use crate::renderer::hierarchy::{LayerNode, Rect, SceneIcon};
use crate::settings::controls::{
    ButtonStyle, add_button, add_toggle, add_toggle_progress, label, plate, right_label, row_label,
    toggle_rect,
};
use crate::settings::{
    ACCENT, ACCENT_TEXT, FG, GROUP_FILL, Hit, Page, SECONDARY, Settings, contains, group_rect,
    padded_scroll_limit,
};

const ROW: f32 = 44.0;

fn header(c: Rect) -> Rect {
    let [x, y, w, _] = group_rect(c, 32., 1).0;
    Rect([x, y, w, 52.])
}

fn scan(c: Rect) -> Rect {
    let [x, y, w, _] = header(c).0;
    Rect([x + w - 79., y - 36., 79., 23.])
}

fn plate_node(rect: Rect, radius: f32, color: [f32; 4]) -> LayerNode {
    LayerNode {
        panel: Some(plate(rect, radius, color)),
        ..Default::default()
    }
}

fn icon(name: &str, rect: [f32; 4]) -> LayerNode {
    LayerNode {
        icon: Some(SceneIcon {
            name: name.into(),
            rect: Rect(rect),
            opacity: 1.,
        }),
        ..Default::default()
    }
}

struct Section {
    title: &'static str,
    start: usize,
    count: usize,
    bounds: Rect,
}

impl Section {
    fn title_rect(&self) -> Rect {
        let [x, y, w, _] = self.bounds.0;
        Rect([x + 4., y - 28., w - 8., 28.])
    }

    fn row(&self, i: usize) -> Rect {
        let [x, y, w, _] = self.bounds.0;
        Rect([x, y + (i - self.start) as f32 * ROW, w, ROW])
    }
}

fn detail_button(row: Rect, item: &Network) -> Rect {
    let [x, y, w, _] = row.0;
    let width = if item.connected { 69. } else { 28. };
    Rect([x + w - width - 12., y + 11., width, 22.])
}

impl Wifi {
    fn sections(&self, c: Rect, offset: f32) -> Vec<Section> {
        let mut sections = Vec::new();
        if !self.show_networks() {
            return sections;
        }
        let [x, _, w, _] = header(c).0;
        let mut y = view(c).0[1] + 6. - offset;
        let rows = self.networks();
        let connected = rows.partition_point(|r| r.connected);
        let known = connected + rows[connected..].partition_point(Network::known);
        for (title, start, end) in [
            ("", 0, connected),
            ("Known Networks", connected, known),
            ("Other Networks", known, rows.len()),
        ] {
            let other = title == "Other Networks";
            if start == end && !other {
                continue;
            }
            if !title.is_empty() {
                y += 28.;
            }
            let count = if other && self.collapsed {
                0
            } else {
                end - start
            };
            let h = if other && self.collapsed {
                0.
            } else if other && count == 0 && self.discovering() {
                ROW * self.recent.len().max(1) as f32
            } else {
                ROW * count.max(1) as f32
            };
            sections.push(Section {
                title,
                start,
                count,
                bounds: Rect([x, y, w, h]),
            });
            y += h + 12.;
        }
        sections
    }

    pub(in crate::settings) fn limit(&self, c: Rect) -> f32 {
        let [_, y, _, h] = view(c).0;
        let bottom = self
            .sections(c, 0.)
            .last()
            .map_or(y, |s| s.bounds.0[1] + s.bounds.0[3]);
        if bottom <= y + h {
            0.
        } else {
            padded_scroll_limit(bottom - y, h)
        }
    }

    pub(in crate::settings) fn hit(&self, c: Rect, p: [f64; 2]) -> Option<WifiHit> {
        if self.busy() {
            return None;
        }
        if let Some(dialog) = &self.dialog {
            return self
                .dialog_controls(c, dialog)
                .into_iter()
                .find_map(|(hit, r, _)| {
                    (contains(r, p) && (hit != WifiHit::Confirm || self.valid_password()))
                        .then_some(hit)
                });
        }
        if self.state.as_ref().is_none_or(|s| s.enabled) && contains(scan(c), p) {
            return Some(WifiHit::Scan);
        }
        if self.state.is_some() && contains(toggle_rect(header(c)), p) {
            return Some(WifiHit::Power);
        }
        if !contains(view(c), p) {
            return None;
        }
        for section in self.sections(c, self.scroll) {
            if section.title == "Other Networks" && contains(section.title_rect(), p) {
                return Some(WifiHit::Other);
            }
            if !contains(section.bounds, p) {
                continue;
            }
            for i in section.start..section.start + section.count {
                let row = section.row(i);
                let item = &self.networks()[i];
                if contains(row, p) {
                    if item.can_join() && !contains(detail_button(row, item), p) {
                        return Some(WifiHit::Connect(i));
                    }
                    return Some(WifiHit::Details(i));
                }
            }
        }
        None
    }

    fn dialog_controls(&self, c: Rect, dialog: &Dialog) -> Vec<(WifiHit, Rect, &'static str)> {
        let [x, y, w, _] = header(c).0;
        let button = |right: f32, width: f32| Rect([x + w - right - width, y + 154., width, 26.]);
        let mut controls = Vec::new();
        match dialog {
            Dialog::Details(i) => {
                let item = &self.networks()[*i];
                if item.known() {
                    controls.push((
                        WifiHit::AutoJoin,
                        toggle_rect(Rect([x, y + 98., w, 36.])),
                        "Auto-Join",
                    ));
                    controls.push((
                        WifiHit::Forget,
                        Rect([x + 14., y + 154., 132., 26.]),
                        "Forget This Network…",
                    ));
                }
                if item.connected {
                    controls.push((WifiHit::Disconnect, button(95., 94.), "Disconnect"));
                }
                controls.push((WifiHit::Cancel, button(14., 72.), "Done"));
            }
            Dialog::Forget(_) | Dialog::Join(_, _) => {
                if self.password().is_some() {
                    controls.push((
                        WifiHit::Password,
                        Rect([x + 16., y + 75., w - 32., 32.]),
                        "Password",
                    ));
                }
                let verb = if matches!(dialog, Dialog::Forget(_)) {
                    "Forget"
                } else {
                    "Join"
                };
                controls.push((WifiHit::Cancel, button(96., 74.), "Cancel"));
                controls.push((WifiHit::Confirm, button(14., 74.), verb));
            }
        }
        controls
    }
}

impl Settings {
    fn wifi_hover(&self, h: WifiHit) -> bool {
        self.hover == Some(Hit::Wifi(h))
    }

    pub(in crate::settings) fn wifi_scene(&self, root: &mut LayerNode, c: Rect) {
        let wifi = &self.wifi;
        let card = header(c);
        let [x, y, w, _] = card.0;
        if let Some(dialog) = &wifi.dialog {
            self.wifi_dialog(root, c, dialog);
            return;
        }
        let enabled = wifi.show_networks();
        let status = match wifi.requested_power {
            Some(true) => "Turning On…",
            Some(false) => "Turning Off…",
            None => wifi
                .progress
                .or(wifi.error.as_deref())
                .unwrap_or(match &wifi.state {
                    None => "Checking Wi-Fi…",
                    Some(s) if s.enabled => "On",
                    Some(_) => "Off",
                }),
        };
        root.children.extend([
            plate_node(card, 10., GROUP_FILL),
            icon(Page::Wifi.icon(), [x + 10., y + 9., 34., 34.]),
            label([x + 53., y + 5., w - 116., 22.], "Wi-Fi", 14., FG),
            label([x + 53., y + 25., w - 116., 19.], status, 11.5, SECONDARY),
        ]);
        if wifi.state.is_some() {
            add_toggle_progress(
                root,
                toggle_rect(card),
                wifi.power
                    .as_ref()
                    .map_or(if enabled { 1. } else { 0. }, |v| v.value),
                self.wifi_hover(WifiHit::Power),
            );
        }
        if enabled || wifi.state.is_none() {
            add_button(
                root,
                scan(c),
                if enabled { "Scan Again" } else { "Retry" },
                !wifi.busy(),
                self.wifi_hover(WifiHit::Scan),
                ButtonStyle::Outlined,
            );
        }
        let viewport = view(c);
        let mut list = LayerNode {
            clip: Some(viewport),
            ..Default::default()
        };
        for section in wifi.sections(c, wifi.scroll) {
            let [x, y, w, h] = section.bounds.0;
            if !section.title.is_empty() {
                let title = section.title_rect().0;
                list.children.push(label(title, section.title, 13., FG));
                if section.title == "Other Networks" {
                    list.children.push(right_label(
                        title,
                        if wifi.collapsed { "Show" } else { "Hide" },
                        12.,
                        ACCENT_TEXT,
                    ));
                }
            }
            if h <= 0. {
                continue;
            }
            list.children
                .push(plate_node(section.bounds, 10., GROUP_FILL));
            if section.count == 0 {
                if wifi.discovering() && !wifi.recent.is_empty() {
                    // These passive rows have no hit target or cached signal strength.
                    for (i, name) in wifi.recent.iter().enumerate() {
                        let top = y + i as f32 * ROW;
                        if top + ROW < viewport.0[1] || top > viewport.0[1] + viewport.0[3] {
                            continue;
                        }
                        list.children.push(row_label(
                            [x + 13., top, w - 134., ROW],
                            name,
                            13.5,
                            SECONDARY,
                            1,
                        ));
                        list.children.push(row_label(
                            [x + w - 117., top, 104., ROW],
                            "Recently seen",
                            11.5,
                            SECONDARY,
                            3,
                        ));
                    }
                } else {
                    let message = if wifi.discovering() {
                        "Looking for networks…"
                    } else {
                        "No other networks found"
                    };
                    list.children
                        .push(row_label([x, y, w, h], message, 13., SECONDARY, 2));
                }
            }
            for i in section.start..section.start + section.count {
                let row = section.row(i);
                if row.0[1] + ROW < viewport.0[1] || row.0[1] > viewport.0[1] + viewport.0[3] {
                    continue;
                }
                if i != section.start {
                    list.children.push(plate_node(
                        Rect([x + 12., row.0[1], w - 24., 1.]),
                        0.,
                        [0., 0., 0., 0.07],
                    ));
                }
                self.wifi_row(&mut list, row, i);
            }
        }
        root.children.push(list);
    }

    fn wifi_row(&self, root: &mut LayerNode, row: Rect, i: usize) {
        let [x, y, _, _] = row.0;
        let item = &self.wifi.networks()[i];
        let hovered = self.wifi_hover(WifiHit::Connect(i));
        let button = detail_button(row, item);
        let mut right = button.0[0] - 10.;
        if hovered {
            right -= 76.;
            add_button(
                root,
                Rect([right + 8., y + 11., 68., 22.]),
                "Connect",
                true,
                true,
                ButtonStyle::Outlined,
            );
        }
        if let Some(strength) = item.strength {
            let signal = match strength {
                0..=32 => "filetype:settings-signal-1",
                33..=65 => "filetype:settings-signal-2",
                _ => "filetype:settings-signal-3",
            };
            root.children
                .push(icon(signal, [right - 19., y + 14., 19., 16.]));
            right -= 28.;
        }
        if !matches!(item.target.security.as_str(), "Open" | "Enhanced Open") {
            root.children.push(icon(
                "filetype:settings-lock",
                [right - 10., y + 15., 10., 14.],
            ));
            right -= 18.;
        }
        let left = if item.connected {
            root.children.push(icon(
                "filetype:settings-checkmark",
                [x + 10., y + 13., 18., 18.],
            ));
            x + 34.
        } else {
            x + 13.
        };
        let subtitle = if item.connected {
            "Connected"
        } else if item.strength.is_none() && self.wifi.discovering() {
            "Saved"
        } else if item.strength.is_none() {
            "Not in range"
        } else if !item.can_join() {
            "Set up in NetworkManager"
        } else {
            ""
        };
        let width = (right - left - 5.).max(1.);
        if subtitle.is_empty() {
            root.children
                .push(row_label([left, y, width, ROW], &item.name, 13.5, FG, 1));
        } else {
            root.children
                .push(label([left, y + 3., width, 21.], &item.name, 13.5, FG));
            root.children.push(label(
                [left, y + 23., width, 17.],
                subtitle,
                11.,
                if item.connected {
                    ACCENT_TEXT
                } else {
                    SECONDARY
                },
            ));
        }
        add_button(
            root,
            button,
            if item.connected {
                "Details…"
            } else {
                "•••"
            },
            !self.wifi.busy(),
            self.wifi_hover(WifiHit::Details(i)),
            ButtonStyle::Outlined,
        );
    }

    fn wifi_dialog(&self, root: &mut LayerNode, c: Rect, dialog: &Dialog) {
        let wifi = &self.wifi;
        let item = &wifi.networks()[dialog.index()];
        let [x, y, w, _] = header(c).0;
        let title = match dialog {
            Dialog::Join(_, _) => "Join Wi-Fi Network",
            Dialog::Forget(_) => "Forget This Network?",
            Dialog::Details(_) => "Network Details",
        };
        root.children.extend([
            plate_node(Rect([x, y, w, 195.]), 11., GROUP_FILL),
            icon(Page::Wifi.icon(), [x + 12., y + 13., 36., 36.]),
            label([x + 58., y + 10., w - 74., 21.], title, 15., FG),
            label([x + 58., y + 31., w - 74., 19.], &item.name, 13., SECONDARY),
        ]);
        let info = match dialog {
            Dialog::Details(_) => {
                let mut details = item.target.security.clone();
                if let Some(f) = item.frequency {
                    details.push_str(&format!("   ·   {f} MHz"));
                }
                if let Some(bssid) = &item.target.bssid {
                    details.push_str(&format!("   ·   {bssid}"));
                }
                root.children.push(label(
                    [x + 16., y + 59., w - 32., 20.],
                    &details,
                    12.,
                    SECONDARY,
                ));
                if item.connected
                    && let Some(ip) = wifi.state.as_ref().and_then(|s| s.ip.as_ref())
                {
                    root.children.push(label(
                        [x + 16., y + 79., w - 32., 19.],
                        &format!("IP address   {ip}"),
                        12.,
                        SECONDARY,
                    ));
                }
                ""
            }
            Dialog::Forget(_) => "The saved profile and its password will be removed.",
            Dialog::Join(_, _) if item.needs_password() => "",
            Dialog::Join(_, _) if item.target.security == "Open" => {
                "This network is open. Traffic may be unencrypted."
            }
            Dialog::Join(_, _) if item.known() => "Join with the saved network settings?",
            Dialog::Join(_, _) => "Join this network without a password?",
        };
        if !info.is_empty() {
            root.children.push(label(
                [x + 16., y + 69., w - 32., 30.],
                info,
                13.,
                SECONDARY,
            ));
        }
        for (hit, rect, name) in wifi.dialog_controls(c, dialog) {
            let hover = self.wifi_hover(hit);
            match hit {
                WifiHit::AutoJoin => {
                    root.children.push(row_label(
                        [x + 16., y + 98., w - 80., 36.],
                        name,
                        13.,
                        FG,
                        1,
                    ));
                    add_toggle(root, rect, item.auto_join, hover);
                }
                WifiHit::Password => {
                    let mut field = plate(rect, 7., [1.; 4]);
                    field.outline = ACCENT;
                    field.outline_width = 1.5;
                    root.children.push(LayerNode {
                        panel: Some(field),
                        ..Default::default()
                    });
                    let mask = "•".repeat(wifi.password().unwrap_or_default().chars().count());
                    let [fx, fy, fw, fh] = rect.0;
                    let mut value = label([fx + 10., fy, fw - 20., fh], &mask, 14., FG);
                    value.label.as_mut().unwrap().input_caret = Some(true);
                    root.children.push(value);
                    if mask.is_empty() {
                        root.children.push(row_label(
                            [fx + 14., fy, fw - 24., fh],
                            name,
                            13.,
                            SECONDARY,
                            1,
                        ));
                    }
                    let hint = if item.target.security == "WPA3" {
                        "Enter the WPA3 password."
                    } else {
                        "Enter the password for this Wi-Fi network."
                    };
                    root.children.push(label(
                        [x + 17., y + 110., w - 34., 20.],
                        hint,
                        11.,
                        SECONDARY,
                    ));
                }
                WifiHit::Confirm if wifi.valid_password() => {
                    let color = if matches!(dialog, Dialog::Forget(_)) {
                        [0.85, 0.18, 0.18, 1.]
                    } else if hover {
                        [0.10, 0.32, 0.78, 1.]
                    } else {
                        ACCENT
                    };
                    root.children.push(plate_node(rect, 6., color));
                    root.children
                        .push(row_label(rect.0, name, 12., [255; 4], 2));
                }
                _ => add_button(
                    root,
                    rect,
                    name,
                    hit != WifiHit::Confirm,
                    hover,
                    ButtonStyle::Outlined,
                ),
            }
        }
    }
}
