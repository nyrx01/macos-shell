"""Wi-Fi fixtures never contact the system bus or operate a real adapter."""
import importlib.util
import io
import json
import os
from pathlib import Path
import unittest
from unittest.mock import Mock, patch

spec = importlib.util.spec_from_file_location("wifi_bridge", Path(__file__).with_name("wifi-bridge.py"))
bridge = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bridge)

try:
    import gi
    gi.require_version("NM", "1.0")
    from gi.repository import GLib, NM
except (ValueError, ImportError):
    NM = None


def access_point(raw, bssid="00:00:00:00:00:01", strength=75, flags=0x100):
    ap = Mock()
    ap.get_ssid.return_value.get_data.return_value = raw
    ap.get_bssid.return_value = bssid
    ap.get_strength.return_value = strength
    ap.get_flags.return_value = 1 if flags else 0
    ap.get_rsn_flags.return_value = flags
    ap.get_wpa_flags.return_value = 0
    ap.get_frequency.return_value = 5240
    ap.connection_valid.return_value = bool(flags & 0x100)
    return ap


def profile(raw):
    saved = Mock()
    wifi = saved.get_setting_wireless.return_value
    wifi.get_ssid.return_value.get_data.return_value = raw
    wifi.get_mode.return_value = "infrastructure"
    saved.get_setting_connection.return_value.get_autoconnect.return_value = True
    saved.get_setting_wireless_security.return_value.get_key_mgmt.return_value = "wpa-psk"
    saved.get_uuid.return_value = "example-uuid"
    return saved


