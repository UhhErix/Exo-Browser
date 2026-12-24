# Developing Exo Browser

The [README](../README.md) has the main build and test commands. This page has the rest. Run every command from the repository root.

## The build script

`tools/cargo.ps1` runs one build at a time, at a lower priority. It puts the output in `.cargo-target`.

- `EXO_JOBS` sets the number of build jobs.
- `EXO_LIGHT=1` uses a second output folder for crates that don't use Rune, such as `exo-webview`, `exo-shield` and `exo-import`. Leave it unset for the browser.

The Rune revision is set in `Cargo.toml`. For a release build:

```powershell
pwsh -NoProfile -File tools/cargo.ps1 build --release -p exo-browser -p exo-agent
```

## Data folder

The browser keeps its data in `%LOCALAPPDATA%\ExoBrowser`. To use another folder, set `EXO_BROWSER_DATA` to a full path before you start `exo-browser` or `exo-agent`. Set the same folder for both.

The folder holds `settings.json`, `session.json`, `exo.sqlite`, `Engine\`, `Shield\` and the agent permissions. It includes sign-ins, so never share it.

## More tests

These two need Node.js:

```powershell
pwsh -NoProfile -File tools/cargo.ps1 test -p exo-scripts -- --ignored
pwsh -NoProfile -File tools/cargo.ps1 test -p exo-browser agent_outline_with_node -- --ignored
```

`tools/test-agent-input.cjs` checks agent input in a real browser. It serves its test pages from your own PC.

1. Set `EXO_BROWSER_DATA` to a new folder under the Windows temporary folder. Don't name it `ExoBrowser`.
2. Start your release build and maximize it. Turn on agents and pair one named `Coding agent`. Close its pages and leave the browser open.
3. In the same terminal, run `node tools/test-agent-input.cjs`. For a debug build, add the path to its `exo-agent.exe`.

## Setup

Setup needs [NSIS](https://nsis.sourceforge.io).

```powershell
pwsh -NoProfile -File tools/Build-Setup.ps1          # writes artifacts\ExoBrowser-Setup.exe
pwsh -NoProfile -File tools/install.ps1              # builds Setup and runs it
pwsh -NoProfile -File tools/install.ps1 -NoBuild     # uses the last release build
pwsh -NoProfile -File tools/install.ps1 -Uninstall   # keeps your browsing data
```

`install.ps1` replaces an installed Exo Browser. You can try Setup without touching it by using a test folder. Set `EXO_BROWSER_DATA` first, because Setup opens the browser:

```powershell
pwsh -NoProfile -File tools/Build-Setup.ps1 -TestRoot "$env:TEMP\exo-setup-test"
```

Setup installs to `%LOCALAPPDATA%\ExoBrowser\app`, for the current Windows user. It checks the new files against a SHA-256 list. Then it swaps the whole folder. If that fails, it puts the old version back.

To check the icons in the built programs:

```powershell
./crates/exo-kit/tools/Test-AppIcons.ps1 -Icon crates/exo-browser/assets/exo-browser.ico -Binary .cargo-target/release/exo-browser.exe, artifacts/ExoBrowser-Setup.exe
```

## Updates

Only the installed copy updates itself. It asks `updates.getexo.app` for a new version one minute after it starts. After that, it asks every six hours. It keeps a downloaded Setup only if the size and SHA-256 match the release. The update installs when you close the browser, or when you choose **Restart to update** in the menu. The code is in `crates/exo-browser/src/update.rs`.

## Code map

| Crate | What it does |
|---|---|
| `exo-browser` | The app: window, tabs, spaces, search, settings, updates and the agent host |
| `exo-webview` | WebView2 pages, input, events, downloads and permissions |
| `exo-scripts` | Scripts for pages, such as reading mode and floating video |
| `exo-shield` | Blocking and hiding parts of pages |
| `exo-store` | History, bookmarks, downloads and address suggestions, in SQLite |
| `exo-url` | Shared URL handling |
| `exo-import` | Reads other browsers' profiles |
| `exo-agent` | The command-line tool for coding agents |
| `exo-browser-setup` | Exo Browser's Setup |
| `exo-kit`, `exo-setup`, `exo-handover` | Shared with Exo Launcher: controls and icons, the Setup window, and the picture shown during an update |

Change the shared crates in [Exo Launcher](https://github.com/UhhErix/Exo-Launcher) first. `node tools/sync-exo-kit.mjs <Exo Launcher checkout>` lists what differs.

Don't run `cargo fmt` on this repository.
