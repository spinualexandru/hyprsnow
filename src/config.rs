use crate::cli::Args;
use iced::futures::channel::mpsc::{UnboundedReceiver, unbounded};
use mlua::{Lua, Value};
use notify::{Event, EventKind, RecursiveMode, Watcher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::thread;
use std::time::Duration;

/// Which layer of the desktop the snow is drawn on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnowLayer {
    Background,
    Bottom,
    Top,
    Overlay,
    Both,
}

impl std::str::FromStr for SnowLayer {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, String> {
        match name.to_ascii_lowercase().as_str() {
            "background" => Ok(Self::Background),
            "bottom" => Ok(Self::Bottom),
            "top" => Ok(Self::Top),
            "overlay" => Ok(Self::Overlay),
            "both" => Ok(Self::Both),
            other => Err(format!(
                "unknown layer '{other}', expected background, bottom, top, overlay or both"
            )),
        }
    }
}

/// Parses `#rrggbb`, `#rgb`, or the same without the `#`.
pub fn parse_color(text: &str) -> Result<[u8; 3], String> {
    let error = || format!("invalid color '{text}', expected a hex color such as #cfe8ff");
    let hex = text.trim().trim_start_matches('#');
    if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(error());
    }
    let hex: String = match hex.len() {
        3 => hex.chars().flat_map(|c| [c, c]).collect(),
        6 => hex.to_string(),
        _ => return Err(error()),
    };
    let channel = |i: usize| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).map_err(|_| error());
    Ok([channel(0)?, channel(1)?, channel(2)?])
}

#[derive(Debug, Clone, PartialEq)]
pub struct SnowConfig {
    pub intensity: u8,
    pub size_min: f32,
    pub size_max: f32,
    pub speed_min: f32,
    pub speed_max: f32,
    pub drift: f32,
    pub max_opacity: f32,
    pub image_paths: Option<Vec<String>>,
    /// Steady sideways wind in pixels per second. Positive blows to the right.
    pub wind: f32,
    /// Strength of the gusts that come and go. 0 turns them off.
    pub gusts: f32,
    /// Strength of the small eddies that make flakes wander. 0 turns them off.
    pub turbulence: f32,
    /// How strongly flakes differ by distance: size, speed, brightness and blur. 0 is flat.
    pub depth: f32,
    /// Draw flakes as clusters of crystals, and a few as six-armed stars, instead of as dots.
    pub crystals: bool,
    pub color: [u8; 3],
    /// Tallest the snow gets on a window, in pixels. 0 turns accumulation off.
    pub pile_height: f32,
    /// Seconds for lying snow to melt to about a third once it stops being fed.
    pub melt_time: f32,
    /// Let flakes land on windows. Off, they fall past them and only settle on the ground.
    pub window_collision: bool,
    /// Let the pointer push flakes around and knock snow off ledges.
    pub cursor: bool,
    pub cursor_radius: f32,
    /// Frames per second. 0 follows the monitor's refresh rate.
    pub fps: u32,
    pub layer: SnowLayer,
    /// Keep snowing over fullscreen windows.
    pub show_on_fullscreen: bool,
    /// Output names to snow on. Empty means all of them.
    pub monitors: Vec<String>,
}

impl Default for SnowConfig {
    fn default() -> Self {
        Self {
            intensity: 3,
            size_min: 2.0,
            size_max: 5.0,
            speed_min: 30.0,
            speed_max: 80.0,
            drift: 20.0,
            max_opacity: 1.0,
            image_paths: None,
            wind: 0.0,
            gusts: 1.0,
            turbulence: 1.0,
            depth: 1.0,
            crystals: true,
            color: [255, 255, 255],
            pile_height: 12.0,
            melt_time: 300.0,
            window_collision: true,
            cursor: true,
            cursor_radius: 80.0,
            fps: 60,
            layer: SnowLayer::Overlay,
            show_on_fullscreen: false,
            monitors: Vec::new(),
        }
    }
}

