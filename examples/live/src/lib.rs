//! live, a Tessera mod for GTA V Enhanced 1158.16 (story mode): a console into the running
//! game. `tessera send live <commands>` calls the game's script functions (natives) by name
//! at the next frame and prints what they return; nothing to rebuild or restart.
//!
//!   tessera send live "GET_ENTITY_COORDS me true"
//!   tessera send live "SET_ENTITY_HEALTH me 200; GET_ENTITY_HEALTH me"
//!   tessera send live "model #adder; CREATE_VEHICLE #adder ahead 0 true false false"
//!   tessera send live find VEHICLE_COLOUR
//!
//! Arguments follow the native's signature (names-1158.16.txt): numbers, true/false,
//! "text", #name (the game's hash of a name), & (an out value, printed after the call),
//! me (the player's ped), player, veh (the player's vehicle), here / ahead (three
//! coordinates: the player's, or 5 m in front), $ (the previous result), $name (a result
//! kept by `name = NATIVE ...`).
//! `model #name` waits (up to 10 s) for a model to load before the next command;
//! `wait <seconds>` waits that much game time (a paused game does not count).
//!
//! It runs inside a script's call of GET_GAME_TIMER, whose handler slot in the native table
//! (data, not code) is pointed at ours, once a frame.

#[path = "../../random-ped/src/table.rs"]
mod table;

use std::collections::{HashMap, VecDeque};
use std::ffi::{c_char, CStr, CString};
use std::path::Path;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use tessera_sdk::{Api, TesseraApi};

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

struct Native {
    name: String,
    handler: usize,
    ret: String,
    params: Vec<String>,
    sig: String,
}

static API: OnceLock<Api<'static>> = OnceLock::new();
static NATIVES: OnceLock<(Vec<Native>, HashMap<String, usize>)> = OnceLock::new();
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static LAST_FRAME: AtomicU32 = AtomicU32::new(u32::MAX);
static JOBS: Mutex<VecDeque<Job>> = Mutex::new(VecDeque::new());
/// `name = NATIVE ...` keeps a result as `$name` (across commands and sends).
static VARS: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);

struct Job {
    commands: Vec<String>,
    next: usize,
    out: String,
    last: u64,
    /// A model being waited for, and since which frame.
    waiting: Option<(u32, u32)>,
    /// `wait`: the game timer (ms) to wait for.
    until: Option<i32>,
    reply: Sender<String>,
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
    let Some(api) = Api::new(raw, "live") else { return 1 };
    let (base, size) = api.module();
    if api.game_id() != "gta5-enhanced" || size != BUILD_IMAGE_SIZE {
        api.log(&format!("made for GTA V Enhanced 1.0.1158.16; this is {} ({size:#x}): not loaded", api.game_id()));
        return 2;
    }
    let dir = std::path::PathBuf::from(CStr::from_ptr(mod_dir).to_string_lossy().into_owned());
    let natives = match load(&dir.join("names-1158.16.txt"), base) {
        Ok(n) => n,
        Err(e) => {
            api.log(&format!("{e}; not loaded"));
            return 3;
        }
    };
    api.log(&format!("{} natives by name", natives.0.len()));
    let _ = NATIVES.set(natives);
    if let Err(e) = tessera_sdk::channel::serve("live", answer) {
        api.log(&format!("channel live: {e}; not loaded"));
        return 4;
    }
    let _ = API.set(api);
    std::thread::spawn(move || install(base));
    0
}

fn load(file: &Path, base: usize) -> Result<(Vec<Native>, HashMap<String, usize>), String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut list = Vec::new();
    let mut by_name = HashMap::new();
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let mut p = line.splitn(6, ' ');
        let (Some(name), Some(hash), Some(rva), Some(ret), Some(types), Some(sig)) = (p.next(), p.next(), p.next(), p.next(), p.next(), p.next()) else { continue };
        let (Ok(_), Ok(rva)) = (u64::from_str_radix(hash, 16), usize::from_str_radix(rva, 16)) else { continue };
        let ret = ret.replace('~', " ");
        let params: Vec<String> = if types == "-" { Vec::new() } else { types.split(',').map(|t| t.replace('~', " ")).collect() };
        by_name.insert(name.to_string(), list.len());
        by_name.insert(format!("0X{hash}"), list.len());
        list.push(Native { name: name.to_string(), handler: base + rva, ret, params, sig: sig.to_string() });
    }
    for need in ["GET_FRAME_COUNT", "GET_GAME_TIMER", "PLAYER_PED_ID", "PLAYER_ID", "GET_VEHICLE_PED_IS_IN", "GET_ENTITY_COORDS", "GET_OFFSET_FROM_ENTITY_IN_WORLD_COORDS", "HAS_MODEL_LOADED", "REQUEST_MODEL", "IS_MODEL_IN_CDIMAGE"] {
        if !by_name.contains_key(need) {
            return Err(format!("{need} is not in {}", file.display()));
        }
    }
    Ok((list, by_name))
}

