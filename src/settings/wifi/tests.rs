use super::*;
use crate::renderer::hierarchy::{LayerNode, Rect};
use crate::settings::{INITIAL, MINIMUM, UI_SCALE, layout};

fn fixture() -> Settings {
    let mut s = Settings::new("test".into(), Default::default());
    s.page = Page::Wifi;
    s.wifi.state = Some(serde_json::from_str(r#"{
        "device": "/wifi0", "enabled": true, "ip": "192.0.2.3",
        "networks": [
            {"name":"Home","connected":true,"auto_join":true,"strength":91,"frequency":5240,
             "target":{"ssid":"486f6d65","uuid":"saved","bssid":"00:00:00:00:00:01","security":"WPA3"}},
            {"name":"Office","connected":false,"auto_join":false,"strength":null,"frequency":null,
             "target":{"ssid":"4f6666696365","uuid":"offline","bssid":null,"security":"WPA2"}},
            {"name":"Кафе","connected":false,"auto_join":false,"strength":62,"frequency":2412,
             "target":{"ssid":"d09ad0b0d184d0b5","uuid":null,"bssid":"00:00:00:00:00:02","security":"WPA2"}}
        ]}"#).unwrap());
    s
}

fn has_text(node: &LayerNode, text: &str) -> bool {
    node.label.as_ref().is_some_and(|l| l.text.contains(text))
        || node.children.iter().any(|child| has_text(child, text))
}

fn has_label(node: &LayerNode, text: &str) -> bool {
    node.label.as_ref().is_some_and(|l| l.text == text)
        || node.children.iter().any(|child| has_label(child, text))
}

fn point(c: Rect, dx: f32, dy: f32) -> [f64; 2] {
    [(c.0[0] + dx) as f64, (c.0[1] + dy) as f64]
}

#[test]
fn connected_known_and_other_share_render_and_hit_geometry() {
    for size in [MINIMUM, INITIAL, [1600, 900]] {
        let mut s = fixture();
        let c = layout(size).unwrap().content;
        for text in [
            "Home",
            "Known Networks",
            "Office",
            "Other Networks",
            "Кафе",
            "Not in range",
        ] {
            assert!(has_text(&s.scene(size), text));
        }
        let p = point(c, c.0[2] / 2., 138.);
        assert_eq!(s.wifi.hit(c, p), Some(WifiHit::Details(0)));
        assert_eq!(
            s.wifi.hit(c, point(c, c.0[2] / 2., 222.)),
            Some(WifiHit::Details(1))
        );
        let p = point(c, c.0[2] / 2., 306.).map(|v| v * UI_SCALE as f64);
        s.pointer(size, Some(p));
        assert_eq!(s.hover, Some(Hit::Wifi(WifiHit::Connect(2))));
        assert!(has_label(&s.scene(size), "Connect"));
        s.activate(size, p);
        assert!(s.wifi_password_focused());
        assert!(!s.wifi_active());
        assert!(!s.poll_wifi());
        assert!(!s.scroll_sidebar(size, p, 40.));
        assert!(s.menu_key(size, 1));
        assert!(s.wifi_active());
        s.wifi.activate(WifiHit::Other);
        assert!(!has_text(&s.scene(size), "Кафе"));
        assert!(s.active_hit(size, p).is_none());
    }
}

#[test]
fn credentials_are_masked_and_never_routed_to_search() {
    let mut s = fixture();
    s.wifi.activate(WifiHit::Connect(2));
    s.edit_search("short\n", false, false);
    assert!(!s.wifi.valid_password());
    assert!(s.menu_key(INITIAL, 28));
    assert!(s.wifi.job.is_none());
    s.edit_search("", false, true);
    s.edit_search("Тест 1234!", false, false);
    s.edit_search("", true, false);
    assert!(s.wifi.valid_password());
    let scene = s.scene(INITIAL);
    assert!(has_text(&scene, "•••••••••"));
    assert!(!has_text(&scene, "Тест"));
    assert!(s.query.is_empty() && s.notification_query.is_empty());
    assert!(s.unfocus_search());
    assert!(s.wifi.password().is_none());
    s.wifi.activate(WifiHit::Connect(2));
    assert_eq!(s.wifi.password(), Some(""));
    s.select(Page::General);
    assert!(!s.wifi_active());
    assert!(!s.poll_wifi());
    assert!(s.wifi.password().is_none());
}

#[test]
fn details_and_forget_require_explicit_confirmation() {
    let mut s = fixture();
    s.wifi.activate(WifiHit::Details(0));
    for text in [
        "192.0.2.3",
        "5240 MHz",
        "Auto-Join",
        "Disconnect",
        "Forget This Network",
    ] {
        assert!(has_text(&s.scene(MINIMUM), text));
    }
    s.wifi.activate(WifiHit::Forget);
    assert!(has_text(&s.scene(MINIMUM), "Forget This Network?"));
    assert!(s.wifi.job.is_none());
    s.wifi.activate(WifiHit::Cancel);
    assert!(!s.wifi.is_modal());
    assert!(s.wifi.job.is_none());
    s.wifi.activate(WifiHit::Connect(1));
    assert!(!s.wifi.is_modal());
}

#[test]
fn scroll_is_clipped_and_radio_off_has_no_invisible_actions() {
    let mut s = fixture();
    let c = layout(MINIMUM).unwrap().content;
    let state = s.wifi.state.as_mut().unwrap();
    for _ in 0..30 {
        state.networks.push(serde_json::from_str(r#"{"name":"Guest","target":{"ssid":"00","security":"Open","uuid":null,"bssid":"a"},"auto_join":false,"connected":false,"strength":20,"frequency":2412}"#).unwrap());
    }
    assert!(s.wifi.limit(c) > 1000.);
    s.wifi.scroll = 44.;
    assert!(s.wifi.hit(c, point(c, 80., 95.)).is_none());
    s.wifi.state.as_mut().unwrap().enabled = false;
    assert_eq!(s.wifi.limit(c), 0.);
    assert!(s.wifi.hit(c, point(c, c.0[2] - 55., 30.)).is_none());
    assert!(!has_text(&s.scene(MINIMUM), "Other Networks"));
    s.wifi.state = None;
    assert_eq!(
        s.wifi.hit(c, point(c, c.0[2] - 55., 30.)),
        Some(WifiHit::Scan)
    );
}

#[test]
fn worker_failure_releases_busy_state_and_supports_retry() {
    let mut s = fixture();
    let (sender, receiver) = std::sync::mpsc::channel();
    s.wifi.job = Some(Job {
        reply: receiver,
        ready: None,
    });
    s.wifi.progress = Some("Connecting…");
    s.wifi.activate(WifiHit::Connect(2));
    assert!(!s.wifi.is_modal());
    drop(sender);
    assert!(s.poll_wifi());
    assert!(s.wifi.job.is_none());
    assert!(has_text(&s.scene(MINIMUM), "timed out"));
    assert!(has_text(&s.scene(MINIMUM), "Retry"));
}

fn wait_for_reply(s: &Settings) {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let mut fds = [PollFd::new(s.wifi_ready().unwrap(), PollFlags::IN)];
    let timeout = Timespec {
        tv_sec: 5,
        tv_nsec: 0,
    };
    assert_eq!(poll(&mut fds, Some(&timeout)).unwrap(), 1);
    assert!(fds[0].revents().contains(PollFlags::HUP));
}

#[test]
fn one_helper_for_repeated_power_clicks_without_reloading_the_page() {
    // The second command will fail if the helper restarts or receives a scan.
    let mut s = fixture();
    s.wifi.worker = Some(Worker::with_helper(
        r#"
import json, sys
for expected in [False, True, False, True]:
    assert json.loads(sys.stdin.readline()) == {"action":"power", "enabled":expected, "device":"/wifi0"}
    print(json.dumps({"enabled": expected}), flush=True)
    if expected:
        assert json.loads(sys.stdin.readline()) == {"action":"probe", "device":"/wifi0"}
        print('{"enabled":true}', flush=True)
"#,
    ));
    for enabled in [false, true, false, true] {
        s.wifi.activate(WifiHit::Power);
        assert!(s.wifi_animating());
        assert_eq!(s.wifi.requested_power, Some(enabled));
        assert!(s.wifi.progress.is_none());
        let first = s.scene(INITIAL);
        assert!(!has_text(&first, "Checking Wi-Fi"));
        if enabled {
            // Before the acknowledgement or any timer, the switch, status
            // and body must already agree on the very first frame.
            for text in [
                "Turning On…",
                "Known Networks",
                "Home",
                "Saved",
                "Other Networks",
                "Кафе",
                "Recently seen",
            ] {
                assert!(has_text(&first, text), "missing {text}");
            }
            assert!(!has_label(&first, "Off"));
            assert!(!has_text(&first, "Not in range"));
        } else {
            assert!(has_text(&first, "Turning Off…"));
            assert!(!has_text(&first, "Other Networks"));
        }
        wait_for_reply(&s);
        assert!(s.poll_wifi());
        let state = s.wifi.state.as_ref().unwrap();
        assert_eq!(state.enabled, enabled);
        assert!(state.ip.is_none());
        assert_eq!(state.networks.len(), 2);
        assert!(
            state
                .networks
                .iter()
                .all(|n| n.known() && !n.connected && !n.can_join())
        );
        assert!(s.wifi.error.is_none());
        if enabled {
            // The first cache check has already started without a poll timeout.
            wait_for_reply(&s);
            assert!(!s.wifi.poll());
            assert!(has_text(&s.scene(INITIAL), "Recently seen"));
            let c = layout(INITIAL).unwrap().content;
            assert!(s.wifi.hit(c, point(c, c.0[2] / 2., 294.)).is_none());
        }
        assert!(s.wifi_ready().is_none());
    }
    s.select(Page::General);
    assert!(s.wifi.worker.is_none());
}

#[test]
fn power_supersedes_a_snapshot_and_reverses_on_denial() {
    let mut s = fixture();
    s.wifi.worker = Some(Worker::with_helper(
        r#"
import json, sys
assert json.loads(sys.stdin.readline())["action"] == "read"
print('{"error":"stale snapshot"}', flush=True)
assert json.loads(sys.stdin.readline())["action"] == "power"
print('{"enabled":true,"error":"denied"}', flush=True)
"#,
    ));
    s.wifi.start(Action::Read);
    assert!(!s.wifi.busy());
    s.wifi.activate(WifiHit::Power);
    let at = Instant::now() + Duration::from_secs(1);
    s.wifi.power.as_mut().unwrap().update(false, at);
    assert_eq!(s.wifi.power.as_ref().unwrap().value, 0.);
    wait_for_reply(&s);
    assert!(s.poll_wifi());
    assert_eq!(s.wifi.error.as_deref(), Some("denied"));
    assert!(s.wifi.state.as_ref().unwrap().enabled);
    assert!(s.wifi.state.as_ref().unwrap().networks[0].connected);
    assert!(s.wifi_animating());
    assert!(!s.wifi.busy());
}

#[test]
fn identical_background_snapshot_does_not_invalidate_the_page() {
    let mut s = fixture();
    let (sender, reply) = std::sync::mpsc::channel();
    s.wifi.job = Some(Job { reply, ready: None });
    sender
        .send(Reply {
            enabled: None,
            state: fixture().wifi.state,
            error: None,
        })
        .unwrap();
    assert!(!s.poll_wifi());
    assert!(!s.wifi.busy());
}

#[test]
fn first_enable_has_immediate_feedback_even_without_cached_networks() {
    let mut s = fixture();
    let state = s.wifi.state.as_mut().unwrap();
    state.enabled = false;
    state.networks.clear();
    s.wifi.worker = Some(Worker::with_helper(
        r#"
import json, sys
assert json.loads(sys.stdin.readline())["action"] == "power"
print('{"enabled": true}', flush=True)
assert json.loads(sys.stdin.readline())["action"] == "probe"
print('{"state":{"device":"/wifi0","enabled":true,"ip":null,"networks":[{"name":"Guest","target":{"ssid":"00","security":"Open","uuid":null,"bssid":"a"},"auto_join":false,"connected":false,"strength":20,"frequency":2412}]}}', flush=True)
"#,
    ));
    s.wifi.activate(WifiHit::Power);
    let first = s.scene(MINIMUM);
    assert!(has_text(&first, "Turning On…"));
    assert!(has_text(&first, "Looking for networks…"));
    assert!(!has_text(&first, "No other networks found"));
    wait_for_reply(&s);
    assert!(s.poll_wifi());
    wait_for_reply(&s);
    assert!(s.poll_wifi());
    assert!(has_text(&s.scene(MINIMUM), "Guest"));
    assert!(!s.wifi.discovering());
    assert!(s.wifi.networks()[0].can_join());
}

#[test]
fn denied_enable_clears_the_preview_and_returns_to_off() {
    let mut s = fixture();
    let state = s.wifi.state.as_mut().unwrap();
    state.enabled = false;
    state.networks.clear();
    s.wifi.recent.push("Coffee shop".into());
    s.wifi.worker = Some(Worker::with_helper(
        r#"
import sys
sys.stdin.readline()
print('{"enabled":false,"error":"denied"}',flush=True)
"#,
    ));
    s.wifi.activate(WifiHit::Power);
    assert!(has_text(&s.scene(INITIAL), "Coffee shop"));
    wait_for_reply(&s);
    assert!(s.poll_wifi());
    assert!(!s.wifi.show_networks());
    assert!(!s.wifi.discovering());
    assert!(!has_text(&s.scene(INITIAL), "Coffee shop"));
    assert!(has_text(&s.scene(INITIAL), "denied"));
}
