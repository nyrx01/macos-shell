use super::*;
use crate::renderer::hierarchy::{CompositeCommand, LayerNode, Rect};
use crate::settings::controls::{group_row, toggle_rect};
use crate::settings::{INITIAL, MINIMUM, UI_SCALE, group_rect, layout};

fn fixture(page: Page) -> Settings {
    let mut s = Settings::new("test".into(), Default::default());
    s.page = page;
    let data = match page {
        Page::Bluetooth => {
            json!({"page":"bluetooth","adapter":"/hci0","address":"AA","powered":true,
            "scanning":false,"devices":[
                {"path":"/hci0/one","address":"BB","name":"Headphones","paired":true,"connected":true,"battery":81},
                {"path":"/hci0/two","address":"CC","name":"Клавиатура","paired":false,"connected":false}
            ]})
        }
        Page::Network => json!({"page":"network","services":[
            {"name":"Ethernet","interface":"enp4s0","path":"/nic","active":"/active",
             "status":"Connected","can_disconnect":true,"profiles":[],
             "details":[["IPv4","192.0.2.1/24"],["Router","192.0.2.254"],["DNS","192.0.2.53"]]},
            {"name":"Wi-Fi","interface":"wlan0","path":"/wifi","active":"/",
             "status":"Not Connected","can_disconnect":false,"profiles":[],"details":[]}
        ]}),
        Page::Battery => json!({"page":"battery","batteries":[{"name":"BAT0","percent":78.3,
            "status":"Discharging","health":97.,"empty":9170,"cycles":-1}],
            "available":true,"modes":["power-saver","balanced"],"active":"balanced"}),
        _ => return s,
    };
    s.devices.snapshot = Some(serde_json::from_value(data).unwrap());
    s.devices.rebuild();
    s
}

fn has(node: &LayerNode, text: &str) -> bool {
    node.label.as_ref().is_some_and(|l| l.text == text)
        || node.children.iter().any(|c| has(c, text))
}

fn center(rect: Rect) -> [f64; 2] {
    let [x, y, w, h] = rect.0;
    [f64::from(x + w * 0.5), f64::from(y + h * 0.5)]
}

