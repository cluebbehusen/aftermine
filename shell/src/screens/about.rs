//! The About page: the build the player is running, where support, the
//! privacy policy and the third-party licenses live, and who made it.
//! Where the device has a browser, on iPad and Mac, the policy and licenses
//! addresses are links a click or tap opens; on Apple TV and elsewhere every
//! address is text, and only Back acts. Windowless update; the coordinator
//! holds the displaced screen and restores it wholesale on leave, as for
//! Settings.

use crate::game::SoundKind;
use crate::press::{Fed, Press};
use crate::theme::{TEXT_ACCENT, TEXT_BODY, TEXT_PRIMARY, TEXT_SECONDARY, TEXT_TITLE, Type};
use aftermine_kit::build::BuildIdentity;
use aftermine_protocol::RawEvent;
use macroquad::prelude::{Rect, Vec2, draw_line, draw_text};

/// The line under the facts.
const CREDIT: &str = "Made by Connor Luebbehusen";

/// How wide, in logical px at 1x, the zone a press opens a link from is.
const LINK_WIDTH: f32 = 360.0;

/// What an About frame decided.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Out {
    /// Still reading.
    Stay,
    /// Still reading, with this page to open in the browser.
    Open(&'static str),
    /// Back to wherever the screen was opened from.
    Leave,
}

/// One line of the page: its small label, the value under it and, where
/// the device can open it, the page the value names.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Fact {
    label: &'static str,
    value: String,
    link: Option<&'static str>,
}

/// The About page.
pub struct AboutScreen {
    /// The facts, top to bottom.
    facts: [Fact; 4],
    back: crate::button::BackButton,
    press: Press<usize>,
}

impl AboutScreen {
    /// Opens on the running build, with links where the device has a
    /// browser.
    pub fn open(build: &BuildIdentity) -> Self {
        Self::with_links(build, aftermine_apple_bridge::links::OPENS)
    }

    fn with_links(build: &BuildIdentity, links: bool) -> Self {
        let fact = |label, value: &str, link: Option<&'static str>| Fact {
            label,
            value: value.to_string(),
            link: link.filter(|_| links),
        };
        Self {
            facts: [
                fact("VERSION", &version(build), None),
                fact("SUPPORT", "support@aftermine.app", None),
                fact(
                    "PRIVACY POLICY",
                    "aftermine.app/privacy",
                    Some("https://aftermine.app/privacy"),
                ),
                fact(
                    "THIRD-PARTY LICENSES",
                    "aftermine.app/licenses",
                    Some("https://aftermine.app/licenses"),
                ),
            ],
            back: crate::button::BackButton::default(),
            press: Press::default(),
        }
    }

    /// Applies a frame's events: the BACK button or Escape leaves, and a
    /// press released on a link opens it.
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
        let zones = self.link_zones(crate::render::viewport(), crate::render::ui_scale());
        for event in &rest {
            let hit = |p: Vec2, _| zones.iter().find(|(_, zone)| zone.contains(p)).map(|z| z.0);
            if let Fed::Activated(index) = self.press.feed(event, hit)
                && let Some(link) = self.facts[index].link
            {
                sounds.push((SoundKind::Click, None));
                return Out::Open(link);
            }
        }
        Out::Stay
    }

    /// The zone a press opens each link from: the value's line, a fingertip
    /// tall, across the middle of the page.
    fn link_zones(&self, view: Vec2, s: f32) -> Vec<(usize, Rect)> {
        let layout = Layout::of(view, s);
        let height = (crate::theme::MIN_TOUCH_TARGET * s).max(layout.value_line);
        let width = (LINK_WIDTH * s).min(layout.room);
        self.facts
            .iter()
            .zip(layout.values)
            .enumerate()
            .filter(|(_, (fact, _))| fact.link.is_some())
            .map(|(index, (_, baseline))| {
                let middle = baseline - layout.value_size * 0.35;
                let zone = Rect::new((view.x - width) / 2.0, middle - height / 2.0, width, height);
                (index, zone)
            })
            .collect()
    }

    /// Draws the title, then the facts and the credit centred beneath it,
    /// links in the accent colour and underlined; the caller draws the
    /// backdrop first.
    pub fn draw(&self) {
        let s = crate::render::ui_scale();
        crate::menu::draw_title("ABOUT", crate::menu::page_title_baseline(s), TEXT_TITLE);
        let view = crate::render::viewport();
        let layout = Layout::of(view, s);
        let centred = |text: &str, size: f32, y: f32, color| {
            let width =
                crate::typography::measure_body(text, crate::numeric::font_size(size)).width;
            let x = (view.x - width) / 2.0;
            draw_text(text, x, y, size, color);
            (x, width)
        };
        for ((fact, label_y), value_y) in self.facts.iter().zip(layout.labels).zip(layout.values) {
            centred(fact.label, layout.label_size, label_y, TEXT_SECONDARY);
            let size =
                crate::typography::fit(&fact.value, layout.value_size, layout.room, Type::Body);
            if fact.link.is_some() {
                let (x, width) = centred(&fact.value, size, value_y, TEXT_ACCENT);
                let under = value_y + size * 0.15;
                let thickness = crate::theme::Stroke::Hairline.at(s);
                draw_line(x, under, x + width, under, thickness, TEXT_ACCENT);
            } else {
                centred(&fact.value, size, value_y, TEXT_PRIMARY);
            }
        }
        centred(CREDIT, layout.label_size, layout.credit, TEXT_BODY);
    }
}

/// Where the page's lines fall in a `view` at UI scale `s`: each fact's
/// label and value baselines and the credit's, centred as a block under the
/// title.
struct Layout {
    labels: [f32; 4],
    values: [f32; 4],
    credit: f32,
    label_size: f32,
    value_size: f32,
    value_line: f32,
    /// The widest a value may be drawn.
    room: f32,
}

impl Layout {
    fn of(view: Vec2, s: f32) -> Self {
        let label_size = Type::Body.at(s);
        let value_size = Type::Heading.at(s);
        let label_line = label_size * 1.4;
        let value_line = value_size * 1.3;
        let gap = value_size * 1.1;
        let block = 4.0 * (label_line + value_line + gap) + label_line;
        let top = crate::menu::page_title_baseline(s) + 64.0 * s;
        let bottom = view.y - 64.0 * s;
        let mut y = top + ((bottom - top - block) / 2.0).max(0.0);
        let mut labels = [0.0; 4];
        let mut values = [0.0; 4];
        for (label, value) in labels.iter_mut().zip(&mut values) {
            y += label_line;
            *label = y;
            y += value_line;
            *value = y;
            y += gap;
        }
        Self {
            labels,
            values,
            credit: y + label_line,
            label_size,
            value_size,
            value_line,
            room: view.x - 64.0 * s,
        }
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
