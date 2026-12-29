# Contributing to GreenLauncher

Bug reports, ideas and pull requests are welcome.

## Reporting a bug

Open an [issue](../../issues) with:

- what you did, what you expected and what happened
- your Windows version and the instance's Minecraft version and loader
- the log from the Console window, if a game failed to launch

Check the log for your username, file paths and proxy details before posting it.

## Building

You need a stable [Rust toolchain](https://rustup.rs). On Windows, rustup also asks for the Visual Studio C++ build tools.

```bash
git clone https://github.com/ObvGreen1/GreenLauncher.git
cd GreenLauncher
cargo run              # debug build
cargo test             # tests
cargo build --release  # target/release/GreenLauncher.exe
```

To keep your real instances safe while testing, point the launcher at another data folder (PowerShell):

```powershell
$env:GREENLAUNCHER_DIR = "$env:TEMP\greenlauncher-dev"
cargo run
```

## Project layout

The launcher is written in Rust with [egui](https://github.com/emilk/egui).

| File | What it holds |
| --- | --- |
| `src/main.rs` | Entry point and window setup |
| `src/ui.rs` | Main window, dialogs and console |
| `src/ui/` | Instance window, download screen and settings |
| `src/icons.rs` | Background image loading |
| `src/widgets.rs` | Instance tiles, icons and toolbar buttons |
| `src/theme.rs` | OLED, Graphite and Light palettes |
| `src/data.rs` | Settings, accounts and instances on disk |
| `src/game.rs` | Game, Java and mod loader downloads |
| `src/launch.rs` | Launching and desktop shortcuts |
| `src/modrinth.rs` | Modrinth search and install |
| `src/net.rs` | HTTP, retries and proxy support |
| `src/forge.rs` | Forge installation |
| `src/folders.rs` | Chosen instance folders and importing |
| `src/update.rs` | In-app updates from GitHub releases |
| `assets/` | App icon and the script that draws it |

`src/main/`, `src/test/` and the Gradle files are left over from the earlier Java version. They are ignored by git and are not part of the repository; new work goes into the Rust code.

Larger files have a folder of the same name beside them (`src/data/`, `src/ui/editor/` and so on). Keep each file under 500 lines.

## Pull requests

1. Fork the repository and create a branch.
2. Make one focused change.
3. Run `cargo test` and check that `cargo build` adds no warnings.
4. Do not commit anything from `target/`.
5. Open a pull request that says what changed and why. Add a screenshot for UI changes.

Keep the OLED theme true black, and check new UI in the other themes too.

## Releasing (maintainers)

1. Add the changes to `CHANGELOGS.md`, set the new version in `Cargo.toml`, run `cargo build`, and commit `Cargo.toml` and `Cargo.lock`.
2. Tag that commit and push the tag, for example `git tag v1.0.1` then `git push origin v1.0.1`.

GitHub Actions tests, builds and publishes the Windows release.

## License

Contributions are released under the [MIT License](LICENSE).
