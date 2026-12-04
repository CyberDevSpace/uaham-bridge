<p align="center"><img src="assets/icon-128.png" width="96" alt=""></p>

# UaHam Bridge

**English** · [Українською](README.uk.md)

A bridge between the programs on your computer and an award log on [uahamaward.com](https://uahamaward.com). The moment you log a contact in **WSJT-X**, **JTDX**, **WSJT-Z** or **N1MM+ Logger**, it appears in the award's log on the site. You don't upload ADIF files and you don't type anything twice.

![The bridge window: Status](docs/screenshots/en/status.png)

- One program with a window. It doesn't need a browser of its own, but the award log on the site has to be open.
- Shows what arrived and what the site answered: saved, already in the log, refused (with the reason).
- A closed window hides in the tray. Hover over the icon to see how many contacts went to the site and whether all is well.
- Tells you when a new version is out, and updates itself when you press «Update».
- Windows 10/11, macOS 11 or newer, Linux (Debian 12, Ubuntu 22.04, Raspberry Pi OS 12 or newer).

## Contents

- [How it works](#how-it-works)
- [Installing](#installing)
- [Setting up WSJT-X, JTDX, WSJT-Z](#setting-up-wsjt-x-jtdx-wsjt-z)
- [Setting up N1MM+ Logger](#setting-up-n1mm-logger)
- [Connecting the log on the site](#connecting-the-log-on-the-site)
- [A real station: WSJT-X through N1MM+](#a-real-station-wsjt-x-through-n1mm)
- [The bridge window](#the-bridge-window)
- [Tray and quitting](#tray-and-quitting)
- [Updates](#updates)
- [WSJT-X or N1MM+ on another computer](#wsjt-x-or-n1mm-on-another-computer)
- [JTAlert, GridTracker and the bridge together](#jtalert-gridtracker-and-the-bridge-together)
- [Troubleshooting](#troubleshooting)
- [Uninstalling](#uninstalling)
- [Advanced](#advanced)
- [Development](#development)

## How it works

```
 WSJT-X / JTDX / WSJT-Z ──UDP 2237──┐
                                    ├──► UaHam Bridge ──WebSocket──► award log ──► uahamaward.com
 N1MM+ Logger ─────────UDP 12060────┘    (this program) 127.0.0.1    in the browser
```

1. WSJT-X or N1MM+ logs a contact and announces it with a UDP packet on the same computer.
2. The bridge receives the packet and hands the contact to the award log page open in your browser.
3. The page saves the contact on the site in your name, exactly as if you had typed it into the form, and tells the bridge what the site answered.

The bridge itself sends nothing to the internet. It knows neither your password nor your sign-in: the contacts are saved by the browser you're signed in with. So **with the log page closed, contacts go nowhere**, and the bridge marks them in its journal as «not sent».

## Installing

Download the bridge from [uahamaward.com/account/bridge](https://uahamaward.com/account/bridge): the page picks the file for your system. The same files are on the [GitHub releases](https://github.com/CyberDev-space/uaham-bridge/releases) page with their `SHA256SUMS`.

| System | File | What it is |
|---|---|---|
| Windows 10/11 (64-bit) | `uaham-bridge_windows_amd64_setup.exe` | installer, **recommended** |
| Windows on ARM | `uaham-bridge_windows_arm64_setup.exe` | installer |
| Windows without installing | `uaham-bridge_windows_amd64.exe` | the program as one file |
| macOS (Apple Silicon and Intel) | `uaham-bridge_darwin_universal.dmg` | disk image with the app |
| Debian, Ubuntu, Mint | `uaham-bridge_linux_amd64.deb` | package |
| Raspberry Pi OS 64-bit | `uaham-bridge_linux_arm64.deb` | package |
| Raspberry Pi OS 32-bit | `uaham-bridge_linux_arm.deb` | package |
| Other Linux | `uaham-bridge_linux_amd64`, `_arm64`, `_arm` | the program as one file |

### Windows

1. Run `uaham-bridge_windows_amd64_setup.exe`.
2. If a blue «Windows protected your PC» window appears, click «More info», then «Run anyway». The file isn't signed with a paid developer certificate, which is why Windows warns.
3. No administrator rights needed: the bridge is installed for you only, into `%LOCALAPPDATA%\Programs\UaHam Bridge`.
4. Optionally tick **«Start the bridge with Windows»**. The bridge then starts minimized to the tray when you sign in.

Windows Firewall asks nothing: the bridge accepts packets from this computer only. The exception is described under [another computer](#wsjt-x-or-n1mm-on-another-computer).

### macOS

1. Open `uaham-bridge_darwin_universal.dmg` and drag **UaHam Bridge** into **Applications**.
2. First launch: in Finder, right-click the app, choose «Open», and «Open» again in the dialog. On macOS 15 or newer: System Settings → Privacy & Security → «Open Anyway» at the bottom.
   The same from Terminal: `xattr -dr com.apple.quarantine "/Applications/UaHam Bridge.app"`.
3. The bridge's icon appears in the menu bar at the top of the screen.

The app isn't notarized by Apple (that needs a paid developer account), which is why macOS asks you to confirm the first launch.

### Linux

```sh
sudo apt install ./uaham-bridge_linux_amd64.deb
```

The bridge appears in the applications menu (Ham Radio / Internet). To remove it: `sudo apt remove uaham-bridge`.

Without a package: `chmod +x uaham-bridge_linux_amd64 && ./uaham-bridge_linux_amd64`. Nothing else needs installing.

**Tray on GNOME.** GNOME on its own shows no tray icons. Install the «AppIndicator and KStatusNotifierItem Support» extension (Ubuntu ships it already). KDE, Xfce, Cinnamon, MATE and Raspberry Pi OS show the icon as they are.

**Raspberry Pi without a screen.** Run `uaham-bridge -headless`: no window and no tray, and everything that happens is written to the console. Without a screen the bridge switches to this by itself.

## Setting up WSJT-X, JTDX, WSJT-Z

**File → Settings → Reporting tab**, **UDP Server** section:

| Field | Value |
|---|---|
| UDP Server | `127.0.0.1` |
| UDP Server port number | `2237` |
| Accept UDP requests | doesn't matter |

These are usually the defaults already: check and close. **«Secondary UDP Server» is not needed**: it sends a different format, which the bridge doesn't read. JTDX and WSJT-Z have the same tab with the same fields.

The bridge gets a contact when WSJT-X logs it: after **OK** in the **Log QSO** window.

## Setting up N1MM+ Logger

**Config → Configure Ports, Mode Control, Winkey, etc… → Broadcast Data tab**:

1. Tick **Contacts**.
2. Enter `127.0.0.1:12060` in the address field next to it.
   If there is already an address for another program, add this one after a **space**: `192.168.1.20:12060 127.0.0.1:12060`.
3. Press **OK**.

The bridge gets a contact the moment N1MM+ logs it, in any mode: SSB, CW, RTTY, digital modes from a WSJT-X started from N1MM+.

**Port 12060 has to be free.** N1MM+'s **WSJT/JTDX Setup** tab has a receiver of WSJT-X packets with its own port. If that is `12060`, N1MM+ itself holds the port and the bridge reports «the port is taken by another program». Then give N1MM+ another port in the bridge's settings, for example `12061`, and the same one in Broadcast Data: `127.0.0.1:12061`.

**WSJT-X started from N1MM+.** Then N1MM+ holds port 2237, and the FT8/FT4 contacts come through N1MM+ anyway. Set up N1MM+ only, and switch the bridge's WSJT-X receiver off (Settings → WSJT-X → untick «Receive contacts»). Otherwise every contact would arrive twice: the site refuses the second as a duplicate, but the journal fills up.

The bridge shows a contact changed or deleted in N1MM+ in its journal, but doesn't carry the change to the site: correct it in the award log by hand.

## Connecting the log on the site

1. Sign in on [uahamaward.com](https://uahamaward.com).
2. In the **«Logs»** menu pick your award. Or the **«Personal log»**, if the contacts should go to you only.
3. Press **«📻 Connect WSJT-X»**. The button turns green: **«WSJT-X active»**. The same button works for N1MM+ too.
4. If the award is worked under several callsigns, pick the one you're on the air as in the **«Working as»** row.

Keep that tab open the whole time you're on the air. In the bridge window, on «Status», the «The award log on the site» row turns green: «1 page connected».

The page finds the bridge by itself: on port 8080 and, if that one is taken, on the next ones. If you changed the port in the bridge, you can enter it on the page too, with the ✏️ next to the button.

## A real station: WSJT-X through N1MM+

A station that works FT8 in WSJT-X and keeps its log in N1MM+. The screenshots come from such a station on 2026-12-04, right after a contact with DK6WS on 40 m FT8 went from WSJT-X through N1MM+ and the bridge into the log on the site: Windows 10, N1MM+, WSJT-X 3.0.2, UaHam Bridge 2.0.0, everything in Ukrainian.

```
WSJT-X ──UDP 2237──▶ N1MM+ ──UDP 12060──▶ UaHam Bridge ──WebSocket 8081──▶ the log page ──▶ uahamaward.com
```

**1. N1MM+ reads WSJT-X.** In N1MM+: Config → Configure Ports, Mode Control, Winkey, etc… → **WSJT/JTDX Setup**. Radio #1: **Enable**, `127.0.0.1`, UDP port `2237`. WSJT-X keeps its default (File → Settings → Reporting → UDP Server `127.0.0.1`, port `2237`): its packets go to N1MM+, and N1MM+ logs the contact.

![N1MM+: WSJT/JTDX Setup](docs/screenshots/station/n1mm-wsjt-jtdx.png)

**2. N1MM+ hands every contact it logs to the bridge.** **Broadcast Data**, in the same window: **Contacts** ticked, `127.0.0.1:12060`. The other rows can stay unticked: the bridge reads contacts only.

![N1MM+: Broadcast Data](docs/screenshots/station/n1mm-broadcast.png)

The two ports must differ. If the WSJT/JTDX Setup port were 12060 as well, N1MM+ would hold the port it sends to, and the bridge would say «the port is taken by another program».

**3. The bridge listens to N1MM+ only.** Settings: the WSJT-X receiver is off, because port 2237 belongs to N1MM+ here and the FT8 contacts come through N1MM+ anyway. With both on, every contact would arrive twice. N1MM+ is on, port 12060.

![The bridge: Settings](docs/screenshots/station/bridge-settings.png)

**4. The log page on the site.** Port 8080 is taken on this computer by another program, so the bridge moved to 8081, and the page found it there by itself. The ✏️ next to «WSJT-X active» shows the port and what is connected: «bridge 2.0.0, UDP 12060, WebSocket 8081». The contact with DK6WS is at the top of the log.

![The log on the site](docs/screenshots/station/site-log.png)

**5. What the bridge shows.** Status: N1MM+ is green, with the time of the last packet and the count; one page is connected; the last contact is DK6WS · 40m · FT8 · N1MM+.

![The bridge: Status](docs/screenshots/station/bridge-status.png)

The journal lists every contact and what became of it. Both rows say «handed to the page»: the site did not yet answer the bridge that day, so the journal stops there. With a site that answers, the row becomes «saved ✔», «already in the log» or the reason it was refused.

![The bridge: Journal](docs/screenshots/station/bridge-journal.png)

## The bridge window

### Status

![Status](docs/screenshots/en/status.png)

- **Where contacts come from**: the WSJT-X and N1MM+ receivers, with the port and the time of the last packet. A green row means all is well. Yellow: listening, but no packets yet. Red: the port is taken, or the receiver is off.
  WSJT-X sends a packet every 15 seconds, even with no contacts, so the row should turn green within a minute. N1MM+ sends a packet only when it logs a contact.
- **Where they go**: how many log pages are connected now.
- **Since start**: how many contacts were received, sent to the site, saved, already in the log, refused, not sent.

### Journal

![Journal](docs/screenshots/en/journal.png)

Every contact with what became of it:

| What happened | What it means | What to do |
|---|---|---|
| **saved ✔** | the site saved the contact in the log | nothing |
| **already in the log** | the same contact (same station, band, mode) was logged within a minute | nothing, it's a repeat |
| **refused by the site: …** | the site didn't take the contact; the reason is beside it (hover to read it whole) | fix the cause, add the contact by hand |
| **handed to the page** | the page got the contact, the site hasn't answered yet | wait a few seconds |
| **not sent: no log page open** | no log page was connected when the contact was logged | open the log and add the missed contacts by hand or by ADIF import |

The «Show events» checkbox adds service lines to the journal: start, a page connecting and disconnecting, contacts changed and deleted in N1MM+, packets that could not be read.

### Settings

![Settings](docs/screenshots/en/settings.png)

- **WSJT-X**, **N1MM+**: whether to accept, and on which port. The port has to match the one in the program.
- **Another computer**: see [below](#wsjt-x-or-n1mm-on-another-computer).
- **The log page on the site**: the port the page connects to (8080). If it's taken, the bridge takes the next free one, and the page finds it.
- **Forwarding WSJT-X packets**: up to three ports to repeat every WSJT-X packet to. See [JTAlert, GridTracker](#jtalert-gridtracker-and-the-bridge-together).
- **Program**: hide a closed window in the tray, check for updates, where the settings file is.

**«Save»** applies the changes at once, with no restart. If a new port is taken, the bridge says so and keeps working as before.

### Help

A short guide inside the program, in the same words as here.

## Tray and quitting

- **Closing the window doesn't stop the bridge.** It hides in the tray (Windows: next to the clock, maybe under the «^» arrow; macOS: the menu bar at the top; Linux: the notification area). You can switch that off under Settings → Program.
- **Hover over the icon** to see how many contacts went to the site and whether all is well, for example «Sent to the site: 12 · saved: 11» with «log pages: 1» under it, or a warning such as «⚠ WSJT-X 2237: port in use» or «⚠ no log page open».
- **Clicking the icon** opens the window. **The icon's menu**: «Show window» and «Quit».
- **To stop the bridge**, press «Quit» at the top of the window (it asks first), or use the icon's menu.
- Starting the bridge while it's already running doesn't open a second copy: the first one's window is shown.

## Updates

Once a day the bridge asks uahamaward.com whether there is a newer version. If there is, a bar with the version number and buttons appears in the window:

![Update](docs/screenshots/en/update.png)

- **«What's new»** shows what changed.
- **«Update»** downloads the new version from uahamaward.com, checks its SHA-256 checksum and restarts the bridge. It takes a few seconds; **don't update in the middle of a contact**.
  - Installed with the Windows installer: the new installer runs over the old one, without windows.
  - `.deb` package: the system asks for the administrator password.
  - Program as one file: the file is replaced in place.
  - macOS: the program is replaced inside `UaHam Bridge.app`.

The bridge never updates without the button. To check now: Settings → Program → «Check now». To switch checking off, untick it there.

The Go bridge 1.x (the old one, with its settings page in the browser) updates to this version with the same button on its page. Its settings file (`uaham-bridge.json` next to the program) is read as it is.

## WSJT-X or N1MM+ on another computer

By default the bridge accepts packets **from this computer only**: nobody on the local network can slip contacts into your log, and the firewall asks nothing.

If WSJT-X or N1MM+ runs on another computer, and the bridge and the browser with the log on this one:

1. In the bridge: Settings → Another computer → **«Accept packets from other computers on the network»** → «Save».
2. Windows asks about the firewall: allow access **on private networks**.
3. In WSJT-X on that computer: UDP Server = this computer's IP address (for example `192.168.1.20`), port `2237`.
   In N1MM+: Broadcast Data → Contacts → `192.168.1.20:12060`.

The journal shows the address such contacts came from.

## JTAlert, GridTracker and the bridge together

WSJT-X sends its packets to one address only. To run JTAlert or GridTracker alongside the bridge:

1. In the bridge: Settings → Forwarding WSJT-X packets → tick a slot and enter a port, for example `2238`. Up to three ports.
2. In JTAlert or GridTracker, set the same port for receiving from WSJT-X.

The bridge repeats every WSJT-X packet to those ports unchanged. Each shows how many packets were sent and how many failed.

## Troubleshooting

**«The port is taken by another program»**
Another program holds the port: N1MM+, JTAlert, GridTracker, the old Go bridge or a second copy of this one. Close it, or change the port both in the bridge and in the program sending the packets.

**WSJT-X: «listening, no packets yet»**
WSJT-X sends a packet every 15 seconds. If none arrive, WSJT-X has another port or address, or sends to the Secondary UDP Server. Check File → Settings → Reporting.

**N1MM+: no packets**
N1MM+ sends a packet only when it logs a contact. Check that Broadcast Data has Contacts ticked and the address `127.0.0.1:12060` (with a colon, without `http://`).

**The button on the site stays «Connecting...»**
The page can't see the bridge. It has to run on the same computer as the browser. Look up the port in the bridge's «The award log on the site» row and, if it isn't 8080, enter it on the page (✏️ next to the button).

**«Not sent: no log page open»**
Open the award log and press «Connect WSJT-X». Add the missed contacts by hand or by ADIF import.

**«Refused by the site»**
The reason is written beside it. Most often: you aren't an activator of this award, the award is switched off, the other station's callsign didn't pass the check, or the computer's clock runs fast (a contact «from the future»).

**No icon in the tray (Linux)**
See [tray on GNOME](#linux).

## Uninstalling

- **Windows**: Settings → Apps → **UaHam Bridge** → Uninstall. The uninstaller stops the bridge first and removes the shortcuts and the autostart.
- **macOS**: quit the bridge, drag «UaHam Bridge» from Applications to the Trash.
- **Linux**: `sudo apt remove uaham-bridge`.

The settings file stays (in case you come back). You can delete it by hand:

| System | Settings file |
|---|---|
| Windows | `%APPDATA%\UaHam Bridge\uaham-bridge.json` |
| macOS | `~/Library/Application Support/UaHam Bridge/uaham-bridge.json` |
| Linux | `~/.config/uaham-bridge/uaham-bridge.json` |

If there is a `uaham-bridge.json` next to the program (where the Go bridge kept it), the bridge reads and writes that file instead.

## Advanced

### Ports

| Port | Protocol | What | Listens on |
|---|---|---|---|
| 2237 | UDP | WSJT-X / JTDX / WSJT-Z packets | `127.0.0.1` (or every address with «Another computer») |
| 12060 | UDP | N1MM+ Broadcast Data → Contacts | the same |
| 8080 | TCP | WebSocket for the log page, `ws://127.0.0.1:8080/ws` | `127.0.0.1` only; if taken, the next free one of 20 |
| your choice | UDP | forwarding of WSJT-X packets | sends to `127.0.0.1` |

### Command line

```
  -udp-port N         UDP port WSJT-X reports to (default 2237; 0 = any free)
  -n1mm-port N        UDP port N1MM+ broadcasts contacts to (default 12060)
  -ws-port N          port the site's log page connects to (default 8080)
  -resend 2238,2239   repeat WSJT-X packets to these local ports ("none" = off)
  -no-update-check    never ask the site for a newer version
  -update-url URL     where to look for new versions
  -minimized          start with the window hidden in the tray
  -headless           no window, no tray: write what happens to the console
  -v, -version        print the version
```

Precedence: flag → environment (`UAHAM_BRIDGE_UDP_PORT`, `UAHAM_BRIDGE_N1MM_PORT`, `UAHAM_BRIDGE_WS_PORT`, `UAHAM_BRIDGE_RESEND`, `UAHAM_BRIDGE_UPDATE_URL`) → settings file → defaults. The Go bridge 1.x flags are accepted too (`-no-browser` is ignored).

### What the bridge sends to the internet

One thing only: once a day a request to `https://uahamaward.com/api/v1/bridge/releases`, to learn whether there is a new version. No data about you. Switched off by its checkbox or by `-no-update-check`. Contacts are saved on the site by the browser, not by the bridge.

### The WebSocket protocol

For anyone writing a page or a program of their own. The bridge sends JSON messages:

```json
{"type":"hello","info":{"app":"uaham-bridge","version":"2.0.0","udpPort":2237,"n1mmPort":12060,"wsPort":8080},"timestamp":"2026-12-04T12:00:00Z"}
{"type":"qso_logged","id":7,"payload":{"workedCallsign":"DL1ABC","band":"20m","frequency":"14074.6","mode":"FT8","rstSent":"-10","rstRecv":"-12","workedGrid":"JO62","workedAt":"2026-12-04T12:00:15Z","activatorCallsign":"UR3PKI","rawAdif":"<call:6>DL1ABC ..."},"timestamp":"2026-12-04T12:00:16Z"}
```

The frequency is in kilohertz, as text; when the program sent none, the field is left out. `rawAdif` is empty for N1MM+, which sends no ADIF. The page answers what became of the contact, and that goes into the journal:

```json
{"type":"qso_result","id":7,"status":"saved"}
{"type":"qso_result","id":8,"status":"duplicate"}
{"type":"qso_result","id":9,"status":"failed","message":"You are not an activator of this award"}
```

A page that doesn't answer (as with the Go bridge) works too: the contact then stays «handed to the page».

## Development

Needs Rust 1.88 or newer.

```sh
cargo run                      # the window
cargo run -- -headless         # the console
cargo test                     # tests
cargo clippy --all-targets -- -D warnings
cargo test screenshots -- --ignored   # the screenshots in docs/screenshots
```

Modules: `wsjtx.rs` and `n1mm.rs` read packets, `qso.rs` builds a contact, `engine.rs` holds the sockets, the state and the journal, `gui.rs` and `tray.rs` show all that, `update.rs` updates.

### Releasing

A release is a version bump in `Cargo.toml` together with `docs/release-notes.md` (sections `# Українська` and `# English`, mentioning the new version number). When CI passes on `main` with a version that has no tag yet:

1. [`release.yml`](.github/workflows/release.yml) publishes on GitHub the very files CI built and tested: the Windows installers, `.deb`, `.dmg`, the bare programs, `SHA256SUMS` and `manifest.json` (written by [`packaging/manifest.py`](packaging/manifest.py)).
2. That is all. The site reads `manifest.json` of the latest release: its download page links to the files of this release, and running bridges see the new version within the site's cache time, about ten minutes. Nothing is copied to the site.

## License

[MIT](LICENSE) © 2026 Petro Ostapuk (UR3PKI)
