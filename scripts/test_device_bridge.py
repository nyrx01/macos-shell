"""Model D-Bus results without touching adapters, connections or system power."""
import importlib.util
from pathlib import Path
import unittest
from unittest.mock import Mock, call

spec = importlib.util.spec_from_file_location("devices", Path(__file__).with_name("device-bridge.py"))
bridge = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bridge)

try:
    from gi.repository import GLib, Gio
    bridge.GLib, bridge.Gio = GLib, Gio
except ImportError:
    GLib = None


class BluetoothTests(unittest.TestCase):
    def setUp(self):
        self.bus = Mock()
        self.bt = bridge.Bluetooth()
        self.radio = dict(Powered=True, Address="AA")
        self.device = dict(Adapter="/hci0", Address="BB", Paired=True, Alias="Head\nset",
                           Connected=True)
        self.objects = {
            "/hci0": {bridge.ADAPTER: self.radio},
            "/hci0/bb": {bridge.DEVICE: self.device, "org.bluez.Battery1": {"Percentage": 87}},
            "/hci0/cc": {bridge.DEVICE: dict(Adapter="/hci0", Address="CC", Name="Mouse")},
            "/hci0/anon": {bridge.DEVICE: dict(Adapter="/hci0", Address="DD")},
            "/hci1": {bridge.ADAPTER: dict(Powered=True, Address="EE")},
            "/hci1/ff": {bridge.DEVICE: dict(Adapter="/hci1", Address="FF", Name="Other")},
        }
        self.bus.call.return_value = (self.objects,)
        self.req = dict(page="bluetooth", adapter="/hci0", address="AA",
                        path="/hci0/bb", device_address="BB")

    def change(self, action, **args):
        return bridge.handle(self.bus, self.bt, {**self.req, "action": action, **args})["snapshot"]

    def test_read_is_passive_and_scoped_to_one_adapter(self):
        result = self.change("read")
        self.assertEqual(["Headset", "Mouse"], [d["name"] for d in result["devices"]])
        self.assertEqual(result["devices"][0]["battery"], 87)
        self.assertEqual(self.bus.call.call_count, 1)
        self.bus.set.assert_not_called()

    def test_discovery_is_owned_and_not_restarted_by_reads(self):
        self.change("discovery", enabled=False)
        self.assertTrue(self.change("discovery", enabled=True)["scanning"])
        self.assertTrue(self.change("read")["scanning"])
        self.change("discovery", enabled=True)
        self.assertFalse(self.change("discovery", enabled=False)["scanning"])
        methods = [c.args[3] for c in self.bus.call.call_args_list if c.args[3] != "GetManagedObjects"]
        self.assertEqual(methods, ["StartDiscovery", "StopDiscovery"])

    def test_toggle_keeps_same_adapter_and_requires_acknowledgement(self):
        with self.assertRaises(bridge.Unavailable):
            self.change("power", enabled=False)
        self.bus.set.side_effect = lambda *a: self.radio.update(Powered=a[-1])
        state = self.change("power", enabled=False)
        self.assertEqual(state["adapter"], "/hci0")
        self.assertFalse(state["powered"])
        self.assertFalse(state["devices"][0]["connected"])
        self.bus.set.assert_called_with("org.bluez", "/hci0", bridge.ADAPTER, "Powered", "b", False)
        with self.assertRaises(bridge.Unavailable):
            self.change("connect")

    def test_revalidate_peer_before_mutation(self):
        for args in [dict(address="replaced"), dict(device_address="different"),
                     dict(path="/hci1/ff"), dict(path="/hci0/cc", device_address="CC")]:
            with self.assertRaises(bridge.Unavailable):
                self.change("forget", **args)
        self.assertTrue(all(c.args[3] == "GetManagedObjects" for c in self.bus.call.call_args_list))
        self.change("forget")
        self.bus.call.assert_any_call("org.bluez", "/hci0", bridge.ADAPTER,
                                      "RemoveDevice", ("(o)", ("/hci0/bb",)))

    def test_pair_and_connect_are_separate_explicit_actions(self):
        self.change("pair", path="/hci0/cc", device_address="CC")
        self.change("disconnect")
        self.device["Connected"] = False
        self.change("connect")
        actions = [(c.args[1], c.args[3]) for c in self.bus.call.call_args_list
                   if c.args[3] != "GetManagedObjects"]
        self.assertEqual(actions, [("/hci0/cc", "Pair"), ("/hci0/bb", "Disconnect"),
                                   ("/hci0/bb", "Connect")])

    def test_missing_adapter(self):
        self.objects.clear()
        with self.assertRaisesRegex(bridge.Unavailable, "No Bluetooth adapter"):
            self.change("read")


