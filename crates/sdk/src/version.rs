//! A Windows file's version (`VS_FIXEDFILEINFO`), and matching it against a manifest's or a
//! profile's list of builds.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO};

/// `"a.b.c.d"` from the file's fixed version block, or `None` when it has none.
pub fn file_version(path: &Path) -> Option<String> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: the buffer is sized by the first call; VerQueryValueW points into it.
    unsafe {
        let size = GetFileVersionInfoSizeW(wide.as_ptr(), std::ptr::null_mut());
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(wide.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let root: Vec<u16> = "\\".encode_utf16().chain(Some(0)).collect();
        let mut info: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        if VerQueryValueW(data.as_ptr().cast(), root.as_ptr(), &mut info, &mut len) == 0
            || info.is_null()
            || (len as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        let f = &*(info as *const VS_FIXEDFILEINFO);
        if f.dwSignature != 0xFEEF04BD {
            return None;
        }
        Some(format!(
            "{}.{}.{}.{}",
            f.dwFileVersionMS >> 16,
            f.dwFileVersionMS & 0xFFFF,
            f.dwFileVersionLS >> 16,
            f.dwFileVersionLS & 0xFFFF
        ))
    }
}

/// Whether `version` is one of `builds`. An entry may end in `.*` (`1.0.1158.*`) to take every
/// build under it; a lone `*` takes any version, even none. No version matches nothing else.
pub fn matches(builds: &[String], version: Option<&str>) -> bool {
    builds.iter().any(|b| {
        if b == "*" {
            return true;
        }
        let Some(v) = version else { return false };
        match b.strip_suffix(".*") {
            Some(prefix) => v.starts_with(prefix) && v[prefix.len()..].starts_with('.'),
            None => b == v,
        }
    })
}

/// Compares two dotted versions (`1.2.10` > `1.2.9`), numbers by number, a missing part read as
/// 0. A pre-release (`1.2.0-beta`) comes before its release; text after `+` is ignored.
pub fn compare(a: &str, b: &str) -> std::cmp::Ordering {
    fn split(v: &str) -> (Vec<u64>, Option<&str>) {
        let v = v.trim().trim_start_matches(['v', 'V']);
        let v = v.split('+').next().unwrap_or("");
        let (core, pre) = match v.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (v, None),
        };
        (core.split('.').map(|n| n.trim().parse().unwrap_or(0)).collect(), pre)
    }
    let ((a, ap), (b, bp)) = (split(a), split(b));
    for i in 0..a.len().max(b.len()) {
        let o = a.get(i).unwrap_or(&0).cmp(b.get(i).unwrap_or(&0));
        if o.is_ne() {
            return o;
        }
    }
    match (ap, bp) {
        (None, None) => std::cmp::Ordering::Equal,
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (Some(x), Some(y)) => x.cmp(y),
    }
}

