//! Memory-access benchmark for the three collision-resolver proposals (Latch Engine issue #8).
//!
//! Synthetic sand: N grains on a square lattice (spacing 1960 units, diameter 2000, 1 unit = 10 um),
//! small deterministic jitter, so every inner grain touches 4 neighbours (~2N contact pairs).
//! Positions live in a paged column exactly like the engine's: pages of ROWS_PER_PAGE rows
//! (131,072 on this Mac: 4 MiB L2 / 19 bytes per row, rounded down to a power of two).
//! Row order is either "spatial" (row = lattice index, like a freshly spawned pile) or
//! "shuffled" (rows unrelated to space, like a pile after grains have mixed for a while).
//!
//! The kernel is the same integer push-apart for every variant, so differences are memory access.
//! Relation (contact list) building is NOT timed for any variant.
//!
//! Variants (one tick = ITERS iterations):
//!   today : poc4 as written, made page-correct: per row, HashMap lookup in the real latch_core
//!           RelationBuffer, neighbour position read at its row (any page), own row written in place.
//!   a     : same in-place Gauss-Seidel, but the relation is a compact CSR of neighbour rows.
//!   b     : tile-only. Per iteration: copy neighbour positions into the relation (random reads),
//!           then page-local tiles read cur + relation stream, write nxt; swap. (Jacobi.)
//!   c     : region resolver buffer (option c of issue #8). Per chunk of 32x32 grains (+ halo): gather positions into a
//!           small local buffer, ITERS Gauss-Seidel iterations there, scatter owned grains back.
//!   c_all : same as c with one chunk holding every grain.

use latch_core::ecs::query::{RelationBuffer, RelationLocation, RelationRecord, RelationType};
use latch_core::ecs::{ArchetypeId, Entity};
use std::collections::HashMap;
use std::time::Instant;

const ROWS_PER_PAGE: usize = 131_072;
const SHIFT: u32 = 17;
const MASK: usize = ROWS_PER_PAGE - 1;
const D: i64 = 2000; // diameter
const D2: i64 = D * D;
const SPACING: i32 = 1960;
const ITERS: usize = 10;
const REPS: usize = 5;
const CHUNK: usize = 32; // chunk side in grains for variant c

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct P {
    x: i32,
    y: i32,
}

/// Paged column: one Box per page, like ComponentColumn's BytePage.
#[derive(Clone)]
struct Paged {
    pages: Vec<Box<[P]>>,
}
impl Paged {
    fn new(n: usize) -> Self {
        let mut pages = Vec::new();
        let mut left = n;
        while left > 0 {
            pages.push(vec![P::default(); ROWS_PER_PAGE].into_boxed_slice());
            left = left.saturating_sub(ROWS_PER_PAGE);
        }
        Self { pages }
    }
    #[inline(always)]
    fn get(&self, row: usize) -> P {
        unsafe { *self.pages.get_unchecked(row >> SHIFT).get_unchecked(row & MASK) }
    }
    #[inline(always)]
    fn set(&mut self, row: usize, p: P) {
        unsafe { *self.pages.get_unchecked_mut(row >> SHIFT).get_unchecked_mut(row & MASK) = p }
    }
    fn copy_from(&mut self, o: &Paged) {
        for (a, b) in self.pages.iter_mut().zip(&o.pages) {
            a.copy_from_slice(b);
        }
    }
}

/// Correction for `a` from contact with `b` (half the overlap, along the centre line, no sqrt).
#[inline(always)]
fn push(a: P, b: P) -> (i64, i64) {
    let dx = (a.x - b.x) as i64;
    let dy = (a.y - b.y) as i64;
    let d2 = dx * dx + dy * dy;
    if d2 >= D2 || d2 == 0 {
        return (0, 0);
    }
    let pen = D2 - d2; // ~ 2*D*overlap
    // dx*pen/(4*D^2) ~= overlap/2 along x; 4*D^2 = 16e6 ~ 2^24
    ((dx * pen) >> 24, (dy * pen) >> 24)
}