impl SnowConfig {
    /// Brings every value into a range the simulation can work with.
    fn sanitized(mut self) -> Self {
        let finite = |value: f32, fallback: f32| if value.is_finite() { value } else { fallback };
        let defaults = Self::default();

        self.intensity = self.intensity.clamp(1, 10);
        self.size_min = finite(self.size_min, defaults.size_min).clamp(0.3, 200.0);
        self.size_max = finite(self.size_max, defaults.size_max).clamp(0.3, 200.0);
        if self.size_min > self.size_max {
            std::mem::swap(&mut self.size_min, &mut self.size_max);
        }
        self.speed_min = finite(self.speed_min, defaults.speed_min).clamp(1.0, 5000.0);
        self.speed_max = finite(self.speed_max, defaults.speed_max).clamp(1.0, 5000.0);
        if self.speed_min > self.speed_max {
            std::mem::swap(&mut self.speed_min, &mut self.speed_max);
        }
        self.drift = finite(self.drift, defaults.drift).clamp(0.0, 1000.0);
        self.max_opacity = finite(self.max_opacity, defaults.max_opacity).clamp(0.0, 1.0);
        self.wind = finite(self.wind, defaults.wind).clamp(-2000.0, 2000.0);
        self.gusts = finite(self.gusts, defaults.gusts).clamp(0.0, 10.0);
        self.turbulence = finite(self.turbulence, defaults.turbulence).clamp(0.0, 10.0);
        self.depth = finite(self.depth, defaults.depth).clamp(0.0, 1.0);
        self.pile_height = finite(self.pile_height, defaults.pile_height).clamp(0.0, 200.0);
        self.melt_time = finite(self.melt_time, defaults.melt_time).clamp(1.0, 86_400.0);
        self.cursor_radius = finite(self.cursor_radius, defaults.cursor_radius).clamp(10.0, 1000.0);
        self.fps = self.fps.min(1000);
        let home = std::env::var("HOME").ok();
        self.image_paths = self
            .image_paths
            .filter(|paths| !paths.is_empty())
            .map(|paths| {
                paths
                    .into_iter()
                    .map(|path| expand_home(path, home.as_deref()))
                    .collect()
            });
        self
    }
}

/// Replaces a leading `~` with the home directory, as a shell would. Lua strings and quoted
/// command line arguments reach us unexpanded. `~user` and paths without a home are left alone.
fn expand_home(path: String, home: Option<&str>) -> String {
    let Some(home) = home.filter(|home| !home.is_empty()) else {
        return path;
    };
    match path.strip_prefix('~') {
        Some("") => home.to_string(),
        Some(rest) if rest.starts_with('/') => format!("{}{rest}", home.trim_end_matches('/')),
        _ => path,
    }
}

const CONFIG_FILE: &str = "hyprsnow.lua";
const LEGACY_CONFIG_FILE: &str = "hyprsnow.conf";

const KNOWN_KEYS: &[&str] = &[
    "intensity",
    "size_min",
    "size_max",
    "speed_min",
    "speed_max",
    "drift",
    "max_opacity",
    "image_paths",
    "wind",
    "gusts",
    "turbulence",
    "depth",
    "crystals",
    "color",
    "pile_height",
    "melt_time",
    "window_collision",
    "cursor",
    "cursor_radius",
    "fps",
    "layer",
    "show_on_fullscreen",
    "monitors",
];

fn config_dir() -> PathBuf {
    let config_home = std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            let home = std::env::var("HOME").unwrap_or_default();
            PathBuf::from(home).join(".config")
        });

    config_home.join("hypr")
}

fn config_path() -> PathBuf {
    config_dir().join(CONFIG_FILE)
}

/// Command line flags. They are applied on top of the file every time it is read, so a flag
/// keeps winning after a hot reload.
static OVERRIDES: OnceLock<Args> = OnceLock::new();

/// The config [`load`] returned, for the watcher to compare the first reload against.
static STARTUP: OnceLock<SnowConfig> = OnceLock::new();

/// Loads the config at startup. Falls back to defaults if the file is missing or invalid.
pub fn load(args: Args) -> SnowConfig {
    let args = OVERRIDES.get_or_init(|| args);
    let path = config_path();

    let mut config = if path.exists() {
        load_config_file(&path).unwrap_or_else(|e| {
            eprintln!("hyprsnow: {e}");
            eprintln!("hyprsnow: Using default config");
            SnowConfig::default()
        })
    } else {
        let legacy = config_dir().join(LEGACY_CONFIG_FILE);
        if legacy.exists() {
            eprintln!(
                "hyprsnow: {} is no longer read, move your settings to {} (see README)",
                legacy.display(),
                path.display()
            );
        }
        SnowConfig::default()
    };

    apply_cli_overrides(&mut config, args);
    warn_about_missing_images(&config);
    let _ = STARTUP.set(config.clone());
    config
}

