//! Native Settings cards. A row computes button bounds once for both input and paint.
use super::{D, Devices, Hit, Page, Settings, Snapshot};
use crate::renderer::hierarchy::{LayerNode, Rect, SceneIcon};
use crate::settings::controls::{
    ButtonStyle, add_button, add_toggle_progress, label, plate, row_label, toggle_rect,
};
use crate::settings::{
    ACCENT, ACCENT_TEXT, FG, GROUP_FILL, SECONDARY, contains, group_rect, padded_scroll_limit,
};

const ROW: f32 = 45.;
const TITLE: f32 = 28.;

fn header(c: Rect) -> Rect {
    let [x, y, w, _] = group_rect(c, 32., 1).0;
    Rect([x, y, w, 52.])
}

fn refresh(c: Rect) -> Rect {
    let [x, y, w, _] = header(c).0;
    Rect([x + w - 76., y - 36., 76., 23.])
}

fn surface(rect: Rect, radius: f32, fill: [f32; 4]) -> LayerNode {
    LayerNode {
        panel: Some(plate(rect, radius, fill)),
        ..Default::default()
    }
}

pub(super) struct Card {
    title: String,
    rows: Vec<Row>,
}

impl Card {
    fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            rows: Vec::new(),
        }
    }

    fn detail(&mut self, title: &str, value: impl Into<String>) {
        let mut row = Row::new(title, "");
        row.value = value.into();
        self.rows.push(row);
    }
}

struct Row {
    title: String,
    subtitle: String,
    value: String,
    controls: Vec<(&'static str, Hit)>,
    selected: bool,
}

impl Row {
    fn new(title: impl Into<String>, subtitle: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            subtitle: subtitle.into(),
            value: String::new(),
            controls: vec![],
            selected: false,
        }
    }

    fn button(&mut self, text: &'static str, target: D) {
        self.controls.push((text, Hit::Device(target)));
    }

    fn confirmation(&mut self, title: String, verb: &'static str) {
        self.title = title;
        self.subtitle.clear();
        // Keep confirmation outside the original button for double-clicks.
        let was_rightmost = self.controls.len() == 1;
        self.controls.clear();
        self.button("Cancel", D::Cancel);
        self.button(verb, D::Confirm);
        if was_rightmost {
            self.controls.reverse();
        }
    }

    fn buttons(&self, r: Rect) -> impl Iterator<Item = (Rect, &'static str, Hit)> + '_ {
        let [x, y, w, h] = r.0;
        let mut edge = x + w - 12.;
        self.controls.iter().rev().map(move |&(name, hit)| {
            let width = if hit == Hit::Device(D::Cancel) {
                89.
            } else {
                (name.len() as f32 * 7. + 19.).max(60.)
            };
            let rect = Rect([edge - width, y + (h - 23.) * 0.5, width, 23.]);
            edge -= width + 7.;
            (rect, name, hit)
        })
    }

    fn draw(&self, root: &mut LayerNode, r: Rect, s: &Settings) {
        let [x, y, w, h] = r.0;
        let mut right = x + w - 12.;
        for (rect, name, hit) in self.buttons(r) {
            add_button(
                root,
                rect,
                name,
                s.devices.enabled(hit),
                s.hover == Some(hit),
                ButtonStyle::Outlined,
            );
            right = rect.0[0] - 10.;
        }
        let left = x + 13.;
        if !self.value.is_empty() {
            right = x + w * 0.36;
            root.children.push(row_label(
                [right + 5., y, x + w - right - 18., h],
                &self.value,
                12.5,
                SECONDARY,
                3,
            ));
        }
        if self.selected {
            root.children.push(row_label(
                [x + w - 115., y, 102., h],
                "Selected",
                12.5,
                ACCENT_TEXT,
                3,
            ));
            right = x + w - 120.;
        }
        let width = (right - left).max(1.);
        if self.subtitle.is_empty() {
            root.children
                .push(row_label([left, y, width, h], &self.title, 13.5, FG, 1));
        } else {
            root.children
                .push(label([left, y + 3., width, 21.], &self.title, 13.5, FG));
            root.children.push(label(
                [left, y + 23., width, 18.],
                &self.subtitle,
                11.5,
                SECONDARY,
            ));
        }
    }
}

impl Devices {
    fn bluetooth_cards(&self, devices: &[super::Peripheral], scanning: bool) -> Vec<Card> {
        if self.powered() != Some(true) {
            return vec![];
        }
        let mut mine = Card::new("My Devices");
        let mut nearby = Card::new("Nearby Devices");
        for (i, d) in devices.iter().enumerate() {
            let known = d.paired || d.connected;
            let subtitle = if d.connected {
                d.battery
                    .map_or_else(|| "Connected".to_string(), |b| format!("Connected · {b}%"))
            } else if d.paired {
                "Not Connected".into()
            } else {
                d.address.clone()
            };
            let mut row = Row::new(&d.name, subtitle);
            if d.paired {
                row.button("Forget", D::Forget(i));
            }
            row.button(
                if d.connected {
                    "Disconnect"
                } else if d.paired {
                    "Connect"
                } else {
                    "Pair"
                },
                D::Peripheral(i),
            );
            if self.confirm == Some(D::Forget(i)) {
                row.confirmation(format!("Forget {}?", d.name), "Forget");
            }
            if known { &mut mine } else { &mut nearby }.rows.push(row);
        }
        if mine.rows.is_empty() {
            mine.rows.push(Row::new("No paired devices", ""));
        }
        let mut search = Row::new(
            if scanning {
                "Looking for devices…"
            } else {
                "Find Bluetooth devices"
            },
            if scanning {
                "Keep the device nearby."
            } else {
                "Put the device in pairing mode."
            },
        );
        search.button(if scanning { "Stop" } else { "Scan" }, D::Discovery);
        nearby.rows.insert(0, search);
        vec![mine, nearby]
    }

