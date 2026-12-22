//! Keeps floating point out of the simulation crates. Reads their sources,
//! without `#[cfg(test)]` modules and comments, and refuses
//! - floating point (types, literals, conversions) in any function, type or
//!   constant that is not listed below with its reason, and
//! - functions that IEEE 754 does not define exactly, anywhere: what is
//!   listed as `AUTHORING` decides what a world starts with.
//!
//! It reads text, not types: a float that is only passed on, and never named
//! or compared with a number, is not seen.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const CRATES: [&str; 3] = ["latch_core", "latch_net", "latch_services"];

/// A file and what in it may have floats.
type Allowed = (&'static str, &'static [&'static str]);

/// Metres, seconds, degrees and shares a game is written in, converted once.
const AUTHORING: &[Allowed] = &[
    (
        "latch_core/src/character.rs",
        &["CharacterSettings", "at", "default"],
    ),
    (
        "latch_core/src/character/walker.rs",
        &["corner", "default", "flat_motor", "new"],
    ),
    ("latch_core/src/fraction.rs", &["new"]),
    (
        "latch_core/src/level/mod.rs",
        &[
            "SCALE",
            "capsule",
            "metres",
            "rotated",
            "sphere",
            "top",
            "with_gravity",
            "with_slope_limit",
            "with_step_height",
        ],
    ),
    ("latch_core/src/math.rs", &["sin_cos_degrees"]),
    (
        "latch_core/src/units.rs",
        &["UnitError", "convert", "metres", "metres_per_second"],
    ),
];

/// Never read by a step: display, sound, reports, settings of the program,
/// and the list of types a component field can have.
const OUTSIDE_THE_STEP: &[Allowed] = &[
    (
        "latch_core/src/collision/penetration.rs",
        &["measure_penetration"],
    ),
    (
        "latch_core/src/collision/penetration_report.rs",
        &["PenetrationReport"],
    ),
    ("latch_core/src/ecs/raw_field.rs", &["top"]),
    ("latch_core/src/feedback.rs", &["metres_per_second"]),
    ("latch_core/src/game.rs", &["interpolation_alpha"]),
    (
        "latch_core/src/level/report.rs",
        &[
            "corners",
            "dimensions",
            "direction",
            "frame",
            "from_units",
            "gap",
            "place",
            "share",
            "steps",
            "top",
            "units",
            "vector",
        ],
    ),
    (
        "latch_core/src/time.rs",
        &[
            "TICK_DURATION_SECS",
            "TICK_RATE_HZ",
            "alpha",
            "interpolation_alpha",
        ],
    ),
    (
        "latch_services/src/settings.rs",
        &["AudioSettings", "default"],
    ),
];

/// EXPERIMENT (docs/float-inside.md): floats inside the default solver's
/// sweeps. The kernel itself (`collision/float_kernel.rs`) is written over
/// the trait `Real` and names no float; these are the two float types
/// behind it and the scratch they are kept in. What they read and write is
/// whole numbers.
const FLOAT_INSIDE: &[Allowed] = &[
    (
        "latch_core/src/collision/real.rs",
        &["HALF", "ONE", "ZERO", "float_mode_is_standard", "is_plain", "top"],
    ),
    ("latch_core/src/collision/region_buffer.rs", &["RegionBuffer"]),
];

/// What hands out such floats. A step that calls one has a float in it.
const REPORTS: &[&str] = &["corners", "dimensions", "interpolation_alpha", "report"];

/// Their last bits depend on the platform's library, or on the CPU.
const NOT_EXACT: &[&str] = &[
    "sin",
    "cos",
    "tan",
    "sin_cos",
    "asin",
    "acos",
    "atan",
    "atan2",
    "sinh",
    "cosh",
    "tanh",
    "asinh",
    "acosh",
    "atanh",
    "exp",
    "exp2",
    "exp_m1",
    "ln",
    "ln_1p",
    "log",
    "log2",
    "log10",
    "powf",
    "powi",
    "cbrt",
    "hypot",
    "mul_add",
    "from_euler",
    "to_euler",
    "from_axis_angle",
    "from_scaled_axis",
    "from_rotation_x",
    "from_rotation_y",
    "from_rotation_z",
    "slerp",
    "angle_between",
    "to_axis_angle",
    "to_scaled_axis",
    "from_angle",
    "to_angle",
];

const FLOATS: &[&str] = &[
    "f32", "f64", "Vec2", "Vec3", "Vec3A", "Vec4", "Quat", "Mat2", "Mat3", "Mat3A", "Mat4",
    "DVec2", "DVec3", "DVec4", "DQuat", "DMat2", "DMat3", "DMat4", "Affine3A", "DAffine3",
];

/// The word before the name of an item.
const DECLARES: &[&str] = &["fn", "const", "static", "struct", "enum", "type", "trait"];

#[derive(Debug, Default, PartialEq)]
struct Found {
    /// The functions, types and constants with floats in them.
    floats: BTreeSet<String>,
    not_exact: Vec<String>,
}

/// `line` without its comment and without what is inside string literals.
fn code_of(line: &str) -> String {
    let (mut code, mut in_string, mut escaped) = (String::new(), false, false);
    for (at, c) in line.char_indices() {
        if in_string {
            in_string = escaped || c != '"';
            escaped = !escaped && c == '\\';
            continue;
        }
        if line[at..].starts_with("//") {
            break;
        }
        // Not the character '"'.
        in_string = c == '"' && !code.ends_with('\'');
        code.push(c);
    }
    code
}

/// Does the number that starts `text` have a point, an exponent or a float
/// type? `before` is the character in front of it.
fn is_float_literal(before: char, text: &str) -> bool {
    let digits = |c: char| c.is_ascii_digit() || c == '_';
    // `pair.0.x` is a field of a field.
    if before == '.' || !text.starts_with(|c: char| c.is_ascii_digit()) {
        return false;
    }
    let rest = text.trim_start_matches(digits);
    if let Some(rest) = rest.strip_prefix('.') {
        // `0..9` is a range and `1.max(x)` a call.
        return !rest.starts_with(|c: char| c == '.' || c == '_' || c.is_alphabetic());
    }
    let exponent = rest
        .strip_prefix(['e', 'E'])
        .map(|rest| rest.trim_start_matches(['+', '-']));
    exponent.is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
        || rest.starts_with("f32")
        || rest.starts_with("f64")
}

/// `DVec3`, `as_secs_f32`, `as_dvec3`, ...
fn names_a_float(word: &str) -> bool {
    FLOATS.contains(&word)
        || ["_f32", "_f64"].iter().any(|end| word.ends_with(end))
        || ["as_vec", "as_dvec", "as_quat", "as_dquat"]
            .iter()
            .any(|start| word.starts_with(start))
}

/// Look at the code of one file.
fn scan(source: &str) -> Found {
    let mut found = Found::default();
    let mut lines = source.lines().peekable();
    let mut item = String::from("top");
    while let Some(line) = lines.next() {
        let next = lines.peek().copied().unwrap_or("");
        if line == "#[cfg(test)]" && next.starts_with("mod ") && next.ends_with('{') {
            // To the bracket that closes the module, at the line start.
            lines.by_ref().find(|line| *line == "}");
            continue;
        }
        let code = code_of(line);
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let (mut before, mut last, mut floats, mut at) = (' ', false, false, 0);
        for part in code.split_inclusive(|c| !is_word(c)) {
            let word = part.trim_end_matches(|c| !is_word(c));
            let after = part[word.len()..].chars().next();
            if last && !word.is_empty() && word != "fn" {
                item = word.to_string();
            }
            floats |= names_a_float(word) || is_float_literal(before, &code[at..]);
            let called = matches!(before, '.' | ':') && matches!(after, Some('('));
            floats |= REPORTS.contains(&word) && (called || after == Some(':'));
            if called && NOT_EXACT.contains(&word) {
                found.not_exact.push(line.trim().to_string());
            }
            if !word.is_empty() {
                // `&'static str` declares nothing.
                last = before != '\'' && DECLARES.contains(&word);
            }
            before = after.unwrap_or(' ');
            at += part.len();
        }
        if floats {
            found.floats.insert(item.clone());
        }
        // What follows a closed item belongs to no item.
        if line == "}" || line == "};" {
            item = String::from("top");
        }
    }
    found
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn simulation_code_keeps_to_whole_numbers() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    for name in CRATES {
        rust_files(&crates.join(name).join("src"), &mut files);
    }
    let found: BTreeMap<String, Found> = files
        .iter()
        .map(|path| {
            let name = path.strip_prefix(crates).unwrap().to_str().unwrap();
            let source = std::fs::read_to_string(path).unwrap();
            (name.replace('\\', "/"), scan(&source))
        })
        .collect();
    let mut wrong = Vec::new();
    let listed: BTreeMap<_, _> = [AUTHORING, OUTSIDE_THE_STEP, FLOAT_INSIDE].concat().into_iter().collect();
    for (name, found) in &found {
        for line in &found.not_exact {
            wrong.push(format!("{name}: differs between platforms: {line}"));
        }
        let allowed = listed.get(name.as_str()).copied().unwrap_or(&[]);
        for item in found
            .floats
            .iter()
            .filter(|item| !allowed.contains(&item.as_str()))
        {
            wrong.push(format!(
                "{name}: floating point in `{item}`; use whole numbers"
            ));
        }
    }
    for (name, allowed) in listed {
        for item in allowed {
            if !found
                .get(name)
                .is_some_and(|found| found.floats.contains(*item))
            {
                wrong.push(format!(
                    "{name}: no floats in `{item}` any more; take it off the list"
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn the_scan_sees_code_and_nothing_else() {
    let clean = "// a.sin() as f64\nlet since = cosine(x); // f32\n\
                 #[cfg(test)]\nmod tests {\n    let x: f32 = y.sin();\n}\nlet sin = 1;\n\
                 let y = a.0.1 + pair.0.x + 0x1e5 + 1.max(2);\nfor i in 0..10 {}\n\
                 panic!(\"1.5 \\\" 2.5\");\n";
    assert_eq!(scan(clean), Found::default());
    for float in [
        "let v = glam::DVec3::ZERO;",
        "let x = 1.5;",
        "let x = (2.);",
        "let x = 1e6;",
        "let x = 1_f64;",
        "let x = time.as_secs_f32();",
        "let x = solid.bounds().corners();",
        "use super::report::units;",
        "call(\"text\", 0.5)",
    ] {
        assert_eq!(scan(float).floats, ["top".to_string()].into(), "{float}");
    }
    for bad in [
        "let y = x.sin();",
        "let y = f64::powi(x, 2);",
        "v.map(f(x.exp()))",
    ] {
        assert_eq!(scan(bad).not_exact, [bad]);
    }
    // Code after a test module counts again.
    let after = scan("#[cfg(test)]\nmod tests {\n}\nfn f(x: f32) {}");
    assert_eq!(after.floats, ["f".to_string()].into());
}

/// An allowed function does not open its whole file.
#[test]
fn floats_are_charged_to_the_function_they_are_in() {
    let source = "impl A {\n    fn metres(x: f64) -> i32 {\n        (x * 2.) as i32\n    }\n\n    \
                  fn step(&self) -> i32 {\n        (self.0 as f32 * 0.5) as i32\n    }\n}\n";
    let both = ["metres", "step"].map(String::from);
    assert_eq!(scan(source).floats, both.into());
}
