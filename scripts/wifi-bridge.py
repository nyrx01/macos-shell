"""A private libnm session for one open Wi-Fi page. One JSON request/reply per line."""
import json
import os
import pwd
import signal
import sys
import time
import unicodedata


class WifiError(Exception):
    """Only fixed, non-sensitive messages may cross back to the UI."""


def require(condition, message="Network changed. Refresh and try again."):
    if not condition:
        raise WifiError(message)


def ssid(obj):
    value = obj.get_ssid()
    return bytes(value.get_data()) if value else b""


def display_name(raw):
    # SSIDs are arbitrary bytes. Never use a display string as an identifier.
    name = "".join(c if not unicodedata.category(c).startswith("C") else "�"
                   for c in raw.decode("utf-8", "replace"))
    return name if name.strip() else raw.hex()


def security(ap):
    flags = int(ap.get_rsn_flags()) | int(ap.get_wpa_flags())
    # NM80211ApSecurityFlags. Do not treat unknown security suites as open.
    if flags & (0x200 | 0x2000):
        return "Enterprise"
    if flags & 0x400:
        return "WPA3" if not flags & 0x100 else "WPA2/WPA3"
    if flags & 0x100:
        return "WPA2" if ap.get_rsn_flags() else "WPA"
    if flags & 0x800:
        return "Enhanced Open"
    if flags or int(ap.get_flags()) & 1:
        return "Protected"
    return "Open"


def saved_security(profile):
    setting = profile.get_setting_wireless_security()
    if not setting:
        return "Open"
    return {"wpa-psk": "WPA/WPA2", "sae": "WPA3", "owe": "Enhanced Open",
            "wpa-eap": "Enterprise"}.get(setting.get_key_mgmt(), "Protected")


def networks(device, profiles, *, enabled=True):
    """Use libnm's compatibility check, including BSSID and security constraints."""
    active = device.get_active_access_point() if enabled else None
    connection = device.get_active_connection() if enabled else None
    # An AP may already be selected during authentication or DHCP.
    # NM_ACTIVE_CONNECTION_STATE_ACTIVATED is 2.
    if not connection or int(connection.get_state()) != 2:
        active = None
    current = connection.get_connection() if active else None
    available = device.get_access_points() if enabled else ()
    aps = sorted((ap for ap in available if ssid(ap)),
                 key=lambda ap: (ap == active, ap.get_strength()), reverse=True)
    rows = []
    known = set()
    for profile in profiles:
        wifi = profile.get_setting_wireless()
        if not wifi or wifi.get_mode() not in (None, "infrastructure") or not ssid(wifi):
            continue
        if profile != current and not device.connection_valid(profile):
            continue
        raw = ssid(wifi)
        matches = [ap for ap in aps if ssid(ap) == raw and ap.connection_valid(profile)]
        known.update((raw, security(ap)) for ap in matches)
        if profile == current:
            known.add((raw, security(active)))
        ap = active if profile == current else next(iter(matches), None)
        rows.append(network(raw, ap, profile, profile == current and active is not None))
    for ap in aps:
        key = ssid(ap), security(ap)
        if key not in known:
            rows.append(network(key[0], ap, None, ap == active))
            known.add(key)
    return sorted(rows, key=lambda row: (not row["connected"], not row["target"]["uuid"],
                                         row["strength"] is None, row["name"].casefold()))


def network(raw, ap, profile, connected):
    return dict(name=display_name(raw), connected=connected,
                target=dict(ssid=raw.hex(), uuid=profile.get_uuid() if profile else None,
                            bssid=ap.get_bssid() if ap else None,
                            security=security(ap) if ap else saved_security(profile)),
                auto_join=profile.get_setting_connection().get_autoconnect() if profile else False,
                strength=ap.get_strength() if ap else None,
                frequency=ap.get_frequency() if ap else None)


