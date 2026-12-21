"""One system-bus session per open Bluetooth, Network or Battery pane."""
import json
import select
import signal
import sys
import time

BLUEZ = "org.bluez"
ADAPTER = BLUEZ + ".Adapter1"
DEVICE = BLUEZ + ".Device1"
NM = "org.freedesktop.NetworkManager"
NM_PATH = "/org/freedesktop/NetworkManager"
UP = "org.freedesktop.UPower"
UP_PATH = "/org/freedesktop/UPower"
PROFILE_SERVICES = (
    (UP + ".PowerProfiles", UP_PATH + "/PowerProfiles"),
    ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles"),
)
PROPERTIES = "org.freedesktop.DBus.Properties"


class Unavailable(Exception):
    """Only these curated messages go to the GUI."""


def require(condition, message="The device changed. Refresh and try again."):
    if not condition:
        raise Unavailable(message)


def clean(value):
    return "".join(c for c in value if c.isprintable()).strip()[:128]


class Bus:
    def __init__(self):
        self.connection = Gio.bus_get_sync(Gio.BusType.SYSTEM, None)

    def call(self, service, path, interface, method, params=None, timeout=4000):
        args = GLib.Variant(*params) if params else None
        return self.connection.call_sync(service, path, interface, method, args, None,
                                         Gio.DBusCallFlags.NONE, timeout, None).unpack()

    def props(self, service, path, interface):
        return self.call(service, path, PROPERTIES, "GetAll", ("(s)", (interface,)))[0]

    def set(self, service, path, interface, key, kind, value):
        args = ("(ssv)", (interface, key, GLib.Variant(kind, value)))
        self.call(service, path, PROPERTIES, "Set", args, timeout=20000)


class Bluetooth:
    def __init__(self):
        # Discovery belongs to the calling D-Bus connection, not the whole system.
        self.scan = None
        self.adapter = None

    def stop(self, bus):
        if self.scan:
            adapter, _ = self.scan
            bus.call(BLUEZ, adapter, ADAPTER, "StopDiscovery")
            self.scan = None

    def snapshot(self, bus):
        objects = bus.call(BLUEZ, "/", "org.freedesktop.DBus.ObjectManager",
                           "GetManagedObjects")[0]
        adapters = [(p, v[ADAPTER]) for p, v in objects.items() if ADAPTER in v]
        require(adapters, "No Bluetooth adapter found.")
        # Keep the same controller when it is turned off on a multi-radio host.
        adapter, data = max(adapters, key=lambda a: (a[0] == self.adapter, a[1]["Powered"]))
        self.adapter = adapter
        if self.scan and (self.scan[0] != adapter or not data["Powered"]):
            self.scan = None
        devices = []
        for path, obj in objects.items():
            d = obj.get(DEVICE)
            if not d or d.get("Adapter") != adapter:
                continue
            paired = d.get("Paired", False)
            connected = data["Powered"] and d.get("Connected", False)
            # Ignore anonymous advertisement addresses.
            if not (paired or connected or d.get("Name")):
                continue
            name = clean(d.get("Alias") or d.get("Name") or d["Address"])
            devices.append(dict(path=path, name=name or d["Address"], address=d["Address"],
                                paired=paired, connected=connected,
                                battery=obj.get(BLUEZ + ".Battery1", {}).get("Percentage")))
        devices.sort(key=lambda d: (not d["paired"], not d["connected"],
                                    d["name"].casefold(), d["path"]))
        return dict(adapter=adapter, address=data["Address"], powered=data["Powered"],
                    scanning=self.scan is not None, devices=devices)

    def change(self, bus, req):
        state = self.snapshot(bus)
        adapter = state["adapter"]
        require(adapter == req["adapter"] and state["address"] == req["address"])
        action = req["action"]
        if action == "power":
            bus.set(BLUEZ, adapter, ADAPTER, "Powered", "b", req["enabled"])
            if not req["enabled"]:
                self.scan = None
            return
        require(state["powered"], "Turn on Bluetooth first.")
        if action == "discovery":
            if req["enabled"] and not self.scan:
                bus.call(BLUEZ, adapter, ADAPTER, "StartDiscovery")
                self.scan = (adapter, time.monotonic() + 15)
            elif not req["enabled"]:
                self.stop(bus)
            return
        device = next((d for d in state["devices"] if d["path"] == req["path"]
                       and d["address"] == req["device_address"]), None)
        require(device)
        path = device["path"]
        if action == "forget":
            require(device["paired"])
            bus.call(BLUEZ, adapter, ADAPTER, "RemoveDevice", ("(o)", (path,)))
        elif action == "disconnect":
            require(device["connected"])
            bus.call(BLUEZ, path, DEVICE, "Disconnect", timeout=10000)
        elif action == "connect":
            require(device["paired"] and not device["connected"])
            bus.call(BLUEZ, path, DEVICE, "Connect", timeout=25000)
        elif action == "pair":
            require(not device["paired"] and not device["connected"])
            # BlueZ delegates passkeys and confirmation to the user's existing agent.
            bus.call(BLUEZ, path, DEVICE, "Pair", timeout=45000)
        else:
            raise Unavailable("Unsupported Bluetooth action.")


