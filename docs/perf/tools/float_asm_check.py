#!/usr/bin/env python3
"""Check the float-inside kernel's machine code (docs/float-inside.md).

Usage: float_asm_check.py FILE.s [FILE.s ...]
FILE.s comes from `cargo rustc --release -p latch_core --lib [--target T] -- --emit asm`.

For the whole file: counts fused multiply-add instructions (must be 0).
For every function of `float_kernel` and `real`: the calls it makes and how
many of its float instructions are scalar and how many packed (SIMD).
Exit 1 if a fused instruction or a call into a maths library is found.
"""
import re, sys

FUSED = re.compile(r"^\s+(v?fn?m(add|sub)\w*|fmadd|fmsub|fnmadd|fnmsub|fmla|fmls)\b", re.I)
CALL = re.compile(r"^\s+(bl|b|call|callq|jmp)\s+([A-Za-z_?$.@\"][^\s,]*)")
LABEL = re.compile(r"^\"?([A-Za-z_?$.@][^\s:\"]*)\"?:")
MATHS = re.compile(r"\b(sinf?|cosf?|tanf?|powf?|expf?|logf?|fmaf?|sqrtf?|roundf?|floorf?|ceilf?|truncf?|fminf?|fmaxf?|fmodf?|cbrtf?|hypotf?)\b")
# x86 SSE/AVX and arm64 float instructions.
SCALAR = re.compile(r"^\s+(v?(add|sub|mul|div|sqrt|ucomi|comi|cvtsi2|cvtt?s[sd]2|cvtss2sd|cvtsd2ss|max|min)s[sd]\w*|f(add|sub|mul|div|sqrt|cmp|cmpe|neg|abs|csel|ccmp|ccmpe)|scvtf|ucvtf|fcvtz[su]|fcvt)\s+([a-z]*[sd][0-9]+|%?xmm|.*)", re.I)
PACKED_X86 = re.compile(r"^\s+v?(add|sub|mul|div|sqrt|cmp\w*|max|min|cvtdq2|cvttp[sd]2dq|and|andn|or|xor|blendv|unpck[lh]|shuf|movl?h?)p[sd]\b", re.I)
PACKED_ARM = re.compile(r"^\s+(fadd|fsub|fmul|fdiv|fsqrt|fcm\w+|fneg|bsl|bif|bit|scvtf|ucvtf)\s+v[0-9]+\.", re.I)


def main(paths):
    bad = False
    for path in paths:
        fused, funcs, name = 0, {}, None
        for line in open(path, errors="replace"):
            m = LABEL.match(line)
            if m and not m.group(1).startswith((".L", "L", "l", ".")):
                name = m.group(1)
                continue
            if FUSED.match(line):
                fused += 1
                print(f"{path}: FUSED in {name}: {line.strip()}")
            if name and ("float_kernel" in name or "9collision4real" in name):
                f = funcs.setdefault(name, {"calls": set(), "scalar": 0, "packed": 0, "sqrt": set()})
                c = CALL.match(line)
                if c and not c.group(2).startswith((".L", "L", "l", "\"L")):
                    f["calls"].add(c.group(2).strip('"'))
                if PACKED_X86.match(line) or PACKED_ARM.match(line):
                    f["packed"] += 1
                elif SCALAR.match(line):
                    f["scalar"] += 1
                s = re.match(r"^\s+(v?sqrt[sp][sd]|fsqrt)\b", line, re.I)
                if s:
                    f["sqrt"].add(s.group(1).lower())
        print(f"{path}: fused multiply-add instructions in the whole crate: {fused}")
        bad |= fused > 0
        for fn, f in sorted(funcs.items()):
            if f["scalar"] + f["packed"] == 0 and not f["calls"]:
                continue
            calls = sorted(f["calls"])
            maths = [c for c in calls if MATHS.search(c) and "latch_core" not in c and "core" not in c.split("latch")[0][:0]]
            short = re.sub(r"^_*R\w*?12float_kernel", "float_kernel::", fn)
            print(f"  {short}: scalar float instr {f['scalar']}, packed {f['packed']}, roots by {sorted(f['sqrt']) or '-'}")
            for c in calls:
                print(f"      calls {c}")
            if maths:
                print(f"      MATHS LIBRARY CALL: {maths}")
                bad = True
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
