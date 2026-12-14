//! cargo run --release --example room_view -- view3d-images [pictures|video|bench]
//! The same GPU path as the window. Saving PNGs and MP4 needs ffmpeg.
#[path = "../demo/orchard.rs"]
mod orchard;
mod station;
use anyhow::{ensure, Context, Result};
use latch_core::{ecs::EntityBuilder, time::TICK_DURATION};
use latch_render::batch::Batch;
use latch_runtime::{Key, Position, Room, Shape, Velocity};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

fn target(device: &wgpu::Device, width: u32, height: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("room proof"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

fn readback(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    image: &wgpu::Texture,
    input: &mut impl Write,
) -> Result<()> {
    let (w, h) = (image.width(), image.height());
    let pitch = (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: u64::from(pitch) * u64::from(h),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        image.as_image_copy(),
        wgpu::ImageCopyBuffer {
            buffer: &buffer,
            layout: wgpu::ImageDataLayout {
                offset: 0,
                bytes_per_row: Some(pitch),
                rows_per_image: Some(h),
            },
        },
        image.size(),
    );
    queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |status| {
        let _ = tx.send(status);
    });
    device.poll(wgpu::Maintain::Wait);
    rx.recv()??;
    for row in slice.get_mapped_range().chunks_exact(pitch as usize) {
        input.write_all(&row[..4 * w as usize])?;
    }
    Ok(())
}

fn encode(
    path: &Path,
    video: bool,
    write: impl FnOnce(&mut std::process::ChildStdin) -> Result<()>,
) -> Result<()> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-y",
        "-loglevel",
        "error",
        "-f",
        "rawvideo",
        "-pixel_format",
        "rgba",
        "-video_size",
        "1600x900",
        "-framerate",
        "60",
        "-i",
        "-",
    ]);
    if video {
        cmd.args([
            "-an",
            "-c:v",
            "libx264",
            "-crf",
            "16",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
        ]);
    } else {
        cmd.args(["-frames:v", "1"]);
    }
    let mut child = cmd.arg(path).stdin(Stdio::piped()).spawn()?;
    let result = write(&mut child.stdin.take().unwrap());
    let status = child.wait()?;
    result?;
    ensure!(status.success(), "ffmpeg failed for {}", path.display());
    Ok(())
}

fn crowd() -> Result<latch_runtime::Client> {
    let mut r = Room::new(100., 30., 100.)?.client;
    r.scene.camera.distance = 21.;
    r.scene.camera.orbit(22., 18.);
    r.scene.lighting.fog_density = 0.018;
    r.place((0., -0.4, 0.), Shape::cuboid((82., 0.8, 82.), 0x48717d))?;
    let colours = [0xff665a, 0xffc340, 0xffefcd, 0x41dacc, 0x338dca, 0x8c68c8];
    for i in 0..10_000 {
        let k = Key(i);
        let (x, z) = ((i % 100) as f64 - 49.5, (i / 100) as f64 - 49.5);
        let h = (x * 0.21 + z * 0.15).sin() * 0.48 + 0.52;
        let p = Position::metres(x * 0.8, 0.43 + h, z * 0.8)?;
        let v = Velocity::metres_per_second(0.13, 0.03, -0.18)?;
        r.game.spawn(k, EntityBuilder::new().with(p).with(v))?;
        let c = colours[((i / 500 + i % 100 / 8) % 6) as usize];
        let shape = match (i * 13 + i / 100) % 4 {
            0 => Shape::cuboid((0.5, 0.68, 0.5), c).rotated(0., 18., 0.),
            1 => Shape::sphere(0.32, c),
            2 => Shape::capsule(0.23, 0.84, c),
            _ => Shape::cylinder(0.27, 0.62, c),
        };
        r.scene.attach(k, Position::default(), shape)?;
    }
    Ok(r)
}

fn main() -> Result<()> {
    let instance = wgpu::Instance::default();
    let adapter =
        pollster::block_on(instance.request_adapter(&Default::default())).context("no adapter")?;
    println!("{:?}", adapter.get_info());
    let (d, q) = pollster::block_on(adapter.request_device(&Default::default(), None))?;
    let dir = std::path::PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "view3d-images".into()),
    );
    std::fs::create_dir_all(&dir)?;
    let mode = std::env::args().nth(2);
    let run = |s: &str| mode.as_deref().is_none_or(|m| m == s);
    let target = target(&d, 1600, 900);
    let mut batch = Batch::new(&d, FORMAT);
    if run("pictures") {
        for (name, mut r, yaw, pitch) in [
            ("demo", orchard::playable()?.0, 0., 0.),
            ("behind", orchard::playable()?.0, 151., 1.),
            ("side", orchard::playable()?.0, -70., 2.),
            ("locked2d", station::station()?, 0., 0.),
            ("crowd", crowd()?, 0., 0.),
        ] {
            r.scene.camera.orbit(yaw, pitch);
            r.advance(Duration::ZERO, |_, _| {})?;
            let stats = batch.draw(&d, &q, &target, &r.scene, 0.);
            println!("{name} {stats:?}");
            encode(&dir.join(format!("{name}.png")), false, |out| {
                readback(&d, &q, &target, out)
            })?;
        }
    }
    if run("video") {
        let mut r = orchard::recorded()?.0;
        let mut reference = orchard::recorded()?.0;
        let mut previous = Duration::ZERO;
        encode(&dir.join("demo.mp4"), true, |out| {
            for i in 0..600 {
                let t = Duration::from_nanos(i * 1_000_000_000 / 60);
                let phase = std::f32::consts::TAU / 600.;
                let lift = |t: f32| 36. * (t * phase).sin().powi(2);
                let pitch = lift((i + 1) as f32) - lift(i as f32);
                r.scene.camera.orbit(0.6, pitch);
                r.advance(t - previous, |_, state| {
                    reference.sources.step(&mut reference.game).unwrap();
                    assert_eq!(reference.game.simulation().state_hash(), state.state_hash());
                })?;
                previous = t;
                batch.draw(&d, &q, &target, &r.scene, r.game.interpolation_alpha());
                readback(&d, &q, &target, out)?;
            }
            Ok(())
        })?;
    }
    if run("bench") {
        for shadows in [false, true] {
            let mut r = crowd()?;
            r.scene.lighting.shadows = shadows;
            let mut times = Vec::with_capacity(300);
            for i in 0..360 {
                let start = Instant::now();
                r.advance(TICK_DURATION, |_, _| {})?;
                let stats = batch.draw(&d, &q, &target, &r.scene, r.game.interpolation_alpha());
                d.poll(wgpu::Maintain::Wait);
                let cost = start.elapsed();
                if i >= 60 {
                    times.push(cost);
                }
                if i == 60 || i == 359 {
                    println!("frame {i} {stats:?}");
                }
                ensure!(
                    stats.instances < 10001 && stats.instances > 1000,
                    "unexpected culling"
                );
            }
            times.sort_unstable();
            println!(
                "shadows {shadows} median {:?} p95 {:?} p99 {:?} max {:?}",
                times[149], times[284], times[296], times[299]
            );
            ensure!(
                r.game.get::<Position>(Key(0)).unwrap().x == -3_960_000 + 208 * 360,
                "hidden body stopped"
            );
        }
    }
    Ok(())
}
