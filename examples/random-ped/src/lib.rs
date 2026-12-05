//! random-ped, a Tessera mod for GTA V Enhanced 1158.16, story mode: once the player is in
//! control, the player takes the model of a random passer-by near them (a random one from a
//! list when nobody is around). F7 picks another. Cutscenes are skipped as they start.
//!
//! Missions too: changing the model makes a new ped, and a mission script still holding the
//! old one would wait for it forever; [`remap`] hands scripts the new ped where they pass the
//! old one, and tells them the player still has the story character's model. Peds that
//! belong to a script (a mission's crew, say) are not picked.
//!
//! How it runs on the game's script thread without touching the game's code: the handler of
//! PLAYER_PED_ID in the game's native table (data, not code) is pointed at ours; scripts call
//! it all the time, so ours runs inside a script's native call, once a frame does the mod's
//! work, then calls the game's own handler.

mod natives;
mod remap;
mod table;

use std::ffi::{c_char, CStr};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use natives::{joaat, Ctx, Natives};
use tessera_sdk::{Api, TesseraApi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_F7};

/// The build this mod's addresses are for: the size of GTA5_Enhanced.exe 1.0.1158.16 in memory.
const BUILD_IMAGE_SIZE: usize = 0x5b45200;

static API: OnceLock<Api<'static>> = OnceLock::new();
static NATIVES: OnceLock<Natives> = OnceLock::new();
/// Handler -> mask of its ped/entity arguments, for [`remap`].
static ENTITY_ARGS: OnceLock<HashMap<usize, u32>> = OnceLock::new();
/// Whether [`remap`] is in place (without it, no swap during a mission).
static REMAP_READY: AtomicBool = AtomicBool::new(false);
/// The story character's ped and model when the game started (or after a character switch).
static STORY_PED: AtomicU32 = AtomicU32::new(0);
static STORY_MODEL: AtomicU32 = AtomicU32::new(0);
/// The game's own PLAYER_PED_ID handler.
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static LAST_FRAME: AtomicU32 = AtomicU32::new(u32::MAX);
static DISABLED: AtomicBool = AtomicBool::new(false);
/// Frames the current cutscene has been asked to stop (0: none playing).
static CUTSCENE_FRAMES: AtomicU32 = AtomicU32::new(0);
static STATE: Mutex<State> = Mutex::new(State::Starting { checked: false, ready_frames: 0 });

/// Passers-by to pick from when nobody is near.
const FALLBACK: &[&str] = &[
    "a_m_y_hipster_01", "a_f_y_hipster_02", "a_m_m_beach_01", "a_f_m_bevhills_01", "a_m_y_business_01",
    "a_m_m_tourist_01", "a_f_y_tourist_01", "a_m_y_skater_01", "a_m_m_farmer_01", "a_f_y_fitness_01",
    "a_m_y_runner_01", "a_m_o_soucent_01", "a_f_m_downtown_01", "a_m_y_stbla_01", "a_m_m_hillbilly_01",
];

enum State {
    /// Waiting for the player to be in control; the first frames check the natives answer sensibly.
    Starting { checked: bool, ready_frames: u32 },
    /// A model was asked for; it is set once it has loaded.
    Loading { model: u32, frames: u32 },
    /// Done; F7 picks another.
    Idle,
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
    let Some(api) = Api::new(raw, "random-ped") else { return 1 };
    let (base, size) = api.module();
    if api.game_id() != "gta5-enhanced" || size != BUILD_IMAGE_SIZE {
        api.log(&format!("made for GTA V Enhanced 1.0.1158.16 (image {BUILD_IMAGE_SIZE:#x}); this is {} ({size:#x}): not loaded", api.game_id()));
        return 2;
    }
    let dir = PathBuf::from(CStr::from_ptr(mod_dir).to_string_lossy().into_owned());
    let natives = match Natives::load(&dir.join("natives-1158.16.txt"), base) {
        Ok((n, notes)) => {
            api.log(&format!("natives: {}", notes.join(", ")));
            n
        }
        Err(e) => {
            api.log(&format!("natives: {e}; not loaded"));
            return 3;
        }
    };
    match remap::load(&dir.join("entity-args-1158.16.txt"), &natives.rvas, base) {
        Ok(m) => {
            let _ = ENTITY_ARGS.set(m);
        }
        Err(e) => api.log(&format!("entity arguments: {e}; no swap during missions")),
    }
    let _ = NATIVES.set(natives);
    let _ = API.set(api);
    // The table fills once the game runs (it is paused now): the hook is put in from a thread.
    std::thread::spawn(move || install(base));
    0
}

