<p align="center"><img src="docs/media/logo.png" alt="Exo Browser logo" width="88"></p>
<h1 align="center">Exo Browser</h1>
<p align="center">A web browser for Windows that lets you choose where your tabs go.</p>
<p align="center">
  <strong>Not out yet.</strong>
  <a href="https://getexo.app/browser">See what it does</a>
  · <a href="https://discord.gg/44mXWhaHP4">Join the Discord</a>
</p>

![Two example pages side by side in Exo Browser, with the tabs in a column on the left](docs/media/split.jpg)

![The same pages in Quiet mode, filling the window](docs/media/quiet.jpg)

## What it does

- **Three layouts.** Put your tabs in a column beside the page or in a row above it. Or pick Full page, with one bar over the page.
- **Split view.** Right-click a tab and choose **Show beside the current tab**.
- **Spaces.** Keep groups of tabs apart.
- **Quiet mode.** Hide everything but the page.
- **Blocking.** It blocks ads, trackers and cookie banners. You can allow ads on a site.
- **Import.** Bring bookmarks, history and sign-ins from Chrome, Edge, Firefox, Arc and others. Passwords and extensions come too, except from Firefox, Zen, Floorp and LibreWolf. Some sites may ask you to sign in again.
- **Reading mode and floating video.** Read a page without the clutter, or keep a video on top.
- **Coding agents.** A coding agent can use its own pages in Exo, signed in as you. This is off until you turn it on.

| Keys | What they do |
|---|---|
| Ctrl+K | Search tabs and pages |
| Ctrl+L | Go to the address |
| Ctrl+Shift+A | Show all tabs |
| Ctrl+Shift+N | Open a private tab |
| Ctrl+Shift+Q | Quiet mode |
| F9 | Reading mode |
| Ctrl+Shift+P | Float the video |

## What it needs

- 64-bit Windows. It installs for your Windows user only. It doesn't need admin rights.
- The Microsoft Edge WebView2 Runtime, which shows the pages. It comes with Windows 11.

## Privacy

Exo Browser has no ads and no Exo account, and it doesn't send usage data or crash reports. Your history, bookmarks and sign-ins stay on your PC ([privacy page](https://getexo.app/privacy)).

## Build and test

The code here is older than the app described above. The newer code comes when the app is out.

You need Windows, PowerShell 7, Git, stable Rust (MSVC), the Visual Studio C++ build tools, the Windows SDK and the WebView2 Runtime. Some of the tests also need Node.js. From the repository root:

```powershell
pwsh -NoProfile -File tools/cargo.ps1 build -p exo-browser -p exo-agent
pwsh -NoProfile -File tools/cargo.ps1 clippy --workspace --all-targets -- -D warnings
pwsh -NoProfile -File tools/cargo.ps1 test --workspace
```

The programs are in `.cargo-target\debug`. Use a separate data folder when you try your build. That way it doesn't touch your real tabs and sign-ins:

```powershell
$env:EXO_BROWSER_DATA = "$env:TEMP\exo-try"
.\.cargo-target\debug\exo-browser.exe
```

[docs/DEVELOPING.md](docs/DEVELOPING.md) has the other tests, Setup, updates and the code map.

## License

Exo Browser's own code is under the [MIT license](LICENSE). Parts made by others keep their own licenses:

- [adblock](https://crates.io/crates/adblock), the blocking engine, is under the [Mozilla Public License 2.0](https://www.mozilla.org/MPL/2.0/).
- Mozilla Readability is under the [Apache License 2.0](crates/exo-scripts/src/js/LICENSE-Readability.txt).
- The fonts are under the [SIL Open Font License 1.1](crates/exo-kit/assets/fonts/OFL.txt).
- Other Rust packages keep the licenses they name.

Product names and logos belong to their owners.
