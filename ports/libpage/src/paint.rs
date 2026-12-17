//! A document painted to RGBA pixels, on white, at a pinned SIMD level.

use anyrender::{AntiAliasing, ImageRenderer, PaintScene};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::BaseDocument;
use peniko::kurbo::Rect;
use peniko::{Color, Fill};

use crate::Level;

/// What paints a document: kept between frames, and made again when the size changes.
pub struct Painter {
    level: Level,
    renderer: Option<(u32, u32, VelloCpuImageRenderer)>,
    pixels: Vec<u8>,
}

impl Painter {
    /// A painter at `level`.
    pub fn new(level: Level) -> Painter {
        Painter { level, renderer: None, pixels: Vec::new() }
    }

    /// `doc` painted at `width` by `height`, its own scroll applied: its RGBA pixels.
    pub fn paint(&mut self, doc: &mut BaseDocument, width: u32, height: u32) -> &[u8] {
        if !matches!(self.renderer, Some((w, h, _)) if (w, h) == (width, height)) {
            let settings = vello_cpu::RenderSettings { level: self.level, num_threads: 0 };
            self.renderer = Some((width, height, VelloCpuImageRenderer::with_settings(width, height, settings)));
            self.pixels = vec![0; width as usize * height as usize * 4];
        }
        let Some((_, _, renderer)) = self.renderer.as_mut() else { return &self.pixels };
        let whole = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
        renderer.render(
            |scene| {
                scene.fill(Fill::NonZero, Default::default(), Color::WHITE, None, &whole, AntiAliasing::Enabled);
                blitz_paint::paint_scene(scene, doc, 1.0, width, height, 0, 0);
            },
            &mut self.pixels,
        );
        &self.pixels
    }
}

/// How wide and tall `doc` is, as its viewport scrolls it: the root element's layout or what
/// overflows it, whichever is larger.
pub fn extent(doc: &BaseDocument) -> (f64, f64) {
    doc.try_root_element().map_or((0.0, 0.0), |root| {
        let size = root.final_layout().size;
        (f64::from(size.width.max(root.scroll_width())), f64::from(size.height.max(root.scroll_height())))
    })
}