fn warn_about_missing_images(config: &SnowConfig) {
    for path in config.image_paths.iter().flatten() {
        if !Path::new(path).is_file() {
            eprintln!("hyprsnow: Image '{path}' does not exist, those flakes will be invisible");
        }
    }
}

fn load_config_file(path: &Path) -> Result<SnowConfig, String> {
    let source = std::fs::read_to_string(path)
        .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
    parse_config(&source, &format!("@{}", path.display()))
}

/// Runs the Lua chunk and reads the table it returns.
fn parse_config(source: &str, chunk_name: &str) -> Result<SnowConfig, String> {
    let lua = Lua::new();
    let value: Value = lua
        .load(source)
        .set_name(chunk_name)
        .eval()
        .map_err(|e| format!("Config error: {e}"))?;

    let table = match value {
        Value::Table(t) => t,
        other => {
            return Err(format!(
                "Config error: the config must return a table, got {}",
                other.type_name()
            ));
        }
    };

    for pair in table.pairs::<Value, Value>() {
        let (key, _) = pair.map_err(|e| format!("Config error: {e}"))?;
        match key
            .as_string()
            .and_then(|s| s.to_str().ok().map(|s| s.to_string()))
        {
            Some(k) if KNOWN_KEYS.contains(&k.as_str()) => {}
            Some(k) => eprintln!("hyprsnow: Ignoring unknown config key '{k}'"),
            None => eprintln!("hyprsnow: Ignoring non-string config key {key:?}"),
        }
    }

    let defaults = SnowConfig::default();

    let get_float = |key: &str, default: f32| -> Result<f32, String> {
        table
            .get::<Option<f32>>(key)
            .map(|v| v.unwrap_or(default))
            .map_err(|e| format!("Config error: '{key}' must be a number ({e})"))
    };

    // Lua happily turns numbers into strings and anything into a boolean, so check the type.
    let get_bool = |key: &str, default: bool| -> Result<bool, String> {
        match table
            .get::<Value>(key)
            .map_err(|e| format!("Config error: {e}"))?
        {
            Value::Nil => Ok(default),
            Value::Boolean(value) => Ok(value),
            other => Err(format!(
                "Config error: '{key}' must be true or false, got {}",
                other.type_name()
            )),
        }
    };

    let get_strings = |key: &str| -> Result<Option<Vec<String>>, String> {
        let wrong_type =
            |found: &str| format!("Config error: '{key}' must be a list of strings, got {found}");
        match table
            .get::<Value>(key)
            .map_err(|e| format!("Config error: {e}"))?
        {
            Value::Nil => Ok(None),
            Value::String(s) => Ok(Some(vec![
                s.to_str()
                    .map_err(|e| format!("Config error: {e}"))?
                    .to_string(),
            ])),
            Value::Table(t) => t
                .sequence_values::<Value>()
                .map(|item| match item {
                    Ok(Value::String(s)) => s
                        .to_str()
                        .map(|s| s.to_string())
                        .map_err(|e| format!("Config error: {e}")),
                    Ok(other) => Err(wrong_type(&format!("a list with a {}", other.type_name()))),
                    Err(e) => Err(format!("Config error: {e}")),
                })
                .collect::<Result<Vec<_>, _>>()
                .map(Some),
            other => Err(wrong_type(other.type_name())),
        }
    };

    let get_integer = |key: &str| -> Result<Option<i64>, String> {
        table
            .get::<Option<i64>>(key)
            .map_err(|e| format!("Config error: '{key}' must be an integer ({e})"))
    };

    let intensity = get_integer("intensity")?
        .map(|v| v.clamp(1, 10) as u8)
        .unwrap_or(defaults.intensity);

    let fps = get_integer("fps")?
        .map(|v| v.clamp(0, 1000) as u32)
        .unwrap_or(defaults.fps);

    let color = match table
        .get::<Value>("color")
        .map_err(|e| format!("Config error: {e}"))?
    {
        Value::Nil => defaults.color,
        Value::String(s) => {
            let text = s.to_str().map_err(|e| format!("Config error: {e}"))?;
            parse_color(&text).map_err(|e| format!("Config error: {e}"))?
        }
        other => {
            return Err(format!(
                "Config error: 'color' must be a hex string such as \"#cfe8ff\", got {}",
                other.type_name()
            ));
        }
    };

    let layer = match get_strings("layer")?.as_deref() {
        None => defaults.layer,
        Some([name]) => name.parse().map_err(|e| format!("Config error: {e}"))?,
        Some(_) => return Err("Config error: 'layer' must be a single name".to_string()),
    };

    Ok(SnowConfig {
        intensity,
        size_min: get_float("size_min", defaults.size_min)?,
        size_max: get_float("size_max", defaults.size_max)?,
        speed_min: get_float("speed_min", defaults.speed_min)?,
        speed_max: get_float("speed_max", defaults.speed_max)?,
        drift: get_float("drift", defaults.drift)?,
        max_opacity: get_float("max_opacity", defaults.max_opacity)?,
        image_paths: get_strings("image_paths")?,
        wind: get_float("wind", defaults.wind)?,
        gusts: get_float("gusts", defaults.gusts)?,
        turbulence: get_float("turbulence", defaults.turbulence)?,
        depth: get_float("depth", defaults.depth)?,
        crystals: get_bool("crystals", defaults.crystals)?,
        color,
        pile_height: get_float("pile_height", defaults.pile_height)?,
        melt_time: get_float("melt_time", defaults.melt_time)?,
        window_collision: get_bool("window_collision", defaults.window_collision)?,
        cursor: get_bool("cursor", defaults.cursor)?,
        cursor_radius: get_float("cursor_radius", defaults.cursor_radius)?,
        fps,
        layer,
        show_on_fullscreen: get_bool("show_on_fullscreen", defaults.show_on_fullscreen)?,
        monitors: get_strings("monitors")?.unwrap_or_default(),
    }
    .sanitized())
}

