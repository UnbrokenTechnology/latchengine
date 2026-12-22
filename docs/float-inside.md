# EXPERIMENT: floats inside the solver, whole numbers at both ends

Status: an experiment on the branch `karen/exp-float-inside-solver`. Not the
default. `docs/same-bits.md` still describes what ships.

## What it is

The default contact solver (`RegionResolver`) has three kernels in one build:

| `ResolverConfig.kernel` | Sweeps computed in | Cargo feature that makes it the default |
|---|---|---|
| `Kernel::Fixed` | whole numbers (as before) | none |
| `Kernel::F64` | `f64` | `float_inside` |
| `Kernel::F32` | `f32` | `float_inside_f32` |

Nothing a game sees changes: positions and velocities are stored as whole
numbers, parameters are whole numbers, snapshots and hashes read whole
numbers. Only the middle of one function is different.

What is **not** covered: the order-free solver and the level/character code
("stairs"). They are whole-number code as before, with every kernel.

## Where floats start and stop

1. **In.** `RegionBuffer::load` fills the region with whole numbers, as
   before. `float_kernel::solve` copies three things per grain to floats:
   the shift, the displacement and the offset of this tick. All three are
   measured **from the grain's own stored start**, in 1/256 unit. A position
   never becomes a float.
2. **Between neighbours.** The offset between two grains' starts is
   subtracted as whole numbers (`i32`), then converted. Neighbours are closer
   than 2^24 units, so the conversion is exact in `f32` and `f64`. This is
   why a pile at 1.9 billion units from the origin moves exactly like one at
   the origin (test `a_pile_far_from_the_origin_moves_exactly_like_one_at_the_origin`).
3. **Inside.** The same sweeps in the same order as the whole-number solve:
   two start sweeps, lone grains once, then the alternating sweeps. One
   region runs on one thread; the order inside a region is by local index and
   list position, never by thread.
4. **Out. The one rounding rule:** when the sweeps are done, shift, offset,
   velocity and held-back momentum of each owned grain are rounded to the
   nearest 1/256 unit, halves away from zero (`real::nearest`; the same rule
   as `fixed.rs`). The rest check, sleeping and the write-back read those
   whole numbers. The write-back to whole units is the existing code.

## The rules that keep the bits the same

- Only `+ − × ÷`, square root, comparisons and conversions to and from whole
  numbers. IEEE 754 defines each of these exactly (one correct result,
  rounded to nearest even). The kernel is written over the trait
  `real::Real`, which offers nothing else: no `min`/`max`/`signum`/`round`
  from the standard library, no `mul_add`, no `sin`/`cos`/`pow`.
  `tests/same_bits_guard.rs` still refuses floats everywhere else and lists
  the two places of this experiment under `FLOAT_INSIDE`.
- **Sine and cosine: the float kernel uses none.** Sphere contacts need
  only lengths and directions (a square root and a division). The standard
  library's `sin`/`cos` are called nowhere in `float_kernel.rs` or
  `real.rs`: the sources have no such call (and `same_bits_guard` refuses
  one anywhere in the simulation crates), and in the generated code the
  kernel's only calls are to its own functions and the bounds-check panic.
  So the same-bits check has no sine in it to test.
  Why this matters: a CPU computes `+ − × ÷` and the square root exactly as
  IEEE 754 says; sine and cosine come from the platform's math library and
  differ in the last bits between systems. (x86 has an old `fsin`
  instruction in its x87 part; it is inexact, arm64 has nothing like it, and
  Rust does not use it.) A float kernel that turns things (boxes, capsules)
  therefore needs its own sine and cosine, like a whole-number kernel does.
  Two candidates are described in the report of Karen job 9952
  (`REPORT-N64-SINCOS.md`, 2026-12-21; not in this repository yet): a
  whole-number `sin_cos` (error 9.3e-10) and a float one built from `+ − ×`
  only (0.5002 ulp, same bits on arm64 and on x86-64 through Rosetta; not
  yet run on Windows).
- No fused multiply-add. Rust never contracts `a * b + c` on its own, and no
  fast-math flag is set. Checked in the generated code, see below.
- The float mode of every worker thread is checked each tick
  (`real::float_mode_is_standard`: rounding to nearest even, subnormals not
  flushed). A host program that changed it gets `ResolverError::FloatMode`
  and no step, not a different result.

### NaN, infinity, subnormals

- **NaN:** only `0/0`, `∞ − ∞`, `0 × ∞` or a root of a negative number make
  one. Every division has a divisor checked `> 0`; every root has an
  argument checked `>= 0` (with a whole-number fallback direction when two
  centres coincide); infinity cannot come up (next point).
- **Infinity:** every stored component is clamped to ±`FARTHEST_PUSH`
  (2^28 in 1/256 unit) after every change (`Model::tidy`). Sums of a few
  such values are below 2^31, their squares below 2^63, far below the
  largest `f32` (2^127).
