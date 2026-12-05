//! trainer, a Tessera mod for GTA V Enhanced 1158.16 (story mode):
//!   F5 god mode, F6 super speed, F8 fly, F9 noclip (fly through walls),
//!   F10 explore: a random passer-by's model, a death that drops the mission (the prologue),
//!   then, back on your feet, the screen faded in and the prologue's snow and weather cleared.
//!   The mission is not completed: the town is the game in a "failed" state.
//! Flying: W/S forward/back along the camera, A/D sideways, Space up, Ctrl down, Shift faster.
//!
//! Runs once a frame inside a script's call of GET_FRAME_TIME (its native table slot is
//! pointed at ours; data, not code). Can be loaded into the running game: `tessera load`.

#[path = "../../random-ped/src/table.rs"]
mod table;

use std::collections::HashMap;
use std::ffi::{c_char, CStr, CString};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use tessera_sdk::{Api, TesseraApi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_A, VK_CONTROL, VK_D, VK_F5, VK_F6, VK_F8, VK_F10, VK_F9, VK_S, VK_SHIFT, VK_SPACE, VK_W};

const BUILD_IMAGE_SIZE: usize = 0x5b45200;

#[repr(C)]
struct Ctx {
    ret: *mut u64,
    arg_count: u32,
    _pad: u32,
    args: *mut u64,
    data_count: i32,
    _data: [u32; 128],
}
type Handler = unsafe extern "C" fn(*mut Ctx);

static API: OnceLock<Api<'static>> = OnceLock::new();
static HANDLERS: OnceLock<HashMap<String, usize>> = OnceLock::new();
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static LAST_FRAME: AtomicU32 = AtomicU32::new(u32::MAX);
static STATE: Mutex<State> = Mutex::new(State { god: false, speed: false, fly: false, noclip: false, keys: 0, flying: 0, explore: Explore::Off });

const USED: &[&str] = &[
    "GET_FRAME_COUNT", "GET_FRAME_TIME", "PLAYER_ID", "PLAYER_PED_ID", "GET_VEHICLE_PED_IS_IN", "GET_ENTITY_COORDS",
    "SET_ENTITY_COORDS_NO_OFFSET", "SET_ENTITY_HEADING", "SET_ENTITY_COLLISION", "FREEZE_ENTITY_POSITION",
    "SET_ENTITY_VELOCITY", "GET_GAMEPLAY_CAM_ROT", "SET_PLAYER_INVINCIBLE", "SET_ENTITY_INVINCIBLE", "SET_PED_CAN_RAGDOLL",
    "SET_RUN_SPRINT_MULTIPLIER_FOR_PLAYER", "SET_SWIM_MULTIPLIER_FOR_PLAYER", "SET_PED_MOVE_RATE_OVERRIDE",
    "SET_SUPER_JUMP_THIS_FRAME", "BEGIN_TEXT_COMMAND_THEFEED_POST", "ADD_TEXT_COMPONENT_SUBSTRING_PLAYER_NAME",
    "END_TEXT_COMMAND_THEFEED_POST_TICKER", "REQUEST_MODEL", "HAS_MODEL_LOADED", "SET_PLAYER_MODEL",
    "SET_PED_DEFAULT_COMPONENT_VARIATION", "SET_MODEL_AS_NO_LONGER_NEEDED", "SET_ENTITY_HEALTH", "IS_ENTITY_DEAD",
    "GET_MISSION_FLAG", "DO_SCREEN_FADE_IN", "CLEAR_OVERRIDE_WEATHER", "CLEAR_WEATHER_TYPE_PERSIST",
    "SET_WEATHER_TYPE_NOW_PERSIST", "SET_SNOW", "_FORCE_GROUND_SNOW_PASS", "USE_SNOW_FOOT_VFX_WHEN_UNSHELTERED",
    "USE_SNOW_WHEEL_VFX_WHEN_UNSHELTERED",
];

const PEDS: &[&str] = &[
    "a_m_y_hipster_01", "a_f_y_hipster_02", "a_m_m_beach_01", "a_f_m_bevhills_01", "a_m_y_business_01",
    "a_m_m_tourist_01", "a_f_y_tourist_01", "a_m_y_skater_01", "a_m_m_farmer_01", "a_f_y_fitness_01",
    "a_m_y_runner_01", "a_m_o_soucent_01", "a_f_m_downtown_01", "a_m_y_stbla_01", "a_m_m_hillbilly_01",
];

