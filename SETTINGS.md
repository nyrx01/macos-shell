# Settings structure

Wallpaper, Notifications and Sound are stabilized for the current phase: do not redesign their pages, change their controls, or replace their underlying functionality as part of unrelated settings work. Shared window chrome and bug fixes remain separate.

Sidebar groups, in display and keyboard order:

- Connectivity & power: Wi-Fi, Bluetooth, Network, Battery.
- Appearance: Appearance, Displays, Wallpaper.
- Shell: Desktop & Dock, Menu Bar, Launcher.
- Alerts: Sound, Notifications, Focus.
- System: General, Accessibility, Language, About.

General owns configuration and links to system information. Launcher owns search, launcher geometry, material, opacity and navigation. Appearance owns the system color scheme, not individual component options.

Next implementation phases include Network through NetworkManager, Bluetooth through BlueZ, power through UPower; desktop/dock and menu bar when their actual features exist; accessibility and localization with real supported capabilities. No dummy toggles or unsupported settings should be presented as working. Displays persistence and arrangement editing remain follow-up work. Focus scheduling is a separate follow-up, not a rewrite of Notifications.

Mouse side buttons navigate Settings history like browser Back/Forward, using the same action as the header arrows. Both evdev SIDE/EXTRA and BACK/FORWARD are supported on button press; history does not wrap at either end. Navigation stays local to the Settings window and does not interrupt an active slider drag or modal wallpaper crop.

Settings history also accepts evdev keyboard Back/Forward and Alt+Left/Right when a mouse reports navigation as keyboard input. To diagnose missing events, launch the installed Settings binary with HKS_SETTINGS_INPUT_DEBUG=1. The log shows received button/key codes and whether a history move occurred. A compositor binding can consume a button before it reaches the application; no global bindings are changed.

The sidebar account and categories pass under the fixed glass search capsule on scroll. The search retains input priority; the region above its top is clipped. Right pane and the three stabilized pages retain their existing layouts.

The sidebar scrollbar supports left-button dragging (preserving the grab point), clicking its track to move the thumb, and wheel scrolling. Its hit area is wider than its visible thumb; scrolling remains bounded and the shared bottom padding is unchanged.

## Applying changes in Full Shell

Settings follows a `config.toml` symlink and atomically replaces the file
in its destination directory. The file and its directory must both be
writable. A broken or circular link is left untouched. For a read-only
configuration managed by Home Manager, edit the source configuration.
Notification preferences also reload when the linked file is replaced.

The shell saves the selected glass style immediately. A worker validates
the Niri profile while the window remains interactive. Material buttons
become available again when validation finishes. The glass and wallpaper
workers serialize edits to the same Niri configuration. A timeout or
failed validator leaves the current Niri profile in place.

After the new wallpaper starts and the configuration is committed, the
worker sends SIGTERM through a Linux pidfd for the old swaybg instance.
It checks the executable, user, arguments and Wayland session again before
signalling. If a handle is unavailable or the identity changes, the old
process is left alone and Settings reports that it could not confirm exit.

## Wi-Fi

Full Shell uses [Apple’s Wi-Fi settings](https://support.apple.com/guide/mac-help/mh11935/mac)
as a reference for the current network, Known Networks, Other Networks,
hover actions and network details. Linux network management stays with NetworkManager.

- Turn Wi-Fi on or off with the switch. **Scan Again** requests a new scan.
  The switch, status and network groups respond together. When enabling
  Wi-Fi, the page immediately shows saved profiles and names of nearby
  networks remembered from this visit. Recently seen names are for display
  only. Connect becomes available when NetworkManager reports a current
  access point. If enabling fails, the page returns to the confirmed state.
- The switch does not request a scan. After NetworkManager confirms power,
  the page checks its access point cache immediately and, if empty, at short
  intervals for up to five seconds. The ordinary refresh interval is 15
  seconds. Opening a dialog pauses refresh.
- Hover over a network and select **Connect**. Confirm an open or saved
  network, or enter a personal WPA/WPA2/WPA3 password. Enter submits the
  dialog. Escape or leaving the page discards the input.
- Use **Details** or **•••** for security, frequency, BSSID and the active
  IPv4 address when available. Saved profiles have Auto-Join and a
  confirmation before removal. Removing an active profile can disconnect it.
- With multiple adapters, the page uses the connected managed adapter, or
  the first managed adapter. The radio switch affects Wi-Fi system-wide.
  Create enterprise profiles and configure hidden networks with NetworkManager.
  A compatible saved profile can be used when its access point is visible.

The embedded helper uses libnm with the signed-in user's permissions.
NetworkManager and the session's authorization agent decide which operations
are allowed. Passwords travel over the helper's standard input. The shell
does not read saved passwords or keep its own credential store. A new
connection starts as a volatile profile and is saved by NetworkManager only
after successful activation. The page reuses a single helper and libnm
client across clicks. Leaving the page releases the session once any
in-flight command finishes.

For a manual check, start Full Shell with `hks-shell --settings` in a Wayland
session with a spare adapter or test access point. Check light and dark themes
and the minimum window size. Try a wrong password, then a correct one. Confirm
that only the successful connection appears as saved. Check reconnect,
Auto-Join, disconnect and both cancel and confirm for profile removal.
Use an isolated test session for the radio switch.