class WifiTests(unittest.TestCase):
    def setUp(self):
        self.ap = access_point(b"Cafe")
        self.device = Mock()
        self.device.get_path.return_value = "/wifi0"
        self.device.get_active_connection.return_value = None
        self.device.get_active_access_point.return_value = None
        self.device.get_access_points.return_value = [self.ap]
        self.device.get_ip4_config.return_value = None
        self.client = Mock()
        self.client.get_connections.return_value = []
        self.client.wireless_get_enabled.return_value = True

    def request(self, action):
        row = bridge.snapshot(self.client, self.device)["networks"][0]
        return dict(action=action, device="/wifi0", target=row["target"])

    def test_strongest_matching_ap_and_no_open_downgrade(self):
        stronger = access_point(b"Cafe", "00:00:00:00:00:02", 91)
        impostor = access_point(b"Cafe", "00:00:00:00:00:03", 99, 0)
        self.device.get_access_points.return_value.extend([stronger, impostor])
        saved = profile(b"Cafe")
        rows = bridge.networks(self.device, [saved])
        self.assertEqual(len(rows), 2)
        self.assertEqual(rows[0]["target"]["bssid"], stronger.get_bssid())
        self.assertIsNone(rows[1]["target"]["uuid"])
        self.assertEqual(rows[1]["target"]["security"], "Open")
        self.device.get_active_access_point.return_value = self.ap
        self.device.get_active_connection.return_value = Mock()
        self.device.get_active_connection.return_value.get_state.return_value = 2
        self.device.get_active_connection.return_value.get_connection.return_value = saved
        rows = bridge.networks(self.device, [saved])
        self.assertTrue(rows[0]["connected"])
        self.assertEqual(rows[0]["target"]["bssid"], self.ap.get_bssid())

    def test_offline_profile_and_raw_ssids(self):
        raw = "кофе:☕".encode()
        self.device.get_access_points.return_value = [
            access_point(b""), access_point(raw), access_point(b"\xff\n"), access_point(b"\xfe\n")]
        saved = profile(b"Home")
        rows = bridge.networks(self.device, [saved])
        self.assertEqual(len(rows), 4)
        self.assertEqual(rows[0]["name"], "Home")
        self.assertIsNone(rows[0]["strength"])
        self.assertIn(raw.decode(), [r["name"] for r in rows])
        self.assertEqual(len({r["target"]["ssid"] for r in rows}), 4)
        self.assertTrue(all("\n" not in row["name"] for row in rows))
        self.assertNotIn("password", json.dumps(rows))

    def test_connecting_is_not_connected(self):
        self.device.get_active_access_point.return_value = self.ap
        self.device.get_active_connection.return_value = Mock()
        self.device.get_active_connection.return_value.get_state.return_value = 1
        self.assertFalse(bridge.networks(self.device, [])[0]["connected"])

    @unittest.skipIf(NM is None, "libnm introspection not installed")
    @patch.object(bridge, "run_async")
    def test_read_only_refresh_and_explicit_radio_and_scan(self, run):
        bridge.NM, bridge.GLib = NM, GLib
        bridge.perform(self.client, self.device, {"action": "read"})
        run.assert_not_called()
        self.device.get_last_scan.side_effect = [10, 11]
        bridge.perform(self.client, self.device, dict(action="scan", device="/wifi0"))
        run.assert_called_once_with(self.device.request_scan_async, self.device.request_scan_finish)
        self.client.wireless_get_enabled.return_value = False
        bridge.perform(self.client, self.device, dict(action="power", device="/wifi0", enabled=False))
        self.assertEqual(run.call_args.args[4], "WirelessEnabled")
        self.assertFalse(run.call_args.args[5].unpack())

    @unittest.skipIf(NM is None, "libnm introspection not installed")
    def test_power_reuses_client_without_rescanning_or_reloading_profiles(self):
        nm = Mock()
        nm.Client.new.return_value = self.client
        nm.DeviceWifi = type(self.device)
        self.client.get_devices.return_value = [self.device]
        bridge.GLib = GLib
        commands = [dict(action="power", device="/wifi0", enabled=value)
                    for value in (False, True, False, True)]

        def set_radio(*args):
            self.client.wireless_get_enabled.return_value = args[5].unpack()

        reader, writer = os.pipe()
        with os.fdopen(writer, "wb") as stream:
            for command in commands:
                stream.write(json.dumps(command).encode() + b"\n")

        output = io.StringIO()
        with os.fdopen(reader, "rb", buffering=0) as stream, \
                patch.object(bridge, "NM", nm, create=True), \
                patch.object(bridge, "run_async", side_effect=set_radio), \
                patch.object(bridge.signal, "alarm"):
            bridge.serve(stream, output)
        self.assertEqual([json.loads(line) for line in output.getvalue().splitlines()],
                         [{"enabled": c["enabled"]} for c in commands])
        nm.Client.new.assert_called_once_with(None)
        self.client.get_connections.assert_not_called()
        self.device.get_access_points.assert_not_called()
        self.device.request_scan_async.assert_not_called()

    def test_disabled_radio_never_lists_stale_aps(self):
        self.client.wireless_get_enabled.return_value = False
        self.assertEqual(bridge.snapshot(self.client, self.device)["networks"], [])
        self.device.get_access_points.assert_not_called()

    def test_radio_off_keeps_only_saved_profiles_for_first_frame(self):
        saved = profile(b"Home")
        self.client.get_connections.return_value = [saved]
        self.client.wireless_get_enabled.return_value = False
        state = bridge.snapshot(self.client, self.device)
        self.assertFalse(state["enabled"])
        self.assertEqual([row["name"] for row in state["networks"]], ["Home"])
        row = state["networks"][0]
        self.assertIsNone(row["target"]["bssid"])
        self.assertIsNone(row["strength"])
        self.assertFalse(row["connected"])
        self.device.get_access_points.assert_not_called()
        self.device.get_active_connection.assert_not_called()

    def test_probe_uses_existing_cache_only_until_first_visible_ap(self):
        nm = Mock()
        nm.DeviceWifi = type(self.device)
        self.client.get_devices.return_value = [self.device]
        self.device.get_access_points.return_value = []
        request = dict(action="probe", device="/wifi0")
        with patch.object(bridge, "NM", nm, create=True):
            self.assertEqual(bridge.handle(self.client, request), {"enabled": True})
            self.client.get_connections.assert_not_called()
            self.device.get_access_points.return_value = [self.ap]
            result = bridge.handle(self.client, request)
            self.assertEqual(result["state"]["networks"][0]["name"], "Cafe")
        self.device.request_scan_async.assert_not_called()
        self.client.get_connections.assert_called_once()

    @patch.object(bridge, "join")
    def test_cannot_join_after_security_or_device_change(self, join):
        request = self.request("join")
        self.device.get_path.return_value = "/wifi1"
        with self.assertRaises(bridge.WifiError):
            bridge.perform(self.client, self.device, request)
        self.device.get_path.return_value = "/wifi0"
        self.ap.get_rsn_flags.return_value = 0
        self.ap.get_flags.return_value = 0
        with self.assertRaises(bridge.WifiError):
            bridge.perform(self.client, self.device, request)
        join.assert_not_called()

    @patch.object(bridge, "run_async")
    def test_forget_uses_exact_profile_and_rejects_replaced_uuid(self, run):
        saved = profile(b"Cafe")
        self.client.get_connections.return_value = [saved]
        self.client.get_connection_by_uuid.return_value = saved
        request = self.request("forget")
        bridge.perform(self.client, self.device, request)
        run.assert_called_once_with(saved.delete_async, saved.delete_finish)
        saved.get_uuid.return_value = "changed"
        with self.assertRaises(bridge.WifiError):
            bridge.perform(self.client, self.device, request)
        self.assertEqual(run.call_count, 1)

    @patch.object(bridge, "run_async")
    def test_auto_join_and_disconnect(self, run):
        saved = profile(b"Cafe")
        self.client.get_connections.return_value = [saved]
        self.client.get_connection_by_uuid.return_value = saved
        bridge.perform(self.client, self.device, dict(self.request("auto_join"), enabled=False))
        self.assertFalse(saved.get_setting_connection().props.autoconnect)
        run.assert_called_with(saved.commit_changes_async, saved.commit_changes_finish, True)
        with self.assertRaises(bridge.WifiError):
            bridge.perform(self.client, self.device, self.request("disconnect"))
        self.device.get_active_access_point.return_value = self.ap
        self.device.get_active_connection.return_value = Mock()
        self.device.get_active_connection.return_value.get_state.return_value = 2
        self.device.get_active_connection.return_value.get_connection.return_value = saved
        bridge.perform(self.client, self.device, self.request("disconnect"))
        run.assert_called_with(self.device.disconnect_async, self.device.disconnect_finish)

    @unittest.skipIf(NM is None, "libnm introspection not installed")
    def test_real_libnm_profile_validation(self):
        bridge.NM = NM
        for flags, kind in [(0, None), (0x100, "wpa-psk"), (0x400, "sae"), (0x800, "owe")]:
            ap = access_point(b"Cafe", flags=flags)
            ap.get_ssid.return_value = GLib.Bytes.new(b"Cafe")
            connection = bridge.new_profile(ap, "test-password")
            connection.normalize()
            self.assertTrue(connection.verify())
            self.assertEqual(connection.get_setting_connection().get_num_permissions(), 1)
            auth = connection.get_setting_wireless_security()
            self.assertEqual(auth.get_key_mgmt() if auth else None, kind)
        with self.assertRaises(bridge.WifiError):
            bridge.new_profile(access_point(b"School", flags=0x200), "")

    @unittest.skipIf(NM is None, "libnm introspection not installed")
    @patch.object(bridge, "run_async")
    def test_only_successful_join_is_saved(self, run):
        bridge.NM, bridge.GLib = NM, GLib
        self.ap.get_ssid.return_value = GLib.Bytes.new(b"Cafe")
        active = Mock()
        run.return_value = (active, {})
        active.get_state.return_value = NM.ActiveConnectionState.DEACTIVATED
        with self.assertRaises(bridge.WifiError):
            bridge.join(self.client, self.device, self.ap, None, "invalid-password")
        self.assertEqual(run.call_count, 1)
        self.assertEqual(run.call_args.args[-1].unpack()["persist"], "volatile")
        active.get_state.return_value = NM.ActiveConnectionState.ACTIVATED
        bridge.join(self.client, self.device, self.ap, None, "test-password")
        saved = active.get_connection.return_value
        run.assert_called_with(saved.save_async, saved.save_finish)


if __name__ == "__main__":
    unittest.main()
