use super::*;
use crate::renderer::hierarchy::LayerNode;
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
        assert!(has_text(&s.scene(size), "Connect"));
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
    s.wifi.job = Some(receiver);
    s.wifi.activate(WifiHit::Connect(2));
    assert!(!s.wifi.is_modal());
    drop(sender);
    assert!(s.poll_wifi());
    assert!(s.wifi.job.is_none());
    assert!(has_text(&s.scene(MINIMUM), "timed out"));
    assert!(has_text(&s.scene(MINIMUM), "Retry"));
}
