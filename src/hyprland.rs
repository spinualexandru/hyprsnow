//! Watches Hyprland and reports what is on screen.
//!
//! A background thread asks Hyprland for the monitors and windows whenever its event socket
//! says something changed. Dragging or resizing a window with the mouse sends no events, so it
//! also keeps an eye on the focused window, and looks at all of them many times a second for as
//! long as something moves. The UI only hears about it when the answer is different.
//!
//! This talks to Hyprland's sockets directly and reads only the JSON fields it needs, so a
//! Hyprland release that adds or drops fields elsewhere does not break it.

use crate::sim::{Decor, Shadow, WindowRect};
use iced::futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::{OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

/// How often to look at the windows while they rest.
const WORLD_INTERVAL: Duration = Duration::from_millis(200);
/// And while one of them moves, so that the snow on it stays on it.
const DRAG_INTERVAL: Duration = Duration::from_millis(16);
/// Windows that have not moved for this long are at rest.
const REST_AFTER: Duration = Duration::from_millis(300);
/// The same safety net while no snow is on screen. Hyprland's events do the real work then.
const IDLE_WORLD_INTERVAL: Duration = Duration::from_secs(5);
const CURSOR_INTERVAL: Duration = Duration::from_millis(33);
/// How often to check on a pointer that has not moved for a while.
const CURSOR_IDLE_INTERVAL: Duration = Duration::from_millis(200);
const CURSOR_IDLE_AFTER: Duration = Duration::from_secs(1);
const RETRY_INTERVAL: Duration = Duration::from_secs(2);
const DECOR_INTERVAL: Duration = Duration::from_secs(10);

/// The namespace of our layer surfaces, which is how we find them in Hyprland's list.
pub const NAMESPACE: &str = "hyprsnow";

/// Whether the watcher should also track the pointer. Set from the config.
pub static TRACK_CURSOR: AtomicBool = AtomicBool::new(false);

/// False while every monitor's snow is hidden. See [`set_animating`].
static ANIMATING: AtomicBool = AtomicBool::new(true);
/// Wakes the watcher from its wait.
static WAKE: OnceLock<mpsc::Sender<()>> = OnceLock::new();

/// Ask for a fresh snapshot after a surface opens or closes. The layer counts can be
/// unchanged when a replacement opens on the same wrong output as its predecessor.
static REFRESH_REQUESTED: AtomicBool = AtomicBool::new(false);

pub fn refresh_surfaces() {
    REFRESH_REQUESTED.store(true, Ordering::Relaxed);
    if let Some(wake) = WAKE.get() {
        let _ = wake.send(());
    }
}

/// Tells the watcher whether any snow is on screen. While none is, it stops following the
/// pointer and only looks at the windows when Hyprland reports an event.
pub fn set_animating(animating: bool) {
    let was = ANIMATING.swap(animating, Ordering::Relaxed);
    if animating
        && !was
        && let Some(wake) = WAKE.get()
    {
        // It may be in the middle of a long wait.
        let _ = wake.send(());
    }
}

static CURSOR_X: AtomicI32 = AtomicI32::new(0);
static CURSOR_Y: AtomicI32 = AtomicI32::new(0);
/// Bumped on every pointer sample, so readers can tell a fresh one from a stale one.
static CURSOR_SAMPLE: AtomicU32 = AtomicU32::new(0);

/// The latest pointer position in global coordinates, with the number of the sample it came from.
pub fn cursor() -> Option<(u32, f32, f32)> {
    let sample = CURSOR_SAMPLE.load(Ordering::Relaxed);
    (sample > 0).then(|| {
        (
            sample,
            CURSOR_X.load(Ordering::Relaxed) as f32,
            CURSOR_Y.load(Ordering::Relaxed) as f32,
        )
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct MonitorInfo {
    /// Output name such as `eDP-1`. Empty when Hyprland could not be reached.
    pub name: String,
    pub x: f32,
    pub y: f32,
    /// Size in logical pixels, after scale and rotation.
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    /// A window is in real fullscreen here, so the snow should get out of the way.
    pub fullscreen: bool,
    /// The display is switched off.
    pub dark: bool,
    /// Height of a bar reserved at the bottom of the monitor.
    pub reserved_bottom: f32,
    /// Number of surfaces owned by this process at each Wayland layer level.
    pub surfaces: [usize; 4],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct World {
    pub monitors: Vec<MonitorInfo>,
    /// Windows that are currently visible, in global coordinates.
    pub windows: Vec<WindowRect>,
    /// Every window that exists, visible or not.
    pub alive: Vec<u64>,
    pub decor: Decor,
}

impl World {
    /// What we assume when Hyprland does not answer: one screen of unknown size, no windows.
    fn unknown() -> Self {
        Self {
            monitors: vec![MonitorInfo {
                name: String::new(),
                x: 0.0,
                y: 0.0,
                width: 1920.0,
                height: 1080.0,
                scale: 1.0,
                fullscreen: false,
                dark: false,
                reserved_bottom: 0.0,
                surfaces: [0; 4],
            }],
            ..Self::default()
        }
    }
}

fn socket(name: &str) -> Option<PathBuf> {
    let signature = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(
        PathBuf::from(runtime)
            .join("hypr")
            .join(signature)
            .join(name),
    )
}

/// Sends `hyprctl -j` style commands in one round trip and parses the reply to each.
fn request(commands: &[&str]) -> Option<Vec<Value>> {
    let mut stream = UnixStream::connect(socket(".socket.sock")?).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(1))).ok()?;
    stream
        .set_write_timeout(Some(Duration::from_secs(1)))
        .ok()?;
    let batch: Vec<String> = commands
        .iter()
        .map(|command| format!("j/{command}"))
        .collect();
    stream
        .write_all(format!("[[BATCH]]{}", batch.join(";")).as_bytes())
        .ok()?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply).ok()?;
    // The replies come back one after another, each a complete JSON value.
    let replies: Vec<Value> = serde_json::Deserializer::from_str(&reply)
        .into_iter()
        .collect::<Result<_, _>>()
        .ok()?;
    (replies.len() == commands.len()).then_some(replies)
}

fn number(value: &Value) -> f32 {
    value.as_f64().unwrap_or(0.0) as f32
}

fn option(reply: &Value) -> f32 {
    number(&reply["int"]).max(number(&reply["float"]))
}

fn window_id(address: &str) -> u64 {
    u64::from_str_radix(address.trim_start_matches("0x"), 16).unwrap_or_else(|_| {
        // Not a hex address. Any stable number will do.
        address.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ byte as u64).wrapping_mul(0x0100_0000_01b3)
        })
    })
}