struct Xs(u64);
impl Xs {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

struct Scene {
    n: usize,
    side: usize,
    row_of: Vec<u32>,     // lattice index -> row
    init: Paged,          // positions by row
    pairs: Vec<(u32, u32)>, // contact pairs as lattice indices (a<b)
    // CSR by row
    off: Vec<u32>,
    nbr: Vec<u32>,
}

fn build_scene(n: usize, shuffled: bool) -> Scene {
    let side = (n as f64).sqrt().ceil() as usize;
    let mut rng = Xs(0x9E37_79B9_7F4A_7C15);
    let mut row_of: Vec<u32> = (0..n as u32).collect();
    if shuffled {
        for i in (1..n).rev() {
            let j = (rng.next() % (i as u64 + 1)) as usize;
            row_of.swap(i, j);
        }
    }
    let mut init = Paged::new(n);
    let mut pos_k = vec![P::default(); n];
    for k in 0..n {
        let (cx, cy) = ((k % side) as i32, (k / side) as i32);
        let jx = (rng.next() % 31) as i32 - 15;
        let jy = (rng.next() % 31) as i32 - 15;
        pos_k[k] = P { x: cx * SPACING + jx, y: cy * SPACING + jy };
        init.set(row_of[k] as usize, pos_k[k]);
    }
    let mut pairs = Vec::new();
    for k in 0..n {
        let (cx, cy) = (k % side, k / side);
        for (ox, oy) in [(1usize, 0usize), (0, 1), (1, 1)] {
            let (nx, ny) = (cx + ox, cy + oy);
            if nx >= side {
                continue;
            }
            let j = ny * side + nx;
            if j >= n {
                continue;
            }
            let (a, b) = (pos_k[k], pos_k[j]);
            let (dx, dy) = ((a.x - b.x) as i64, (a.y - b.y) as i64);
            if dx * dx + dy * dy < D2 {
                pairs.push((k as u32, j as u32));
            }
        }
    }
    // CSR by row, neighbours sorted by row (deterministic order)
    let mut adj: Vec<Vec<u32>> = vec![Vec::new(); n];
    for &(a, b) in &pairs {
        let (ra, rb) = (row_of[a as usize], row_of[b as usize]);
        adj[ra as usize].push(rb);
        adj[rb as usize].push(ra);
    }
    let mut off = Vec::with_capacity(n + 1);
    let mut nbr = Vec::with_capacity(pairs.len() * 2);
    off.push(0);
    for l in adj.iter_mut() {
        l.sort_unstable();
        nbr.extend_from_slice(l);
        off.push(nbr.len() as u32);
    }
    Scene { n, side, row_of, init, pairs, off, nbr }
}

/// Sum of overlaps (units) over all contact pairs: the residual the resolver should drive to 0.
fn overlap_sum(s: &Scene, pos: &Paged) -> f64 {
    let mut t = 0.0;
    for &(a, b) in &s.pairs {
        let (pa, pb) = (pos.get(s.row_of[a as usize] as usize), pos.get(s.row_of[b as usize] as usize));
        let (dx, dy) = ((pa.x - pb.x) as f64, (pa.y - pb.y) as f64);
        let d = (dx * dx + dy * dy).sqrt();
        if d < D as f64 {
            t += D as f64 - d;
        }
    }
    t
}

// ---------------------------------------------------------------- today (real RelationBuffer)
fn build_today(s: &Scene) -> (RelationBuffer, Vec<u32>) {
    // entity id = lattice index; entity id of each row for the sequential sweep
    let arch = 1 as ArchetypeId;
    let mut rb = RelationBuffer::new(2048, 256);
    let ty = RelationType::new(1);
    for &(a, b) in &s.pairs {
        let (ea, eb) = (Entity::new(a, 0), Entity::new(b, 0));
        rb.push_relation(
            RelationRecord::new(ea, eb, ty, None),
            &[],
            None,
            Some(RelationLocation::new(arch, s.row_of[a as usize] as usize)),
            Some(RelationLocation::new(arch, s.row_of[b as usize] as usize)),
        );
    }
    let mut id_of_row = vec![0u32; s.n];
    for k in 0..s.n {
        id_of_row[s.row_of[k] as usize] = k as u32;
    }
    (rb, id_of_row)
}

fn tick_today(rb: &RelationBuffer, ids: &[u32], pos: &mut Paged) {
    for _ in 0..ITERS {
        for row in 0..ids.len() {
            let me = pos.get(row);
            let (mut cx, mut cy) = (0i64, 0i64);
            for e in rb.relations_for_entity_id(ids[row]) {
                let other = pos.get(e.other_location.unwrap().row);
                let (x, y) = push(me, other);
                cx += x;
                cy += y;
            }
            pos.set(row, P { x: me.x + cx as i32, y: me.y + cy as i32 });
        }
    }
}

// ---------------------------------------------------------------- (a) in place, CSR, any page
fn tick_a(s: &Scene, pos: &mut Paged) {
    for _ in 0..ITERS {
        for row in 0..s.n {
            let me = pos.get(row);
            let (mut cx, mut cy) = (0i64, 0i64);
            for &j in &s.nbr[s.off[row] as usize..s.off[row + 1] as usize] {
                let (x, y) = push(me, pos.get(j as usize));
                cx += x;
                cy += y;
            }
            pos.set(row, P { x: me.x + cx as i32, y: me.y + cy as i32 });
        }
    }
}

// ---------------------------------------------------------------- (b) tile-only, neighbour copies
const TILE: usize = 2048; // 2048 rows * (8 cur + 8 nxt) = 32 KiB + relation stream
fn tick_b(s: &Scene, cur: &mut Paged, nxt: &mut Paged, edge: &mut [P], iters: usize) {
    for _ in 0..iters {
        // relation refresh: copy each neighbour's current position next to the edge (random reads)
        for (e, &j) in edge.iter_mut().zip(&s.nbr) {
            *e = cur.get(j as usize);
        }
        // page-local tiles: read cur tile + relation stream, write nxt tile
        for (pi, (cp, np)) in cur.pages.iter().zip(nxt.pages.iter_mut()).enumerate() {
            let base = pi << SHIFT;
            let rows = (s.n.saturating_sub(base)).min(ROWS_PER_PAGE);
            let mut t0 = 0;
            while t0 < rows {
                let t1 = (t0 + TILE).min(rows);
                let (ct, nt) = (&cp[t0..t1], &mut np[t0..t1]);
                for i in 0..ct.len() {
                    let row = base + t0 + i;
                    let me = ct[i];
                    let (mut cx, mut cy) = (0i64, 0i64);
                    for o in &edge[s.off[row] as usize..s.off[row + 1] as usize] {
                        let (x, y) = push(me, *o);
                        cx += x;
                        cy += y;
                    }
                    nt[i] = P { x: me.x + cx as i32, y: me.y + cy as i32 };
                }
                t0 = t1;
            }
        }
        std::mem::swap(cur, nxt);
    }
}

// ---------------------------------------------------------------- (c) resolver buffer per chunk
struct Chunk {
    rows: Vec<u32>,   // global rows: owned first, then halo
    owned: usize,
    off: Vec<u32>,    // local CSR for owned grains
    nbr: Vec<u32>,    // local indices
}

fn build_chunks(s: &Scene, chunk_side: usize) -> Vec<Chunk> {
    let side = s.side;
    let mut out = Vec::new();
    let ch = (side + chunk_side - 1) / chunk_side;
    for cyb in 0..ch {
        for cxb in 0..ch {
            let mut owned_k = Vec::new();
            for y in cyb * chunk_side..((cyb + 1) * chunk_side).min(side) {
                for x in cxb * chunk_side..((cxb + 1) * chunk_side).min(side) {
                    let k = y * side + x;
                    if k < s.n {
                        owned_k.push(k);
                    }
                }
            }
            if owned_k.is_empty() {
                continue;
            }
            let mut local: HashMap<u32, u32> = HashMap::new();
            let mut rows = Vec::new();
            for &k in &owned_k {
                let r = s.row_of[k];
                local.insert(r, rows.len() as u32);
                rows.push(r);
            }
            let owned = rows.len();
            let mut off = vec![0u32];
            let mut nbr = Vec::new();
            for li in 0..owned {
                let r = rows[li] as usize;
                for &j in &s.nbr[s.off[r] as usize..s.off[r + 1] as usize] {
                    let l = *local.entry(j).or_insert_with(|| {
                        rows.push(j);
                        (rows.len() - 1) as u32
                    });
                    nbr.push(l);
                }
                off.push(nbr.len() as u32);
            }
            out.push(Chunk { rows, owned, off, nbr });
        }
    }
    out
}

fn tick_c(chunks: &[Chunk], cur: &Paged, nxt: &mut Paged, buf: &mut Vec<P>) {
    for c in chunks {
        buf.clear();
        buf.extend(c.rows.iter().map(|&r| cur.get(r as usize))); // gather
        for _ in 0..ITERS {
            for li in 0..c.owned {
                let me = buf[li];
                let (mut cx, mut cy) = (0i64, 0i64);
                for &j in &c.nbr[c.off[li] as usize..c.off[li + 1] as usize] {
                    let (x, y) = push(me, buf[j as usize]);
                    cx += x;
                    cy += y;
                }
                buf[li] = P { x: me.x + cx as i32, y: me.y + cy as i32 };
            }
        }
        for li in 0..c.owned {
            nxt.set(c.rows[li] as usize, buf[li]); // scatter back
        }
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

fn hash_pos(s: &Scene, p: &Paged) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for r in 0..s.n {
        let q = p.get(r);
        for b in q.x.to_le_bytes().iter().chain(q.y.to_le_bytes().iter()) {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    h
}

fn run(n: usize, shuffled: bool, today: bool) {
    let s = build_scene(n, shuffled);
    let pairs = s.pairs.len() as f64;
    let order = if shuffled { "shuffled" } else { "spatial" };
    let before = overlap_sum(&s, &s.init);
    println!("n={n} pairs={} directed_edges={}", s.pairs.len(), s.nbr.len());
    let report = |name: &str, ns: f64, after: f64, h: u64| {
        println!(
            "n={n:>8} rows={order:<8} {name:<14} tick={:>8.2} ms  ns/pair/iter={:>6.2}  ns/pair/tick={:>7.1}  overlap {:.0}->{:.0} ({:.1}%)  hash={h:016x}",
            ns / 1e6,
            ns / (pairs * ITERS as f64),
            ns / pairs,
            before,
            after,
            100.0 * after / before
        );
    };
    let mut pos = s.init.clone();
    let mut nxt = s.init.clone();

    // today
    if today {
    let (rb, ids) = build_today(&s);
    let mut t = Vec::new();
    for _ in 0..REPS {
        pos.copy_from(&s.init);
        let st = Instant::now();
        tick_today(&rb, &ids, &mut pos);
        t.push(st.elapsed().as_nanos() as f64);
    }
    report("today(poc4)", median(t), overlap_sum(&s, &pos), hash_pos(&s, &pos));
    drop(rb);
    }

    // a
    let mut t = Vec::new();
    for _ in 0..REPS {
        pos.copy_from(&s.init);
        let st = Instant::now();
        tick_a(&s, &mut pos);
        t.push(st.elapsed().as_nanos() as f64);
    }
    report("a in-place", median(t), overlap_sum(&s, &pos), hash_pos(&s, &pos));

    // b: 1 iteration per tick (one relation build per tick) and ITERS refreshes
    let mut edge = vec![P::default(); s.nbr.len()];
    for iters in [1usize, ITERS] {
        let mut t = Vec::new();
        for _ in 0..REPS {
            pos.copy_from(&s.init);
            nxt.copy_from(&s.init);
            let st = Instant::now();
            tick_b(&s, &mut pos, &mut nxt, &mut edge, iters);
            t.push(st.elapsed().as_nanos() as f64);
        }
        let ns = median(t);
        let name = if iters == 1 { "b tiles x1" } else { "b tiles x10" };
        // ns/pair/iter reported against ITERS; for x1 scale so the column reads per iteration
        let ns_scaled = if iters == 1 { ns * ITERS as f64 } else { ns };
        let after = overlap_sum(&s, &pos);
        println!(
            "{}",
            if iters == 1 { "   (b x1: one Jacobi iteration per tick; ns columns below are x10 to compare per iteration)" } else { "" }
        );
        report(name, ns_scaled, after, hash_pos(&s, &pos));
    }

    // c chunked and c_all
    for (name, chunks) in [("c buffer 32x32", build_chunks(&s, CHUNK)), ("c_all one buf", build_chunks(&s, s.side))] {
        let mut buf = Vec::with_capacity(chunks.iter().map(|c| c.rows.len()).max().unwrap());
        let mut t = Vec::new();
        for _ in 0..REPS {
            pos.copy_from(&s.init);
            nxt.copy_from(&s.init);
            let st = Instant::now();
            tick_c(&chunks, &pos, &mut nxt, &mut buf);
            t.push(st.elapsed().as_nanos() as f64);
        }
        report(name, median(t), overlap_sum(&s, &nxt), hash_pos(&s, &nxt));
    }
    println!();
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s.as_str()) == Some("panic") {
        panic_repro();
        return;
    }
    println!("ROWS_PER_PAGE={ROWS_PER_PAGE} ITERS={ITERS} REPS={REPS} (median) single thread");
    println!("size_of EntityRelationEntry = {} bytes, RelationRecord = {} bytes", std::mem::size_of::<latch_core::ecs::query::EntityRelationEntry>(), std::mem::size_of::<RelationRecord>());
    // optional: resolver_bench <n> [notoday]  (shuffled rows only)
    if let Some(n) = args.get(1).and_then(|a| a.parse::<usize>().ok()) {
        run(n, true, args.get(2).map(|s| s.as_str()) != Some("notoday"));
        return;
    }
    for n in [100_000usize, 1_000_000] {
        for shuffled in [false, true] {
            run(n, shuffled, true);
        }
    }
}

// ---------------------------------------------------------------- the #8 panic, with the real World
mod comps {
    use latch_core::define_component;
    #[derive(Clone, Copy, Debug)]
    pub struct Position { pub x: i32, pub y: i32 }
    define_component!(Position, 1, "Position");
    #[derive(Clone, Copy, Debug)]
    pub struct Velocity { pub x: i16, pub y: i16 }
    define_component!(Velocity, 2, "Velocity");
    #[derive(Clone, Copy, Debug)]
    pub struct Color { pub r: u8, pub g: u8, pub b: u8 }
    define_component!(Color, 3, "Color");
}

fn panic_repro() {
    use comps::*;
    use latch_core::ecs::World;
    let mut world = World::new();
    for i in 0..131_073i32 {
        latch_core::spawn!(world, Position { x: i, y: 0 }, Velocity { x: 0, y: 0 }, Color { r: 0, g: 0, b: 0 });
    }
    let ids = [Position::ID, Velocity::ID];
    world.for_each(&ids, |storage| {
        let n = storage.entity_count();
        println!(
            "entities={n} rows_per_page={} bytes_per_row={} page_bytes={}",
            storage.rows_per_page(),
            storage.plan().bytes_per_row,
            storage.plan().page_bytes
        );
        println!("entity_ids_slice(0..n) -> {:?}", storage.entity_ids_slice(0..n).map(|s| s.len()));
        let (pos_col, _vel) = storage.columns_mut_pair(Position::ID, Velocity::ID).unwrap();
        println!("column_slice_write::<Position>() -> {:?}", pos_col.column_slice_write::<Position>().map(|s| s.len()));
    });
}