fn install(base: usize) {
    let Some((list, by_name)) = NATIVES.get() else { return };
    let target = list[by_name["GET_GAME_TIMER"]].handler;
    let started = Instant::now();
    loop {
        if let Some(slots) = table::slots(base) {
            if slots.len() > 6000 {
                let hits: Vec<usize> = slots.iter().filter(|(_, h)| *h == target).map(|(s, _)| *s).collect();
                if hits.len() != 1 {
                    log(&format!("native table: GET_GAME_TIMER's handler is in {} slots (1 expected): console off", hits.len()));
                    return;
                }
                ORIGINAL.store(target, Ordering::SeqCst);
                let ours = hooked as *const () as usize;
                let api = API.get().expect("set before the thread");
                // SAFETY: an aligned pointer-sized slot of the table, written in one store.
                let ok = unsafe { api.write_memory(hits[0], &ours.to_ne_bytes()) };
                log(&format!("console {}: tessera send live <commands>", if ok { "on" } else { "off (write failed)" }));
                return;
            }
        }
        if started.elapsed() > Duration::from_secs(300) {
            log("native table: not filled after 300 s: console off");
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The channel's side: `find`/`help` at once, the rest queued for the next frame.
fn answer(line: &str) -> String {
    let line = line.trim();
    let Some((list, _)) = NATIVES.get() else { return "not ready".into() };
    if line.is_empty() || line == "help" {
        return "commands separated by ;  e.g. GET_ENTITY_COORDS me true | find <part of a name> | model #name\n\
                arguments: numbers, true/false, \"text\", #name, &, me, player, veh, here, ahead, $"
            .into();
    }
    if let Some(part) = line.strip_prefix("find ") {
        let part = part.trim().to_uppercase();
        let hits: Vec<String> = list.iter().filter(|n| n.name.contains(&part)).take(40).map(|n| format!("{} {}", n.name, n.sig)).collect();
        return if hits.is_empty() { format!("no native with {part}") } else { hits.join("\n") };
    }
    if ORIGINAL.load(Ordering::Relaxed) == 0 {
        return "the console is not on yet (the game is still loading)".into();
    }
    let (tx, rx) = channel();
    let commands = split_commands(line);
    JOBS.lock().unwrap().push_back(Job { commands, next: 0, out: String::new(), last: 0, waiting: None, until: None, reply: tx });
    // Long enough for a game paused while its window is in the background, or for `wait`.
    rx.recv_timeout(Duration::from_secs(600))
        .unwrap_or_else(|_| "no answer in 10 min: no script ran a frame (paused, or in a menu?)".into())
}

fn split_commands(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                cur.push(c);
            }
            ';' if !quoted => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

unsafe extern "C" fn hooked(ctx: *mut Ctx) {
    if let Some(n) = NATIVES.get() {
        let frame = call_named(n, "GET_FRAME_COUNT", &[])[0] as u32;
        if LAST_FRAME.swap(frame, Ordering::Relaxed) != frame {
            if std::panic::catch_unwind(|| run_jobs(n, frame)).is_err() {
                log("a panic in a console command");
            }
        }
    }
    let original: Handler = std::mem::transmute(ORIGINAL.load(Ordering::Relaxed));
    original(ctx);
}

unsafe fn call(handler: usize, args: &[u64]) -> [u64; 3] {
    let mut ret = [0u64; 3];
    let mut a = [0u64; 32];
    a[..args.len()].copy_from_slice(args);
    let mut ctx = Ctx { ret: ret.as_mut_ptr(), arg_count: args.len() as u32, _pad: 0, args: a.as_mut_ptr(), data_count: 0, _data: [0; 128] };
    let f: Handler = std::mem::transmute(handler);
    f(&mut ctx);
    ret
}

unsafe fn call_named(n: &(Vec<Native>, HashMap<String, usize>), name: &str, args: &[u64]) -> [u64; 3] {
    call(n.0[n.1[name]].handler, args)
}

fn run_jobs(n: &(Vec<Native>, HashMap<String, usize>), frame: u32) {
    let Ok(mut jobs) = JOBS.try_lock() else { return };
    let mut i = 0;
    while i < jobs.len() {
        // SAFETY: on the game's script thread, inside a script's native call.
        let done = unsafe { step(n, &mut jobs[i], frame) };
        if done {
            let job = jobs.remove(i).unwrap();
            let _ = job.reply.send(job.out);
        } else {
            i += 1;
        }
    }
}

/// Runs a job's commands until one has to wait for a later frame; true when it is done.
unsafe fn step(n: &(Vec<Native>, HashMap<String, usize>), job: &mut Job, frame: u32) -> bool {
    if let Some(until) = job.until {
        if (call_named(n, "GET_GAME_TIMER", &[])[0] as i32).wrapping_sub(until) < 0 {
            return false;
        }
        job.until = None;
    }
    if let Some((model, since)) = job.waiting {
        if call_named(n, "HAS_MODEL_LOADED", &[u64::from(model)])[0] & 0xff != 0 {
            job.out.push_str(&format!("model {model:#010x} loaded\n"));
            job.waiting = None;
        } else if frame.wrapping_sub(since) > 600 {
            job.out.push_str(&format!("model {model:#010x} did not load; stopped\n"));
            return true;
        } else {
            return false;
        }
    }
    while job.next < job.commands.len() {
        let cmd = job.commands[job.next].clone();
        job.next += 1;
        // `name = rest`: the result of rest kept as $name.
        let (var, body) = match cmd.split_once('=') {
            Some((v, b)) if !v.trim().is_empty() && v.trim().chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => (Some(v.trim().to_string()), b.trim().to_string()),
            _ => (None, cmd.clone()),
        };
        match run(n, &body, job.last) {
            Ok(Outcome::Value(text, raw)) => {
                job.last = raw;
                if let Some(v) = var {
                    VARS.lock().unwrap().get_or_insert_with(HashMap::new).insert(v, raw);
                }
                job.out.push_str(&format!("{cmd}\n  = {text}\n"));
            }
            Ok(Outcome::Wait(ms)) => {
                job.until = Some((call_named(n, "GET_GAME_TIMER", &[])[0] as i32).wrapping_add(ms));
                job.out.push_str(&format!("{cmd}\n"));
                return false;
            }
            Ok(Outcome::WaitModel(model)) => {
                job.waiting = Some((model, frame));
                job.out.push_str(&format!("{cmd}\n"));
                return false;
            }
            Err(e) => {
                job.out.push_str(&format!("{cmd}\n  ! {e}\n"));
                return true;
            }
        }
    }
    true
}

enum Outcome {
    Value(String, u64),
    WaitModel(u32),
    /// Milliseconds of game time.
    Wait(i32),
}

fn tokens(cmd: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in cmd.chars() {
        match c {
            '"' => {
                if quoted {
                    out.push(format!("\"{cur}"));
                    cur.clear();
                }
                quoted = !quoted;
            }
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn joaat(name: &str) -> u32 {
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

fn int(t: &str) -> Option<i64> {
    let (neg, t) = t.strip_prefix('-').map_or((false, t), |r| (true, r));
    let v = if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) { i64::from_str_radix(h, 16).ok()? } else { t.parse().ok()? };
    Some(if neg { -v } else { v })
}

/// One command: a native call, or `model #name`.
unsafe fn run(n: &(Vec<Native>, HashMap<String, usize>), cmd: &str, last: u64) -> Result<Outcome, String> {
    let t = tokens(cmd);
    let Some(first) = t.first() else { return Err("empty".into()) };
    let me = call_named(n, "PLAYER_PED_ID", &[])[0] as u32 as u64;
    // Expand words that stand for values.
    let mut words: Vec<String> = Vec::new();
    for w in &t[1..] {
        match w.as_str() {
            "here" | "ahead" => {
                let v = if w == "here" {
                    call_named(n, "GET_ENTITY_COORDS", &[me, 1])
                } else {
                    call_named(n, "GET_OFFSET_FROM_ENTITY_IN_WORLD_COORDS", &[me, 0, u64::from(5.0f32.to_bits()), 0])
                };
                for x in v {
                    words.push(format!("{}", f32::from_bits(x as u32)));
                }
            }
            _ => words.push(w.clone()),
        }
    }
    if first == "wait" {
        let [secs] = &words[..] else { return Err("wait <seconds>".into()) };
        let secs: f32 = secs.parse().map_err(|_| "wait <seconds>".to_string())?;
        return Ok(Outcome::Wait((secs * 1000.0) as i32));
    }
    if first == "model" {
        let [m] = &words[..] else { return Err("model #name".into()) };
        let model = value(n, m, "Hash", me, last, &mut Vec::new(), &mut Vec::new())? as u32;
        if call_named(n, "IS_MODEL_IN_CDIMAGE", &[u64::from(model)])[0] & 0xff == 0 {
            return Err(format!("{m} is not a model of the game"));
        }
        call_named(n, "REQUEST_MODEL", &[u64::from(model)]);
        return Ok(Outcome::WaitModel(model));
    }
    let key = first.to_uppercase();
    let Some(&i) = n.1.get(&key) else { return Err(format!("no native {first} (try: find {})", key.split('_').next_back().unwrap_or(&key))) };
    let native = &n.0[i];
    if words.len() != native.params.len() {
        return Err(format!("{} takes {} argument(s): {}", native.name, native.params.len(), native.sig));
    }
    let mut strings: Vec<CString> = Vec::new();
    let mut outs: Vec<Box<[u64; 3]>> = Vec::new();
    let mut args = Vec::new();
    for (w, ty) in words.iter().zip(&native.params) {
        args.push(value(n, w, ty, me, last, &mut strings, &mut outs)?);
    }
    let ret = call(native.handler, &args);
    let mut text = show(&native.ret, ret);
    for (k, o) in outs.iter().enumerate() {
        text.push_str(&format!("  &{}: {} / {}", k + 1, o[0] as i64, f32::from_bits(o[0] as u32)));
    }
    Ok(Outcome::Value(text, ret[0]))
}

unsafe fn value(n: &(Vec<Native>, HashMap<String, usize>), w: &str, ty: &str, me: u64, last: u64, strings: &mut Vec<CString>, outs: &mut Vec<Box<[u64; 3]>>) -> Result<u64, String> {
    let bad = || format!("{w} is not a {ty}");
    Ok(match w {
        "me" => me,
        "player" => call_named(n, "PLAYER_ID", &[])[0] as u32 as u64,
        "veh" => call_named(n, "GET_VEHICLE_PED_IS_IN", &[me, 0])[0] as u32 as u64,
        "$" => last,
        _ if w.starts_with('$') => *VARS.lock().unwrap().get_or_insert_with(HashMap::new).get(&w[1..]).ok_or_else(|| format!("no variable {w}"))?,
        "true" => 1,
        "false" => 0,
        "&" => {
            let mut b = Box::new([0u64; 3]);
            let p = b.as_mut_ptr() as u64;
            outs.push(b);
            p
        }
        _ if w.starts_with('#') => u64::from(joaat(&w[1..])),
        _ if w.starts_with('"') => {
            let s = CString::new(&w[1..]).map_err(|_| bad())?;
            let p = s.as_ptr() as u64;
            strings.push(s);
            p
        }
        _ if ty == "float" => u64::from(w.parse::<f32>().map_err(|_| bad())?.to_bits()),
        _ => int(w).ok_or_else(bad)? as u64,
    })
}

fn show(ty: &str, r: [u64; 3]) -> String {
    let f = |x: u64| f32::from_bits(x as u32);
    match ty {
        "void" => "done".into(),
        "float" => format!("{}", f(r[0])),
        "BOOL" => format!("{}", r[0] as u32 != 0),
        "Vector3" => format!("{:.2} {:.2} {:.2}", f(r[0]), f(r[1]), f(r[2])),
        "Hash" => format!("{:#010x}", r[0] as u32),
        "const char*" => {
            if r[0] == 0 {
                "(null)".into()
            } else {
                // SAFETY: the native returned a C string.
                unsafe { CStr::from_ptr(r[0] as *const c_char).to_string_lossy().into_owned() }
            }
        }
        _ => format!("{}", r[0] as i32),
    }
}
