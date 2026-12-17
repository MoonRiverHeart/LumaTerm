//! Preserve a supplied terminal colour when it can be read on its actual
//! background. Extremely dark text on dark themes and light text on pale
//! themes need different corrections.
use luma_ui::{Color, mix};
use std::sync::LazyLock;

fn luminance(color: Color) -> f32 {
    static LINEAR: LazyLock<[f32; 256]> = LazyLock::new(|| {
        std::array::from_fn(|i| {
            let c = i as f32 / 255.;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        })
    });
    let [_, r, g, b] = color.to_be_bytes();
    let values = &*LINEAR;
    values[r as usize] * 0.2126 + values[g as usize] * 0.7152 + values[b as usize] * 0.0722
}

pub(super) fn readable(fg: Color, bg: Color, dim: bool) -> Color {
    let background = luminance(bg) + 0.05;
    let minimum = if dim { 3.0 } else { 4.5 };
    let enough = |color| {
        let f = luminance(color) + 0.05;
        f.max(background) >= minimum * f.min(background)
    };
    if enough(fg) {
        return fg;
    }
    let target = if background * background > 0.05 * 1.05 {
        0
    } else {
        0xffffff
    };
    // Just enough black or white to reach the target. Keep the hue of
    // indexed and true-colour runs rather than substituting a theme colour.
    let (mut low, mut high) = (0., 1.);
    for _ in 0..8 {
        let mid = (low + high) / 2.;
        if enough(mix(fg, target, mid)) {
            high = mid;
        } else {
            low = mid;
        }
    }
    mix(fg, target, high)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::palette;

    #[test]
    fn contrast_changes_only_faint_colours_and_preserves_dim() {
        for i in 0..4 {
            let theme = palette(i);
            let bg = theme.background;
            assert_eq!(readable(theme.text, bg, false), theme.text);
            for dim in [false, true] {
                let target = if dim { 3.0 } else { 4.5 };
                for fg in [
                    0xffffff, 0x010101, bg, 0x333344, 0xfefeff, 0xcc2244, 0x556677,
                ] {
                    let adjusted = readable(fg, bg, dim);
                    let f = luminance(adjusted) + 0.05;
                    let b = luminance(bg) + 0.05;
                    assert!(f.max(b) / f.min(b) >= target);
                }
            }
        }
    }
}
