use super::*;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "UPPERCASE")]
pub enum ProxyType {
    #[default]
    System,
    None,
    Socks5,
    Http,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct ProxySettings {
    #[serde(rename = "type")]
    pub kind: ProxyType,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub password: String,
}

impl Default for ProxySettings {
    fn default() -> Self {
        Self {
            kind: ProxyType::System,
            address: String::new(),
            port: 1080,
            username: String::new(),
            password: String::new(),
        }
    }
}

/// Size of the game window. Minecraft decides unless `custom` or `fullscreen` is set.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(default)]
pub struct GameWindow {
    pub custom: bool,
    pub width: u32,
    pub height: u32,
    pub fullscreen: bool,
}

impl Default for GameWindow {
    fn default() -> Self {
        Self { custom: false, width: 854, height: 480, fullscreen: false }
    }
}

/// Commands run around the game.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Commands {
    pub pre_launch: String,
    /// Program that starts Java, such as a performance overlay.
    pub wrapper: String,
    pub post_exit: String,
}

/// What the launcher does around a game session.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Behaviour {
    pub minimize_on_launch: bool,
    pub close_on_quit: bool,
    pub show_console_on_launch: bool,
    pub show_console_on_crash: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Memory {
    pub min: u32,
    pub max: u32,
}

/// Per-instance replacements for global settings; `None` means use the global value.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Overrides {
    pub memory: Option<Memory>,
    pub java_args: Option<String>,
    pub window: Option<GameWindow>,
    pub behaviour: Option<Behaviour>,
    pub commands: Option<Commands>,
    pub env_vars: Option<String>,
    /// Username to play with; empty uses the default account.
    pub account: String,
    /// Server to join as soon as the game starts.
    pub join_server: String,
}

/// Order of instances inside each group.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub enum SortBy {
    #[default]
    Name,
    LastPlayed,
    Playtime,
}

/// How the toolbar and sidebar icons are drawn.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub enum IconStyle {
    #[default]
    Outline,
    Tiles,
    Mono,
}

/// Size of the squares in the instance grid.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub enum TileSize {
    Small,
    #[default]
    Medium,
    Large,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub theme: String,
    pub start_minimized: bool,
    pub close_on_quit: bool,
    pub show_console_on_launch: bool,
    pub show_console_on_crash: bool,
    pub proxy: ProxySettings,
    #[serde(rename = "memoryMB")]
    pub memory_mb: u32,
    pub custom_java_args: String,
    pub default_java_path: String,
    #[serde(rename = "minMemoryMB")]
    pub min_memory_mb: u32,
    pub minimize_on_launch: bool,
    pub window: GameWindow,
    pub commands: Commands,
    /// One NAME=value pair per line.
    pub env_vars: String,
    pub check_updates: bool,
    /// A version the user chose not to be asked about again.
    pub skipped_version: String,
    pub sort_by: SortBy,
    /// Zoom of the whole interface; 1.0 is normal.
    pub ui_scale: f32,
    pub show_playtime: bool,
    pub default_loader: Loader,
    /// `#rrggbb`, or empty for the theme's own colour.
    pub accent: String,
    pub background: String,
    pub icon_style: IconStyle,
    pub tile_size: TileSize,
    /// Icon of instances that have none of their own.
    pub default_icon: String,
}

impl Settings {
    /// The interface scale, kept within a usable range even if the file was edited.
    pub fn zoom(&self) -> f32 {
        if self.ui_scale.is_finite() { self.ui_scale.clamp(0.8, 1.5) } else { 1.0 }
    }

    pub fn behaviour(&self) -> Behaviour {
        Behaviour {
            minimize_on_launch: self.minimize_on_launch,
            close_on_quit: self.close_on_quit,
            show_console_on_launch: self.show_console_on_launch,
            show_console_on_crash: self.show_console_on_crash,
        }
    }

    /// The settings an instance actually launches with.
    pub fn for_instance(&self, o: &Overrides) -> Settings {
        let mut s = self.clone();
        if let Some(m) = o.memory {
            (s.min_memory_mb, s.memory_mb) = (m.min, m.max);
        }
        if let Some(args) = &o.java_args {
            s.custom_java_args = args.clone();
        }
        if let Some(window) = o.window {
            s.window = window;
        }
        if let Some(b) = o.behaviour {
            s.minimize_on_launch = b.minimize_on_launch;
            s.close_on_quit = b.close_on_quit;
            s.show_console_on_launch = b.show_console_on_launch;
            s.show_console_on_crash = b.show_console_on_crash;
        }
        if let Some(commands) = &o.commands {
            s.commands = commands.clone();
        }
        if let Some(env) = &o.env_vars {
            s.env_vars = env.clone();
        }
        s
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "dark".into(),
            start_minimized: false,
            close_on_quit: false,
            show_console_on_launch: false,
            show_console_on_crash: true,
            proxy: ProxySettings::default(),
            memory_mb: 4096,
            custom_java_args: String::new(),
            default_java_path: String::new(),
            min_memory_mb: 512,
            minimize_on_launch: false,
            window: GameWindow::default(),
            commands: Commands::default(),
            env_vars: String::new(),
            check_updates: true,
            skipped_version: String::new(),
            sort_by: SortBy::Name,
            ui_scale: 1.0,
            show_playtime: true,
            default_loader: Loader::None,
            accent: String::new(),
            background: String::new(),
            icon_style: IconStyle::Outline,
            tile_size: TileSize::Medium,
            default_icon: "grass".into(),
        }
    }
}

pub fn load_settings() -> Settings {
    read_json(&launcher_dir().join("settings.json")).unwrap_or_default()
}

pub fn save_settings(settings: &Settings) -> io::Result<()> {
    write_json(&launcher_dir().join("settings.json"), settings)
}
