# Vigie

A small native app for macOS and Windows, written in Rust, that shows the dev
servers running on your computer, opens, stops and starts them. It lives in the menu
bar (or the notification area), out of the Dock, and in a window if you prefer.

**[vigie.toevenstay.com](https://vigie.toevenstay.com/en/)** · [Français](README.fr.md)

## Install

**macOS** 14.4 or later, Apple Silicon:

```sh
curl -fsSL https://vigie.toevenstay.com/install.sh | sh
```

Or download [Vigie.dmg](https://github.com/ToEvenStay/vigie/releases/latest/download/Vigie.dmg)
and drag Vigie to Applications. The app is not signed with a paid Apple developer
account, so macOS blocks the first launch of a copy downloaded in a browser: allow
it in System Settings, Privacy & Security, "Open Anyway".

**Windows** 10 or 11, 64-bit: run
[Vigie-Setup.exe](https://github.com/ToEvenStay/vigie/releases/latest/download/Vigie-Setup.exe).
It installs for your user, without administrator rights. It is not signed either:
if SmartScreen steps in, click "More info", then "Run anyway".

## What it does

- **See**: project, framework, Git branch, port, memory and uptime of each server.
- **Open**: the right address in your browser, http or https. Copy it, open the
  project folder, or go back to the terminal or editor it was started from.
- **Stop**: the server, its children and whatever launched it (`npm run dev`, a
  supervisor), so it does not come straight back. Never your terminal, editor or coding agent.
  If one launcher runs several servers (`turbo dev`), only the one you picked stops.
  On macOS, servers get 3 seconds to shut down cleanly before being forced. On
  Windows they are terminated at once: Ctrl+C would also reach your terminal.
- **Start**: click the star of a server to keep it at the top of the list, running or
  not, and start it again in one click. Or add a project folder: Vigie finds its usual
  command (`package.json` scripts, Django, Rails, Cargo…), which you can edit on macOS.
  It runs in that folder, in a terminal, where you can read its output. If that command
  starts several servers (`turbo dev`), each one gets its own line once they have run
  together, to start and stop it on its own.
- **Restart**: a server stopped from Vigie can be restarted with the same
  command, in a new terminal. Variables set by hand are not kept.
- **Out of the way**: on macOS, click the icon for the full list, right-click it for the
  options. Vigie only shows in the Dock if you turn that on.
- **Terminal**: `/Applications/Vigie.app/Contents/MacOS/vigie --list`, or
  `%LOCALAPPDATA%\Programs\Vigie\vigie.exe --list`

No account, no analytics. Vigie only contacts your own servers, when you open or
copy an address.

## What is listed

Processes you own that listen on TCP and are either a common runtime (Node, Bun,
Deno, Python, Ruby, PHP, Java…), a known database, or a binary started from a
project folder. Installed apps, coding agents and `adb` are left out. The lists are at
the top of [`src/scan.rs`](src/scan.rs); additions are welcome.

Docker containers, servers inside WSL, and servers started with `sudo` or as
administrator are not shown.

## Build

    cargo test
    ./paquet/creer-app.sh                       # macOS: dist/Vigie.dmg
    ./paquet/windows/creer-installateur.ps1     # Windows: dist/Vigie-Setup.exe

You need [Rust](https://rustup.rs), plus the Xcode command line tools on macOS, or
the Windows SDK and [Inno Setup 6](https://jrsoftware.org/isinfo.php) on Windows.
Code comments are in French. Every push installs and tries the Windows version on
a GitHub machine ([`essai.ps1`](paquet/windows/essai.ps1)).

| File | Role |
| --- | --- |
| `src/scan.rs` | Recognizes, groups and names servers |
| `src/launch.rs` | Commands: reads, suggests and starts them |
| `src/board.rs` | Favorites, and what the list shows |
| `src/actions.rs` | Stops servers, finds the URL |
| `src/lang.rs` | French and English |
| `src/mac/` | libproc, sysctl and AppKit |
| `src/windows/` | Win32 |
| `site/` | The website, a static Cloudflare Worker |

## License

[MIT](LICENSE)
