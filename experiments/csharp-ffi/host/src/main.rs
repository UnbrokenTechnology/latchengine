//! Direction A: Rust engine is the exe and loads C# game logic (Native AOT .dylib) with dlopen.
use engine::*;
use std::ffi::{c_char, c_int, c_void, CString};
use std::time::Instant;

extern "C" {
    fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
    fn dlsym(h: *mut c_void, name: *const c_char) -> *mut c_void;
}
#[repr(C)]
struct EngineApi {
    get: unsafe extern "C" fn(*const World, usize) -> i32,
    set: unsafe extern "C" fn(*mut World, usize, i32),
}
unsafe fn sym<T>(h: *mut c_void, n: &str) -> T {
    let c = CString::new(n).unwrap();
    let p = dlsym(h, c.as_ptr());
    assert!(!p.is_null(), "missing {n}");
    std::mem::transmute_copy(&p)
}

fn main() {
    unsafe {
        let path = std::env::args().nth(1).expect("path to gamelogic.dylib");
        let t0 = Instant::now();
        let h = dlopen(CString::new(path).unwrap().as_ptr(), 2);
        assert!(!h.is_null());
        let init: unsafe extern "C" fn(*const EngineApi) -> i32 = sym(h, "gl_init");
        let api = EngineApi { get: latch_get, set: latch_set };
        init(&api);
        println!("dlopen + first call into C# (runtime start): {:.2} ms", t0.elapsed().as_secs_f64() * 1e3);

        let one: unsafe extern "C" fn(i32) -> i32 = sym(h, "gl_update_one");
        let page: unsafe extern "C" fn(*const i32, *mut i32, usize) = sym(h, "gl_update_page");
        let via: unsafe extern "C" fn(*mut World, usize) = sym(h, "gl_update_via_engine");
        let viaf: unsafe extern "C" fn(*mut World, usize) = sym(h, "gl_update_via_engine_fast");
        let alloc: unsafe extern "C" fn(i32) = sym(h, "gl_alloc_tick");
        let gcc: unsafe extern "C" fn(i32) -> i32 = sym(h, "gl_gc_count");
        let gci: unsafe extern "C" fn(i32) -> i64 = sym(h, "gl_gc_info");

        for &n in &[10_000usize, 100_000] {
            let ticks = 500;
            println!("\n== {n} entities, {ticks} ticks (median tick shown) ==");
            let mut run = |name: &str, f: &mut dyn FnMut(&mut World)| {
                let mut w = World::new(n);
                for _ in 0..20 { f(&mut w); w.swap(); } // warm-up
                let mut ts = Vec::with_capacity(ticks);
                for _ in 0..ticks {
                    let t = Instant::now();
                    f(&mut w);
                    ts.push(t.elapsed().as_nanos() as f64);
                    w.swap();
                }
                ts.sort_by(|a, b| a.partial_cmp(b).unwrap());
                let med = ts[ticks / 2];
                println!("{name:<58} {:>9.3} ms/tick {:>7.2} ns/entity  (max {:.3} ms) check={}",
                    med / 1e6, med / n as f64, ts[ticks - 1] / 1e6, w.checksum());
            };
            run("Rust only (baseline, same loop in Rust)", &mut |w| {
                for p in 0..w.pages_cur.len() {
                    let rows = (w.len - p * ROWS_PER_PAGE).min(ROWS_PER_PAGE);
                    let (c, x) = (&w.pages_cur[p], &mut w.pages_nxt[p]);
                    for i in 0..rows { x[i] = c[i] + 3; }
                }
            });
            run("Rust -> C# once per page of 1024 (span over engine mem)", &mut |w| {
                for p in 0..w.pages_cur.len() {
                    let (mut c, mut x) = (std::ptr::null(), std::ptr::null_mut());
                    let rows = latch_page(w, p, &mut c, &mut x);
                    page(c, x, rows);
                }
            });
            run("Rust -> C# once per entity", &mut |w| {
                for i in 0..w.len { latch_set(w, i, one(latch_get(w, i))); }
            });
            run("Rust -> C# once, C# -> Rust get+set per entity", &mut |w| via(w, w.len));
            run("  same, with SuppressGCTransition on C# -> Rust", &mut |w| viaf(w, w.len));
        }

        // GC next to a fixed tick: C# allocates small objects every tick, keeps last 50k alive.
        println!("\n== GC: C# allocates N x 40-byte objects per tick, 3000 ticks ==");
        println!("server GC={}, latency mode={}", gci(1), gci(2));
        for &per_tick in &[0, 1_000, 10_000, 100_000] {
            let (g0, g1, g2, p0) = (gcc(0), gcc(1), gcc(2), gci(0));
            let mut ts = Vec::new();
            for _ in 0..3000 {
                let t = Instant::now();
                alloc(per_tick);
                ts.push(t.elapsed().as_secs_f64() * 1e3);
            }
            ts.sort_by(|a, b| a.partial_cmp(b).unwrap());
            println!("alloc {per_tick:>6}/tick: median {:.3} ms p99 {:.3} ms max {:.3} ms | GCs gen0/1/2 +{}/+{}/+{} | total GC pause {:.2} ms",
                ts[1500], ts[2970], ts[2999], gcc(0) - g0, gcc(1) - g1, gcc(2) - g2, (gci(0) - p0) as f64 / 1e3);
        }
    }
}
