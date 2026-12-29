# GreenLauncher

A lightweight Minecraft launcher written in Rust, with a true-black OLED theme. It manages multiple instances, downloads game files and Java runtimes, and launches with Fabric or Forge.

Not affiliated with Mojang or Microsoft. Minecraft is a trademark of Mojang AB.

## Features

- Instance grid with collapsible groups and search
- Independent versions, mods and saves for every instance
- Fabric and Forge loader support
- Instance window with mods, resource packs, shaders, notes, worlds, screenshots and logs
- Built-in Modrinth browser with required-dependency handling, updates and version switching
- Enable, disable and add your own mod files
- Per-instance memory, Java, window, account, auto-join server, commands and environment variables
- Automatic Java runtime download
- Offline accounts
- OLED, Graphite and Light themes, custom accent and background colours, and three icon styles
- Built-in or custom instance icons, and instance renaming
- SOCKS5 / HTTP proxy support
- Desktop shortcuts that launch an instance directly
- Per-instance choice of where mods, packs, worlds and screenshots live, and folder import
- One-click updates from inside the launcher

## Download

Get `GreenLauncher.exe` from the [latest release](../../releases/latest) and run it. There is nothing to install. The release also has a zip that includes the license.

GreenLauncher needs 64-bit Windows 10 or newer. The exe is unsigned, so Windows SmartScreen may warn on first run: choose **More info**, then **Run anyway**.

Offline accounts only work on servers with `online-mode=false`. Microsoft login is not supported yet.

## Where your data lives

By default everything is stored in `%APPDATA%\GreenLauncher`, separate from the exe:

```
<data folder>\
├── accounts.json       account list
├── settings.json       preferences
├── instances\          one folder per instance
│   └── <instance name>\
│       ├── instance.json
│       └── minecraft\  mods, saves, resource packs, shader packs
├── game-assets\        sounds and textures, shared by all instances
├── runtimes\           downloaded Java runtimes
└── logs\               launch logs
```

In **Settings → Data folder** you can **Change...** to another folder (for example `D:\Games\GreenLauncher`), **Reset to default**, or **Open** the current folder. When changing, you can move your existing instances, runtimes, game assets, accounts, settings and logs to the new folder, or just switch to a fresh one. Moving copies and verifies every file before removing the old ones, updates saved Java paths, and leaves unrelated files in the new folder alone. Desktop shortcuts keep working because they launch by instance id.

The chosen folder is remembered in `%APPDATA%\GreenLauncher\location.json`, which stays in the default folder and is never moved. Setting `GREENLAUNCHER_DIR` overrides both the default and that pointer file.

Instance folders are named after the instance (with Windows-illegal characters, `;` and `!` replaced, and ` (2)`, ` (3)`… added for duplicates). Existing UUID folders are renamed on startup when possible; the `id` inside `instance.json` never changes.

## Building from source

With a stable [Rust toolchain](https://rustup.rs) installed:

```bash
git clone https://github.com/ObvGreen1/GreenLauncher.git
cd GreenLauncher
cargo run --release
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for the project layout, tests and release steps.

## License

MIT. See [LICENSE](LICENSE).