fn install(base: usize) {
    let Some(n) = NATIVES.get() else { return };
    let target = n.addr("PLAYER_PED_ID");
    let started = Instant::now();
    loop {
        if let Some(slots) = table::slots(base) {
            if slots.len() > 6000 {
                let hits: Vec<usize> = slots.iter().filter(|(_, h)| *h == target).map(|(s, _)| *s).collect();
                if hits.len() != 1 {
                    log(&format!("native table: {} entries, but PLAYER_PED_ID's handler is in {} slots (1 expected): mod off", slots.len(), hits.len()));
                    return;
                }
                ORIGINAL.store(target, Ordering::SeqCst);
                let ours = hooked as *const () as usize;
                let api = API.get().expect("set before the thread");
                // SAFETY: an aligned pointer-sized slot of the table, written in one store.
                let ok = unsafe { api.write_memory(hits[0], &ours.to_ne_bytes()) };
                log(&format!(
                    "native table: {} entries after {:.1} s; PLAYER_PED_ID's slot {:#x} now calls the mod ({})",
                    slots.len(),
                    started.elapsed().as_secs_f32(),
                    hits[0],
                    if ok { "written" } else { "write failed" }
                ));
                if !ok {
                    return;
                }
                if let Some(masks) = ENTITY_ARGS.get() {
                    let (hooked, handlers) = remap::install(&slots, masks, n.addr("GET_ENTITY_MODEL"), target, |slot, f| {
                        // SAFETY: as above.
                        unsafe { api.write_memory(slot, &f.to_ne_bytes()) }
                    });
                    log(&format!("{hooked} slots of {handlers} natives that take a ped now go through the remap"));
                    REMAP_READY.store(hooked > 0, Ordering::SeqCst);
                }
                return;
            }
        }
        if started.elapsed() > Duration::from_secs(300) {
            log("native table: not filled after 300 s: mod off");
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Our PLAYER_PED_ID: the mod's work once a frame, then the game's own.
unsafe extern "C" fn hooked(ctx: *mut Ctx) {
    if !DISABLED.load(Ordering::Relaxed) {
        if let Some(n) = NATIVES.get() {
            let frame = n.call("GET_FRAME_COUNT", &[]) as u32;
            if LAST_FRAME.swap(frame, Ordering::Relaxed) != frame {
                // A panic must never cross into the game.
                if std::panic::catch_unwind(|| tick(n, frame)).is_err() {
                    DISABLED.store(true, Ordering::Relaxed);
                    log("a panic in the mod's frame work: mod off");
                }
            }
        }
    }
    let original: natives::Handler = std::mem::transmute(ORIGINAL.load(Ordering::Relaxed));
    original(ctx);
}

fn tick(n: &Natives, frame: u32) {
    let Ok(mut state) = STATE.try_lock() else { return };
    // SAFETY: inside a script's native call, on the game's script thread.
    unsafe {
        let player = n.call("PLAYER_ID", &[]);
        let ped = n.call("PLAYER_PED_ID", &[]) as u32 as u64;
        skip_cutscene(n, frame);
        follow_player(n, ped as u32);
        match &mut *state {
            State::Starting { checked, ready_frames } => {
                if !*checked {
                    *checked = true;
                    let by_player = n.call("GET_PLAYER_PED", &[player]) as u32 as u64;
                    let exists = n.call("DOES_ENTITY_EXIST", &[ped]) & 0xff != 0;
                    let model = n.call("GET_ENTITY_MODEL", &[ped]) as u32;
                    log(&format!(
                        "first frame {frame}: player {player}, ped {ped} (GET_PLAYER_PED {by_player}), exists {exists}, model {model:#010x} ({})",
                        model_name(model)
                    ));
                    STORY_PED.store(ped as u32, Ordering::SeqCst);
                    STORY_MODEL.store(model, Ordering::SeqCst);
                    if ped == 0 || by_player != ped {
                        DISABLED.store(true, Ordering::Relaxed);
                        log("the natives do not agree (ped and GET_PLAYER_PED differ): mod off");
                        return;
                    }
                }
                let playing = n.call("IS_PLAYER_PLAYING", &[player]) & 0xff != 0;
                let control = n.call("IS_PLAYER_CONTROL_ON", &[player]) & 0xff != 0;
                let free = REMAP_READY.load(Ordering::Relaxed) || !on_mission(n);
                *ready_frames = if playing && control && free { *ready_frames + 1 } else { 0 };
                // About five seconds in control first (the loading screen and intro over).
                if *ready_frames > 300 {
                    *state = pick(n, ped, frame);
                }
            }
            State::Loading { model, frames } => {
                *frames += 1;
                if on_mission(n) && !REMAP_READY.load(Ordering::Relaxed) {
                    // A mission started while the model loaded: give up on it.
                    n.call("SET_MODEL_AS_NO_LONGER_NEEDED", &[u64::from(*model)]);
                    log("a mission started: the model stays; F7 once it is over");
                    *state = State::Idle;
                } else if n.call("HAS_MODEL_LOADED", &[u64::from(*model)]) & 0xff != 0 {
                    n.call("SET_PLAYER_MODEL", &[player, u64::from(*model)]);
                    let new_ped = n.call("PLAYER_PED_ID", &[]) as u32 as u64;
                    n.call("SET_PED_DEFAULT_COMPONENT_VARIATION", &[new_ped]);
                    n.call("SET_MODEL_AS_NO_LONGER_NEEDED", &[u64::from(*model)]);
                    let now = n.call("GET_ENTITY_MODEL", &[new_ped]) as u32;
                    if REMAP_READY.load(Ordering::Relaxed) {
                        // Scripts' handle of the story character's ped now means the new one.
                        remap::redirect(STORY_PED.load(Ordering::Relaxed), new_ped as u32, STORY_MODEL.load(Ordering::Relaxed));
                    }
                    log(&format!("player model set to {model:#010x}, the player's ped is now {new_ped} with model {now:#010x} (F7: another)"));
                    *state = State::Idle;
                } else if *frames > 600 {
                    n.call("SET_MODEL_AS_NO_LONGER_NEEDED", &[u64::from(*model)]);
                    log(&format!("model {model:#010x} did not load in 600 frames; F7 to try another"));
                    *state = State::Idle;
                }
            }
            State::Idle => {
                // Bit 0: pressed since the last call.
                if GetAsyncKeyState(i32::from(VK_F7)) & 1 != 0 {
                    if on_mission(n) && !REMAP_READY.load(Ordering::Relaxed) {
                        log("F7: on a mission and no remap, the model stays (it would break the mission)");
                    } else {
                        *state = pick(n, ped, frame);
                    }
                }
            }
        }
    }
}

/// Drops the remap when it no longer holds: the old handle names a live entity again, or the
/// game gave the player another ped (a character switch); that ped is the story one then.
unsafe fn follow_player(n: &Natives, ped: u32) {
    let from = remap::from();
    if from == 0 {
        // No swap holds: the player's ped is the story character's.
        if ped != STORY_PED.load(Ordering::Relaxed) && ped != 0 {
            STORY_PED.store(ped, Ordering::Relaxed);
            STORY_MODEL.store(n.call("GET_ENTITY_MODEL", &[u64::from(ped)]) as u32, Ordering::Relaxed);
        }
        return;
    }
    if ped != remap::to() {
        remap::clear();
        STORY_PED.store(ped, Ordering::Relaxed);
        STORY_MODEL.store(n.call("GET_ENTITY_MODEL", &[u64::from(ped)]) as u32, Ordering::Relaxed);
        log(&format!("the game gave the player ped {ped} (a character switch?): remap off"));
    } else if n.call("DOES_ENTITY_EXIST", &[u64::from(from)]) & 0xff != 0 {
        remap::clear();
        log(&format!("handle {from} names an entity again: remap off"));
    }
}

/// Whether a story mission is on.
unsafe fn on_mission(n: &Natives) -> bool {
    n.call("GET_MISSION_FLAG", &[]) & 0xff != 0
}

/// Ends a playing cutscene the way the player's skip does; if it is still playing a second
/// later, ends it at once.
unsafe fn skip_cutscene(n: &Natives, frame: u32) {
    if n.call("IS_CUTSCENE_PLAYING", &[]) & 0xff == 0 {
        CUTSCENE_FRAMES.store(0, Ordering::Relaxed);
        return;
    }
    let asked = CUTSCENE_FRAMES.fetch_add(1, Ordering::Relaxed);
    if asked == 0 {
        n.call("STOP_CUTSCENE", &[0]);
        log(&format!("frame {frame}: a cutscene is playing: skipped"));
    } else if asked == 60 {
        n.call("STOP_CUTSCENE_IMMEDIATELY", &[]);
        log(&format!("frame {frame}: the cutscene still plays a second later: stopped at once"));
    }
}

/// A random human passer-by's model near the player (or from [`FALLBACK`]), asked to load.
unsafe fn pick(n: &Natives, ped: u64, frame: u32) -> State {
    let current = n.call("GET_ENTITY_MODEL", &[ped]) as u32;
    // Script array: the first 8-byte slot is its size, then one ped per slot.
    let mut array = [0u64; 1 + 32];
    array[0] = 32;
    let found = n.call("GET_PED_NEARBY_PEDS", &[ped, array.as_mut_ptr() as u64, u64::MAX]) as u32 as usize;
    let mut models: Vec<u32> = Vec::new();
    for &p in array.iter().skip(1).take(found.min(32)) {
        let p = p as u32 as u64;
        if p == 0 || n.call("DOES_ENTITY_EXIST", &[p]) & 0xff == 0 || n.call("IS_ENTITY_DEAD", &[p, 0]) & 0xff != 0 {
            continue;
        }
        if n.call("IS_PED_HUMAN", &[p]) & 0xff == 0 || n.call("IS_ENTITY_A_MISSION_ENTITY", &[p]) & 0xff != 0 {
            continue;
        }
        let m = n.call("GET_ENTITY_MODEL", &[p]) as u32;
        if m != current && !models.contains(&m) {
            models.push(m);
        }
    }
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    let seed = frame ^ nanos ^ std::process::id().rotate_left(7);
    let (model, from) = if models.is_empty() {
        let name = FALLBACK[(rand(seed) as usize) % FALLBACK.len()];
        (joaat(name), format!("the list ({name})"))
    } else {
        (models[(rand(seed) as usize) % models.len()], format!("one of {} passers-by near the player", models.len()))
    };
    n.call("REQUEST_MODEL", &[u64::from(model)]);
    log(&format!("{found} peds near the player; picked {model:#010x} from {from}"));
    State::Loading { model, frames: 0 }
}

fn rand(seed: u32) -> u32 {
    let mut x = seed.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^ (x >> 12)
}

fn model_name(model: u32) -> &'static str {
    match model {
        m if m == joaat("player_zero") => "Michael",
        m if m == joaat("player_one") => "Franklin",
        m if m == joaat("player_two") => "Trevor",
        _ => "not a main character",
    }
}