fn button(s: &Settings, size: [u32; 2], name: &str) -> [f64; 2] {
    let [w, h] = size.map(|n| n as f32);
    s.scene(size)
        .composition(Rect([0., 0., w, h]))
        .into_iter()
        .find_map(|cmd| match cmd {
            CompositeCommand::Text(l, _) if l.text == name && l.row_align == 2 => {
                Some(center(l.rect))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing button {name}"))
}

fn finish(s: &mut Settings) {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let mut fds = [PollFd::new(s.bridge_ready().unwrap(), PollFlags::IN)];
    let timeout = Timespec {
        tv_sec: 5,
        tv_nsec: 0,
    };
    assert_eq!(poll(&mut fds, Some(&timeout)).unwrap(), 1);
    assert!(s.poll_bridge());
}

#[test]
fn bluetooth_has_immediate_feedback_and_rolls_back_without_scanning() {
    let mut s = fixture(Page::Bluetooth);
    let Some(Snapshot::Bluetooth { powered, .. }) = &mut s.devices.snapshot else {
        panic!()
    };
    *powered = false;
    s.devices.rebuild();
    s.devices.worker = Some(Worker::with_helper(
        r#"
import sys,json
assert json.loads(sys.stdin.readline()) == dict(action="power",adapter="/hci0",address="AA",enabled=True,page="bluetooth")
print('{"error":"denied"}',flush=True)
"#,
    ));
    let c = layout(MINIMUM).unwrap().content;
    let [x, y, w, _] = group_rect(c, 32., 1).0;
    let p = center(toggle_rect(Rect([x, y, w, 52.]))).map(|v| v * UI_SCALE as f64);
    assert!(!has(&s.scene(MINIMUM), "My Devices"));
    s.activate(MINIMUM, p);
    let first = s.scene(MINIMUM);
    for text in [
        "Turning On…",
        "My Devices",
        "Headphones",
        "Nearby Devices",
        "Scan",
    ] {
        assert!(has(&first, text), "{text}");
    }
    assert!(s.toggles_animating());
    assert!(s.active_hit(MINIMUM, p).is_none());
    finish(&mut s);
    assert_eq!(s.devices.powered(), Some(false));
    assert!(has(&s.scene(MINIMUM), "denied"));
    assert!(!has(&s.scene(MINIMUM), "My Devices"));
}

#[test]
fn bluetooth_actions_match_rendered_buttons_and_require_confirmation() {
    for size in [MINIMUM, INITIAL, [1600, 900]] {
        let mut s = fixture(Page::Bluetooth);
        assert!(has(&s.scene(size), "Connected · 81%"));
        for (name, target) in [
            ("Disconnect", D::Peripheral(0)),
            ("Pair", D::Peripheral(1)),
            ("Scan", D::Discovery),
        ] {
            assert_eq!(
                s.active_hit(size, button(&s, size, name)),
                Some(Hit::Device(target))
            );
        }
        let p = button(&s, size, "Forget");
        s.activate(size, p);
        assert_eq!(s.devices.confirm, Some(D::Forget(0)));
        assert_ne!(s.active_hit(size, p), Some(Hit::Device(D::Confirm)));
        assert!(!s.poll_bridge());
        assert!(s.devices.job.is_none());
        assert!(s.menu_key(size, 1));
        assert!(s.devices.confirm.is_none());
    }
}

#[test]
fn network_details_scroll_and_disconnect_checks_current_connection() {
    let mut s = fixture(Page::Network);
    let size = MINIMUM;
    let p = button(&s, size, "Details");
    assert_eq!(s.active_hit(size, p), Some(Hit::Device(D::Details(0))));
    s.activate(size, p);
    for text in ["192.0.2.1/24", "192.0.2.254", "192.0.2.53"] {
        assert!(has(&s.scene(size), text));
    }
    assert!(s.scroll_sidebar(size, p, 40.));
    s.devices.scroll = 65.;
    let p = button(&s, size, "Disconnect");
    s.activate(size, p);
    assert!(s.devices.job.is_none());
    assert_eq!(s.devices.confirm, Some(D::Disconnect(0)));
    assert_ne!(s.active_hit(size, p), Some(Hit::Device(D::Confirm)));
    s.devices.worker = Some(Worker::with_helper(
        r#"
import sys,json
assert json.loads(sys.stdin.readline()) == dict(action="disconnect",path="/nic",active="/active",interface="enp4s0",page="network")
print('{"snapshot":{"page":"network","services":[]}}',flush=True)
"#,
    ));
    s.activate(size, button(&s, size, "Disconnect"));
    finish(&mut s);
    assert!(has(&s.scene(size), "No network services found"));
    s.poll_scroll(size);
    assert_eq!(s.devices.scroll, 0.);
}

#[test]
fn navigation_releases_the_helper_and_does_not_apply_late_replies() {
    let mut s = fixture(Page::Network);
    s.devices.activate(Page::Network, D::Details(1));
    let p = button(&s, INITIAL, "Wi-Fi");
    // Use the centered service button, distinct from the service name and sidebar.
    assert!(s.pointer(INITIAL, Some(p)));
    assert_eq!(s.hover, Some(Hit::PageLink(Page::Wifi)));
    let (tx, rx) = std::sync::mpsc::channel();
    s.devices.job = Some(Job {
        reply: rx,
        ready: None,
    });
    assert!(s.bridge_needs_fallback_poll());
    s.activate(INITIAL, p);
    assert_eq!(s.page, Page::Wifi);
    assert!(
        tx.send(Reply {
            snapshot: None,
            error: None
        })
        .is_err()
    );
    assert!(s.devices.snapshot.is_none());
    assert!(s.devices.cards.is_empty());
    assert!(s.devices.expanded.is_none());
}

#[test]
fn battery_uses_reported_modes_and_hides_unknown_metrics() {
    let mut s = fixture(Page::Battery);
    let scene = s.scene(INITIAL);
    for text in [
        "78% · Discharging",
        "97%",
        "2 h 32 min",
        "Low Power",
        "Balanced",
        "Selected",
    ] {
        assert!(has(&scene, text), "{text}");
    }
    assert!(!has(&scene, "Cycle Count"));
    assert!(!has(&scene, "High Performance"));
    s.devices.worker = Some(Worker::with_helper(
        r#"
import sys,json
assert json.loads(sys.stdin.readline()) == dict(action="mode",mode="power-saver",page="battery")
print('{"snapshot":{"page":"battery","available":true,"batteries":[],"modes":["power-saver","balanced"],"active":"power-saver"}}',flush=True)
"#,
    ));
    s.activate(INITIAL, button(&s, INITIAL, "Select"));
    assert!(has(&s.scene(INITIAL), "Changing energy mode…"));
    finish(&mut s);
    assert!(has(&s.scene(MINIMUM), "No system battery detected."));
    let p = button(&s, MINIMUM, "Select");
    assert_eq!(s.active_hit(MINIMUM, p), Some(Hit::Device(D::Mode(1))));
}

#[test]
fn accessibility_reuses_existing_preferences_at_all_sizes() {
    let s = fixture(Page::Accessibility);
    for size in [MINIMUM, INITIAL, [1600, 900]] {
        let c = layout(size).unwrap().content;
        for (index, hit) in [Hit::ReduceTransparency, Hit::NotificationFlag(3)]
            .into_iter()
            .enumerate()
        {
            let p = center(toggle_rect(group_row(c, 59., index, 0.))).map(|v| v * UI_SCALE as f64);
            assert_eq!(s.active_hit(size, p), Some(hit));
        }
    }
}
