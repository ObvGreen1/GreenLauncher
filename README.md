# GreenLauncher

A lightweight Minecraft launcher written in Rust, with a true-black OLED theme. It manages multiple instances, downloads game files and Java runtimes, and launches with Fabric or Forge.

Not affiliated with Mojang or Microsoft. Minecraft is a trademark of Mojang AB.

## Features

- Instance grid with collapsible groups and search
- Independent versions, mods and saves for every instance
- Fabric and Forge loader support
- Modrinth search and install for mods, resource packs and shaders
- Automatic Java runtime download
- Offline accounts
- OLED, Graphite and Light themes
- Memory, Java and SOCKS5 / HTTP proxy settings
- Desktop shortcuts that launch an instance directly

## Download

Get `GreenLauncher.exe` from the [latest release](../../releases/latest) and run it. There is nothing to install. The release also has a zip that includes the license.

GreenLauncher needs 64-bit Windows 10 or newer. The exe is unsigned, so Windows SmartScreen may warn on first run: choose **More info**, then **Run anyway**.

Offline accounts only work on servers with `online-mode=false`. Microsoft login is not supported yet.

## Where your data lives

Everything is stored in `%APPDATA%\GreenLauncher`, separate from the exe:

```
%APPDATA%\GreenLauncher\
├── accounts.json       account list
├── settings.json       preferences
├── instances\          one folder per instance
│   └── <id>\
│       ├── instance.json
│       └── minecraft\  mods, saves, resource packs, shader packs
└── runtimes\           downloaded Java runtimes
```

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