fn apply_cli_overrides(config: &mut SnowConfig, args: &Args) {
    macro_rules! take {
        ($($field:ident),*) => {
            $(if let Some(value) = &args.$field {
                config.$field = value.clone();
            })*
        };
    }
    take!(
        intensity,
        size_min,
        size_max,
        speed_min,
        speed_max,
        drift,
        max_opacity,
        wind,
        gusts,
        turbulence,
        depth,
        color,
        pile_height,
        melt_time,
        fps,
        layer
    );

    if let Some(paths) = &args.image_path {
        config.image_paths = Some(paths.clone());
    }
    if let Some(names) = &args.monitor {
        config.monitors = names.clone();
    }
    if args.no_crystals {
        config.crystals = false;
    }
    if args.no_cursor {
        config.cursor = false;
    }
    if args.no_window_collision {
        config.window_collision = false;
    }
    if args.show_on_fullscreen {
        config.show_on_fullscreen = true;
    }

    *config = config.clone().sanitized();
}

/// Where the config file really is, when it is a symlink into another directory.
fn link_target(path: &Path) -> Option<PathBuf> {
    let target = std::fs::canonicalize(path).ok()?;
    let directory = std::fs::canonicalize(path.parent()?).ok()?;
    (target.parent() != Some(directory.as_path())).then_some(target)
}

