"""Headless profile and perspective view of matched straight-flight traces."""
import argparse
import math
import subprocess
from pathlib import Path
from functools import lru_cache

from PIL import Image, ImageDraw, ImageFont

BIN = "target/release/examples/stairs"
W, H = 480, 304
DARK, INK, PAPER = "#102838", "#153443", "#e7f0ee"


@lru_cache
def font(size):
    for name in ["DejaVuSans-Bold.ttf", "/System/Library/Fonts/Supplemental/Arial Bold.ttf"]:
        try:
            return ImageFont.truetype(name, size)
        except OSError:
            pass
    return ImageFont.load_default(size=size)


def poses(path, course, options):
    text = subprocess.check_output([BIN, "poses", str(path), course, options.mode,
                                    str(options.speed), str(options.hz)], text=True)
    return [list(map(float, row.split(','))) for row in text.splitlines()]


def profile(data, d, h, focus, detail=False):
    scale = 385 if detail else 109
    image = Image.new("RGB", (W, H), PAPER)
    draw = ImageDraw.Draw(image)
    cx, cy = focus

    def point(x, y):
        return round(W/2 + scale*(x-cx)), round(H*(0.76 if detail else 0.81) - scale*(y-cy))

    def ball(x, y, r, color):
        a, b = point(x, y)
        k = round(scale*r)
        draw.ellipse((a-k, b-k, a+k, b+k), fill=color)

    def limb(a, b, radius, color):
        draw.line((point(*a), point(*b)), fill=color, width=round(2*radius*scale))
        ball(*a, radius, color)
        ball(*b, radius, color)

    for n in range(-18, 28):
        x, y = point(n*d, min(10, max(0, n+1))*h)
        if x < W and x > -scale*d-1:
            draw.line((x, 0, x, H), fill="#d7e6e3")
            if y < H:
                draw.rectangle((x, y, x+math.ceil(scale*d), H), fill="#577585")
                draw.line((x, y, x+math.ceil(scale*d), y), fill=INK, width=3)
                if 0 <= n < 10:
                    draw.line((x, y, x, y+scale*h), fill="#244755", width=2)
                    draw.rectangle((x, y, x+0.055*scale, y+0.017*scale), fill="#e09b3c")
    x, y = data[6:8]
    face = data[9]
    for i in [0, 1]:
        off = 12+9*i
        hip, knee, foot = [tuple(data[k:k+2]) for k in [off, off+3, off+6]]
        dark, light = (("#446070", "#49767c") if i == 0 else (DARK, "#00998c"))
        limb(hip, knee, 0.077, dark)
        limb(knee, (foot[0], foot[1]+0.059), 0.059, light)
        draw.rounded_rectangle((point(foot[0]-0.094, foot[1]+0.094),
                                point(foot[0]+0.094, foot[1])), radius=round(0.02*scale), fill=dark)
        if data[30+i]:
            draw.line((point(foot[0]-0.09, foot[1]), point(foot[0]+0.09, foot[1])),
                      fill="#12cfac", width=3)
    limb((x, y+0.055), (x, y+0.365), 0.186, "#00877e")
    ball(x, y+0.705, 0.164, "#f3ac64")
    limb((x+face*0.06, y+0.718), (x+face*0.16, y+0.718), 0.04, DARK)
    return image


