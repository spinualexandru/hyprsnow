//! Watches Hyprland and reports what is on screen.
//!
//! A background thread asks Hyprland for the monitors and windows whenever its event socket
//! says something changed, and on a slow timer as well, because dragging or resizing a window
//! with the mouse sends no events. The UI only hears about it when the answer is different.

//!
//! This talks to Hyprland's sockets directly and reads only the JSON fields it needs, so a
//! Hyprland release that adds or drops fields elsewhere does not break it.

use crate::sim::{Decor, WindowRect};
use iced::futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const WORLD_INTERVAL: Duration = Duration::from_millis(200);
const CURSOR_INTERVAL: Duration = Duration::from_millis(33);
/// How often to check on a pointer that has not moved for a while.
const CURSOR_IDLE_INTERVAL: Duration = Duration::from_millis(200);
const CURSOR_IDLE_AFTER: Duration = Duration::from_secs(1);
const RETRY_INTERVAL: Duration = Duration::from_secs(2);
const DECOR_INTERVAL: Duration = Duration::from_secs(10);

/// Whether the watcher should also track the pointer. Set from the config.
pub static TRACK_CURSOR: AtomicBool = AtomicBool::new(false);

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
    /// Height of a bar reserved at the bottom of the monitor.
    pub reserved_bottom: f32,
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
                reserved_bottom: 0.0,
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
fn fetch_decor() -> Decor {
    let replies = request(&[
        "getoption general:border_size",
        "getoption decoration:rounding",
    ]);
    replies.map_or_else(Decor::default, |replies| Decor {
        border: option(&replies[0]),
        rounding: option(&replies[1]),
    })
}

fn fetch_world(decor: Decor) -> Option<World> {
    let replies = request(&["monitors", "clients"])?;
    let monitors = replies[0].as_array()?;
    let clients = replies[1].as_array()?;

    let visible_workspaces: Vec<&str> = monitors
        .iter()
        .flat_map(|monitor| [&monitor["activeWorkspace"], &monitor["specialWorkspace"]])
        .map(workspace_name)
        .filter(|name| !name.is_empty())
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

        let workspace = workspace_name(&client["workspace"]);
        let mapped = client["mapped"].as_bool().unwrap_or(true);
        let hidden = client["hidden"].as_bool().unwrap_or(false);
        if !mapped || hidden || !visible_workspaces.contains(&workspace) {
            continue;
        }
        // 0 none, 1 maximized, 2 fullscreen, 3 both.
        let fullscreen = client["fullscreen"].as_i64().unwrap_or(0);
        if fullscreen >= 2 {
            fullscreen_workspaces.push(workspace);
        }
        if windows.iter().any(|window| window.id == id) {
            continue;
        }

        let floating = client["floating"].as_bool().unwrap_or(false);
        let special = workspace.starts_with("special");
        windows.push(WindowRect {
            id,
            x: number(&client["at"][0]),
            y: number(&client["at"][1]),
            w: number(&client["size"][0]),
            h: number(&client["size"][1]),
            rank: special as i32 * 4 + floating as i32 * 2 + (fullscreen > 0) as i32,
            floating,
            focus: client["focusHistoryID"].as_i64().unwrap_or(0) as i32,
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
            Some(MonitorInfo {
                name: monitor["name"].as_str()?.to_string(),
                x: number(&monitor["x"]),
                y: number(&monitor["y"]),
                width: width / scale,
                height: height / scale,
                scale,
                fullscreen: shows(&monitor["activeWorkspace"])
                    || shows(&monitor["specialWorkspace"]),
                reserved_bottom: number(&monitor["reserved"][3]),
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

fn sample_cursor() -> Option<(i32, i32)> {
    let reply = request(&["cursorpos"])?;
    let position = (number(&reply[0]["x"]) as i32, number(&reply[0]["y"]) as i32);
    CURSOR_X.store(position.0, Ordering::Relaxed);
    CURSOR_Y.store(position.1, Ordering::Relaxed);
    let next = CURSOR_SAMPLE.load(Ordering::Relaxed).wrapping_add(1).max(1);
    CURSOR_SAMPLE.store(next, Ordering::Relaxed);
    Some(position)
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
    thread::spawn(move || listen_for_events(wake));

    let mut last: Option<World> = None;
    let mut next_look = Instant::now();
    let mut next_cursor = Instant::now();
    let mut cursor_at = (i32::MIN, i32::MIN);
    let mut cursor_moved = Instant::now();
    let mut decor = Decor::default();
    let mut decor_at: Option<Instant> = None;

    loop {
        let connected = last
            .as_ref()
            .is_some_and(|world| *world != World::unknown());
        let track_cursor = connected && TRACK_CURSOR.load(Ordering::Relaxed);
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
            if let Some(position) = sample_cursor().filter(|position| *position != cursor_at) {
                cursor_at = position;
                cursor_moved = now;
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

        let world = match fetch_world(decor) {
            Some(world) => world,
            // One missed answer is not a reason to tear the snow down. Ask again shortly.
            None if connected => {
                next_look = Instant::now() + RETRY_INTERVAL;
                continue;
            }
            None => World::unknown(),
        };
        next_look = Instant::now()
            + if world == World::unknown() {
                RETRY_INTERVAL
            } else {
                WORLD_INTERVAL
            };
        if last.as_ref() != Some(&world) {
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