/// Workspaces are matched by name: special workspaces have no numeric id.
fn workspace_name(workspace: &Value) -> &str {
    workspace["name"].as_str().unwrap_or_default()
}

/// Border size and corner rounding. Asked for separately from the windows so that a Hyprland
/// that renames these options costs us the fine positioning, not the windows.
///
/// A sharp shadow is drawn as a solid ring outside the border, so it counts as part of the
/// edge the snow sits on. A soft one does not.
fn fetch_decor() -> Decor {
    let replies = request(&[
        "getoption general:border_size",
        "getoption decoration:rounding",
    ]);
    replies.map_or_else(Decor::default, |replies| Decor {
        border: option(&replies[0]),
        rounding: option(&replies[1]),
        shadow: fetch_shadow(),
    })
}

/// The sharp shadow, if there is one. Asked for on its own, so a Hyprland without these options
/// still gets the border.
fn fetch_shadow() -> Option<Shadow> {
    parse_shadow(&request(&[
        "getoption decoration:shadow:enabled",
        "getoption decoration:shadow:sharp",
        "getoption decoration:shadow:range",
        "getoption decoration:shadow:offset",
        "getoption decoration:shadow:scale",
    ])?)
}

/// Reads the replies to [`fetch_shadow`]. `None` when the shadow is off or soft.
fn parse_shadow(replies: &[Value]) -> Option<Shadow> {
    let [enabled, sharp, range, offset, scale] = replies else {
        return None;
    };
    let flag = |reply: &Value| reply["bool"].as_bool().unwrap_or(option(reply) != 0.0);
    (flag(enabled) && flag(sharp)).then(|| Shadow {
        range: option(range),
        offset: (number(&offset["vec2"][0]), number(&offset["vec2"][1])),
        // Hyprland never draws the shadow larger than its range makes it.
        scale: option(scale).clamp(0.0, 1.0),
    })
}

