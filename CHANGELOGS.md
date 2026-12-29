# Changelog

All notable changes to GreenLauncher. Downloads are on the [releases page](../../releases).

## 1.5.1 - 2026-12-29

### Added
- The window title shows the version.
- A bar above the status bar offers the update while the launcher is out of date.

## 1.5.0 - 2026-12-29

### Added
- Choose another folder for an instance's mods, resource packs, shader packs, worlds or screenshots.
- Import everything inside a folder into any of those.
- Importing mods can also bring their config folder, optionally replacing yours with a backup.

### Changed
- Game assets are shared between instances, so they download only once. Existing files are reused.
- Buttons and other controls have outlines.
- Errors block the window until acknowledged.
- Opening an already open window brings it to the front.
- Source files are split into modules, each under 500 lines.

### Fixed
- Downloads are retried and verified, and use the Windows TLS stack, fixing "peer closed connection" errors.
- Forge installs for 1.7.10 through 1.20.x, which failed before.
- Missing sounds on very old versions.
- Log4Shell hardening for old versions, and very long command lines.
- A clear message when a custom Java path is the wrong version.

## 1.4.0 - 2026-12-27

### Added
- Instance icons: 12 built-in pixel icons, letter tiles or your own image.
- Instance renaming, which also renames the instance folder.
- Icon styles for the toolbar and sidebars: outline, colourful tiles and monochrome.
- Custom accent and background colours, with ready-made accent swatches and live preview.
- Small, medium and large icons in the instance grid, and a default instance icon.
- Sorting instances by name, last played or playtime.
- Interface scale from 80% to 150%.
- Option to hide playtime.
- Default mod loader for new instances.
- This changelog.

### Fixed
- Tests no longer write into the real launcher folder.

## 1.3.0 - 2026-12-27

### Changed
- Faster loading: web responses, mod identification, version files and folder listings are cached.
- "Check for updates now" always asks GitHub rather than using the cache.
- The unused Java sources and build files were removed from the repository.

## 1.2.0 - 2026-12-27

### Added
- A separate instance window with pages for the log, version, mods, resource packs, shader packs, notes, worlds, screenshots, settings and other logs.
- Modrinth browser that shows results straight away, with icons, descriptions, sorting, version picking and required dependencies.
- Installed file list with enable, disable, update, change version, add and remove.
- Per-instance settings for memory, Java, window size, account, auto-join server, launcher behaviour, commands and environment variables.
- Global window size, fullscreen, minimum memory, minimize on launch, commands and environment variables.
- Settings in its own window with an icon sidebar, including account management.
- One-click updates from inside the launcher.
- An app icon for the window, taskbar and exe.

### Fixed
- Disabled buttons and empty checkboxes were invisible on the OLED theme.
- The settings window stretched past the screen.

## 1.1.0 - 2026-12-26

### Added
- Choose where launcher data is stored, and move existing data there.

### Changed
- Instance folders are named after the instance instead of a long ID.
- New instances are named after the chosen version.

## 1.0.0 - 2026-12-26

### Added
- First release of the launcher, rewritten in Rust with a true-black OLED theme.
- Instance grid with collapsible groups, a toolbar, a side panel and playtime tracking.
- Fabric and Forge, Modrinth downloads, automatic Java, offline accounts and desktop shortcuts.
- Contributing guide and automated Windows releases.

## Before 1.0.0

The first version was written in Java with a JavaFX interface. It was never published as a release.