def ip_details(bus, path, version):
    if not path or path == "/":
        return []
    info = bus.props(NM, path, NM + ".IP" + version + "Config")
    details = [("IPv" + version, f"{a['address']}/{a['prefix']}")
               for a in info.get("AddressData", []) if "address" in a and "prefix" in a]
    if info.get("Gateway"):
        details.append(("Router", info["Gateway"]))
    details.extend(("DNS", a["address"]) for a in info.get("NameserverData", [])
                   if a.get("address"))
    return details


def network_snapshot(bus):
    paths = bus.call(NM, NM_PATH, NM, "GetDevices")[0]
    services = []
    for path in paths:
        d = bus.props(NM, path, NM + ".Device")
        kind = d["DeviceType"]
        state = d["State"]
        if kind == 32 or d["Interface"] == "lo" or (kind not in (1, 2) and state != 100):
            continue
        name = {1: "Ethernet", 2: "Wi-Fi", 5: "Bluetooth", 8: "Mobile Broadband",
                13: "Bridge", 16: "Tunnel", 29: "WireGuard"}.get(kind, "Network")
        status = {10: "Unmanaged", 20: "Unavailable", 30: "Not Connected",
                  100: "Connected", 110: "Disconnecting", 120: "Failed"}.get(state)
        status = status or ("Connecting" if 40 <= state <= 90 else "Unknown")
        active = d.get("ActiveConnection", "/")
        details = []
        if active != "/":
            connection = bus.props(NM, active, NM + ".Connection.Active")
            details.append(("Connection", clean(connection["Id"])))
        if d.get("HwAddress"):
            details.append(("Hardware Address", d["HwAddress"]))
        for version in ("4", "6"):
            details += ip_details(bus, d.get("Ip" + version + "Config"), version)
        profiles = []
        if kind == 1 and state == 30 and d.get("Managed"):
            for profile in d.get("AvailableConnections", []):
                settings = bus.call(NM, profile, NM + ".Settings.Connection", "GetSettings")[0]
                info = settings["connection"]
                if info["type"] == "802-3-ethernet":
                    profiles.append(dict(name=clean(info["id"]), path=profile, uuid=info["uuid"]))
        services.append(dict(path=path, name=name, interface=d["Interface"], status=status,
                             details=details, active=active, profiles=profiles,
                             can_disconnect=kind == 1 and state == 100 and active != "/"
                             and d.get("Managed", False)))
    services.sort(key=lambda s: (s["status"] != "Connected", s["interface"]))
    return dict(services=services)


def change_network(bus, req):
    services = network_snapshot(bus)["services"]
    service = next((s for s in services if s["path"] == req["path"]
                    and s["interface"] == req["interface"]), None)
    require(service)
    if req["action"] == "disconnect":
        require(service["can_disconnect"] and service["active"] == req["active"])
        bus.call(NM, service["path"], NM + ".Device", "Disconnect", timeout=20000)
    elif req["action"] == "connect":
        profile = next((p for p in service["profiles"] if p["path"] == req["profile"]
                        and p["uuid"] == req["uuid"]), None)
        require(profile)
        bus.call(NM, NM_PATH, NM, "ActivateConnection",
                 ("(ooo)", (profile["path"], service["path"], "/")), timeout=20000)
    else:
        raise Unavailable("Unsupported network action.")