/// F10's steps.
#[derive(Clone, Copy, PartialEq)]
enum Explore {
    Off,
    /// A model asked for, since that many frames.
    Loading(u32, u32),
    /// Dead, waiting to be back on one's feet with no mission on.
    Respawning(u32),
    /// Back: the screen and weather are put right for a while (scripts may set them again).
    Fixing(u32),
}

struct State {
    god: bool,
    speed: bool,
    fly: bool,
    noclip: bool,
    /// Toggle keys held last frame (bit per key), for presses.
    keys: u32,
    /// The entity being flown (0: none).
    flying: u32,
    explore: Explore,
}

fn log(m: &str) {
    if let Some(api) = API.get() {
        api.log(m);
    }
}

/// # Safety
/// Called once by the Tessera host.
#[no_mangle]
pub unsafe extern "C" fn tessera_mod_init(raw: *const TesseraApi, mod_dir: *const c_char) -> i32 {
    let Some(api) = Api::new(raw, "trainer") else { return 1 };
    let (base, size) = api.module();
    if api.game_id() != "gta5-enhanced" || size != BUILD_IMAGE_SIZE {
        api.log("made for GTA V Enhanced 1.0.1158.16: not loaded");
        return 2;
    }
    let dir = std::path::PathBuf::from(CStr::from_ptr(mod_dir).to_string_lossy().into_owned());
    let text = match std::fs::read_to_string(dir.join("names-1158.16.txt")) {
        Ok(t) => t,
        Err(e) => {
            api.log(&format!("names-1158.16.txt: {e}; not loaded"));
            return 3;
        }
    };
    let mut handlers = HashMap::new();
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let mut p = line.split(' ');
        if let (Some(name), Some(_), Some(rva)) = (p.next(), p.next(), p.next()) {
            if USED.contains(&name) {
                if let Ok(rva) = usize::from_str_radix(rva, 16) {
                    handlers.insert(name.to_string(), base + rva);
                }
            }
        }
    }
    if let Some(missing) = USED.iter().find(|n| !handlers.contains_key(**n)) {
        api.log(&format!("{missing} is not in names-1158.16.txt; not loaded"));
        return 3;
    }
    let _ = HANDLERS.set(handlers);
    let _ = API.set(api);
    std::thread::spawn(move || install(base));
    0
}

