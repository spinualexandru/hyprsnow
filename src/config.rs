use crate::cli::Args;
use mlua::{Lua, Value};
use notify::{Event, EventKind, RecursiveMode, Watcher};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct SnowConfig {
    pub intensity: u8,
    pub size_min: f32,
    pub size_max: f32,
    pub speed_min: f32,
    pub speed_max: f32,
    pub drift: f32,
    pub max_opacity: f32,
    pub image_paths: Option<Vec<String>>,
}

#[derive(Debug, Clone)]
pub enum ConfigEvent {
    ConfigChanged(SnowConfig),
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
        }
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

pub fn get_config_path() -> Option<PathBuf> {
    let config_file = config_dir().join(CONFIG_FILE);
    if config_file.exists() {
        Some(config_file)
    } else {
        None
    }
}

/// Loads the config at startup. Falls back to defaults if the file is missing or invalid.
pub fn load_config() -> SnowConfig {
    let path = match get_config_path() {
        Some(p) => p,
        None => {
            let legacy = config_dir().join(LEGACY_CONFIG_FILE);
            if legacy.exists() {
                eprintln!(
                    "hyprsnow: {} is no longer read, move your settings to {} (see README)",
                    legacy.display(),
                    config_dir().join(CONFIG_FILE).display()
                );
            }
            return SnowConfig::default();
        }
    };

    match load_config_file(&path) {
        Ok(config) => config,
        Err(e) => {
            eprintln!("hyprsnow: {e}");
            eprintln!("hyprsnow: Using default config");
            SnowConfig::default()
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
        match key.as_string().and_then(|s| s.to_str().ok().map(|s| s.to_string())) {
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

    let intensity = table
        .get::<Option<i64>>("intensity")
        .map_err(|e| format!("Config error: 'intensity' must be an integer ({e})"))?
        .map(|v| v.clamp(1, 10) as u8)
        .unwrap_or(defaults.intensity);

    let image_paths = match table
        .get::<Value>("image_paths")
        .map_err(|e| format!("Config error: {e}"))?
    {
        Value::Nil => None,
        Value::String(s) => Some(vec![s.to_str().map_err(|e| format!("Config error: {e}"))?.to_string()]),
        Value::Table(t) => Some(
            t.sequence_values::<String>()
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| format!("Config error: 'image_paths' must be a list of strings ({e})"))?,
        ),
        other => {
            return Err(format!(
                "Config error: 'image_paths' must be a list of strings, got {}",
                other.type_name()
            ));
        }
    }
    .filter(|v| !v.is_empty());

    Ok(SnowConfig {
        intensity,
        size_min: get_float("size_min", defaults.size_min)?,
        size_max: get_float("size_max", defaults.size_max)?,
        speed_min: get_float("speed_min", defaults.speed_min)?,
        speed_max: get_float("speed_max", defaults.speed_max)?,
        drift: get_float("drift", defaults.drift)?,
        max_opacity: get_float("max_opacity", defaults.max_opacity)?.clamp(0.0, 1.0),
        image_paths,
    })
}

pub fn apply_cli_overrides(config: &mut SnowConfig, args: &Args) {
    if let Some(v) = args.intensity {
        config.intensity = v;
    }
    if let Some(v) = args.size_min {
        config.size_min = v;
    }
    if let Some(v) = args.size_max {
        config.size_max = v;
    }
    if let Some(v) = args.speed_min {
        config.speed_min = v;
    }
    if let Some(v) = args.speed_max {
        config.speed_max = v;
    }
    if let Some(v) = args.drift {
        config.drift = v;
    }
    if let Some(v) = args.max_opacity {
        config.max_opacity = v.clamp(0.0, 1.0);
    }
    if let Some(v) = &args.image_path {
        config.image_paths = Some(v.clone());
    }
}

pub fn spawn_config_watcher() -> mpsc::Receiver<ConfigEvent> {
    let (tx, rx) = mpsc::channel();

    thread::spawn(move || {
        let config_path = match get_config_path() {
            Some(p) => p,
            None => {
                eprintln!("hyprsnow: No config file found, hot reload disabled");
                return;
            }
        };

        let watch_dir = match config_path.parent() {
            Some(p) => p.to_path_buf(),
            None => return,
        };

        let config_filename = config_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(CONFIG_FILE)
            .to_string();

        let tx_clone = tx.clone();
        let config_path_clone = config_path.clone();
        let last_reload = std::sync::Arc::new(std::sync::Mutex::new(Instant::now()));
        let last_reload_clone = last_reload.clone();
        let debounce_duration = Duration::from_millis(100);

        let mut watcher = match notify::recommended_watcher(move |res: Result<Event, _>| {
            if let Ok(event) = res {
                match event.kind {
                    EventKind::Modify(_) | EventKind::Create(_) => {
                        // Check if this event is for our config file
                        let is_config_file = event
                            .paths
                            .iter()
                            .any(|p| p.file_name().and_then(|n| n.to_str()) == Some(&config_filename));

                        if is_config_file {
                            // Debounce: skip if we reloaded recently
                            let mut last = last_reload_clone.lock().unwrap();
                            if last.elapsed() > debounce_duration {
                                *last = Instant::now();
                                drop(last);
                                // On error, keep the current config instead of resetting to defaults
                                match load_config_file(&config_path_clone) {
                                    Ok(new_config) => {
                                        let _ = tx_clone.send(ConfigEvent::ConfigChanged(new_config));
                                    }
                                    Err(e) => eprintln!("hyprsnow: {e}"),
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }) {
            Ok(w) => w,
            Err(e) => {
                eprintln!("hyprsnow: Failed to create file watcher: {}", e);
                return;
            }
        };

        if let Err(e) = watcher.watch(&watch_dir, RecursiveMode::NonRecursive) {
            eprintln!("hyprsnow: Failed to watch config directory: {}", e);
            return;
        }

        // Keep thread alive - watcher is dropped when thread ends
        loop {
            thread::park();
        }
    });

    rx
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(config.image_paths, Some(vec!["/a.png".into(), "/b.png".into()]));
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
    fn empty_image_paths_is_none() {
        let config = parse("return { image_paths = {} }").unwrap();
        assert_eq!(config.image_paths, None);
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
