//! Oh My Posh uses private-use characters that ordinary CJK or UI fonts
//! either don't cover or assign to different symbols.
use ab_glyph::{Font, FontRef, Outline, OutlinedGlyph, PxScaleFactor, point};
use fontdb::{Database, Style, Weight};
use luma_ui::{Color, Painter, Pixmap, Rect};
use std::{collections::HashMap, sync::LazyLock};

static PROMPT: LazyLock<FontRef<'static>> = LazyLock::new(|| {
    FontRef::try_from_slice(include_bytes!("fonts/LumaTermPromptSymbols.ttf")).unwrap()
});

pub fn private(ch: char) -> bool {
    matches!(ch, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..='\u{ffffd}' | '\u{100000}'..='\u{10fffd}')
}

pub struct Symbols {
    installed: Database,
    tiles: HashMap<(char, u32, u32, Color), Option<Pixmap>>,
    bytes: usize,
}

impl Symbols {
    pub fn new(db: &Database) -> Self {
        // Keep font locations only. Reuse the terminal's system font scan.
        let mut installed = Database::new();
        for face in db.faces() {
            if face.style == Style::Normal
                && face.weight == Weight::NORMAL
                && face.families.iter().any(|(name, _)| {
                    name.contains("Nerd Font") || name.ends_with(" NF") || name.ends_with(" NFM")
                })
            {
                installed.push_face_info(face.clone());
            }
        }
        Self {
            installed,
            tiles: HashMap::new(),
            bytes: 0,
        }
    }

    pub fn draw(&mut self, p: &mut Painter, r: Rect, ch: char, color: Color) -> bool {
        // Round both edges so powerline separators meet their neighbours at
        // fractional display scales (e.g. 125% in Windows).
        let s = p.scale();
        let w = ((r.right() * s).round() - (r.x * s).round()) as u32;
        let h = ((r.bottom() * s).round() - (r.y * s).round()) as u32;
        if w == 0 || h == 0 {
            return false;
        }
        if self.tiles.len() >= 256 || self.bytes >= 256 * 1024 {
            self.tiles.clear();
            self.bytes = 0;
        }
        let tile = self.tiles.entry((ch, w, h, color)).or_insert_with(|| {
            let outline = outline(&PROMPT, ch).or_else(|| {
                self.installed.faces().find_map(|face| {
                    self.installed.with_face_data(face.id, |data, index| {
                        let font = FontRef::try_from_slice_and_index(data, index).ok()?;
                        outline(&font, ch)
                    })?
                })
            })?;
            let tile = raster(outline, ch, w, h, color)?;
            self.bytes += tile.data().len();
            Some(tile)
        });
        if let Some(tile) = tile {
            p.image(r.x, r.y, tile);
            return true;
        }
        false
    }
}

fn outline(font: &FontRef, ch: char) -> Option<Outline> {
    let id = font.glyph_id(ch);
    if id.0 == 0 {
        return None;
    }
    font.outline(id)
}

fn raster(outline: Outline, ch: char, w: u32, h: u32, color: Color) -> Option<Pixmap> {
    let mut tile = Pixmap::new(w, h)?;
    let (width, height) = (w as f32, h as f32);
    let bounds = outline.bounds;
    let (bw, bh) = (bounds.width(), -bounds.height());
    if bw <= 0. || bh <= 0. {
        return None;
    }
    let (horizontal, vertical) = if matches!(ch, '\u{e0b0}'..='\u{e0d7}') {
        (width / bw, height / bh)
    } else {
        let fit = (width / bw).min(height * 0.78 / bh);
        (fit, fit)
    };
    let offset = point(
        (width - bw * horizontal) * 0.5 - bounds.min.x * horizontal,
        (height - bh * vertical) * 0.5 + bounds.min.y * vertical,
    );
    let glyph = OutlinedGlyph::new(
        ab_glyph::GlyphId(0).with_scale_and_position(1., offset),
        outline,
        PxScaleFactor {
            horizontal,
            vertical,
        },
    );
    let origin = glyph.px_bounds().min;
    let [_, r, g, b] = color.to_be_bytes();
    glyph.draw(|x, y, alpha| {
        let x = (origin.x as i32 + x as i32) as u32;
        let y = (origin.y as i32 + y as i32) as u32;
        if x < w && y < h {
            let a = alpha.min(1.);
            let pixel = [r, g, b, 255].map(|v| (a * f32::from(v)).round() as u8);
            let i = ((y * w + x) * 4) as usize;
            tile.data_mut()[i..i + 4].copy_from_slice(&pixel);
        }
    });
    Some(tile)
}

#[cfg(test)]
mod tests {
    use super::*;
    use luma_ui::Context;

    #[test]
    fn git_and_powerline_work_without_installed_fonts_at_fractional_dpi() {
        let mut icons = Symbols::new(&Database::new());
        let mut ui = Context::default();
        for scale in [1., 1.25, 1.5, 2.] {
            let mut image = Pixmap::new(80, 88).unwrap();
            for ch in [
                '\u{e0a0}',
                '\u{f418}',
                '\u{e725}',
                '\u{f126}',
                '\u{ea68}',
                '\u{f09b}',
                '\u{f02a2}',
                '\u{f062c}',
                '\u{e0b0}',
                '\u{e0b4}',
            ] {
                assert!(private(ch));
                let rect = Rect::new(11., 5., 9., 22.);
                ui.render(&mut image, scale, |ui| {
                    ui.clear(0);
                    assert!(
                        icons.draw(&mut ui.paint, rect, ch, 0xffffff),
                        "U+{:X}",
                        ch as u32
                    );
                });
                let mut count = 0;
                for (i, pixel) in image.data().as_chunks::<4>().0.iter().enumerate() {
                    if pixel[0] == 0 {
                        continue;
                    }
                    let (x, y) = ((i % 80) as f32, (i / 80) as f32);
                    assert!(x >= (rect.x * scale).round() && x < (rect.right() * scale).round());
                    assert!(y >= (rect.y * scale).round() && y < (rect.bottom() * scale).round());
                    count += 1;
                }
                assert!(count > 10, "{ch} at {scale}");
            }
        }
        assert!(!private('考'));
    }
}