class NetworkTests(unittest.TestCase):
    def setUp(self):
        self.bus = Mock()
        self.props = {
            "/lo": dict(Interface="lo", DeviceType=32, State=100),
            "/nic": dict(Interface="enp4s0", DeviceType=1, State=100, ActiveConnection="/active",
                         Managed=True, Ip4Config="/ip4", Ip6Config="/ip6"),
            "/active": {"Id": "Office"},
            "/ip4": dict(AddressData=[dict(address="192.0.2.1", prefix=24)], Gateway="192.0.2.254",
                         NameserverData=[dict(address="192.0.2.53")]),
            "/ip6": dict(AddressData=[dict(address="2001:db8::1", prefix=64)]),
            "/wifi": dict(Interface="wlan0", DeviceType=2, State=30, Managed=True),
        }
        self.bus.props.side_effect = lambda service, path, iface: self.props[path]
        self.bus.call.side_effect = lambda *a, **_: {
            "GetDevices": (["/lo", "/wifi", "/nic"],),
            "GetSettings": ({"connection": dict(id="Office", type="802-3-ethernet", uuid="abc")},),
        }.get(a[3], ())
        self.req = dict(action="disconnect", interface="enp4s0", path="/nic", active="/active")

    def test_only_real_services_and_addresses(self):
        services = bridge.network_snapshot(self.bus)["services"]
        self.assertEqual([s["name"] for s in services], ["Ethernet", "Wi-Fi"])
        self.assertEqual(services[0]["details"], [
            ("Connection", "Office"), ("IPv4", "192.0.2.1/24"), ("Router", "192.0.2.254"),
            ("DNS", "192.0.2.53"), ("IPv6", "2001:db8::1/64")])
        self.assertFalse(services[1]["can_disconnect"])

    def test_only_disconnect_displayed_active_ethernet(self):
        for change in [dict(active="/old"), dict(interface="other"),
                       dict(path="/wifi", interface="wlan0", active="/")]:
            with self.assertRaises(bridge.Unavailable):
                bridge.change_network(self.bus, {**self.req, **change})
        self.assertFalse(any(c.args[3] == "Disconnect" for c in self.bus.call.call_args_list))
        bridge.change_network(self.bus, self.req)
        self.bus.call.assert_called_with(bridge.NM, "/nic", bridge.NM + ".Device", "Disconnect",
                                         timeout=20000)

    def test_connect_checks_profile_uuid_and_managed_device(self):
        d = self.props["/nic"]
        d.update(State=30, ActiveConnection="/", AvailableConnections=["/profile"])
        req = dict(self.req, action="connect", profile="/profile", uuid="stale")
        with self.assertRaises(bridge.Unavailable):
            bridge.change_network(self.bus, req)
        req["uuid"] = "abc"
        bridge.change_network(self.bus, req)
        self.bus.call.assert_called_with(bridge.NM, bridge.NM_PATH, bridge.NM, "ActivateConnection",
                                         ("(ooo)", ("/profile", "/nic", "/")), timeout=20000)
        d["Managed"] = False
        with self.assertRaises(bridge.Unavailable):
            bridge.change_network(self.bus, req)


class PowerTests(unittest.TestCase):
    def setUp(self):
        self.bus = Mock()
        self.bus.call.return_value = (["/battery", "/mouse", "/ac"],)
        self.profiles = dict(ActiveProfile="balanced", Profiles=[
            {"Profile": "balanced"}, {"Profile": "power-saver"}, {"Profile": "unknown"}])
        self.battery = dict(Type=2, IsPresent=True, PowerSupply=True, State=2, Percentage=54.1,
                            TimeToEmpty=7200, TimeToFull=100, Capacity=83, ChargeCycles=128)
        self.bus.props.side_effect = lambda svc, path, iface: {
            "/battery": self.battery,
            "/mouse": dict(Type=2, IsPresent=True, PowerSupply=False),
            "/ac": dict(Type=1, IsPresent=True, PowerSupply=True),
        }.get(path, self.profiles)

    def test_battery_ignores_accessories_and_stale_estimates(self):
        data = bridge.battery_snapshot(self.bus)
        self.assertEqual(data["modes"], ["balanced", "power-saver"])
        self.assertEqual(len(data["batteries"]), 1)
        battery = data["batteries"][0]
        self.assertEqual((battery["percent"], battery["health"], battery["cycles"]), (54.1, 83, 128))
        self.assertEqual((battery["empty"], battery["full"]), (7200, None))
        self.battery.update(IsPresent=False)
        self.assertEqual(bridge.battery_snapshot(self.bus)["batteries"], [])

    def test_energy_mode_requires_support_and_readback(self):
        req = dict(page="battery", action="mode", mode="performance")
        with self.assertRaises(bridge.Unavailable):
            bridge.handle(self.bus, None, req)
        self.bus.set.assert_not_called()
        req["mode"] = "power-saver"
        with self.assertRaises(bridge.Unavailable):
            bridge.handle(self.bus, None, req)
        self.bus.set.side_effect = lambda *a: self.profiles.update(ActiveProfile=a[-1])
        self.assertEqual(bridge.handle(self.bus, None, req)["snapshot"]["active"], "power-saver")

    @unittest.skipIf(GLib is None, "PyGObject unavailable")
    def test_legacy_power_modes_work_without_upower_or_battery(self):
        self.bus.call.side_effect = GLib.Error("unavailable")
        self.bus.props.side_effect = [GLib.Error("unavailable"), self.profiles]
        result = bridge.battery_snapshot(self.bus)
        self.assertFalse(result["available"])
        self.assertEqual(result["active"], "balanced")
        self.bus.props.assert_has_calls([call(s, p, s) for s, p in bridge.PROFILE_SERVICES])

    @unittest.skipIf(GLib is None, "PyGObject unavailable")
    def test_dbus_property_variant_and_unpacked_nested_types(self):
        bus = bridge.Bus.__new__(bridge.Bus)
        bus.connection = Mock()
        bus.connection.call_sync.return_value = GLib.Variant("()", ())
        bus.set(bridge.BLUEZ, "/hci0", bridge.ADAPTER, "Powered", "b", True)
        args = bus.connection.call_sync.call_args.args[4]
        self.assertEqual(args.get_type_string(), "(ssv)")
        self.assertEqual(args.unpack(), (bridge.ADAPTER, "Powered", True))
        bus.connection.call_sync.return_value = GLib.Variant("(a{sv})", (
            {"Powered": GLib.Variant("b", True)},))
        self.assertEqual(bus.props(bridge.BLUEZ, "/hci0", bridge.ADAPTER), {"Powered": True})