def eye(data, d, h, yaw):
    # Clip world-space polygons to a near plane before perspective division.
    image = Image.new("RGB", (W, H), "#b5dbdf")
    draw = ImageDraw.Draw(image)
    x, y, z = data[3:6]
    y += 1.59
    sn, cs = math.sin(yaw), math.cos(yaw)
    pitch = math.radians(21)
    sp, cp = math.sin(pitch), math.cos(pitch)

    def project(p):
        a, b, c = p
        forward = (a-x)*cs + (c-z)*sn
        return ((c-z)*cs - (a-x)*sn, (b-y)*cp+forward*sp, forward*cp-(b-y)*sp)

    def polygon(verts, colour):
        pts = list(map(project, verts))
        out = []
        for a, b in zip(pts[-1:]+pts[:-1], pts):
            if (a[2] < 0.08) != (b[2] < 0.08):
                t = (0.08-a[2])/(b[2]-a[2])
                out.append(tuple(v+t*(w-v) for v, w in zip(a, b)))
            if b[2] >= 0.08:
                out.append(b)
        if len(out) >= 3:
            draw.polygon([(W/2+255*u/r, H/2-255*v/r) for u, v, r in out], fill=colour)

    draw.rectangle((0, H/2-255*math.tan(pitch), W, H), fill="#acc4b8")
    for n in sorted(range(-24, 34), key=lambda i: -abs((i+0.5)*d-x)):
        a, b = n*d, (n+1)*d
        top = h*min(10, max(n+1, 0))
        if 0 <= n < 10:
            polygon([(a, top-h, -1.5), (a, top-h, 1.5), (a, top, 1.5), (a, top, -1.5)], "#526d7a")
        for v, u, colour in [(a, b, "#d1dcda" if n % 2 else "#c4d3d1"),
                              (a, a+0.026, "#eba849" if 0 <= n < 10 else "#acbebb")]:
            polygon([(v, top, -1.5), (v, top, 1.5), (u, top, 1.5), (u, top, -1.5)], colour)
        for sign in [-1, 1]:
            edge = 1.48*sign
            low = h*max(0, min(10, n+1))
            high = h*max(0, min(10, n+2))
            if n % 2 == 0:
                polygon([(a, low, edge), (a+0.04, low, edge),
                         (a+0.04, low+1, edge), (a, low+1, edge)], "#324e60")
            polygon([(a, low+1, edge), (a, low+1.065, edge),
                     (b, high+1.065, edge), (b, high+1, edge)], INK)
    draw.ellipse((W//2-2, H//2-2, W//2+2, H//2+2), fill="white")
    return image


def fixed(base, forward):
    x, y, z = base
    leg = [x, y+0.90, z, x, y+0.48, z, x, y, z]
    return base*2 + leg[:3] + [forward, 0., 0.] + leg*2 + [0, 0]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("trace", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--course", default="18-30")
    parser.add_argument("--mode", default="up")
    parser.add_argument("--speed", type=float, default=1.2)
    parser.add_argument("--hz", type=int, default=60)
    parser.add_argument("--compare", type=Path, action="append", default=[])
    parser.add_argument("--ramp", type=Path)
    parser.add_argument("--still", type=int)
    options = parser.parse_args()
    h, d = (int(x)/100 for x in options.course.split("-"))
    data = poses(options.trace, options.course, options)
    comparisons = [poses(p, options.course, options) for p in options.compare]
    ramp = poses(options.ramp, "ramp", options) if options.ramp else None
    if options.still is not None and not 0 <= options.still < len(data):
        parser.error(f"expected frame in [0, {len(data)})")
    if ramp and len(ramp)!=len(data):
        parser.error("ramp and body traces must have the same duration")
    if comparisons:
        labels = [p.parent.name for p in [options.trace]+options.compare]
    else:
        labels = ["Raw body", "Hidden ramp", "Walker"]
    width = len(labels)*W
    height = H*2+86
    if options.still is None:
        encoder = subprocess.Popen(["ffmpeg", "-loglevel", "error", "-y", "-f", "rawvideo",
                                    "-pix_fmt", "rgb24", "-s", f"{width}x{height}", "-r", str(options.hz),
                                    "-i", "-", "-an", "-c:v", "libx264", "-preset", "veryfast",
                                    "-crf", "20", "-pix_fmt", "yuv420p", "-movflags", "+faststart",
                                    str(options.output)], stdin=subprocess.PIPE)
    yaw = math.pi if options.mode == "down" else 0.
    for i, row in enumerate(data):
        if i:
            dx, dz = row[0]-data[i-1][0], row[2]-data[i-1][2]
            if abs(dx)+abs(dz) > 0.0001:
                goal = math.atan2(dz, dx)
                yaw += max(-10/options.hz, min(10/options.hz, math.remainder(goal-yaw, 2*math.pi)))
        if options.still is not None and i != options.still:
            continue
        base = row[:3]
        level = max(0, min(10, base[0]/d+1))*h
        focus = (base[0], level)
        if comparisons:
            rows = [row]+[v[min(i, len(v)-1)] for v in comparisons]
        else:
            glide = ramp[i][:3] if ramp else [base[0], level, base[2]]
            rows = [fixed(base, math.cos(yaw)), fixed(glide, math.cos(yaw)), row]
        frame = Image.new("RGB", (width, height), DARK)
        draw = ImageDraw.Draw(frame)
        for j, actor in enumerate(rows):
            x = j*W
            frame.paste(profile(actor, d, h, focus), (x, 42))
            frame.paste(eye(actor, d, h, yaw), (x, 46+H))
            draw.text((x+14, 9), labels[j], font=font(20), fill="#78e2c9" if j==len(rows)-1 else "white")
            if comparisons:
                # Raw capsule-bottom reference makes body corrections visible
                # even when two traces produce the same displayed height.
                y = 42 + H*0.81 - 109*(actor[1]-level)
                draw.line((x+W/2-26, y, x+W/2+26, y), fill="#d35038", width=2)
                info = f"body {actor[1]:.3f} m   /   view base {actor[4]:.3f} m"
                draw.text((x+94, 14), info, font=font(14), fill=PAPER)
            if j:
                draw.line((x, 0, x, height-40), width=3, fill=DARK)
        info = f"{options.speed:g} m/s     /     {options.mode.upper()}     /     {i/options.hz:05.2f} s     /     {options.hz} Hz     /     SIDE + EYE"
        draw.text((14, height-31), info, font=font(16), fill=PAPER)
        if options.still is not None:
            frame.save(options.output)
            profile(row, d, h, focus, True).save(options.output.with_name(options.output.stem+"-feet.png"))
            break
        encoder.stdin.write(frame.tobytes())
    if options.still is None:
        encoder.stdin.close()
        if encoder.wait():
            raise RuntimeError("ffmpeg failed")


if __name__ == "__main__":
    main()
