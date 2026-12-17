// Luma's default font stack is proportional. Cache terminal glyphs with
// Luma's own offscreen renderer and leave CJK to its normal system fallback.
use crate::symbols::{Symbols, private};
use fontdb::{Database, Family, Query, Style, Weight};
use luma_ui::{Color, Context, Painter, Pixmap, Rect, Text};
use std::collections::HashMap;

#[derive(Default, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Face {
    pub bold: bool,
    pub italic: bool,
}

#[derive(Default)]
pub struct Mono {
    fonts: Option<Faces>,
    cache: HashMap<(u8, Color, Face), Pixmap>,
    metrics: (u32, u32, u32),
}
struct Faces {
    ascii: [Option<Context>; 4],
    pending: [Option<fontdb::ID>; 4],
    files: Database,
    symbols: Symbols,
}

impl Faces {
    // Load a font only when its first glyph is requested. Plain output never
    // pays for the bold or italic files.
    fn context(&mut self, face: Face) -> Option<&mut Context> {
        let normal = usize::from(face.bold);
        let mut i = normal + usize::from(face.italic) * 2;
        if self.pending[i].is_none() && self.ascii[i].is_none() {
            i = normal;
        }
        if let Some(id) = self.pending[i].take() {
            self.ascii[i] = self
                .files
                .with_face_data(id, |data, _| Context::with_font(data.to_vec()))
                .flatten();
        }
        self.ascii[i].as_mut()
    }
}

fn load() -> Faces {
    let mut db = Database::new();
    db.load_system_fonts();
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
    let mut files = Database::new();
    let pending = std::array::from_fn(|i| {
        let italic = i >= 2;
        let weight = if i % 2 == 0 {
            Weight::NORMAL
        } else {
            Weight::BOLD
        };
        let style = if italic { Style::Italic } else { Style::Normal };
        let id = db
            .query(&Query {
                families: &families,
                weight,
                style,
                ..Query::default()
            })
            .or_else(|| {
                db.faces()
                    .find(|f| f.monospaced && f.style == style)
                    .map(|f| f.id)
            })?;
        let face = db.face(id)?;
        if italic && face.style == Style::Normal {
            return None;
        }
        Some(files.push_face_info(face.clone()))
    });
    Faces {
        ascii: Default::default(),
        pending,
        files,
        symbols: Symbols::new(&db),
    }
}
impl Mono {
    // Keep proportional text and search highlights aligned in log rows.
    pub fn text(&mut self, p: &mut Painter, mut r: Rect, mut line: &str, style: Text) {
        while let Some(i) = line.find(private) {
            let (prefix, rest) = line.split_at(i);
            p.text(r, prefix, style);
            let x = r.x + p.measure(prefix, style);
            let icon = &rest[..rest.chars().next().unwrap().len_utf8()];
            let width = p.measure(icon, style);
            if x + width > r.right() {
                return;
            }
            self.draw(
                p,
                Rect::new(x, r.y, width, r.h),
                icon,
                style.size,
                style.color,
                false,
            );
            let next = x + width;
            r = Rect::new(next, r.y, r.right() - next, r.h);
            line = &rest[icon.len()..];
        }
        p.text(r, line, style);
    }
    pub fn draw(
        &mut self,
        p: &mut Painter,
        r: Rect,
        glyph: &str,
        size: f32,
        color: Color,
        bold: bool,
    ) {
        self.draw_styled(
            p,
            r,
            glyph,
            size,
            color,
            Face {
                bold,
                italic: false,
            },
        )
    }
    pub fn draw_styled(
        &mut self,
        p: &mut Painter,
        r: Rect,
        glyph: &str,
        size: f32,
        color: Color,
        face: Face,
    ) {
        let bold = face.bold;
        if glyph == " " {
            return;
        }
        let scale = p.scale();
        if glyph.len() == 1
            && let Some(ctx) = self.fonts.get_or_insert_with(load).context(face)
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
                .entry((glyph.as_bytes()[0], color, face))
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
            if let Some(ch) = glyph.chars().next().filter(|c| private(*c))
                && self
                    .fonts
                    .get_or_insert_with(load)
                    .symbols
                    .draw(p, r, ch, color)
            {
                return;
            }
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
