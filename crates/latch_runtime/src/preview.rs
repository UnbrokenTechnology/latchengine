//! Desktop surface lifecycle. The offscreen path uses the same batch.
use anyhow::{Context, Result};
use latch_render::{batch::Batch, scene::Scene};
use std::sync::Arc;
use winit::window::Window;

pub(super) struct Preview {
    pub window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    device: wgpu::Device,
    queue: wgpu::Queue,
    batch: Batch,
    pub reconfigure: bool,
}

impl Preview {
    pub async fn new(window: Arc<Window>) -> Result<Self> {
        let instance = wgpu::Instance::default();
        let surface = instance.create_surface(window.clone())?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .context("no display adapter, try --headless")?;
        let limits = wgpu::Limits::default().using_resolution(adapter.limits());
        let (device, queue) = adapter
            .request_device(
                &wgpu::DeviceDescriptor {
                    required_limits: limits,
                    ..Default::default()
                },
                None,
            )
            .await?;
        let config = surface
            .get_default_config(&adapter, 1, 1)
            .context("no compatible surface format")?;
        let batch = Batch::new(&device, config.format);
        Ok(Self {
            window,
            surface,
            config,
            device,
            queue,
            batch,
            reconfigure: true,
        })
    }

    pub fn draw(&mut self, scene: &Scene, alpha: f32) -> Result<()> {
        // inner_size is physical pixels, including the current display scale.
        let size = self.window.inner_size();
        let Some((w, h)) = drawable(
            size.width,
            size.height,
            self.device.limits().max_texture_dimension_2d,
        ) else {
            return Ok(());
        };
        if self.reconfigure || (self.config.width, self.config.height) != (w, h) {
            self.config.width = w;
            self.config.height = h;
            self.surface.configure(&self.device, &self.config);
            self.reconfigure = false;
        }
        self.window.request_redraw();
        let output = match self.surface.get_current_texture() {
            Ok(frame) => frame,
            Err(wgpu::SurfaceError::Lost) => {
                // Even the adapter/format may have changed on another display.
                // During a display transition the adapter may briefly be absent.
                // The pending redraw will retry without destroying the running game.
                if let Ok(replacement) = pollster::block_on(Self::new(self.window.clone())) {
                    *self = replacement;
                }
                return Ok(());
            }
            Err(wgpu::SurfaceError::Outdated) => {
                self.reconfigure = true;
                return Ok(());
            }
            Err(wgpu::SurfaceError::Timeout) => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        self.batch
            .draw(&self.device, &self.queue, &output.texture, scene, alpha);
        self.window.pre_present_notify();
        output.present();
        Ok(())
    }
}

fn drawable(width: u32, height: u32, max: u32) -> Option<(u32, u32)> {
    if width == 0 || height == 0 {
        return None;
    }
    let scale = (f64::from(max) / f64::from(width.max(height))).min(1.);
    let dimension = |n| ((f64::from(n) * scale).round() as u32).clamp(1, max);
    Some((dimension(width), dimension(height)))
}

#[test]
fn skip_minimized_windows_and_fit_large_displays() {
    assert_eq!(drawable(0, 900, 8192), None);
    assert_eq!(drawable(800, 0, 8192), None);
    assert_eq!(drawable(1600, 900, 8192), Some((1600, 900)));
    assert_eq!(drawable(16384, 9216, 8192), Some((8192, 4608)));
}