fn install(base: usize) {
    let target = HANDLERS.get().unwrap()["GET_FRAME_TIME"];
    let started = Instant::now();
    loop {
        if let Some(slots) = table::slots(base) {
            if slots.len() > 6000 {
                let hits: Vec<usize> = slots.iter().filter(|(_, h)| *h == target).map(|(s, _)| *s).collect();
                if hits.len() != 1 {
                    log(&format!("GET_FRAME_TIME's handler is in {} slots (1 expected): trainer off", hits.len()));
                    return;
                }
                ORIGINAL.store(target, Ordering::SeqCst);
                let ours = hooked as *const () as usize;
                // SAFETY: an aligned pointer-sized slot of the table, written in one store.
                let ok = unsafe { API.get().unwrap().write_memory(hits[0], &ours.to_ne_bytes()) };
                log(if ok { "trainer on: F5 god, F6 speed, F8 fly, F9 noclip, F10 explore" } else { "trainer off: write failed" });
                return;
            }
        }
        if started.elapsed() > Duration::from_secs(300) {
            log("native table not filled after 300 s: trainer off");
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

unsafe fn call(name: &str, args: &[u64]) -> [u64; 3] {
    let mut ret = [0u64; 3];
    let mut a = [0u64; 16];
    a[..args.len()].copy_from_slice(args);
    let mut ctx = Ctx { ret: ret.as_mut_ptr(), arg_count: args.len() as u32, _pad: 0, args: a.as_mut_ptr(), data_count: 0, _data: [0; 128] };
    let f: Handler = std::mem::transmute(HANDLERS.get().unwrap()[name]);
    f(&mut ctx);
    ret
}

fn fl(x: f32) -> u64 {
    u64::from(x.to_bits())
}

fn unfl(x: u64) -> f32 {
    f32::from_bits(x as u32)
}

fn down(vk: u16) -> bool {
    // SAFETY: reads the keyboard state.
    unsafe { GetAsyncKeyState(i32::from(vk)) as u16 & 0x8000 != 0 }
}

unsafe extern "C" fn hooked(ctx: *mut Ctx) {
    let frame = call("GET_FRAME_COUNT", &[])[0] as u32;
    if LAST_FRAME.swap(frame, Ordering::Relaxed) != frame && std::panic::catch_unwind(tick).is_err() {
        log("a panic in the trainer");
    }
    let original: Handler = std::mem::transmute(ORIGINAL.load(Ordering::Relaxed));
    original(ctx);
}

fn joaat(name: &str) -> u32 {
    let mut h: u32 = 0;
    for b in name.bytes().map(|b| b.to_ascii_lowercase()) {
        h = h.wrapping_add(u32::from(b));
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// One frame of F10: model, death, respawn, fixes.
unsafe fn explore(st: &mut State, player: u64, me: u64) {
    match st.explore {
        Explore::Off => {}
        Explore::Loading(model, frames) => {
            if call("HAS_MODEL_LOADED", &[u64::from(model)])[0] & 0xff != 0 {
                call("SET_PLAYER_MODEL", &[player, u64::from(model)]);
                let me = call("PLAYER_PED_ID", &[])[0] as u32 as u64;
                call("SET_PED_DEFAULT_COMPONENT_VARIATION", &[me]);
                call("SET_MODEL_AS_NO_LONGER_NEEDED", &[u64::from(model)]);
                if call("GET_MISSION_FLAG", &[])[0] & 0xff != 0 {
                    // The death that drops the mission; god mode would stop it.
                    st.god = false;
                    call("SET_PLAYER_INVINCIBLE", &[player, 0]);
                    call("SET_ENTITY_INVINCIBLE", &[me, 0, 0]);
                    call("SET_ENTITY_HEALTH", &[me, 0, 0, 0]);
                    log("explore: new model, died to drop the mission");
                    st.explore = Explore::Respawning(0);
                } else {
                    notify("explore: new model (no mission on, no death needed)");
                    st.explore = Explore::Fixing(0);
                }
            } else if frames > 600 {
                notify("explore: the model did not load; F10 again");
                st.explore = Explore::Off;
            } else {
                st.explore = Explore::Loading(model, frames + 1);
            }
        }
        Explore::Respawning(frames) => {
            let alive = call("IS_ENTITY_DEAD", &[me, 0])[0] & 0xff == 0;
            let mission = call("GET_MISSION_FLAG", &[])[0] & 0xff != 0;
            st.explore = if alive && !mission && frames > 120 {
                log("explore: back on your feet with no mission on");
                Explore::Fixing(0)
            } else if frames > 60 * 120 {
                log("explore: no respawn after two minutes; stopped");
                Explore::Off
            } else {
                Explore::Respawning(frames + 1)
            };
        }
        Explore::Fixing(frames) => {
            // Once at the start, then every two seconds for half a minute.
            if frames % 120 == 0 {
                let sunny = CString::new("EXTRASUNNY").unwrap();
                call("DO_SCREEN_FADE_IN", &[1000]);
                call("CLEAR_OVERRIDE_WEATHER", &[]);
                call("CLEAR_WEATHER_TYPE_PERSIST", &[]);
                call("SET_WEATHER_TYPE_NOW_PERSIST", &[sunny.as_ptr() as u64]);
                call("CLEAR_WEATHER_TYPE_PERSIST", &[]);
                call("SET_SNOW", &[fl(0.0)]);
                call("_FORCE_GROUND_SNOW_PASS", &[0]);
                call("USE_SNOW_FOOT_VFX_WHEN_UNSHELTERED", &[0]);
                call("USE_SNOW_WHEEL_VFX_WHEN_UNSHELTERED", &[0]);
            }
            if frames == 0 {
                notify("explore: screen on, sunny, no snow. Avoid the pause menu's map.");
            }
            st.explore = if frames > 30 * 60 { Explore::Off } else { Explore::Fixing(frames + 1) };
        }
    }
}

unsafe fn notify(text: &str) {
    let s = CString::new("STRING").unwrap();
    let t = CString::new(text).unwrap();
    call("BEGIN_TEXT_COMMAND_THEFEED_POST", &[s.as_ptr() as u64]);
    call("ADD_TEXT_COMPONENT_SUBSTRING_PLAYER_NAME", &[t.as_ptr() as u64]);
    call("END_TEXT_COMMAND_THEFEED_POST_TICKER", &[0, 1]);
    log(text);
}

fn tick() {
    let Ok(mut st) = STATE.try_lock() else { return };
    // SAFETY: on the game's script thread, inside a script's native call.
    unsafe {
        let player = call("PLAYER_ID", &[])[0] as u32 as u64;
        let me = call("PLAYER_PED_ID", &[])[0] as u32 as u64;
        let veh = call("GET_VEHICLE_PED_IS_IN", &[me, 0])[0] as u32 as u64;

        // Presses of the toggle keys.
        let mut keys = 0;
        for (i, vk) in [VK_F5, VK_F6, VK_F8, VK_F9, VK_F10].into_iter().enumerate() {
            if down(vk) {
                keys |= 1 << i;
            }
        }
        let pressed = keys & !st.keys;
        st.keys = keys;
        let on = |b: bool| if b { "on" } else { "off" };
        if pressed & 1 != 0 {
            st.god = !st.god;
            if !st.god {
                call("SET_PLAYER_INVINCIBLE", &[player, 0]);
                call("SET_ENTITY_INVINCIBLE", &[me, 0, 0]);
                call("SET_PED_CAN_RAGDOLL", &[me, 1]);
            }
            notify(&format!("god mode {}", on(st.god)));
        }
        if pressed & 2 != 0 {
            st.speed = !st.speed;
            let m = if st.speed { 1.49 } else { 1.0 };
            call("SET_RUN_SPRINT_MULTIPLIER_FOR_PLAYER", &[player, fl(m)]);
            call("SET_SWIM_MULTIPLIER_FOR_PLAYER", &[player, fl(m)]);
            notify(&format!("super speed {}", on(st.speed)));
        }
        if pressed & 4 != 0 {
            st.fly = !st.fly;
            st.noclip = false;
            notify(&format!("fly {}", on(st.fly)));
        }
        if pressed & 8 != 0 {
            st.noclip = !st.noclip;
            st.fly = false;
            notify(&format!("noclip {}", on(st.noclip)));
        }

        if pressed & 16 != 0 && st.explore == Explore::Off {
            let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
            let name = PEDS[(nanos as usize / 1000) % PEDS.len()];
            let model = joaat(name);
            call("REQUEST_MODEL", &[u64::from(model)]);
            st.explore = Explore::Loading(model, 0);
            notify(&format!("explore: becoming {name}"));
        }
        explore(&mut st, player, me);

        if st.god {
            call("SET_PLAYER_INVINCIBLE", &[player, 1]);
            call("SET_ENTITY_INVINCIBLE", &[me, 1, 0]);
            call("SET_PED_CAN_RAGDOLL", &[me, 0]);
        }
        if st.speed && veh == 0 {
            call("SET_PED_MOVE_RATE_OVERRIDE", &[me, fl(2.5)]);
            call("SET_SUPER_JUMP_THIS_FRAME", &[player]);
        }

        let ent = if veh != 0 { veh } else { me };
        let flying = st.fly || st.noclip;
        // Leaving flight, or flying something else now: give the old entity its physics back.
        if st.flying != 0 && (!flying || u64::from(st.flying) != ent) {
            let old = u64::from(st.flying);
            call("FREEZE_ENTITY_POSITION", &[old, 0]);
            call("SET_ENTITY_COLLISION", &[old, 1, 1]);
            st.flying = 0;
        }
        if !flying {
            return;
        }
        st.flying = ent as u32;
        call("FREEZE_ENTITY_POSITION", &[ent, 1]);
        call("SET_ENTITY_COLLISION", &[ent, u64::from(!st.noclip), 1]);

        let dt = unfl(call("GET_FRAME_TIME", &[])[0]).clamp(0.0, 0.1);
        let rot = call("GET_GAMEPLAY_CAM_ROT", &[2]);
        let (pitch, yaw) = (unfl(rot[0]).to_radians(), unfl(rot[2]).to_radians());
        let fwd = [-yaw.sin() * pitch.cos(), yaw.cos() * pitch.cos(), pitch.sin()];
        let right = [yaw.cos(), yaw.sin(), 0.0];
        let mut d = [0.0f32; 3];
        let mut add = |v: [f32; 3], k: f32| (0..3).for_each(|i| d[i] += v[i] * k);
        if down(VK_W) {
            add(fwd, 1.0);
        }
        if down(VK_S) {
            add(fwd, -1.0);
        }
        if down(VK_D) {
            add(right, 1.0);
        }
        if down(VK_A) {
            add(right, -1.0);
        }
        if down(VK_SPACE) {
            add([0.0, 0.0, 1.0], 1.0);
        }
        if down(VK_CONTROL) {
            add([0.0, 0.0, 1.0], -1.0);
        }
        let speed = if down(VK_SHIFT) { 60.0 } else { 15.0 } * dt;
        let p = call("GET_ENTITY_COORDS", &[ent, 0]);
        let (x, y, z) = (unfl(p[0]) + d[0] * speed, unfl(p[1]) + d[1] * speed, unfl(p[2]) + d[2] * speed);
        call("SET_ENTITY_COORDS_NO_OFFSET", &[ent, fl(x), fl(y), fl(z), 0, 0, 0]);
        call("SET_ENTITY_HEADING", &[ent, fl(unfl(rot[2]))]);
    }
}
