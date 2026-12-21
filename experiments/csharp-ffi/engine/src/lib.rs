//! Toy Latch-like column: i32 values, double buffered (cur/nxt), paged (1024 rows/page).
pub const ROWS_PER_PAGE: usize = 1024;

#[repr(C)]
pub struct World {
    pub len: usize,
    pub pages_cur: Vec<Box<[i32; ROWS_PER_PAGE]>>,
    pub pages_nxt: Vec<Box<[i32; ROWS_PER_PAGE]>>,
}

impl World {
    pub fn new(len: usize) -> World {
        let n = (len + ROWS_PER_PAGE - 1) / ROWS_PER_PAGE;
        let mut w = World { len, pages_cur: Vec::new(), pages_nxt: Vec::new() };
        for p in 0..n {
            let mut a = Box::new([0i32; ROWS_PER_PAGE]);
            for i in 0..ROWS_PER_PAGE { a[i] = (p * ROWS_PER_PAGE + i) as i32; }
            w.pages_cur.push(a);
            w.pages_nxt.push(Box::new([0i32; ROWS_PER_PAGE]));
        }
        w
    }
    pub fn swap(&mut self) { std::mem::swap(&mut self.pages_cur, &mut self.pages_nxt); }
    pub fn checksum(&self) -> i64 {
        let mut s = 0i64;
        for i in 0..self.len { s += self.pages_cur[i / ROWS_PER_PAGE][i % ROWS_PER_PAGE] as i64; }
        s
    }
}

// ---- C ABI exported by the engine (used when C# calls into Rust) ----
#[no_mangle] pub extern "C" fn latch_world_new(len: usize) -> *mut World { Box::into_raw(Box::new(World::new(len))) }
#[no_mangle] pub unsafe extern "C" fn latch_world_free(w: *mut World) { drop(Box::from_raw(w)) }
#[no_mangle] pub unsafe extern "C" fn latch_len(w: *const World) -> usize { (*w).len }
#[no_mangle] pub unsafe extern "C" fn latch_page_count(w: *const World) -> usize { (*w).pages_cur.len() }
/// Gives read pointer to cur page and write pointer to nxt page, returns rows valid in that page.
#[no_mangle] pub unsafe extern "C" fn latch_page(w: *mut World, page: usize, cur: *mut *const i32, nxt: *mut *mut i32) -> usize {
    let w = &mut *w;
    *cur = w.pages_cur[page].as_ptr();
    *nxt = w.pages_nxt[page].as_mut_ptr();
    (w.len - page * ROWS_PER_PAGE).min(ROWS_PER_PAGE)
}
/// Per-entity "handle API": read cur / write nxt one value at a time.
#[no_mangle] pub unsafe extern "C" fn latch_get(w: *const World, i: usize) -> i32 { (&(*w).pages_cur)[i >> 10][i & 1023] }
#[no_mangle] pub unsafe extern "C" fn latch_set(w: *mut World, i: usize, v: i32) { (&mut (*w).pages_nxt)[i >> 10][i & 1023] = v }
#[no_mangle] pub unsafe extern "C" fn latch_swap(w: *mut World) { (*w).swap() }
#[no_mangle] pub unsafe extern "C" fn latch_checksum(w: *const World) -> i64 { (*w).checksum() }