/// Calls `emit` with the new config every time the file at `path` changes it from `current`,
/// until `emit` returns false.
fn watch(path: PathBuf, mut current: Option<SnowConfig>, mut emit: impl FnMut(SnowConfig) -> bool) {
    let Some(directory) = path.parent().filter(|dir| dir.is_dir()) else {
        eprintln!(
            "hyprsnow: {} does not exist, hot reload disabled",
            path.parent().unwrap_or(&path).display()
        );
        return;
    };

    // Dotfile managers put a symlink in the config directory. Edits then happen where the link
    // points and the config directory hears nothing of them, so that place is watched as well.
    let mut target = link_target(&path);
    let shared_target = Arc::new(Mutex::new(target.clone()));

    let (touched, touches) = mpsc::channel();
    let event_target = Arc::clone(&shared_target);
    let mut watcher = match notify::recommended_watcher(move |result: Result<Event, _>| {
        let Ok(event) = result else { return };
        let relevant = matches!(event.kind, EventKind::Modify(_) | EventKind::Create(_));
        let target = event_target.lock().unwrap_or_else(|e| e.into_inner());
        let ours = event.paths.iter().any(|p| {
            p.file_name() == Some(CONFIG_FILE.as_ref()) || Some(p.as_path()) == target.as_deref()
        });
        if relevant && ours {
            let _ = touched.send(());
        }
    }) {
        Ok(watcher) => watcher,
        Err(e) => {
            eprintln!("hyprsnow: Failed to create file watcher: {e}");
            return;
        }
    };

    // Watch the directory, not the file: editors replace the file when they save.
    if let Err(e) = watcher.watch(directory, RecursiveMode::NonRecursive) {
        eprintln!("hyprsnow: Failed to watch {}: {e}", directory.display());
        return;
    }
    let watch_target = |watcher: &mut notify::RecommendedWatcher, target: &Option<PathBuf>| {
        let Some(parent) = target.as_deref().and_then(Path::parent) else {
            return;
        };
        if let Err(e) = watcher.watch(parent, RecursiveMode::NonRecursive) {
            eprintln!("hyprsnow: Failed to watch {}: {e}", parent.display());
        }
    };
    watch_target(&mut watcher, &target);

    while touches.recv().is_ok() {
        // A save is several writes. Wait until the file has been quiet for a moment.
        while touches.recv_timeout(Duration::from_millis(80)).is_ok() {}

        // The link may have appeared, gone, or been pointed somewhere else.
        let new_target = link_target(&path);
        if new_target != target {
            if let Some(old) = target.as_deref().and_then(Path::parent) {
                let _ = watcher.unwatch(old);
            }
            watch_target(&mut watcher, &new_target);
            *shared_target.lock().unwrap_or_else(|e| e.into_inner()) = new_target.clone();
            target = new_target;
        }

        // On error, keep the current config instead of resetting to defaults.
        let mut config = match load_config_file(&path) {
            Ok(config) => config,
            Err(e) => {
                eprintln!("hyprsnow: {e}");
                continue;
            }
        };
        if let Some(args) = OVERRIDES.get() {
            apply_cli_overrides(&mut config, args);
        }
        if current.as_ref() == Some(&config) {
            continue;
        }
        eprintln!("hyprsnow: Config reloaded");
        warn_about_missing_images(&config);
        current = Some(config.clone());
        if !emit(config) {
            return;
        }
    }
}

