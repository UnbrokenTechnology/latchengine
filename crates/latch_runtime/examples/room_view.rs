//! cargo run --release --example room_view -- [image-directory]
//! Runs the offscreen benchmark. With a directory, also saves PNGs via ffmpeg.
#[path = "../src/first_room.rs"]
mod first_room;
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

fn save(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    image: &wgpu::Texture,
    file: &Path,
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
    let mut png = Command::new("ffmpeg")
        .args([
            "-y",
            "-loglevel",
            "error",
            "-f",
            "rawvideo",
            "-pixel_format",
            "rgba",
            "-video_size",
            &format!("{w}x{h}"),
            "-i",
            "-",
            "-frames:v",
            "1",
        ])
        .arg(file)
        .stdin(Stdio::piped())
        .spawn()?;
    let mut input = png.stdin.take().unwrap();
    let write = slice
        .get_mapped_range()
        .chunks_exact(pitch as usize)
        .try_for_each(|row| input.write_all(&row[..4 * w as usize]));
    drop(input);
    let status = png.wait()?;
    write?;
    ensure!(status.success(), "ffmpeg failed for {}", file.display());
    Ok(())
}

fn pictures(device: &wgpu::Device, queue: &wgpu::Queue, dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut batch = Batch::new(device, FORMAT);
    let mut room = first_room::room()?;
    let mut reference = first_room::room()?.game;
    for tick in 0..=first_room::TICKS {
        if tick != 0 {
            reference.step()?;
            room.advance(TICK_DURATION, |_, _| {})?;
            ensure!(
                reference.simulation().state_hash() == room.game.simulation().state_hash(),
                "tick {tick}"
            );
        } else {
            room.advance(Duration::ZERO, |_, _| {})?;
        }
        if let Some((w, h, name)) = match tick {
            0 => Some((800, 450, "centre")),
            100 => Some((1440, 540, "right")),
            300 => Some((768, 768, "left")),
            600 => Some((1600, 900, "retina")),
            _ => None,
        } {
            let frame = target(device, w, h);
            let stats = batch.draw(
                device,
                queue,
                &frame,
                &room.scene,
                room.game.interpolation_alpha(),
            );
            println!(
                "{name} {w}x{h} player {:?} {stats:?}",
                room.game.get::<Position>(first_room::PLAYER)
            );
            save(device, queue, &frame, &dir.join(format!("{name}.png")))?;
        }
    }
    Ok(())
}

fn rss() -> Option<u64> {
    let output = Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()?;
    String::from_utf8(output.stdout).ok()?.trim().parse().ok()
}

fn stress(device: &wgpu::Device, queue: &wgpu::Queue) -> Result<()> {
    let mut room = Room::new(128., 6.)?;
    let velocity = Velocity::metres_per_second(0.1, 0., 0.)?;
    for id in 0..10_000 {
        let key = Key(id);
        let p = Position::metres(
            (id % 500) as f64 * 0.2 - 50.,
            (id / 500) as f64 * 0.2 - 1.9,
            0.,
        )?;
        room.game
            .spawn(key, EntityBuilder::new().with(p).with(velocity))?;
        let shape = if id % 2 == 0 {
            Shape::Circle {
                radius: 0.07,
                colour: 0x44edd1,
            }
        } else {
            Shape::Rectangle {
                width: 0.14,
                height: 0.14,
                colour: 0xfb976a,
            }
        };
        room.scene.attach(key, Position::default(), shape)?;
    }
    // Follow the centre row so all 20 rows and 41 columns intersect the view.
    room.scene.follow(Key(5250));
    let frame = target(device, 1280, 720);
    let mut batch = Batch::new(device, FORMAT);
    let mut costs = Vec::with_capacity(600);
    for n in 1..=780 {
        let start = Instant::now();
        room.advance(TICK_DURATION, |_, _| {})?;
        let stats = batch.draw(
            device,
            queue,
            &frame,
            &room.scene,
            room.game.interpolation_alpha(),
        );
        device.poll(wgpu::Maintain::Wait);
        let elapsed = start.elapsed();
        if n > 180 {
            costs.push(elapsed);
        }
        if n >= 180 && (n - 180) % 150 == 0 {
            println!("frame {n}, {stats:?}, RSS KiB {:?}", rss());
        }
        ensure!(
            stats.instances == 820 && stats.draws == 1,
            "unexpected visibility {stats:?}"
        );
    }
    let hidden = room.game.get::<Position>(Key(0)).unwrap();
    ensure!(
        hidden.x == -5_000_000 + velocity.x * 780,
        "offscreen entity stopped"
    );
    costs.sort_unstable();
    println!("600 frames including tick, extraction, upload and GPU completion. Median {:?}, p95 {:?}, p99 {:?}, worst {:?}. Offscreen x {}",costs[299],costs[569],costs[593],costs[599],hidden.x);
    Ok(())
}

fn main() -> Result<()> {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
        .context("no graphics adapter")?;
    println!("{:?}", adapter.get_info());
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default(), None))?;
    if let Some(dir) = std::env::args_os().nth(1) {
        pictures(&device, &queue, Path::new(&dir))?;
    }
    stress(&device, &queue)
}