- **Subnormals:** every stored component smaller than 2^-20 (of 1/256 unit)
  is set to zero by `tidy`. Squares of stored values are 0 or above 2^-40;
  the smallest normal `f32` is 2^-126. An intermediate subnormal would still
  give the same bits everywhere, because the mode check refuses hosts that
  flush them; `tidy` keeps them out of what is stored so they also cost no
  time.
- Debug builds assert after each solve that every stored float is finite and
  not subnormal.

## How the generated code was checked for fused multiply-adds

```
cargo rustc --release -p latch_core --lib -- --emit asm
cargo rustc --release -p latch_core --lib --target x86_64-pc-windows-msvc -- --emit asm
python3 docs/perf/tools/float_asm_check.py <the .s file>
```

The script counts fused multiply-add instructions in the whole crate
(`fmadd`, `fmsub`, `fnmadd`, `fnmsub`, `fmla`, `fmls` on arm64; `vfmadd*`,
`vfmsub*`, `vfnmadd*`, `vfnmsub*` on x86-64) and lists, per kernel function,
what it calls. Result with rustc 1.100.1: **0** on both targets. The square
root is the CPU's instruction (`fsqrt`, `sqrtss`, `sqrtsd`), not a library
call. The kernel calls no math library.

## Precision

Floats hold offsets from a grain's own start, in 1/256 unit. With the test
grain (diameter 2,000 units = 512,000 = 2^19 in 1/256 unit):

| Quantity | Usual size | Worst size allowed | `f32` (24 bits) keeps | `f64` (53 bits) keeps |
|---|---|---|---|---|
| Offset between neighbours' starts | up to 2 diameters, 2^20 | 2^32 (2^24 units) | exact (whole units) | exact |
| Shift, offset, displacement of a grain | up to 1 diameter, 2^19 | 2^28 (clamp) | 1/8192 unit at 1 diameter; 1/16 unit at the clamp | 1e-13 unit; 1e-10 unit |
| Squared distances | 2^40 | 2^65 | 7 digits: 0.00012 unit of distance at 1 diameter | 16 digits |
| Unit vectors, shares | 0..1 | 1 | 6e-8 | 1e-16 |
| Stored result | | | rounded to 1/256 unit | rounded to 1/256 unit |

For comparison, the whole-number kernel keeps 1/256 unit in lengths and
2^-30 in unit vectors, and rounds after every multiplication.

What neither float type loses: anything that depends on where the pile is in
the world. Nothing in the kernel grows with the distance from the origin.

Large grains: with a diameter of 2^20 units and more, `f32` resolves less
than 1/256 unit at one diameter. `f64` has no such limit inside `i32`
positions.

## What can break the same bits, and what would catch it

| Risk | Where | Caught by |
|---|---|---|
| Compiler contracts `a*b+c` into a fused multiply-add | a future rustc/LLVM default, `-C llvm-args=-fp-contract=fast`, a C dependency | `float_inside` test hashes (recorded), the assembly script |
| Fast-math style flags or intrinsics (`fadd_fast`, `core::intrinsics`) | a contributor | `same_bits_guard`, recorded hashes |
| x87 arithmetic (80-bit intermediates) | 32-bit x86 without SSE2 (`i586` targets) | recorded hashes; not a target today |
| Host sets flush-to-zero / denormals-are-zero or another rounding mode | audio code, some game engines' job systems, plugins | `float_mode_is_standard` on every worker, every tick → `ResolverError::FloatMode` |
| A CPU with an inexact square root or division | none known in IEEE 754 hardware since the Pentium FDIV bug; consoles and phones are arm64 | recorded hashes on that device |
| Library `sqrt` instead of the instruction | soft-float targets, some wasm hosts (wasm's `f32.sqrt` is exact by its specification) | recorded hashes |
| Vectorised code with a different order of additions | only if someone writes it; the compiler may not reorder float additions | recorded hashes |
| NaN payload or sign differences | only when a NaN exists; none can | debug assertion `all_plain` |

The recorded hashes in `tests/float_inside.rs` are the alarm: a platform
that computes one bit differently fails `every_kernel_gives_the_recorded_bits_on_any_thread_count`.
They were recorded on macOS arm64. Linux has not been run (no machine).

## Cost in code

- New: `collision/real.rs` (the trait and the mode check), 
  `collision/float_kernel.rs` (a port of `sphere_kernel.rs`, `sweep_toi.rs`,
  `grain_envelope.rs`, `wall_clamp.rs` and `region_solve.rs`' sweeps).
- The whole-number kernel stays: sleeping, the rest check, loading and
  storing use it, and so does `Kernel::Fixed`. Two kernels that must mean the
  same thing is the real cost: every change to contact behaviour is made
  twice, and the two give different (both valid) piles.
- Replays and golden hashes recorded with one kernel do not match another.
  The kernel is part of the simulation version, like the iteration count.
