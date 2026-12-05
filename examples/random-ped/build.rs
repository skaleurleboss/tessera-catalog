// One remapping entry point per hooked native (remap::<0> .. remap::<MAX-1>): each knows its
// own original handler by its index, with no code written at run time.
use std::fmt::Write as _;

const MAX: usize = 1536;

fn main() {
    let mut s = format!("pub const MAX: usize = {MAX};\npub static THUNKS: [Handler; MAX] = [\n");
    for i in 0..MAX {
        let _ = writeln!(s, "    remap::<{i}>,");
    }
    s.push_str("];\n");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("thunks.rs");
    std::fs::write(out, s).unwrap();
    println!("cargo:rerun-if-changed=build.rs");
}
