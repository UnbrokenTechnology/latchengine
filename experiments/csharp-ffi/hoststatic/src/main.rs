//! Direction A, ship variant: C# game logic linked statically into the Rust exe (one binary).
use engine::*;
use std::time::Instant;
#[repr(C)] struct EngineApi { get: unsafe extern "C" fn(*const World, usize) -> i32, set: unsafe extern "C" fn(*mut World, usize, i32) }
extern "C" {
    fn gl_init(a: *const EngineApi) -> i32;
    fn gl_update_one(v: i32) -> i32;
    fn gl_update_page(c: *const i32, x: *mut i32, n: usize);
}
fn main() { unsafe {
    let t0 = Instant::now();
    gl_init(&EngineApi { get: latch_get, set: latch_set });
    println!("first call into C# (runtime start, static link): {:.2} ms", t0.elapsed().as_secs_f64() * 1e3);
    let n = 100_000; let mut w = World::new(n);
    let mut bench = |name: &str, f: &mut dyn FnMut(&mut World)| {
        for _ in 0..20 { f(&mut w); w.swap(); }
        let mut ts: Vec<f64> = (0..500).map(|_| { let t = Instant::now(); f(&mut w); let e = t.elapsed().as_secs_f64(); w.swap(); e }).collect();
        ts.sort_by(|a, b| a.partial_cmp(b).unwrap());
        println!("{name:<50} {:.3} ms/tick {:.2} ns/entity check={}", ts[250] * 1e3, ts[250] * 1e9 / n as f64, w.checksum());
    };
    bench("static: Rust -> C# once per page (span)", &mut |w| for p in 0..w.pages_cur.len() {
        let (mut c, mut x) = (std::ptr::null(), std::ptr::null_mut()); let r = latch_page(w, p, &mut c, &mut x); gl_update_page(c, x, r); });
    bench("static: Rust -> C# once per entity", &mut |w| for i in 0..w.len { latch_set(w, i, gl_update_one(latch_get(w, i))); });
}}
