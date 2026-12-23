# Vigie

A small native macOS app, written in Rust, that shows the dev servers running on
your Mac, opens them and stops them. It lives in the menu bar and in a window.

**[vigie.toevenstay.com](https://vigie.toevenstay.com/en/)** · [Français](README.fr.md)

## Install

Requires an Apple Silicon Mac with macOS 14.4 or later.

```sh
curl -fsSL https://vigie.toevenstay.com/install.sh | sh
```

Or download [Vigie.dmg](https://github.com/ToEvenStay/vigie/releases/latest/download/Vigie.dmg)
and drag Vigie to Applications. The app is not signed with a paid Apple developer
account, so macOS blocks the first launch of a copy downloaded in a browser: allow
it in System Settings, Privacy & Security, "Open Anyway".

## What it does

- **See**: project, framework, Git branch, port and uptime of each server.
- **Open**: the right address in your browser, http or https. Copy it, or open the project folder.
- **Stop**: the server, its children and whatever launched it (`npm run dev`, a
  supervisor), so it does not come straight back. Never your terminal, editor or coding agent.
  If one launcher runs several servers (`turbo dev`), only the one you picked stops.
  Servers get 3 seconds to shut down cleanly before being forced.
- **Terminal**: `/Applications/Vigie.app/Contents/MacOS/vigie --list`

No account, no analytics. Vigie only contacts your own servers, when you open or
copy an address.

## What is listed

Processes you own that listen on TCP and are either a common runtime (Node, Bun,
Deno, Python, Ruby, PHP, Java…), a known database, or a binary started from a
project folder. macOS apps, coding agents and `adb` are left out. The lists are at
the top of [`src/scan.rs`](src/scan.rs); additions are welcome.

Docker containers and servers started with `sudo` are not shown.

## Build

    ./paquet/creer-app.sh     # dist/Vigie.app and dist/Vigie.dmg
    cargo test

You need [Rust](https://rustup.rs) and the Xcode command line tools. Code comments are in French.

| File | Role |
| --- | --- |
| `src/sys.rs` | Reads processes and ports (libproc, sysctl) |
| `src/scan.rs` | Recognizes, groups and names servers |
| `src/actions.rs` | Stops servers, finds the URL, opens it |
| `src/app.rs`, `menu.rs`, `window.rs` | AppKit interface |
| `src/lang.rs`, `login.rs` | French and English, open at login |
| `site/` | The website, a static Cloudflare Worker |

## License

[MIT](LICENSE)
