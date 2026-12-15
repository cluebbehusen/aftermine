//! The About page: the build the player is running, where support, the
//! privacy policy and the third-party licenses live, and who made it. A
//! page of text with nothing to press but Back; Apple TV has no browser, so
//! the addresses are text everywhere. Windowless update; the coordinator
//! holds the displaced screen and restores it wholesale on leave, as for
//! Settings.

use crate::game::SoundKind;
use crate::theme::{TEXT_BODY, TEXT_PRIMARY, TEXT_SECONDARY, TEXT_TITLE, Type};
use aftermine_kit::build::BuildIdentity;
use aftermine_protocol::RawEvent;
use macroquad::prelude::{Vec2, draw_text};

/// The line under the facts.
const CREDIT: &str = "Made by Connor Luebbehusen";

/// What an About frame decided.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Out {
    /// Still reading.
    Stay,
    /// Back to wherever the screen was opened from.
    Leave,
}

/// The About page.
pub struct AboutScreen {
    /// Each fact's small label and its value, top to bottom.
    facts: [(&'static str, String); 4],
    back: crate::button::BackButton,
}

impl AboutScreen {
    /// Opens on the running build.
    pub fn open(build: &BuildIdentity) -> Self {
        Self {
            facts: [
                ("VERSION", version(build)),
                ("SUPPORT", "support@aftermine.app".to_string()),
                ("PRIVACY POLICY", "aftermine.app/privacy".to_string()),
                ("THIRD-PARTY LICENSES", "aftermine.app/licenses".to_string()),
            ],
            back: crate::button::BackButton::default(),
        }
    }

    /// Applies a frame's events: only the BACK button or Escape acts.
    pub fn update(
        &mut self,
        events: &[RawEvent],
        sounds: &mut Vec<(SoundKind, Option<Vec2>)>,
    ) -> Out {
        let (back, rest) = self.back.route(events);
        if back {
            sounds.push((SoundKind::Click, None));
            return Out::Leave;
        }
        if crate::nav::escaped(&rest) {
            return Out::Leave;
        }
        Out::Stay
    }

    /// Draws the title, then the facts and the credit centred beneath it;
    /// the caller draws the backdrop first.
    pub fn draw(&self) {
        let s = crate::render::ui_scale();
        crate::menu::draw_title("ABOUT", crate::menu::page_title_baseline(s), TEXT_TITLE);
        let view = crate::render::viewport();
        let label_size = Type::Body.at(s);
        let value_size = Type::Heading.at(s);
        let label_line = label_size * 1.4;
        let value_line = value_size * 1.3;
        let gap = value_size * 1.1;
        let credit_size = Type::Body.at(s);
        let credit_line = credit_size * 1.4;
        let block = self.facts.len() as f32 * (label_line + value_line + gap) + credit_line;
        let top = crate::menu::page_title_baseline(s) + 64.0 * s;
        let bottom = view.y - 64.0 * s;
        let room = view.x - 64.0 * s;
        let mut y = top + ((bottom - top - block) / 2.0).max(0.0);
        let centred = |text: &str, size: f32, y: f32, color| {
            let width =
                crate::typography::measure_body(text, crate::numeric::font_size(size)).width;
            draw_text(text, (view.x - width) / 2.0, y, size, color);
        };
        for (label, value) in &self.facts {
            y += label_line;
            centred(label, label_size, y, TEXT_SECONDARY);
            y += value_line;
            let size = crate::typography::fit(value, value_size, room, Type::Body);
            centred(value, size, y, TEXT_PRIMARY);
            y += gap;
        }
        centred(CREDIT, credit_size, y + credit_line, TEXT_BODY);
    }
}

/// The package version and the commit it was built from, which together
/// name the exact build in a support email.
fn version(build: &BuildIdentity) -> String {
    if build.revision == "unknown" {
        return build.version.clone();
    }
    let commit = build.revision.get(..7).unwrap_or(&build.revision);
    let dirty = if build.dirty == "true" { "-dirty" } else { "" };
    format!("{} ({commit}{dirty})", build.version)
}

#[cfg(test)]
mod tests;
