//! Keeps missions working after the player's ped is replaced.
//!
//! Changing the player's model makes a new ped; a mission script still holds the old handle
//! and hands it to natives, which find nothing, and the mission stalls. Every native that
//! takes a ped or an entity (per `entity-args-1158.16.txt`) is routed through here: an
//! argument equal to the old handle becomes the new one. GET_ENTITY_MODEL of the player's
//! ped, asked by a script, answers the original model, so scripts checking which story
//! character is played still find theirs.
//!
//! As for PLAYER_PED_ID, only handler slots of the native table (data) are written.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use crate::natives::{Ctx, Handler};

include!(concat!(env!("OUT_DIR"), "/thunks.rs"));

#[allow(clippy::declare_interior_mutable_const)]
const ZERO: AtomicUsize = AtomicUsize::new(0);
#[allow(clippy::declare_interior_mutable_const)]
const ZERO32: AtomicU32 = AtomicU32::new(0);
static ORIGINAL: [AtomicUsize; MAX] = [ZERO; MAX];
static MASK: [AtomicU32; MAX] = [ZERO32; MAX];

/// The replaced ped's handle (0: none) and the one that took its place.
static FROM: AtomicU32 = AtomicU32::new(0);
static TO: AtomicU32 = AtomicU32::new(0);
/// The model scripts are told the player's ped has (0: the real one).
static SHOWN_MODEL: AtomicU32 = AtomicU32::new(0);
static GET_ENTITY_MODEL: AtomicUsize = AtomicUsize::new(0);

unsafe extern "C" fn remap<const I: usize>(ctx: *mut Ctx) {
    let original = ORIGINAL[I].load(Ordering::Relaxed);
    let from = FROM.load(Ordering::Relaxed);
    if from != 0 {
        let to = TO.load(Ordering::Relaxed);
        let c = &mut *ctx;
        let mask = MASK[I].load(Ordering::Relaxed);
        for i in 0..(c.arg_count as usize).min(32) {
            if mask & (1 << i) != 0 {
                let a = c.args.add(i);
                if *a as u32 == from {
                    *a = (*a & !0xffff_ffff) | u64::from(to);
                }
            }
        }
    }
    let f: Handler = std::mem::transmute(original);
    f(ctx);
    let shown = SHOWN_MODEL.load(Ordering::Relaxed);
    if shown != 0 && original == GET_ENTITY_MODEL.load(Ordering::Relaxed) {
        let c = &mut *ctx;
        if c.arg_count >= 1 && *c.args as u32 == TO.load(Ordering::Relaxed) {
            *c.ret = (*c.ret & !0xffff_ffff) | u64::from(shown);
        }
    }
}

/// From now on scripts' `from` means `to`, and the player's ped shows as `model`.
pub fn redirect(from: u32, to: u32, model: u32) {
    TO.store(to, Ordering::SeqCst);
    SHOWN_MODEL.store(model, Ordering::SeqCst);
    FROM.store(from, Ordering::SeqCst);
}

/// Back to plain calls.
pub fn clear() {
    FROM.store(0, Ordering::SeqCst);
    SHOWN_MODEL.store(0, Ordering::SeqCst);
}

pub fn from() -> u32 {
    FROM.load(Ordering::Relaxed)
}

pub fn to() -> u32 {
    TO.load(Ordering::Relaxed)
}

/// Reads the entity-argument map: handler address -> argument mask. Natives that share a
/// handler but disagree on the mask are left out.
pub fn load(file: &Path, rvas: &HashMap<u64, usize>, base: usize) -> Result<HashMap<usize, u32>, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut by_handler: HashMap<usize, Option<u32>> = HashMap::new();
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let mut p = line.split_whitespace();
        let (Some(h), Some(m)) = (p.next(), p.next()) else { continue };
        let (Ok(h), Ok(m)) = (u64::from_str_radix(h, 16), u32::from_str_radix(m, 16)) else { continue };
        let Some(&rva) = rvas.get(&h) else { continue };
        let e = by_handler.entry(base + rva).or_insert(Some(m));
        if *e != Some(m) {
            *e = None;
        }
    }
    Ok(by_handler.into_iter().filter_map(|(h, m)| m.map(|m| (h, m))).collect())
}

/// Routes every slot whose handler is in `masks` through a remap entry point; `write`
/// writes one slot. Returns (slots hooked, handlers hooked).
pub fn install(slots: &[(usize, usize)], masks: &HashMap<usize, u32>, get_entity_model: usize, skip: usize, write: impl Fn(usize, usize) -> bool) -> (usize, usize) {
    GET_ENTITY_MODEL.store(get_entity_model, Ordering::SeqCst);
    let mut index: HashMap<usize, usize> = HashMap::new();
    let mut hooked = 0;
    for &(slot, handler) in slots {
        if handler == skip {
            continue;
        }
        let Some(&mask) = masks.get(&handler) else { continue };
        let i = match index.get(&handler) {
            Some(&i) => i,
            None => {
                let i = index.len();
                if i >= MAX {
                    break;
                }
                ORIGINAL[i].store(handler, Ordering::SeqCst);
                MASK[i].store(mask, Ordering::SeqCst);
                index.insert(handler, i);
                i
            }
        };
        if write(slot, THUNKS[i] as *const () as usize) {
            hooked += 1;
        }
    }
    (hooked, index.len())
}
