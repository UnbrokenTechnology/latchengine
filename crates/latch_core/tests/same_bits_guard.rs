//! Keeps the simulation crates to arithmetic that gives the same bits on
//! every CPU. Reads their sources, without `#[cfg(test)]` modules and
//! comments, and refuses
//! - functions that IEEE 754 does not define exactly, anywhere, and
//! - floating point in a file that is not listed below with its reason.
//!
//! Whether the listed ones do give the same bits is proven by the recordings
//! in `latch_net/tests/golden_replay.rs`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const CRATES: [&str; 3] = ["latch_core", "latch_net", "latch_services"];

/// Exact operations only, results stored as whole numbers. Moving these to
/// fixed point is an open part of issue #36.
const EXACT_STEP: &[&str] = &[
    "latch_core/src/collision/capsule_distance.rs",
    "latch_core/src/collision/cluster_hits.rs",
    "latch_core/src/collision/fallback_normal.rs",
    "latch_core/src/collision/grain_envelope.rs",
    "latch_core/src/collision/locked_sleep.rs",
    "latch_core/src/collision/order_free/body.rs",
    "latch_core/src/collision/order_free/fixed.rs",
    "latch_core/src/collision/order_free/impact.rs",
    "latch_core/src/collision/order_free/light_body.rs",
    "latch_core/src/collision/order_free/link_groups.rs",
    "latch_core/src/collision/order_free/link_solve.rs",
    "latch_core/src/collision/order_free/pair_push.rs",
    "latch_core/src/collision/order_free/relations.rs",
    "latch_core/src/collision/order_free/solver.rs",
    "latch_core/src/collision/order_free/wake.rs",
    "latch_core/src/collision/region_buffer.rs",
    "latch_core/src/collision/region_contacts.rs",
    "latch_core/src/collision/region_resolver.rs",
    "latch_core/src/collision/region_solve.rs",
    "latch_core/src/collision/rest_check.rs",
    "latch_core/src/collision/sphere_kernel.rs",
    "latch_core/src/collision/sphere_params.rs",
    "latch_core/src/collision/sweep_toi.rs",
    "latch_core/src/collision/vec3.rs",
    "latch_core/src/collision/wall_clamp.rs",
    "latch_core/src/level/footing.rs",
    "latch_core/src/level/geometry.rs",
    "latch_core/src/level/motion.rs",
];

/// Metres, seconds and degrees a game is written in, converted once.
const AUTHORING: &[&str] = &[
    "latch_core/src/character.rs",
    "latch_core/src/character/walker.rs",
    "latch_core/src/level/mod.rs",
    "latch_core/src/math.rs",
    "latch_core/src/units.rs",
];

/// Never read by a step: display, sound, reports, and the list of types a
/// component field can have.
const OUTSIDE_THE_STEP: &[&str] = &[
    "latch_core/src/collision/penetration.rs",
    "latch_core/src/collision/penetration_report.rs",
    "latch_core/src/ecs/raw_field.rs",
    "latch_core/src/feedback.rs",
    "latch_core/src/game.rs",
    "latch_core/src/time.rs",
    "latch_services/src/settings.rs",
];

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

#[derive(Debug, Default, PartialEq)]
struct Found {
    floats: bool,
    not_exact: Vec<String>,
}

/// Look at the code of one file.
fn scan(source: &str) -> Found {
    let mut found = Found::default();
    let mut lines = source.lines().peekable();
    while let Some(line) = lines.next() {
        let next = lines.peek().copied().unwrap_or("");
        if line == "#[cfg(test)]" && next.starts_with("mod ") && next.ends_with('{') {
            // To the bracket that closes the module, at the line start.
            lines.by_ref().find(|line| *line == "}");
            continue;
        }
        let code = line.split("//").next().unwrap();
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let mut before = ' ';
        for part in code.split_inclusive(|c| !is_word(c)) {
            let word = part.trim_end_matches(|c| !is_word(c));
            let after = part[word.len()..].chars().next();
            found.floats |= FLOATS.contains(&word);
            let called = matches!(before, '.' | ':') && matches!(after, Some('('));
            if called && NOT_EXACT.contains(&word) {
                found.not_exact.push(line.trim().to_string());
            }
            before = after.unwrap_or(' ');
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
fn simulation_code_keeps_to_exact_arithmetic() {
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
    let listed = [EXACT_STEP, AUTHORING, OUTSIDE_THE_STEP].concat();
    for (name, found) in &found {
        for line in &found.not_exact {
            wrong.push(format!("{name}: differs between platforms: {line}"));
        }
        if found.floats && !listed.contains(&name.as_str()) {
            wrong.push(format!("{name}: new floating point; use whole numbers"));
        }
    }
    for name in listed {
        if !found.get(name).is_some_and(|found| found.floats) {
            wrong.push(format!(
                "{name}: has no floats any more; take it off the list"
            ));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn the_scan_sees_code_and_nothing_else() {
    let clean = "// a.sin() as f64\nlet since = cosine(x); // f32\n\
                 #[cfg(test)]\nmod tests {\n    let x: f32 = y.sin();\n}\nlet sin = 1;\n";
    assert_eq!(scan(clean), Found::default());
    assert!(scan("let v = glam::DVec3::ZERO;").floats);
    for bad in [
        "let y = x.sin();",
        "let y = f64::powi(x, 2);",
        "v.map(f(x.exp()))",
    ] {
        assert_eq!(scan(bad).not_exact, [bad]);
    }
    // Code after a test module counts again.
    assert!(scan("#[cfg(test)]\nmod tests {\n}\nfn f(x: f32) {}").floats);
}