fn fetch_world(decor: Decor) -> Option<World> {
    let replies = request(&["monitors", "clients", "layers"])
        // The layers are only a cross-check. Do without them rather than without the windows.
        .or_else(|| request(&["monitors", "clients"]))?;
    let layers = replies.get(2).unwrap_or(&Value::Null);
    parse_world(&replies[0], &replies[1], layers, decor)
}

/// How many layer surfaces of this process `layers` lists on the monitor called `name`.
fn own_surfaces(layers: &Value, name: &str) -> [usize; 4] {
    let pid = std::process::id() as i64;
    std::array::from_fn(|level| {
        layers[name]["levels"][level.to_string()]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|layer| {
                layer["namespace"].as_str() == Some(NAMESPACE) && layer["pid"].as_i64() == Some(pid)
            })
            .count()
    })
}

fn parse_world(monitors: &Value, clients: &Value, layers: &Value, decor: Decor) -> Option<World> {
    let monitors = monitors.as_array()?;
    let clients = clients.as_array()?;

    let visible_workspaces: Vec<&str> = monitors
        .iter()
        .flat_map(|monitor| [&monitor["activeWorkspace"], &monitor["specialWorkspace"]])
        .map(workspace_name)
        .filter(|name| !name.is_empty())
        .collect();

    let shown = |client: &Value| {
        let mapped = client["mapped"].as_bool().unwrap_or(true);
        let hidden = client["hidden"].as_bool().unwrap_or(false);
        mapped && !hidden && visible_workspaces.contains(&workspace_name(&client["workspace"]))
    };
    // 0 none, 1 maximized, 2 fullscreen, 3 both.
    let fullscreen_mode = |client: &Value| client["fullscreen"].as_i64().unwrap_or(0);
    let focus_rank = |client: &Value| client["focusHistoryID"].as_i64().unwrap_or(0);

    // A maximized or fullscreen window covers its workspace. Remember when each was focused.
    let covers: Vec<(&str, i64)> = clients
        .iter()
        .filter(|client| shown(client) && fullscreen_mode(client) > 0)
        .map(|client| (workspace_name(&client["workspace"]), focus_rank(client)))
        .collect();

    let mut windows: Vec<WindowRect> = Vec::new();
    let mut alive = Vec::new();
    let mut fullscreen_workspaces = Vec::new();

    for client in clients {
        let Some(address) = client["address"].as_str() else {
            continue;
        };
        // Tabs of a group share one frame, so they share one ledge too.
        let id = client["grouped"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .chain([address])
            .map(window_id)
            .min()
            .unwrap_or_default();
        alive.push(id);

        if !shown(client) {
            continue;
        }
        let workspace = workspace_name(&client["workspace"]);
        let fullscreen = fullscreen_mode(client);
        if fullscreen >= 2 {
            fullscreen_workspaces.push(workspace);
        }
        let floating = client["floating"].as_bool().unwrap_or(false);
        let focus = focus_rank(client);

        // Hyprland stops drawing everything under such a window. What it still draws on top
        // are pinned windows and the floating ones that opened after it. Older versions do
        // not say which those are, so there we go by which was focused more recently.
        let cover = covers
            .iter()
            .find(|(covered, _)| *covered == workspace)
            .filter(|_| fullscreen == 0);
        if let Some((_, cover_focus)) = cover {
            let on_top = client["pinned"].as_bool().unwrap_or(false)
                || client["allowedOverFullscreen"]
                    .as_bool()
                    .unwrap_or(focus < *cover_focus);
            if !floating || !on_top {
                continue;
            }
        }
        if windows.iter().any(|window| window.id == id) {
            continue;
        }

        let special = workspace.starts_with("special");
        windows.push(WindowRect {
            id,
            x: number(&client["at"][0]),
            y: number(&client["at"][1]),
            w: number(&client["size"][0]),
            h: number(&client["size"][1]),
            rank: special as i32 * 4 + floating as i32 * 2 + (fullscreen > 0) as i32,
            floating,
            focus: focus as i32,
        });
    }

    let monitors = monitors
        .iter()
        .filter(|monitor| !monitor["disabled"].as_bool().unwrap_or(false))
        .filter_map(|monitor| {
            // Transforms 1 and 3 are quarter turns, 5 and 7 the same but flipped.
            let rotated = monitor["transform"].as_i64().unwrap_or(0) % 2 == 1;
            let (width, height) = (number(&monitor["width"]), number(&monitor["height"]));
            let (width, height) = if rotated {
                (height, width)
            } else {
                (width, height)
            };
            let scale = Some(number(&monitor["scale"]))
                .filter(|scale| *scale > 0.0)
                .unwrap_or(1.0);
            let shows = |workspace: &Value| {
                let name = workspace_name(workspace);
                !name.is_empty() && fullscreen_workspaces.contains(&name)
            };
            let name = monitor["name"].as_str()?;
            Some(MonitorInfo {
                name: name.to_string(),
                x: number(&monitor["x"]),
                y: number(&monitor["y"]),
                width: width / scale,
                height: height / scale,
                scale,
                fullscreen: shows(&monitor["activeWorkspace"])
                    || shows(&monitor["specialWorkspace"]),
                dark: monitor["dpmsStatus"] == false,
                reserved_bottom: number(&monitor["reserved"][3]),
                surfaces: own_surfaces(layers, name),
            })
        })
        .collect::<Vec<_>>();

    if monitors.is_empty() {
        return None;
    }

    windows.sort_by_key(|window| window.id);
    alive.sort_unstable();
    alive.dedup();

    Some(World {
        monitors,
        windows,
        alive,
        decor,
    })
}

/// Takes note of where the pointer is. Returns that, and which window has the focus and where it
/// is: the one that gets dragged.
fn sample_cursor() -> Option<((i32, i32), Value)> {
    let reply = request(&["cursorpos", "activewindow"])?;
    let position = (number(&reply[0]["x"]) as i32, number(&reply[0]["y"]) as i32);
    CURSOR_X.store(position.0, Ordering::Relaxed);
    CURSOR_Y.store(position.1, Ordering::Relaxed);
    let next = CURSOR_SAMPLE.load(Ordering::Relaxed).wrapping_add(1).max(1);
    CURSOR_SAMPLE.store(next, Ordering::Relaxed);
    let window = &reply[1];
    let place = Value::from_iter(["address", "at", "size"].map(|key| window[key].clone()));
    Some((position, place))
}

/// Pokes `wake` every time Hyprland reports an event. We do not parse them: any event is a
/// reason to look again.
fn listen_for_events(wake: mpsc::Sender<()>) {
    loop {
        if let Some(stream) =
            socket(".socket2.sock").and_then(|path| UnixStream::connect(path).ok())
        {
            for line in BufReader::new(stream).lines() {
                if line.is_err() || wake.send(()).is_err() {
                    break;
                }
            }
        }
        if wake.send(()).is_err() {
            return;
        }
        thread::sleep(RETRY_INTERVAL);
    }
}

fn watch(output: UnboundedSender<World>) {
    let (wake, woken) = mpsc::channel();
    let _ = WAKE.set(wake.clone());
    thread::spawn(move || listen_for_events(wake));

    let mut last: Option<World> = None;
    let mut next_look = Instant::now();
    let mut next_cursor = Instant::now();
    let mut cursor_at = (i32::MIN, i32::MIN);
    let mut cursor_moved = Instant::now();
    let mut focused = Value::Null;
    let mut windows_moved: Option<Instant> = None;
    let mut decor = Decor::default();
    let mut decor_at: Option<Instant> = None;

    loop {
        let connected = last
            .as_ref()
            .is_some_and(|world| *world != World::unknown());
        // With no snow on screen there is nobody to push flakes around for.
        let track_cursor =
            connected && ANIMATING.load(Ordering::Relaxed) && TRACK_CURSOR.load(Ordering::Relaxed);
        let deadline = if track_cursor {
            next_look.min(next_cursor)
        } else {
            next_look
        };
        let wait = deadline.saturating_duration_since(Instant::now());

        let mut changed = false;
        if !wait.is_zero() {
            match woken.recv_timeout(wait) {
                Ok(()) => changed = true,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => thread::sleep(wait),
            }
        }
        if changed {
            // Events come in bursts. Let the burst finish, then look once.
            thread::sleep(Duration::from_millis(8));
            while woken.try_recv().is_ok() {}
        }

        let now = Instant::now();
        if track_cursor && now >= next_cursor {
            if let Some((position, place)) = sample_cursor() {
                if position != cursor_at {
                    cursor_at = position;
                    cursor_moved = now;
                }
                if place != focused {
                    focused = place;
                    next_look = now;
                }
            }
            // A resting pointer does not need thirty looks a second.
            let idle = now.duration_since(cursor_moved) > CURSOR_IDLE_AFTER;
            next_cursor = now
                + if idle {
                    CURSOR_IDLE_INTERVAL
                } else {
                    CURSOR_INTERVAL
                };
        }

        if !changed && now < next_look {
            continue;
        }

        // Decorations only change with the Hyprland config, which announces itself.
        if changed || decor_at.is_none_or(|at| now.duration_since(at) > DECOR_INTERVAL) {
            decor = fetch_decor();
            decor_at = Some(now);
        }

        let refresh = REFRESH_REQUESTED.swap(false, Ordering::Relaxed);
        let world = match fetch_world(decor) {
            Some(world) => world,
            // One missed answer is not a reason to tear the snow down. Ask again shortly.
            None if connected => {
                next_look = Instant::now() + RETRY_INTERVAL;
                continue;
            }
            None => World::unknown(),
        };
        if last
            .as_ref()
            .is_some_and(|last| last.windows != world.windows)
        {
            windows_moved = Some(now);
        }
        next_look = Instant::now()
            + if world == World::unknown() {
                RETRY_INTERVAL
            } else if !ANIMATING.load(Ordering::Relaxed) {
                IDLE_WORLD_INTERVAL
            } else if windows_moved.is_some_and(|at| now.duration_since(at) < REST_AFTER) {
                DRAG_INTERVAL
            } else {
                WORLD_INTERVAL
            };
        if refresh || last.as_ref() != Some(&world) {
            last = Some(world.clone());
            if output.unbounded_send(world).is_err() {
                return;
            }
        } else if output.is_closed() {
            return;
        }
    }
}

/// A stream of world snapshots. The first one arrives right away.
pub fn worlds() -> UnboundedReceiver<World> {
    let (sender, receiver) = unbounded();
    thread::spawn(move || watch(sender));
    receiver
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn monitors() -> Value {
        json!([{
            "name": "DP-1", "x": 0, "y": 0, "width": 1920, "height": 1080, "scale": 1.0,
            "transform": 0, "reserved": [0, 0, 0, 0],
            "activeWorkspace": { "name": "1" }, "specialWorkspace": { "name": "" },
        }])
    }

    fn client(address: &str, floating: bool, fullscreen: i64, focus: i64) -> Value {
        json!({
            "address": address, "mapped": true, "hidden": false, "at": [10, 400],
            "size": [600, 300], "workspace": { "name": "1" }, "floating": floating,
            "fullscreen": fullscreen, "focusHistoryID": focus, "grouped": [],
        })
    }

    fn visible(clients: Value) -> Vec<u64> {
        let world = parse_world(&monitors(), &clients, &Value::Null, Decor::default()).unwrap();
        world.windows.iter().map(|window| window.id).collect()
    }

    #[test]
    fn floating_windows_are_ledges_until_something_covers_them() {
        let tiled = client("0x1", false, 0, 1);
        let floating = client("0x2", true, 0, 0);
        assert_eq!(visible(json!([tiled, floating])), [1, 2]);
    }

    #[test]
    fn a_maximized_window_hides_what_is_under_it() {
        let maximized = client("0x1", false, 1, 0);
        let tiled = client("0x2", false, 0, 1);
        let mut under = client("0x3", true, 0, 2);
        under["allowedOverFullscreen"] = json!(false);
        let mut over = client("0x4", true, 0, 3);
        over["allowedOverFullscreen"] = json!(true);
        let mut pinned = client("0x5", true, 0, 4);
        pinned["allowedOverFullscreen"] = json!(false);
        pinned["pinned"] = json!(true);

        let clients = json!([maximized, tiled, under, over, pinned]);
        assert_eq!(visible(clients.clone()), [1, 4, 5]);

        // They all still exist, so their snow is kept for later.
        let world = parse_world(&monitors(), &clients, &Value::Null, Decor::default()).unwrap();
        assert_eq!(world.alive, [1, 2, 3, 4, 5]);
        assert!(!world.monitors[0].fullscreen);
    }

    #[test]
    fn a_display_is_on_unless_hyprland_says_otherwise() {
        let mut monitors = monitors();
        for (status, dark) in [
            (json!(null), false),
            (json!(true), false),
            (json!(false), true),
        ] {
            monitors[0]["dpmsStatus"] = status;
            let world = parse_world(&monitors, &json!([]), &Value::Null, Decor::default());
            assert_eq!(world.unwrap().monitors[0].dark, dark);
        }
    }

    #[test]
    fn without_the_hint_recent_focus_decides_what_is_on_top() {
        let fullscreen = client("0x1", false, 2, 1);
        let opened_later = client("0x2", true, 0, 0);
        let was_there_before = client("0x3", true, 0, 2);
        assert_eq!(
            visible(json!([fullscreen, opened_later, was_there_before])),
            [1, 2]
        );
    }

    #[test]
    fn only_a_sharp_shadow_counts() {
        let replies = |enabled: bool, sharp: bool| {
            [
                json!({ "bool": enabled }),
                json!({ "bool": sharp }),
                json!({ "int": 6 }),
                json!({ "vec2": [8, -10] }),
                json!({ "float": 1.5 }),
            ]
        };
        assert_eq!(parse_shadow(&replies(false, true)), None);
        assert_eq!(parse_shadow(&replies(true, false)), None);
        let shadow = Shadow {
            range: 6.0,
            offset: (8.0, -10.0),
            scale: 1.0,
        };
        assert_eq!(parse_shadow(&replies(true, true)), Some(shadow));

        // Flags can also come as numbers.
        let mut numeric = replies(true, true);
        numeric[0] = json!({ "int": 1 });
        numeric[1] = json!({ "int": 1 });
        assert_eq!(parse_shadow(&numeric), Some(shadow));
        numeric[1] = json!({ "int": 0 });
        assert_eq!(parse_shadow(&numeric), None);
    }

    #[test]
    fn counts_only_our_own_layer_surfaces() {
        let pid = std::process::id();
        let layers = json!({
            "DP-1": { "levels": {
                "0": [{ "namespace": "wallpaper", "pid": pid }],
                "1": [{ "namespace": NAMESPACE, "pid": pid }],
                "3": [
                    { "namespace": NAMESPACE, "pid": pid },
                    { "namespace": NAMESPACE, "pid": pid + 1 },
                ],
            }},
        });
        let world = parse_world(&monitors(), &json!([]), &layers, Decor::default()).unwrap();
        assert_eq!(world.monitors[0].surfaces, [0, 1, 0, 1]);
        assert_eq!(own_surfaces(&layers, "HDMI-A-1"), [0; 4]);
    }
}