/// Whether `version` is in `range`, written as in Fabric's `fabric.mod.json`:
/// `*` (any), `1.2.3` or `=1.2.3` (that one), `>=1.2`, `>1.2`, `<=2`, `<2`, `^1.2` (1.2 or later,
/// same first number), `~1.2` (1.2 or later, same first two numbers), `1.x` / `1.2.*` (every
/// version under it). Several conditions separated by spaces must all hold; alternatives are
/// separated by `|`. A malformed range is an error, so a typo never passes as "any version".
pub fn in_range(range: &str, version: &str) -> Result<bool, String> {
    use std::cmp::Ordering::*;
    let range = range.trim();
    if range.is_empty() {
        return Ok(true);
    }
    let mut any = false;
    for alternative in range.split('|') {
        let mut all = true;
        let conds: Vec<&str> = alternative.split_whitespace().collect();
        if conds.is_empty() {
            return Err(format!("empty alternative in the version range {range:?}"));
        }
        for c in conds {
            let (op, v) = ["<=", ">=", "<", ">", "=", "^", "~"]
                .iter()
                .find_map(|op| c.strip_prefix(op).map(|v| (*op, v)))
                .unwrap_or(("", c));
            if v.is_empty() || !v.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '+' | '*')) {
                return Err(format!("not a version condition: {c:?} (in {range:?})"));
            }
            let wild = v == "*" || v.ends_with(".x") || v.ends_with(".X") || v.ends_with(".*");
            let ok = if wild {
                if !op.is_empty() {
                    return Err(format!("{c:?}: a wildcard takes no operator"));
                }
                let prefix = v.trim_end_matches(['*', 'x', 'X']).trim_end_matches('.');
                prefix.is_empty() || {
                    let want: Vec<&str> = prefix.split('.').collect();
                    let have: Vec<&str> = version.split(['-', '+']).next().unwrap_or("").split('.').collect();
                    want.iter().enumerate().all(|(i, w)| have.get(i).is_some_and(|h| h.parse::<u64>().ok() == w.parse::<u64>().ok() && w.parse::<u64>().is_ok()))
                }
            } else {
                let o = compare(version, v);
                let parts: Vec<u64> = v.split(['-', '+']).next().unwrap_or("").split('.').map(|n| n.parse().unwrap_or(0)).collect();
                let have: Vec<u64> = version.split(['-', '+']).next().unwrap_or("").split('.').map(|n| n.parse().unwrap_or(0)).collect();
                let same = |n: usize| (0..n).all(|i| have.get(i).unwrap_or(&0) == parts.get(i).unwrap_or(&0));
                match op {
                    "" | "=" => o == Equal,
                    ">=" => o != Less,
                    ">" => o == Greater,
                    "<=" => o != Greater,
                    "<" => o == Less,
                    "^" => o != Less && same(1),
                    "~" => o != Less && same(2.min(parts.len().max(1))),
                    _ => unreachable!(),
                }
            };
            all &= ok;
        }
        any |= all;
    }
    Ok(any)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn matching() {
        assert!(matches(&l(&["1.0.1158.16"]), Some("1.0.1158.16")));
        assert!(!matches(&l(&["1.0.1158.16"]), Some("1.0.1158.17")));
        assert!(matches(&l(&["1.0.1158.*"]), Some("1.0.1158.17")));
        assert!(!matches(&l(&["1.0.1158.*"]), Some("1.0.11580.1")));
        assert!(!matches(&l(&["1.0.1158.*"]), None));
        assert!(matches(&l(&["*"]), None));
        assert!(!matches(&[], Some("1.0.0.0")));
    }

    #[test]
    fn ranges() {
        let r = |range: &str, v: &str| in_range(range, v).unwrap();
        assert!(compare("1.2.10", "1.2.9").is_gt());
        assert!(compare("1.2", "1.2.0").is_eq());
        assert!(compare("1.2.0-beta", "1.2.0").is_lt());
        assert!(r("*", "0.1") && r("", "3"));
        assert!(r("1.2.3", "1.2.3") && !r("1.2.3", "1.2.4"));
        assert!(r(">=1.2", "1.2.0") && r(">=1.2", "2.0") && !r(">=1.2", "1.1.9"));
        assert!(r(">=1.2 <2", "1.9") && !r(">=1.2 <2", "2.0"));
        assert!(r("^1.2", "1.9.0") && !r("^1.2", "2.0.0") && !r("^1.2", "1.1"));
        assert!(r("~1.2", "1.2.7") && !r("~1.2", "1.3.0"));
        assert!(r("1.x", "1.7.3") && !r("1.x", "2.0") && r("1.2.*", "1.2.0") && !r("1.2.*", "1.20.0"));
        assert!(r("<1 | >=3", "3.1") && !r("<1 | >=3", "2"));
        assert!(in_range(">=", "1").is_err() && in_range("abc def!", "1").is_err() && in_range(">=1.x", "1").is_err());
    }

    #[test]
    fn reads_a_version() {
        // Every Windows has kernel32.dll with a version block.
        let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let v = file_version(&Path::new(&sys).join("System32").join("kernel32.dll")).expect("kernel32 version");
        assert_eq!(v.split('.').count(), 4);
        assert_eq!(file_version(Path::new(r"C:\does\not\exist.exe")), None);
    }
}