    fn network_cards(&self, services: &[super::Service]) -> Vec<Card> {
        let mut card = Card::new("Network Services");
        for (i, s) in services.iter().enumerate() {
            let open = self.expanded.as_ref() == Some(&s.path);
            let mut row = Row::new(&s.name, format!("{} · {}", s.status, s.interface));
            row.button(if open { "Hide" } else { "Details" }, D::Details(i));
            card.rows.push(row);
            if open {
                card.detail("Interface", &s.interface);
                for (title, value) in &s.details {
                    card.detail(title, value);
                }
                if s.name == "Wi-Fi" {
                    let mut row = Row::new("Wi-Fi Networks", "");
                    row.controls.push(("Wi-Fi", Hit::PageLink(Page::Wifi)));
                    card.rows.push(row);
                }
                if s.can_disconnect {
                    let mut row = Row::new("Ethernet Connection", &s.interface);
                    row.button("Disconnect", D::Disconnect(i));
                    if self.confirm == Some(D::Disconnect(i)) {
                        row.confirmation(format!("Disconnect {}?", s.interface), "Disconnect");
                    }
                    card.rows.push(row);
                }
                for (j, p) in s.profiles.iter().enumerate() {
                    let mut row = Row::new(&p.name, "Saved Ethernet Profile");
                    row.button("Connect", D::Ethernet(i, j));
                    card.rows.push(row);
                }
            }
        }
        if services.is_empty() {
            card.rows.push(Row::new("No network services found", ""));
        }
        vec![card]
    }

