# Popit

![Popit icon](assets/icon.svg)

A small app drawer for the Windows taskbar. Pin it, click it, and a rounded grid of your apps pops up right above the click. Click an app to launch it; the drawer hides.

![The Popit drawer on a dark panel: two rows of app tiles, with the Tools folder open and its five apps in a panel under the row.](assets/drawer.png)

> [!NOTE]
> Early (v0.1.6), one maintainer. The exe is not code-signed yet, so Windows SmartScreen warns on first run.
> Windows only. Developed on Windows 11; Windows 10 is untested. MIT licensed.

Windows gives you two ways to launch an app: a taskbar pin, which takes one slot per app, and the Start menu, which lists everything installed. Popit sits between them: one taskbar icon that opens only the apps you chose, grouped in folders, with a radial for the few you reach for all day.

Popit is one exe, with no installer and no account. It stays running in the background, so the drawer is already loaded when you click. It makes no network request except the optional [update check](#updates), and its settings live in one TOML file you can edit by hand. The drawer holds only the apps you add. It does not search or index files and does not replace the Start menu, so use the Start menu for search.

## Install

Download `popit.exe` from the [latest release](https://github.com/NickoGNS/popit/releases/latest). The exe is not code-signed yet, so SmartScreen warns on first run: choose **More info** → **Run anyway**. Compare its SHA-256 with `popit.exe.sha256` from the same release if you want to check the download.

Or build it yourself. You need stable Rust with the MSVC toolchain (`Cargo.toml` declares 1.89 as the minimum, but CI builds on the latest stable, so older versions are untested):

```
cargo build --release --locked
```

Then:

1. Put `popit.exe` (or `target\release\popit.exe` if you built it) somewhere permanent, e.g. `%LOCALAPPDATA%\Programs\Popit\`.
2. Right-click `popit.exe` in Explorer → **Show more options** → **Pin to taskbar** (Windows 11; Windows 10 lists **Pin to taskbar** directly). The drawer has no taskbar button of its own, so pin the file.
3. Click the pinned icon. The first click starts Popit and opens the drawer; later clicks toggle it.

Popit stays running in the background. Quit it from **Settings → Quit Popit**.

## Use

### Drawer

- Click an app to launch it. Esc or clicking elsewhere hides the drawer. With more apps than fit on the screen, the grid scrolls with the mouse wheel.
- Right-click an app (drawer or Settings) for its action list. Esc or the back arrow closes the list.
  - **Rename** takes typed text: Enter saves, Esc cancels.
  - **Folder…** takes a folder name, typed the same way (Enter saves, Esc cancels). Apps sharing a name sit in one folder tile; an empty name takes the app out.
  - **Pin to radial** shows the app as a wedge in the [radial selector](#radial-selector).
  - **Open file location** selects the app in Explorer (a shortcut resolves to the file it points at).
  - **More options** opens Windows' own right-click menu for the app, with whatever your shell extensions add.
- Keys **1** to **9** open the matching tile of the drawer, counting from the top left: an app launches, a folder opens. **Ctrl+,** opens Settings.
- Click a folder tile to open its apps in a panel under its row; click it again to close.
- Drag a tile onto another to move it there. An app dropped on a folder tile joins that folder; an app dropped on a tile inside a folder panel takes its place and its folder; a folder tile moves all its apps together. To take an app out of a folder, drop it on a loose tile. Esc during a drag puts everything back. Closing the drawer or letting go outside it keeps the new order.
- Right-click a folder tile to pin the whole folder to the radial (right-click again to unpin).

### Radial selector

![The radial selector: a wheel of eight wedges around a center hub. The Tools folder wedge is lit and its three pinned apps fan out to the left, with Registry highlighted.](assets/radial.png)

- Hold **Ctrl+Alt+Space**: the radial opens at the cursor with your pinned apps as wedges of a wheel (up to 12 wedges; a folder is one). Point at one and release the keys (or click) to launch it. Release with nothing pointed at, or press Esc, to close it.
- A pinned folder is one wedge, and all its apps fan out past the wheel: move outward and point at one, then release. An app pinned inside a folder is its own wedge as well.
- Press a wedge and drag (keys held): it lifts and follows the mouse, and the others slide aside as you cross them. The radial keeps its own order, separate from the drawer's. Dropped on a folder wedge, an app joins that folder. A click without moving still launches. Releasing the keys mid-drag drops the wedge where it is, and after a drag the keys only close the radial. Esc during a drag puts the wedges back.

### Settings

- Drop `.exe` or `.lnk` files from Explorer or the desktop onto the drawer to add them.
- The gear opens Settings: reorder or remove apps, **Add app…**, **Import taskbar pins** (adds the apps pinned to the Windows taskbar, skipping any already in the drawer), max columns, launch at login, open the config file.

## Updates

A downloaded release checks GitHub for a newer one at start and then once a day. The only request is the public list of this repository's releases, sent with the fixed User-Agent `popit-updater`; Popit adds nothing else to it (GitHub sees your IP address, as with any download). When one is found, Settings shows **Update and restart**: Popit downloads it, checks its SHA-256, swaps the exe and starts again.

- **Settings → Check for updates** turns the check off. **Include pre-releases** also offers betas (`v1.2.0-beta.1`); pre-releases are marked as such on the Releases page.
- A copy you built yourself never updates.

## Uninstall

Turn off **Launch at login** in Settings, choose **Quit Popit**, then delete `popit.exe` and the folder `%APPDATA%\Popit`. Unpin it from the taskbar if you pinned it.

## Config

`%APPDATA%\Popit\config.toml`, created on first run. Settings writes it for you; you can also edit it by hand: Popit picks the edit up the next time the drawer opens. If the file has an error, Popit shows it with a **Reload** button and never overwrites the file. Any change made in Settings rewrites the file, so comments you add by hand are not kept.

```toml
max_columns = 6         # 1–12
launch_at_login = false
check_updates = true        # release builds only
prerelease_updates = false  # also offer pre-releases
pinned_folders = ["Work"]   # optional: folders pinned to the radial
radial_order = ["folder:Work"]  # optional: wedge order, set by dragging in the radial

[[apps]]
name = "Notepad"
target = 'C:\Windows\notepad.exe'
args = 'C:\notes.txt'   # optional command-line arguments
folder = "Work"         # optional: group apps under a folder
pinned = true           # optional: show in the radial

[[apps]]
name = "Firefox"
target = 'C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Firefox.lnk'

[[apps]]
name = "Calculator"      # Store apps: shell:AppsFolder\<AppID from Get-StartApps>
target = 'shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App'

[[apps]]
name = "GitHub"
target = "https://github.com"
```

## Build

The build command is under [Install](#install). Checks, releases and the icon recipe are in [BUILDING.md](BUILDING.md).

## License

MIT, see [LICENSE](LICENSE). The licenses of the crates Popit is built from are attached to each release as `THIRD-PARTY-LICENSES.html`.

## Security

Report vulnerabilities privately: see [SECURITY.md](SECURITY.md).
