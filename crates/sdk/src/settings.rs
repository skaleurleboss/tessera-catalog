//! A mod's settings: declared in its `manifest.txt`, set by the player in the app, read by the
//! mod from `settings.txt` in its folder. As NeoForge's config specs, every value has a type, a
//! default and its limits, so a wrong value in the file never reaches the mod.
//!
//! Declaring, one line per setting (the label after `:` is what the app shows):
//!
//! ```text
//! setting.godmode = bool false : Invincible
//! setting.speed   = float 1.0 0.1..10 : Vitesse du joueur
//! setting.cars    = int 20 1..200 : Voitures par vague
//! setting.mode    = choice normal normal|hard|insane : Difficulté
//! setting.title   = text Hello world : Texte à l'écran
//! ```
//!
//! The values (`settings.txt`, written by the app, `key = value`) are read back with
//! [`Settings::load`]; a C mod can read the same file itself.

use std::path::Path;

/// The type of a setting, with its limits.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Bool,
    Int { min: i64, max: i64 },
    Float { min: f64, max: f64 },
    Choice(Vec<String>),
    Text,
}

/// One declared setting.
#[derive(Debug, Clone, PartialEq)]
pub struct Setting {
    pub name: String,
    pub kind: Kind,
    pub default: String,
    pub label: String,
}

/// The file the values are kept in, in the mod's folder.
pub const FILE: &str = "settings.txt";

impl Setting {
    /// `<type> <default> [<limits>] [: <label>]`.
    pub fn parse(name: &str, text: &str) -> Result<Self, String> {
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return Err(format!("setting.{name}: a name is letters, digits, - and _"));
        }
        let (spec, label) = match text.split_once(':') {
            Some((s, l)) => (s.trim(), l.trim().to_string()),
            None => (text.trim(), String::new()),
        };
        let mut words = spec.split_whitespace();
        let kind = words.next().unwrap_or("");
        let err = |what: &str| Err(format!("setting.{name}: {what}"));
        let (kind, default) = match kind {
            "bool" => {
                let d = words.next().unwrap_or("false");
                (Kind::Bool, d.to_string())
            }
            "int" | "float" => {
                let Some(d) = words.next() else { return err("needs a default value") };
                let (lo, hi) = match words.next() {
                    Some(r) => match r.split_once("..") {
                        Some((a, b)) => (a, b),
                        None => return err("limits are written min..max"),
                    },
                    None => ("", ""),
                };
                if kind == "int" {
                    let p = |v: &str, or: i64| if v.is_empty() { Ok(or) } else { v.parse::<i64>().map_err(|_| format!("setting.{name}: {v:?} is not a whole number")) };
                    (Kind::Int { min: p(lo, i64::MIN)?, max: p(hi, i64::MAX)? }, d.to_string())
                } else {
                    let p = |v: &str, or: f64| if v.is_empty() { Ok(or) } else { v.parse::<f64>().map_err(|_| format!("setting.{name}: {v:?} is not a number")) };
                    (Kind::Float { min: p(lo, f64::NEG_INFINITY)?, max: p(hi, f64::INFINITY)? }, d.to_string())
                }
            }
            "choice" => {
                let Some(d) = words.next() else { return err("needs a default value") };
                let Some(options) = words.next() else { return err("needs its options, a|b|c") };
                (Kind::Choice(options.split('|').map(str::to_string).filter(|o| !o.is_empty()).collect()), d.to_string())
            }
            "text" => (Kind::Text, words.collect::<Vec<_>>().join(" ")),
            other => return err(&format!("unknown type {other:?} (bool, int, float, choice, text)")),
        };
        let s = Self { name: name.to_string(), kind, default, label };
        if let Kind::Int { min, max } = s.kind {
            if min > max {
                return err("min is above max");
            }
        }
        if let Kind::Float { min, max } = s.kind {
            if min > max {
                return err("min is above max");
            }
        }
        s.check(&s.default).map_err(|e| format!("setting.{name}: the default: {e}"))?;
        Ok(s)
    }

    /// The value as it should be stored, or why it is refused.
    pub fn check(&self, value: &str) -> Result<String, String> {
        let v = value.trim();
        match &self.kind {
            Kind::Bool => match v.to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" | "on" => Ok("true".into()),
                "false" | "0" | "no" | "off" => Ok("false".into()),
                _ => Err(format!("{v:?} is not true or false")),
            },
            Kind::Int { min, max } => {
                let n: i64 = v.parse().map_err(|_| format!("{v:?} is not a whole number"))?;
                if n < *min || n > *max {
                    return Err(format!("{n} is outside {}..{}", min, max));
                }
                Ok(n.to_string())
            }
            Kind::Float { min, max } => {
                let n: f64 = v.parse().map_err(|_| format!("{v:?} is not a number"))?;
                if !n.is_finite() || n < *min || n > *max {
                    return Err(format!("{n} is outside {min}..{max}"));
                }
                Ok(v.to_string())
            }
            Kind::Choice(options) => options.iter().find(|o| o.eq_ignore_ascii_case(v)).cloned().ok_or_else(|| format!("{v:?} is not one of {}", options.join(", "))),
            Kind::Text => {
                if v.contains(['#', '\n', '\r']) {
                    return Err("a text cannot hold # or a line break".into());
                }
                Ok(v.to_string())
            }
        }
    }
}