def power_modes(bus):
    for service, path in PROFILE_SERVICES:
        try:
            state = bus.props(service, path, service)
        except GLib.Error:
            continue
        modes = [p["Profile"] for p in state.get("Profiles", [])
                 if p.get("Profile") in ("power-saver", "balanced", "performance")]
        if modes:
            return service, path, modes, state.get("ActiveProfile")
    return None, None, [], None


def battery_snapshot(bus):
    batteries = []
    available = True
    try:
        paths = bus.call(UP, UP_PATH, UP, "EnumerateDevices")[0]
        for path in paths:
            d = bus.props(UP, path, UP + ".Device")
            if not d.get("PowerSupply") or not d.get("IsPresent") or d.get("Type") not in (2, 3):
                continue
            state = d.get("State")
            status = {1: "Charging", 2: "Discharging", 3: "Empty", 4: "Fully Charged",
                      5: "Pending Charge", 6: "Pending Discharge"}.get(state, "Unknown")
            name = "Battery" if d["Type"] == 2 else "UPS"
            batteries.append(dict(name=clean(d.get("Model", "")) or name, status=status,
                                  percent=d.get("Percentage"), health=d.get("Capacity"),
                                  cycles=d.get("ChargeCycles"),
                                  empty=d.get("TimeToEmpty") if state == 2 else None,
                                  full=d.get("TimeToFull") if state == 1 else None))
    except GLib.Error:
        available = False
    _, _, modes, active = power_modes(bus)
    return dict(available=available, batteries=batteries, modes=modes, active=active)


def handle(bus, bluetooth, req):
    page = req["page"]
    action = req["action"]
    if page == "bluetooth":
        if action != "read":
            bluetooth.change(bus, req)
        result = bluetooth.snapshot(bus)
        if action == "power":
            require(result["powered"] == req["enabled"], "Bluetooth did not change.")
    elif page == "network":
        if action != "read":
            change_network(bus, req)
        result = network_snapshot(bus)
    elif page == "battery":
        if action == "mode":
            service, path, modes, _ = power_modes(bus)
            require(req["mode"] in modes, "This energy mode is unavailable.")
            bus.set(service, path, service, "ActiveProfile", "s", req["mode"])
        else:
            require(action == "read")
        result = battery_snapshot(bus)
        if action == "mode":
            require(result["active"] == req["mode"], "The energy mode did not change.")
    else:
        raise Unavailable("Unsupported settings page.")
    return {"snapshot": dict(page=page, **result)}


def serve():
    bus = None
    bluetooth = Bluetooth()
    while True:
        if bluetooth.scan:
            remaining = max(0, bluetooth.scan[1] - time.monotonic())
            if not select.select([sys.stdin], [], [], remaining)[0]:
                try:
                    bluetooth.stop(bus)
                except GLib.Error:
                    # Exiting releases our discovery session, including on errors.
                    return
                continue
        line = sys.stdin.readline()
        if not line:
            return
        signal.alarm(60)
        req = json.loads(line)
        try:
            if bus is None:
                bus = Bus()
            result = handle(bus, bluetooth, req)
        except Unavailable as e:
            result = {"error": str(e)}
        except GLib.Error:
            message = "Action failed. Check device access and permissions."
            if req["action"] == "read":
                message = {"bluetooth": "Bluetooth unavailable. Check BlueZ.",
                           "network": "NetworkManager is unavailable."}.get(
                               req["page"], "Power information is unavailable.")
            elif req["action"] == "pair":
                message = "Pairing failed. Check the device and your Bluetooth agent."
            result = {"error": message}
        except Exception:
            result = {"error": "Could not read the device state."}
        print(json.dumps(result), flush=True)
        signal.alarm(0)


if __name__ == "__main__":
    try:
        from gi.repository import Gio, GLib
    except ImportError:
        for _line in sys.stdin:
            print(json.dumps({"error": "Install Python 3 and PyGObject."}), flush=True)
    else:
        serve()