/// A stream with the new config every time the config file changes.
pub fn changes() -> UnboundedReceiver<SnowConfig> {
    let (sender, receiver) = unbounded();
    // Start from what the app is running with, so that a save which changes nothing is not
    // taken for a change.
    let current = STARTUP.get().cloned();
    thread::spawn(move || {
        watch(config_path(), current, move |config| {
            sender.unbounded_send(config).is_ok()
        })
    });
    receiver
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    fn parse(source: &str) -> Result<SnowConfig, String> {
        parse_config(source, "=test")
    }

    #[test]
    fn full_config() {
        let config = parse(
            r#"
            return {
                intensity = 5,
                size_min = 1.5,
                size_max = 6,
                speed_min = 10.0,
                speed_max = 90.0,
                drift = 0,
                max_opacity = 0.5,
                image_paths = { "/a.png", "/b.png" },
            }
            "#,
        )
        .unwrap();

        assert_eq!(config.intensity, 5);
        assert_eq!(config.size_min, 1.5);
        assert_eq!(config.size_max, 6.0);
        assert_eq!(config.speed_min, 10.0);
        assert_eq!(config.speed_max, 90.0);
        assert_eq!(config.drift, 0.0);
        assert_eq!(config.max_opacity, 0.5);
        assert_eq!(
            config.image_paths,
            Some(vec!["/a.png".into(), "/b.png".into()])
        );
    }

    #[test]
    fn missing_keys_use_defaults() {
        let config = parse("return { intensity = 7 }").unwrap();
        let defaults = SnowConfig::default();
        assert_eq!(config.intensity, 7);
        assert_eq!(config.size_min, defaults.size_min);
        assert_eq!(config.max_opacity, defaults.max_opacity);
        assert_eq!(config.image_paths, None);
    }

    #[test]
    fn values_are_clamped() {
        let config = parse("return { intensity = 42, max_opacity = 3 }").unwrap();
        assert_eq!(config.intensity, 10);
        assert_eq!(config.max_opacity, 1.0);
    }

    #[test]
    fn lua_expressions_work() {
        let config = parse(
            r#"
            local dir = "/home/me/flakes"
            local paths = {}
            for i = 1, 3 do paths[#paths + 1] = dir .. "/" .. i .. ".png" end
            return { size_max = 2 * 4, image_paths = paths }
            "#,
        )
        .unwrap();
        assert_eq!(config.size_max, 8.0);
        assert_eq!(config.image_paths.unwrap().len(), 3);
    }

    #[test]
    fn single_image_path_string() {
        let config = parse(r#"return { image_paths = "/a.png" }"#).unwrap();
        assert_eq!(config.image_paths, Some(vec!["/a.png".into()]));
    }

    #[test]
    fn tilde_expands_to_the_home_directory() {
        let home = Some("/home/me");
        let expand = |path: &str| expand_home(path.to_string(), home);
        assert_eq!(
            expand("~/.config/hypr/leaf.png"),
            "/home/me/.config/hypr/leaf.png"
        );
        assert_eq!(expand("~"), "/home/me");
        assert_eq!(
            expand_home("~/a.png".into(), Some("/home/me/")),
            "/home/me/a.png"
        );
        assert_eq!(expand("/abs/~/a.png"), "/abs/~/a.png");
        assert_eq!(expand("~other/a.png"), "~other/a.png");
        assert_eq!(expand("relative/a.png"), "relative/a.png");
        assert_eq!(expand_home("~/a.png".into(), None), "~/a.png");
        assert_eq!(expand_home("~/a.png".into(), Some("")), "~/a.png");
    }

    #[test]
    fn image_paths_from_the_config_file_expand_tilde() {
        let Some(home) = std::env::var("HOME").ok().filter(|home| !home.is_empty()) else {
            return;
        };
        let config =
            parse(r#"return { image_paths = { "~/.config/hypr/leaf.png", "/b.png" } }"#).unwrap();
        assert_eq!(
            config.image_paths,
            Some(vec![
                format!("{}/.config/hypr/leaf.png", home.trim_end_matches('/')),
                "/b.png".into()
            ])
        );
    }

    #[test]
    fn image_paths_from_the_command_line_expand_tilde() {
        let Some(home) = std::env::var("HOME").ok().filter(|home| !home.is_empty()) else {
            return;
        };
        let mut config = SnowConfig::default();
        let args = Args::try_parse_from(["hyprsnow", "--image-path", "~/flake.png"]).unwrap();
        apply_cli_overrides(&mut config, &args);
        assert_eq!(
            config.image_paths,
            Some(vec![format!("{}/flake.png", home.trim_end_matches('/'))])
        );
    }

    #[test]
    fn empty_image_paths_is_none() {
        let config = parse("return { image_paths = {} }").unwrap();
        assert_eq!(config.image_paths, None);
    }

    #[test]
    fn a_symlinked_config_reloads_and_an_unchanged_save_does_not() {
        let root = std::env::temp_dir().join(format!("hyprsnow-test-{}", std::process::id()));
        let (config_dir, dotfiles) = (root.join("config"), root.join("dotfiles"));
        std::fs::create_dir_all(&config_dir).unwrap();
        std::fs::create_dir_all(&dotfiles).unwrap();
        let real = dotfiles.join("snow.lua");
        let link = config_dir.join(CONFIG_FILE);
        std::fs::write(&real, "return { intensity = 2 }").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let current = load_config_file(&link).unwrap();
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || watch(link, Some(current), move |c| sender.send(c).is_ok()));
        thread::sleep(Duration::from_millis(300));

        std::fs::write(&real, "return { intensity = 2 }").unwrap();
        assert!(receiver.recv_timeout(Duration::from_millis(500)).is_err());

        std::fs::write(&real, "return { intensity = 7 }").unwrap();
        let reloaded = receiver.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(reloaded.intensity, 7);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn window_collision_can_be_turned_off() {
        assert!(SnowConfig::default().window_collision);
        let config = parse("return { window_collision = false }").unwrap();
        assert!(!config.window_collision);
        assert!(parse(r#"return { window_collision = "no" }"#).is_err());
    }

    #[test]
    fn errors() {
        assert!(parse("return 5").is_err());
        assert!(parse("").is_err());
        assert!(parse("return {").is_err());
        assert!(parse(r#"return { size_min = "big" }"#).is_err());
        assert!(parse("return { intensity = 2.5 }").is_err());
        assert!(parse("return { image_paths = { 1, {} } }").is_err());
    }
}