/// The settings a manifest's `setting.*` lines declare, and the errors in them.
pub fn declared(manifest: &[(String, String)]) -> (Vec<Setting>, Vec<String>) {
    let (mut ok, mut errors) = (Vec::new(), Vec::new());
    for (k, v) in manifest {
        if let Some(name) = k.strip_prefix("setting.") {
            match Setting::parse(name, v) {
                Ok(s) if ok.iter().any(|o: &Setting| o.name == s.name) => errors.push(format!("setting.{name} is declared twice")),
                Ok(s) => ok.push(s),
                Err(e) => errors.push(e),
            }
        }
    }
    (ok, errors)
}

/// A mod's settings, each with a valid value: the player's, or the default.
#[derive(Debug, Clone, Default)]
pub struct Settings {
    pub values: Vec<(String, String)>,
    /// Values in `settings.txt` that were refused (the default was used instead).
    pub refused: Vec<String>,
}

impl Settings {
    /// Reads `manifest.txt` and `settings.txt` in `mod_dir`.
    pub fn load(mod_dir: &Path) -> Self {
        let manifest = crate::Manifest::parse(&std::fs::read_to_string(mod_dir.join("manifest.txt")).unwrap_or_default());
        let saved = crate::parse_manifest(&std::fs::read_to_string(mod_dir.join(FILE)).unwrap_or_default());
        Self::resolve(&manifest.settings, &saved)
    }

    pub fn resolve(declared: &[Setting], saved: &[(String, String)]) -> Self {
        let mut out = Self::default();
        for s in declared {
            let v = match saved.iter().find(|(k, _)| *k == s.name) {
                Some((_, v)) => s.check(v).unwrap_or_else(|e| {
                    out.refused.push(format!("{}: {e}; the default {} is used", s.name, s.default));
                    s.default.clone()
                }),
                None => s.default.clone(),
            };
            out.values.push((s.name.clone(), v));
        }
        out
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.values.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub fn bool(&self, name: &str) -> bool {
        self.get(name) == Some("true")
    }

    pub fn int(&self, name: &str) -> Option<i64> {
        self.get(name)?.parse().ok()
    }

    pub fn float(&self, name: &str) -> Option<f64> {
        self.get(name)?.parse().ok()
    }

    /// The text of `settings.txt` for these values.
    pub fn to_file(values: &[(String, String)]) -> String {
        let mut s = String::from("# Written by Tessera: the mod's settings, as set in the app.\n");
        for (k, v) in values {
            s.push_str(&format!("{k} = {v}\n"));
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(text: &str) -> Vec<(String, String)> {
        crate::parse_manifest(text)
    }

    #[test]
    fn declaring() {
        let (ok, errors) = declared(&m("setting.speed = float 1.0 0.1..10 : Vitesse\nsetting.mode = choice normal normal|hard\nsetting.god = bool\nsetting.title = text Hello world : Titre\nsetting.n = int 5 1..3\nsetting.x = colour red"));
        assert_eq!(ok.len(), 4);
        assert_eq!(ok[0].kind, Kind::Float { min: 0.1, max: 10.0 });
        assert_eq!(ok[0].label, "Vitesse");
        assert_eq!(ok[1].kind, Kind::Choice(vec!["normal".into(), "hard".into()]));
        assert_eq!((ok[2].kind.clone(), ok[2].default.as_str()), (Kind::Bool, "false"));
        assert_eq!(ok[3].default, "Hello world");
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors[0].contains("the default"));
    }

    #[test]
    fn values() {
        let (decl, _) = declared(&m("setting.speed = float 1.0 0.1..10\nsetting.n = int 5 1..9\nsetting.mode = choice normal normal|hard\nsetting.god = bool"));
        let s = Settings::resolve(&decl, &m("speed = 99\nn = 7\nmode = HARD\ngod = on\nother = 1"));
        assert_eq!(s.float("speed"), Some(1.0));
        assert_eq!(s.int("n"), Some(7));
        assert_eq!(s.get("mode"), Some("hard"));
        assert!(s.bool("god"));
        assert_eq!(s.refused.len(), 1);
        let text = Settings::to_file(&s.values);
        assert_eq!(Settings::resolve(&decl, &m(&text)).values, s.values);
    }
}
