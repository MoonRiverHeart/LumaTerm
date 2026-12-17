// Luma's default font stack is proportional. Cache terminal glyphs with
// Luma's own offscreen renderer and leave CJK to its normal system fallback.
use fontdb::{Database, Family, Query, Weight};
use luma_ui::{Color, Context, Painter, Pixmap, Rect, Text};
use std::collections::HashMap;

#[derive(Default)]
pub struct Mono {
    fonts: Option<[Option<Context>; 2]>,
    cache: HashMap<(u8, Color, bool), Pixmap>,
    metrics: (u32, u32, u32),
}
fn load() -> [Option<Context>; 2] {
    let mut db = Database::new();
    db.load_system_fonts();
    [Weight::NORMAL, Weight::BOLD].map(|weight| {
        let families = [
            "JetBrains Mono",
            "Cascadia Mono",
            "Consolas",
            "Menlo",
            "Noto Sans Mono",
            "DejaVu Sans Mono",
            "Liberation Mono",
        ]
        .map(Family::Name);
        let id = db
            .query(&Query {
                families: &families,
                weight,
                ..Query::default()
            })
            .or_else(|| db.faces().find(|f| f.monospaced).map(|f| f.id))?;
        let bytes = db.with_face_data(id, |data, _| data.to_vec())?;
        Context::with_font(bytes)
    })
}
impl Mono {
    pub fn draw(
        &mut self,
        p: &mut Painter,
        r: Rect,
        glyph: &str,
        size: f32,
        color: Color,
        bold: bool,
    ) {
        if glyph == " " {
            return;
        }
        let scale = p.scale();
        if glyph.len() == 1
            && let Some(ctx) = &mut self.fonts.get_or_insert_with(load)[bold as usize]
        {
            let width = (r.w * scale).round().max(1.) as u32;
            let height = (r.h * scale).round().max(1.) as u32;
            let metrics = (width, height, (size * scale * 4.).round() as u32);
            // Bound physical pixel storage at high DPI as well as entry count.
            let bytes = (width as usize * height as usize * 4).max(1);
            let capacity = (1536 * 1024 / bytes).clamp(64, 2048);
            if metrics != self.metrics || self.cache.len() > capacity {
                self.metrics = metrics;
                self.cache.clear();
            }
            let tile = self
                .cache
                .entry((glyph.as_bytes()[0], color, bold))
                .or_insert_with(|| {
                    let mut tile = Pixmap::new(width, height).unwrap();
                    ctx.render(&mut tile, scale, |ui| {
                        ui.clear(0);
                        let style = Text::new(size, 0xffffff).center();
                        ui.paint
                            .text(ui.bounds(), glyph, if bold { style.bold() } else { style });
                    });
                    let [_, red, green, blue] = color.to_be_bytes();
                    for pixel in tile.data_mut().as_chunks_mut::<4>().0 {
                        let a = pixel[0];
                        let premul = |v: u8| ((v as u16 * a as u16 + 127) / 255) as u8;
                        pixel.copy_from_slice(&[premul(red), premul(green), premul(blue), a]);
                    }
                    tile
                });
            p.image(r.x, r.y, tile);
        } else {
            let width = p.measure(glyph, Text::new(size, color));
            let style = Text::new(
                if width > r.w {
                    size * r.w / width
                } else {
                    size
                },
                color,
            )
            .center();
            p.text(r, glyph, if bold { style.bold() } else { style });
        }
    }
}