    pub(super) fn rebuild(&mut self) {
        self.cards = match &self.snapshot {
            None => vec![],
            Some(Snapshot::Bluetooth {
                devices, scanning, ..
            }) => self.bluetooth_cards(devices, *scanning),
            Some(Snapshot::Network { services }) => self.network_cards(services),
            Some(Snapshot::Battery {
                batteries,
                modes,
                active,
                ..
            }) => {
                let mut cards = Vec::new();
                for b in batteries {
                    let mut card = Card::new(&b.name);
                    if let Some(percent) = b.percent {
                        card.detail("Battery Level", format!("{percent:.0}% · {}", b.status));
                    } else {
                        card.detail("Status", &b.status);
                    }
                    for (title, time) in [("Time Remaining", b.empty), ("Time Until Full", b.full)]
                    {
                        if let Some(seconds) = time.filter(|s| *s > 0) {
                            let mins = (seconds / 60).max(1);
                            card.detail(title, format!("{} h {} min", mins / 60, mins % 60));
                        }
                    }
                    if let Some(health) = b.health.filter(|h| *h > 0.) {
                        card.detail("Maximum Capacity", format!("{health:.0}%"));
                    }
                    if let Some(cycles) = b.cycles.filter(|n| *n >= 0) {
                        card.detail("Cycle Count", cycles.to_string());
                    }
                    cards.push(card);
                }
                if !modes.is_empty() {
                    let mut modes_card = Card::new("Energy Mode");
                    for (i, mode) in modes.iter().enumerate() {
                        let name = match mode.as_str() {
                            "balanced" => "Balanced",
                            "power-saver" => "Low Power",
                            "performance" => "High Performance",
                            _ => continue,
                        };
                        let mut row = Row::new(name, "");
                        row.selected = Some(mode) == active.as_ref();
                        if !row.selected {
                            row.button("Select", D::Mode(i));
                        }
                        modes_card.rows.push(row);
                    }
                    cards.push(modes_card);
                }
                cards
            }
        };
    }

    fn status(&self) -> String {
        if let Some(action) = self.action {
            return match action {
                D::Power if self.powered() == Some(true) => "Turning On…",
                D::Power => "Turning Off…",
                D::Refresh => "Refreshing…",
                D::Discovery => "Updating discovery…",
                D::Mode(_) => "Changing energy mode…",
                D::Ethernet(_, _) => "Connecting…",
                D::Forget(_) => "Forgetting device…",
                D::Disconnect(_) => "Disconnecting…",
                D::Peripheral(i) => match &self.snapshot {
                    Some(Snapshot::Bluetooth { devices, .. }) if devices[i].connected => {
                        "Disconnecting…"
                    }
                    Some(Snapshot::Bluetooth { devices, .. }) if devices[i].paired => "Connecting…",
                    _ => "Pairing… Check your Bluetooth agent.",
                },
                _ => unreachable!(),
            }
            .into();
        }
        if let Some(error) = &self.error {
            return error.clone();
        }
        match &self.snapshot {
            None => "Checking device status…".into(),
            Some(Snapshot::Bluetooth {
                powered, scanning, ..
            }) => if *scanning {
                "Looking for devices…"
            } else if *powered {
                "On"
            } else {
                "Off"
            }
            .into(),
            Some(Snapshot::Network { services }) => {
                let count = services.iter().filter(|s| s.status == "Connected").count();
                match count {
                    0 => "Not Connected".into(),
                    1 => "1 active service".into(),
                    _ => format!("{count} active services"),
                }
            }
            Some(Snapshot::Battery {
                available: false, ..
            }) => "Battery information unavailable. Check UPower.".into(),
            Some(Snapshot::Battery { batteries, .. }) => match batteries.as_slice() {
                [] => "No system battery detected.".into(),
                [battery] => battery.percent.map_or_else(
                    || battery.status.clone(),
                    |p| format!("{p:.0}% · {}", battery.status),
                ),
                many => format!("{} power sources", many.len()),
            },
        }
    }

    fn enabled(&self, hit: Hit) -> bool {
        self.action.is_none()
            && (self.confirm.is_none() || matches!(hit, Hit::Device(D::Cancel | D::Confirm)))
    }

    pub(in crate::settings) fn limit(&self, c: Rect) -> f32 {
        let height = self
            .cards
            .iter()
            .map(|card| TITLE + ROW * card.rows.len() as f32 + 12.)
            .sum::<f32>();
        let viewport = super::view(c).0[3];
        if height <= viewport {
            0.
        } else {
            padded_scroll_limit(height, viewport)
        }
    }

    fn layout(&self, c: Rect) -> impl Iterator<Item = (&Card, Rect)> {
        let [x, _, w, _] = header(c).0;
        let mut y = super::view(c).0[1] - self.scroll;
        self.cards.iter().map(move |card| {
            let h = card.rows.len() as f32 * ROW;
            let rect = Rect([x, y + TITLE, w, h]);
            y += TITLE + h + 12.;
            (card, rect)
        })
    }

