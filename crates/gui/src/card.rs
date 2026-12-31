//! The console's picture drawn by the graphics card, shown in the window.

use borrowdisc_core::gpu::Gpu;
use borrowdisc_render::Renderer;
use eframe::egui::{TextureId, Vec2, vec2};
use eframe::egui_wgpu::RenderState;
use eframe::wgpu::FilterMode;

pub struct Card {
    state: RenderState,
    renderer: Renderer,
    /// What egui calls the picture, and whether it is shown with sharp pixels.
    shown: Option<(TextureId, bool)>,
}

impl Card {
    /// `gpu` starts its list over, so the new renderer gets all there is.
    pub fn new(state: &RenderState, scale: u32, gpu: &mut Gpu) -> Self {
        gpu.set_recording(false);
        gpu.set_recording(true);
        Self {
            state: state.clone(),
            renderer: Renderer::new(&state.device, &state.queue, scale),
            shown: None,
        }
    }

    pub fn scale(&self) -> u32 {
        self.renderer.scale()
    }

    /// Draws what is new and returns the picture and its size, or `None` when
    /// only the emulator can make this picture.
    pub fn update(&mut self, gpu: &mut Gpu, sharp: bool) -> Option<(TextureId, Vec2)> {
        gpu.set_recording(true);
        self.renderer.draw(&gpu.take_commands());
        let area = gpu.display_area()?;
        let (view, width, height, new) = self.renderer.present(area);
        let filter = if sharp {
            FilterMode::Nearest
        } else {
            FilterMode::Linear
        };
        let device = &self.state.device;
        let mut egui = self.state.renderer.write();
        let id = match self.shown {
            Some((id, was)) => {
                if new || was != sharp {
                    egui.update_egui_texture_from_wgpu_texture(device, view, filter, id);
                }
                id
            }
            None => egui.register_native_texture(device, view, filter),
        };
        self.shown = Some((id, sharp));
        Some((id, vec2(width as f32, height as f32)))
    }
}

impl Drop for Card {
    fn drop(&mut self) {
        if let Some((id, _)) = self.shown {
            self.state.renderer.write().free_texture(&id);
        }
    }
}
