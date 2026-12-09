//! Shared interface lettering for short labels and body copy.

use crate::numeric;
use macroquad::prelude::*;
use std::cell::RefCell;

pub(crate) use aftermine_kit::roster::{entity_name, plural_name, series};

/// `text` with its first letter capitalized. Refusal reasons are
/// lowercase fragments so they also read inside longer messages; a
/// surface that shows one alone starts it as a sentence. A name that
/// carries its own capitals, such as iCloud, keeps them.
pub(crate) fn sentence_case(text: &str) -> String {
    let first_word = text.split_whitespace().next().unwrap_or_default();
    if first_word.chars().skip(1).any(char::is_uppercase) {
        return text.to_owned();
    }
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

thread_local! {
    static DISPLAY: RefCell<Option<Font>> = const { RefCell::new(None) };
}

pub(crate) fn install(font: Font) {
    DISPLAY.with(|current| *current.borrow_mut() = Some(font));
    REMEMBERED_SIZES.with(|cache| *cache.borrow_mut() = Remembered::default());
}

/// `text` cut to `max` characters, its last three spent on "...". Counts
/// chars, not bytes: names are player-typed, and slicing bytes could
/// split a multibyte character.
pub(crate) fn clip_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut clipped: String = text.chars().take(max.saturating_sub(3)).collect();
    clipped.push_str("...");
    clipped
}

/// `text` clipped with "..." until `measure` says it fits `max_width`;
/// empty when not even four characters fit.
pub(crate) fn elide_to_width(text: &str, max_width: f32, measure: &impl Fn(&str) -> f32) -> String {
    if measure(text) <= max_width {
        return text.to_string();
    }
    for cap in (4..text.chars().count()).rev() {
        let candidate = clip_chars(text, cap);
        if measure(&candidate) <= max_width {
            return candidate;
        }
    }
    String::new()
}

/// The size at which body-face `text` fits `width`: `size` when it
/// already fits, else shrunk to fit, but never below `floor`, which comes from
/// the type scale so nothing shrinks past what the scale can read.
pub(crate) fn fit(text: &str, size: f32, width: f32, floor: crate::theme::Type) -> f32 {
    let measured = measure_body(text, numeric::font_size(size)).width;
    if measured <= width {
        size
    } else {
        (size * width / measured)
            .max(floor.at(crate::render::ui_scale()))
            .min(size)
    }
}

pub(crate) fn measure(text: &str, size: f32) -> TextDimensions {
    let size = numeric::font_size(size);
    remembered(Face::Display, text, size, || {
        DISPLAY.with(|font| measure_text(text, font.borrow().as_ref(), size, 1.0))
    })
}

/// The size of body-face `text` at `font_size`, as macroquad measures it.
pub(crate) fn measure_body(text: &str, font_size: u16) -> TextDimensions {
    remembered(Face::Body, text, font_size, || {
        measure_text(text, None, font_size, 1.0)
    })
}

/// The faces a remembered size is kept apart by.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Face {
    Body,
    Display,
}

/// Sizes remembered before they are all forgotten: the HUD lays out
/// several times a frame and draws what it laid out, while numbers in its
/// labels keep minting new strings.
const REMEMBERED: usize = 1024;

/// Measured sizes, for the display scale they were measured at.
#[derive(Default)]
struct Remembered {
    dpi: u32,
    count: usize,
    sizes:
        std::collections::HashMap<(Face, u16), std::collections::HashMap<String, TextDimensions>>,
}

thread_local! {
    static REMEMBERED_SIZES: RefCell<Remembered> = RefCell::new(Remembered::default());
}

impl Remembered {
    /// `measure`'s answer for `text` in `face` at `font_size` and display
    /// scale `dpi`, measured once until the scale changes or the cache
    /// fills. macroquad looks every character up three times per measure,
    /// and a frame's HUD layouts ask for the same strings many times.
    fn size(
        &mut self,
        dpi: f32,
        face: Face,
        text: &str,
        font_size: u16,
        measure: impl FnOnce() -> TextDimensions,
    ) -> TextDimensions {
        let dpi = dpi.to_bits();
        if self.dpi != dpi || self.count >= REMEMBERED {
            *self = Self {
                dpi,
                ..Self::default()
            };
        }
        if let Some(size) = self
            .sizes
            .get(&(face, font_size))
            .and_then(|sizes| sizes.get(text))
        {
            return *size;
        }
        let size = measure();
        self.count += 1;
        self.sizes
            .entry((face, font_size))
            .or_default()
            .insert(text.to_owned(), size);
        size
    }
}

/// [`Remembered::size`] against the window's display scale.
fn remembered(
    face: Face,
    text: &str,
    font_size: u16,
    measure: impl FnOnce() -> TextDimensions,
) -> TextDimensions {
    let dpi = screen_dpi_scale();
    REMEMBERED_SIZES.with(|cache| cache.borrow_mut().size(dpi, face, text, font_size, measure))
}

pub(crate) fn draw(text: &str, x: f32, y: f32, size: f32, color: Color) {
    DISPLAY.with(|font| {
        draw_text_ex(
            text,
            x,
            y,
            TextParams {
                font: font.borrow().as_ref(),
                font_size: numeric::font_size(size),
                color,
                ..Default::default()
            },
        );
    });
}

#[cfg(test)]
mod casing_tests;

#[cfg(test)]
mod tests;