    pub(in crate::settings) fn hit(&self, c: Rect, p: [f64; 2]) -> Option<Hit> {
        if contains(refresh(c), p) {
            let hit = Hit::Device(D::Refresh);
            return self.enabled(hit).then_some(hit);
        }
        if self.powered().is_some() && contains(toggle_rect(header(c)), p) {
            let hit = Hit::Device(D::Power);
            return self.enabled(hit).then_some(hit);
        }
        if !contains(super::view(c), p) {
            return None;
        }
        for (card, rect) in self.layout(c) {
            if contains(rect, p) {
                let [x, y, w, _] = rect.0;
                let i = ((p[1] as f32 - y) / ROW) as usize;
                let bounds = Rect([x, y + i as f32 * ROW, w, ROW]);
                return card
                    .rows
                    .get(i)?
                    .buttons(bounds)
                    .find_map(|(r, _, h)| (contains(r, p) && self.enabled(h)).then_some(h));
            }
        }
        None
    }
}

impl Settings {
    pub(in crate::settings) fn device_scene(&self, root: &mut LayerNode, c: Rect) {
        let d = &self.devices;
        let r = header(c);
        let [x, y, w, _] = r.0;
        let toggle = d.powered();
        let width = w - if toggle.is_some() { 116. } else { 65. };
        root.children.extend([
            surface(r, 10., GROUP_FILL),
            LayerNode {
                icon: Some(SceneIcon {
                    name: self.page.icon().into(),
                    rect: Rect([x + 10., y + 9., 34., 34.]),
                    opacity: 1.,
                }),
                ..Default::default()
            },
            label([x + 53., y + 5., width, 22.], self.page.title(), 14., FG),
            label([x + 53., y + 25., width, 19.], &d.status(), 11.5, SECONDARY),
        ]);
        if let Some(powered) = toggle {
            add_toggle_progress(
                root,
                toggle_rect(r),
                d.power.map_or(if powered { 1. } else { 0. }, |v| v.value),
                self.hover == Some(Hit::Device(D::Power)),
            );
        }
        if d.error.is_none()
            && let Some(Snapshot::Battery {
                batteries,
                available: true,
                ..
            }) = &d.snapshot
            && let [battery] = batteries.as_slice()
            && let Some(level) = battery.percent
        {
            let bar = Rect([x + w - 115., y + 23., 101., 6.]);
            root.children.push(surface(bar, 3., [0.5, 0.5, 0.5, 0.21]));
            let filled = (level.clamp(0., 100.) as f32 * 1.01).min(101.);
            if filled > 0. {
                root.children
                    .push(surface(Rect([bar.0[0], bar.0[1], filled, 6.]), 3., ACCENT));
            }
        }
        let hit = Hit::Device(D::Refresh);
        add_button(
            root,
            refresh(c),
            if d.error.is_some() {
                "Retry"
            } else {
                "Refresh"
            },
            d.enabled(hit),
            self.hover == Some(hit),
            ButtonStyle::Outlined,
        );
        let view = super::view(c);
        let mut body = LayerNode {
            clip: Some(view),
            ..Default::default()
        };
        let top = view.0[1];
        let bottom = top + view.0[3];
        for (card, rect) in d.layout(c) {
            let [x, y, w, h] = rect.0;
            if y + h < top || y - TITLE > bottom {
                continue;
            }
            body.children.push(row_label(
                [x + 4., y - TITLE, w - 8., TITLE],
                &card.title,
                13.,
                FG,
                1,
            ));
            body.children.push(surface(rect, 10., GROUP_FILL));
            for (i, row) in card.rows.iter().enumerate() {
                let ry = y + i as f32 * ROW;
                if ry + ROW < top || ry > bottom {
                    continue;
                }
                if i > 0 {
                    body.children.push(surface(
                        Rect([x + 12., ry, w - 24., 1.]),
                        0.,
                        [0., 0., 0., 0.07],
                    ));
                }
                row.draw(&mut body, Rect([x, ry, w, ROW]), self);
            }
        }
        root.children.push(body);
    }
}