def snapshot(client, device):
    enabled = client.wireless_get_enabled()
    ip = device.get_ip4_config() if enabled else None
    addresses = ip.get_addresses() if ip else []
    return dict(device=device.get_path(), enabled=enabled,
                ip=addresses[0].get_address() if addresses else None,
                networks=networks(device, client.get_connections(), enabled=enabled))


def run_async(start, finish, *args):
    # This GLib context belongs to the helper, separate from Wayland dispatch.
    results = []
    start(*args, None, lambda obj, result, *_: results.append(result), None)
    while not results:
        GLib.MainContext.default().iteration(True)
    return finish(results[0])


def wait_for(predicate, seconds):
    end = time.monotonic() + seconds
    context = GLib.MainContext.default()
    while time.monotonic() < end:
        while context.pending():
            context.iteration(False)
        if predicate():
            return True
        time.sleep(0.06)
    return False


def new_profile(ap, password):
    auth = security(ap)
    key = {"WPA": "wpa-psk", "WPA2": "wpa-psk", "WPA2/WPA3": "wpa-psk",
           "WPA3": "sae", "Enhanced Open": "owe"}.get(auth)
    require(key or auth == "Open", "Configure this network in NetworkManager first.")
    profile = NM.SimpleConnection.new()
    connection = NM.SettingConnection.new()
    connection.props.id = display_name(ssid(ap))
    connection.props.type = NM.SETTING_WIRELESS_SETTING_NAME
    require(connection.add_permission("user", pwd.getpwuid(os.getuid()).pw_name, None))
    profile.add_setting(connection)
    wifi = NM.SettingWireless.new()
    wifi.props.ssid = ap.get_ssid()
    profile.add_setting(wifi)
    if key:
        setting = NM.SettingWirelessSecurity.new()
        setting.props.key_mgmt = key
        if key != "owe":
            require(password, "Enter the network password.")
            setting.props.psk = password
        profile.add_setting(setting)
    return profile


def join(client, device, ap, profile, password):
    if profile:
        active = run_async(client.activate_connection_async, client.activate_connection_finish,
                           profile, device, ap.get_path())
    else:
        # A failed password must not create a broken saved network.
        options = GLib.Variant("a{sv}", {"persist": GLib.Variant("s", "volatile")})
        active, _ = run_async(client.add_and_activate_connection2,
                              client.add_and_activate_connection2_finish,
                              new_profile(ap, password), device, ap.get_path(), options)
    states = NM.ActiveConnectionState
    wait_for(lambda: active.get_state() in (states.ACTIVATED, states.DEACTIVATED), 30)
    require(active.get_state() == states.ACTIVATED, "Unable to join. Check the network and password.")
    if not profile:
        saved = active.get_connection()
        require(saved, "Connected, but the network could not be saved.")
        try:
            run_async(saved.save_async, saved.save_finish)
        except GLib.Error as error:
            raise WifiError("Connected, but the network could not be saved.") from error


