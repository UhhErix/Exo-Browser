# Exo Browser

<img src="docs/media/logo.png" alt="Exo Browser icon" width="96" align="right">

Exo Browser is a native Windows 11 browser with tabs in a side column. Rune draws the shell,
WebView2 renders pages, and the interface is pure AMOLED black (`#000000`) with white type and
thin borders.

**Not out yet.** The installer will be at [getexo.app/download](https://getexo.app/download) ·
**Website:** [getexo.app](https://getexo.app) ·
**Discord:** [discord.gg/44mXWhaHP4](https://discord.gg/44mXWhaHP4)

**Exo suite:** [Exo Launcher](https://github.com/UhhErix/Exo-Launcher) ·
[Exo Cinema](https://github.com/UhhErix/Exo-Cinema) ·
[Exo Browser](https://github.com/UhhErix/Exo-Browser)

![Exo Browser new tab](docs/media/browser.jpg)

![Split view](docs/media/split.jpg)

![Quiet mode](docs/media/quiet.jpg)

## Get around

- **New tab** shows local time, today's date and a colour-coded strip of today's visits.
  Hover a tick for details. Click to open a page, or middle-click to open it in the background.
  A private new tab omits browsing activity.
- **Ctrl+K** searches tabs, spaces, bookmarks, history and commands locally. Type `@` for tabs,
  `#` for spaces or `>` for commands, or cycle filters with Tab and Shift+Tab. **Ctrl+Shift+K**
  starts in commands. Private search leaves out regular browsing data.
- **Ctrl+L** goes to the address field. Choose a search engine in Settings, or use a shortcut
  such as `!mdn fetch`, `webview2 !gh` or `!w`. A shortcut on its own opens the site.
- **Right-click a link → Preview link** opens a live page above its source. Esc dismisses it.
  **Open in tab** or Ctrl+Enter keeps the page and its navigation history.
- **Right-click a tab → Show beside the current tab** for split view. Drag tabs to reorder
  them. Ctrl+Tab moves through recently used tabs in this space; Ctrl+PgDn follows column order.
- **Quiet mode** gives the page the window. Move to the top edge for the bar, or the left
  edge for the column and bar. Ctrl+L brings the address field back.
- **Ctrl+J** lists downloads. Pause, resume or cancel a transfer in progress. Exo never opens a
  downloaded file: pressing a finished download selects it in Explorer, after checking it is
  still the file that was saved. Choose where files go in **Settings → Downloads**.
- **Ctrl+Shift+H** picks something to hide on a site. Check the preview before saving.
  Esc cancels. The shield also blocks ads and trackers, with exceptions for individual sites.

## Bring a browser over

On a first start the empty new tab offers the browser you used last: **Bring it all** brings
everything from it, **Not now** stops the offer. To find it, Exo looks at when each browser's
profile on this PC was last written; nothing is read from them until you choose. Any time
after, open **Settings → Import** and choose a profile. Sources include Chrome, Edge, Brave,
Vivaldi, Opera, Helium, Firefox, Zen and Arc. Exo reads supported bookmarks, history,
sign-ins, saved passwords and extensions. Arc's sidebar can also supply spaces and pins.
If the source browser holds its sign-ins open, Exo offers a separate action to close it
briefly, bring the sign-ins over and reopen it. Save work there first. Private windows
won't return, and windows from other profiles may stay closed.

Some sign-ins are sealed to the source application or device, and websites can require a new
login. The import summary reports what came over. Restart when prompted to apply extensions
or pending passwords. Removing an extension also takes effect on restart.

## Default shortcuts

Open **Settings → Keyboard shortcuts** to change supported bindings, check conflicts or
restore defaults. Editing keys, native shortcuts and the emergency stop are protected.

| Action | Keys |
|---|---|
| New tab · private tab · close · reopen | Ctrl+T or Ctrl+N · Ctrl+Shift+N · Ctrl+W · Ctrl+Shift+T |
| Previous activity · reverse · by position | Ctrl+Tab · Ctrl+Shift+Tab · Ctrl+PgUp/PgDn |
| First eight tabs · last tab | Ctrl+1–8 · Ctrl+9 |
| Pin · duplicate · new space | Ctrl+D · Ctrl+Shift+D · Ctrl+Shift+S |
| Address · back/forward · reload | Ctrl+L or F6 · Alt+Left/Right · Ctrl+R or F5 |
| Search Exo · commands · find on page | Ctrl+K · Ctrl+Shift+K · Ctrl+F |
| Bookmark · bookmarks · history · downloads | Ctrl+Shift+B · Ctrl+Shift+O · Ctrl+H · Ctrl+J |
| Reading mode · float video · hide an element | F9 · Ctrl+Shift+P · Ctrl+Shift+H |
| Zoom in/out/reset · print · developer tools | Ctrl+Plus/Minus/0 · Ctrl+P · F12 |
| Quiet · fold column · full screen | Ctrl+Shift+Q · Ctrl+B · F11 |
| Settings · clear browsing data | Ctrl+, · Ctrl+Shift+Delete |
| Stop all agent runs, including in full screen | Ctrl+Shift+X |

## Coding agents

Agent access starts off. Enable **Settings → Agents → Let coding agents use Exo**. **Copy path**
gives you the companion executable for your coding tool. Use a different `--as NAME` for each
integration. Exo asks before granting signed-in access.

Agents get their own muted pages outside the visible tab list. They share regular site sign-ins
and can act on your accounts. They cannot attach to your tabs or use your private profile.
The working indicator opens agent settings. Stop a tool and close its pages, or revoke its
access there. **Ctrl+Shift+X** stops all current runs.

Use `exo-agent help` for pairing, filtered outlines (`--match`, `--budget`), batching,
wait options and privacy limits.

## Build and check

Use PowerShell 7, Rust for Windows MSVC, the Windows SDK and WebView2. Node.js runs the
JavaScript tests. The Rune revision is pinned in `Cargo.toml`. From the repository root:

```powershell
pwsh -NoProfile -File tools/cargo.ps1 build -p exo-browser -p exo-agent
pwsh -NoProfile -File tools/cargo.ps1 build --release -p exo-browser -p exo-agent
pwsh -NoProfile -File tools/cargo.ps1 clippy --workspace --all-targets -- -D warnings
pwsh -NoProfile -File tools/cargo.ps1 test --workspace
pwsh -NoProfile -File tools/cargo.ps1 test -p exo-scripts -- --ignored
pwsh -NoProfile -File tools/cargo.ps1 test -p exo-browser agent_outline_with_node -- --ignored
pwsh -NoProfile -File tools/cargo.ps1 test -p exo-browser busy_new_tab -- --ignored --nocapture
```

`tools/cargo.ps1` serializes builds, runs at Idle priority and uses `.cargo-target` in the
development checkout. `EXO_LIGHT=1` selects a separate target for crates that do not use Rune.
Leave it unset for the browser.

Profile data defaults to `%LOCALAPPDATA%\ExoBrowser`. Set `EXO_BROWSER_DATA` to an absolute
scratch directory before launching either executable to isolate a test session. It selects the
profile, single-instance name and local agent connection. The profile includes `settings.json`,
`session.json`, `exo.sqlite`, `Engine\`, `Shield\` and any agent permissions. Keep it private.

Run the optional live input check on a maximized development build using a separate
absolute `EXO_BROWSER_DATA` folder under the Windows temporary directory. In that profile,
enable agents, pair `Coding agent`, close its pages and leave Exo running. In the same
environment run `node tools/test-agent-input.cjs`. For a debug build, pass the path to
the matching `exo-agent.exe`. This check uses an ephemeral loopback site. It exercises
real WebView2 input, first-paint timing, repeated fills, keyboard navigation, frame
redirects and stale refs. It refuses the default profile and requires an existing pairing.

## Install for the current Windows user

```powershell
pwsh -NoProfile -File tools/Build-Setup.ps1             # artifacts\ExoBrowser-Setup.exe
pwsh -NoProfile -File tools/install.ps1                 # build Setup and run it
pwsh -NoProfile -File tools/install.ps1 -NoBuild        # use the existing release pair instead
pwsh -NoProfile -File tools/install.ps1 -Uninstall      # keep browsing data
```

Exo Browser Setup is the same window as Exo Launcher's and Exo Cinema's (crate `exo-setup`, taken
verbatim from Exo Launcher; `node tools/sync-exo-kit.mjs <launcher-checkout>` checks it with the
kit). It installs at once, for the current user, no admin: `%LOCALAPPDATA%\ExoBrowser\app`, beside
the browsing data in `%LOCALAPPDATA%\ExoBrowser`, which updates never touch. Its engine
(`tools/ExoBrowser.nsi`) stages both executables, checks them against the payload's SHA-256
manifest and swaps the folder whole, putting the previous version back if that fails. It registers
the browser with Windows (Default apps offers it; only you make it the default) and adds a Start
menu entry, an optional desktop shortcut and an entry in Settings > Apps. An install from before
Setup (`%LOCALAPPDATA%\Programs\Exo Browser`) is closed, replaced and removed.

During an update Setup asks the browser window to close, as its close button does. A browser that
won't close (a dialog is open) is never forced; nothing changes and Setup says so. The uninstall
asks once and can take the browsing data too. `-Quiet` runs either without the window.

### Updates

The installed copy updates itself from Exo's update address, `updates.getexo.app/v1/browser`
(`src/update.rs`), and asks nothing else. A minute after it starts and every six hours it reads
the newest release. A newer one's Setup is downloaded into `%LOCALAPPDATA%\ExoBrowser\updates`
and kept only when its size and SHA-256 are the ones the release names and it describes itself as
Exo Browser Setup. It then installs, without a window, once you close Exo Browser; "Restart to
update" in the menu (and in Settings > About) installs it now, under a picture of the window, and
the new version opens in its place. An update waiting a day puts a dot on the menu button. The
request carries the browser's version in its user agent and nothing about you; the address sees
your IP while it answers. A copy run from anywhere else (a build, a test) never updates itself.

A release goes up with Exo Launcher's `cloud/updates/publish-release.ps1 -App browser -Tag vX.Y.Z
-Dir artifacts`: `tools/Build-Setup.ps1` writes Setup, its `.sha256` and `whats-new.json` (from the
one beside `Cargo.toml`, when it is for the workspace version) into `artifacts`.

`tools/Build-Setup.ps1 -TestRoot <folder>` builds a Setup that installs only under that folder,
with its own shortcut and Apps entry, and leaves Windows' browser registration and the real install
alone. Run it with `EXO_BROWSER_DATA` set to a scratch folder so the browser it opens uses a test
profile.

## Code map

| Crate | Responsibility |
|---|---|
| `exo-browser` | Windows shell, spaces, tabs, search, previews, shortcuts, Settings, recovery and agent host |
| `exo-webview` | WebView2 controllers, native windows, input, events and site permissions |
| `exo-scripts` | Page styling, reading mode and document keyboard handling |
| `exo-shield` | Request blocking with adblock-rust, cosmetic rules and element picking |
| `exo-store` | SQLite history, bookmarks, downloads and address suggestions |
| `exo-url` | URL handling shared across the app, store and engine |
| `exo-import` | Browser profile readers, sign-ins and Arc sidebar data |
| `exo-kit` | Exo typography, icons, controls and motion for Rune |
| `exo-agent` | Companion CLI, integration names, local pipe name and message limits |
| `exo-setup` | Exo's setup window (install, update, uninstall), the same in all three apps; taken verbatim from Exo Launcher |
| `exo-browser-setup` | Exo Browser Setup: the setup window told about Exo Browser (`ExoSetup.exe`) |

Browser shares the pure black background, white type, thin borders and opaque hover
states of Launcher and Cinema. Site icons, artwork and workspace colours supply the
accents. Each WebView2 page owns a child window. Menus cover a still of the page,
and picture-in-picture uses Chromium's native window.

### App icons

Run `npm ci --prefix tools` once and `node tools/make-logo.mjs` to generate Browser's
Windows, setup and in-app icons from the shared Exo artwork. Run
`node tools/make-logo.mjs --check` to verify the 21 Windows image sizes and the
generated assets without writing files. After building Setup, use PowerShell to
check the icon in the browser and installer executables.

```powershell
./crates/exo-kit/tools/Test-AppIcons.ps1 -Icon crates/exo-browser/assets/exo-browser.ico -Binary .cargo-target/release/exo-browser.exe, artifacts/ExoBrowser-Setup.exe
```