def perform(client, device, request):
    action = request["action"]
    if action in ("read", "probe"):
        return
    require(device.get_path() == request["device"])
    if action == "power":
        enabled = request["enabled"]
        run_async(client.dbus_set_property, client.dbus_set_property_finish,
                  NM.DBUS_PATH, NM.DBUS_INTERFACE, "WirelessEnabled",
                  GLib.Variant("b", enabled), 8000)
        require(wait_for(lambda: client.wireless_get_enabled() == enabled, 3),
                "Wi-Fi did not change. Check permissions.")
        return
    require(client.wireless_get_enabled())
    if action == "scan":
        previous = device.get_last_scan()
        run_async(device.request_scan_async, device.request_scan_finish)
        wait_for(lambda: device.get_last_scan() != previous, 6)
        return
    target = request["target"]
    # Revalidate the exact network before any mutation, including after a dialog.
    rows = networks(device, client.get_connections())
    row = next((r for r in rows if r["target"] == target), None)
    require(row)
    profile = client.get_connection_by_uuid(target["uuid"]) if target["uuid"] else None
    if action == "join":
        require(not row["connected"] and target["bssid"])
        ap = next((a for a in device.get_access_points()
                   if a.get_bssid() == target["bssid"] and ssid(a).hex() == target["ssid"]
                   and security(a) == target["security"]), None)
        require(ap and (profile or not target["uuid"]))
        join(client, device, ap, profile, request.get("password"))
    elif action == "disconnect":
        require(row["connected"])
        run_async(device.disconnect_async, device.disconnect_finish)
    elif action == "forget":
        require(profile)
        run_async(profile.delete_async, profile.delete_finish)
    elif action == "auto_join":
        require(profile)
        setting = profile.get_setting_connection()
        previous = setting.get_autoconnect()
        setting.props.autoconnect = request["enabled"]
        try:
            run_async(profile.commit_changes_async, profile.commit_changes_finish, True)
        except GLib.Error:
            setting.props.autoconnect = previous
            raise
    else:
        raise WifiError("Unsupported Wi-Fi action.")


def handle(client, request):
    try:
        require(client.get_nm_running(), "NetworkManager is not running.")
        devices = [d for d in client.get_devices() if isinstance(d, NM.DeviceWifi)]
        require(devices, "No Wi-Fi adapter found.")
        require(client.wireless_hardware_get_enabled(), "Wi-Fi is blocked by hardware.")
        managed = [d for d in devices if d.get_managed()]
        require(managed, "Wi-Fi adapter is unmanaged.")
        device = next((d for d in managed if d.get_active_access_point()), managed[0])
    except GLib.Error:
        return {"error": "Cannot reach NetworkManager."}
    except WifiError as error:
        return {"error": str(error)}
    # Only consult libnm's local AP cache during radio startup. Build a full
    # list once there is something current to show, or on the final read.
    if (request["action"] == "probe" and request["device"] == device.get_path()
            and client.wireless_get_enabled()
            and not any(ssid(ap) for ap in device.get_access_points())):
        return {"enabled": True}
    result = {}
    try:
        perform(client, device, request)
    except GLib.Error:
        result["error"] = {
            "scan": "Scan unavailable. Try again in a few seconds.",
            "join": "Unable to join. Check the network and permissions.",
        }.get(request["action"], "NetworkManager refused the request. Check permissions.")
    except WifiError as error:
        result["error"] = str(error)
    if request["action"] == "power":
        # The switch does not need a scan or a rebuild of every saved profile.
        result["enabled"] = client.wireless_get_enabled()
    else:
        result["state"] = snapshot(client, device)
    return result


def serve(stream, output):
    # Keep dispatching the libnm cache's D-Bus signals between requests.
    loop = GLib.MainLoop()
    client = None

    def receive(_source, _condition):
        nonlocal client
        line = stream.readline()
        if not line:
            loop.quit()
            return False
        signal.alarm(45)
        try:
            if client is None:
                client = NM.Client.new(None)
            result = handle(client, json.loads(line))
        except GLib.Error:
            client = None
            result = {"error": "Cannot reach NetworkManager."}
        except Exception:
            # Never include a raw library error, SSID or credential in an error message.
            client = None
            result = {"error": "Wi-Fi request failed."}
        print(json.dumps(result), file=output, flush=True)
        signal.alarm(0)
        return True

    GLib.io_add_watch(stream.fileno(), GLib.PRIORITY_DEFAULT,
                      GLib.IO_IN | GLib.IO_HUP | GLib.IO_ERR, receive)
    loop.run()


if __name__ == "__main__":
    try:
        import gi
        gi.require_version("NM", "1.0")
        from gi.repository import GLib, NM
    except (ImportError, ValueError):
        for _ in sys.stdin.buffer:
            print(json.dumps({"error": "Install PyGObject and libnm introspection."}), flush=True)
    else:
        serve(sys.stdin.buffer, sys.stdout)
