//! Painted widgets for the main window: pixel icons, instance tiles, toolbar buttons
//! and group headers. Everything is drawn at runtime, so there are no image assets.

use crate::data::IconStyle;
use crate::theme::{self, Palette};
use eframe::egui::{self, text::LayoutJob, Align, Color32, FontId, Rect, Response, Rounding, Sense, Stroke};

/// Built-in instance icons: name, the three colours of its art, and the art itself.
/// In the art `a`, `b` and `c` pick a colour and `.` is left empty.
pub const ART: [(&str, [u32; 3], [&str; 8]); 11] = [
    ("dirt", [0x865c3c, 0x6b472e, 0x9c7450], ["aaabaaca", "abaaaaaa", "aaaacaba", "caaaaaaa", "aaabaaac", "aacaaaaa", "abaaacaa", "aaaabaab"]),
    ("stone", [0x8b8f93, 0x6f7377, 0xa4a8ac], ["aabaaacc", "aaaacaaa", "bbaaaaba", "aaacaaaa", "acaaabba", "aaabaaaa", "baaaaaca", "aacaabaa"]),
    ("brick", [0xb0533c, 0xc9c2b8, 0x8f3f2e], ["aaabaaaa", "accbacca", "bbbbbbbb", "aaaaaaba", "ccaaacba", "bbbbbbbb", "aabaaaac", "accbacca"]),
    ("wood", [0xa9824f, 0x7d5d35, 0xc29b64], ["aaaaaaaa", "ccaaccca", "bbbbbbbb", "aaaaaaaa", "accccaac", "bbbbbbbb", "aaaaaaaa", "caaccaaa"]),
    ("water", [0x2f6fd6, 0x2457ad, 0x6aa2f0], ["aaaaaaaa", "accaaaaa", "aaaaacca", "bbaaaaaa", "aaaaaaaa", "aaaccaab", "abbaaaaa", "aaaaaaaa"]),
    ("lava", [0xe8681a, 0xb8360f, 0xffc233], ["abaaaaca", "aaacaaab", "bbaccaaa", "aaaaaaba", "acabbaaa", "aaaaaacc", "caaaaaaa", "aabaccab"]),
    ("diamond", [0x46d3d0, 0x2a9aa0, 0xbdf7f4], ["........", "..bbbb..", ".bccaab.", "bcaaaaab", ".baaaab.", "..baab..", "...bb...", "........"]),
    ("emerald", [0x2fc063, 0x1c8444, 0xa4f0bf], ["...bb...", "..bcab..", ".bcaaab.", ".bcaaab.", ".baaaab.", ".baaaab.", "..baab..", "...bb..."]),
    ("gold", [0xf2c230, 0xb8860b, 0xffe78a], ["........", "........", "..bbbbb.", ".bcccab.", "bcaaaab.", "baaaabb.", "bbbbbb..", "........"]),
    ("sword", [0xc9d2d8, 0x6e7a82, 0x8a5a2b], ["......ba", ".....baa", "....baa.", "b..baa..", ".bbaa...", "..bb....", ".cbbb...", "cc......"]),
    ("heart", [0xe8414b, 0x9e1f2a, 0xffa0a6], ["........", ".bb..bb.", "bccbbaab", "bcaaaaab", "baaaaaab", ".baaaab.", "..baab..", "...bb..."]),
];

/// What an instance looks like in the grid and side panel.
pub enum Face {
    Grass,
    Art(usize),
    /// First characters of the name on a colour derived from it.
    Letter(String),
    Image(egui::TextureHandle),
}

fn rgb(value: u32) -> Color32 {
    Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

impl Face {
    /// A built-in face by name; unknown names get the default block.
    pub fn named(icon: &str, name: &str) -> Face {
        if icon == "letter" {
            return Face::Letter(name.to_string());
        }
        ART.iter().position(|a| a.0 == icon).map_or(Face::Grass, Face::Art)
    }

    pub fn paint(&self, painter: &egui::Painter, rect: Rect) {
        match self {
            Face::Grass => block_icon(painter, rect),
            Face::Art(index) => {
                let (_, colors, art) = &ART[*index];
                let cell = rect.size() / 8.0;
                for (y, row) in art.iter().enumerate() {
                    for (x, key) in row.chars().enumerate() {
                        let color = match key {
                            'a' => rgb(colors[0]),
                            'b' => rgb(colors[1]),
                            'c' => rgb(colors[2]),
                            _ => continue,
                        };
                        let min = rect.min + egui::vec2(x as f32 * cell.x, y as f32 * cell.y);
                        painter.rect_filled(Rect::from_min_size(min, cell), Rounding::ZERO, color);
                    }
                }
            }
            Face::Letter(name) => {
                let hue = name.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b))) % 360;
                let fill: Color32 = egui::ecolor::Hsva::new(hue as f32 / 360.0, 0.55, 0.6, 1.0).into();
                painter.rect_filled(rect, Rounding::same(rect.width() / 5.0), fill);
                let text: String = name.chars().filter(|c| c.is_alphanumeric()).take(2).flat_map(char::to_uppercase).collect();
                painter.text(rect.center(), egui::Align2::CENTER_CENTER, text, FontId::proportional(rect.height() * 0.4), Color32::WHITE);
            }
            Face::Image(texture) => {
                let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                painter.image(texture.id(), rect, uv, Color32::WHITE);
            }
        }
    }
}

const BLOCK: [&str; 8] = [
    "GgGGgGGg",
    "GGgGGGgG",
    "gDGgDGDg",
    "DDgDDdDD",
    "DdDDDDDd",
    "DDDlDdDD",
    "dDDDDDlD",
    "DDdDDDDD",
];

const HEAD: [&str; 8] = [
    "hhhhhhhh",
    "hhhhhhhh",
    "hsssssSh",
    "ssssssss",
    "sweSSews",
    "sssSSsss",
    "ssmmmmss",
    "ssmssmss",
];

fn pixels(painter: &egui::Painter, rect: Rect, art: &[&str; 8], base: Color32) {
    painter.rect_filled(rect, Rounding::same(rect.width() / 12.0), base);
    let cell = rect.size() / 8.0;
    for (y, row) in art.iter().enumerate() {
        for (x, key) in row.chars().enumerate() {
            let color = match key {
                'G' => Color32::from_rgb(0x8f, 0xc9, 0x4a),
                'g' => Color32::from_rgb(0x74, 0xac, 0x38),
                'D' => Color32::from_rgb(0x86, 0x5c, 0x3c),
                'd' => Color32::from_rgb(0x6b, 0x47, 0x2e),
                'l' => Color32::from_rgb(0x9c, 0x74, 0x50),
                'h' => Color32::from_rgb(0x3d, 0x2a, 0x1a),
                's' => Color32::from_rgb(0xb8, 0x86, 0x66),
                'S' => Color32::from_rgb(0xa3, 0x72, 0x55),
                'w' => Color32::from_rgb(0xf0, 0xf0, 0xf0),
                'e' => Color32::from_rgb(0x46, 0x3a, 0x8c),
                'm' => Color32::from_rgb(0x5a, 0x35, 0x25),
                _ => continue,
            };
            // Corner pixels are left to the rounded base so the icon keeps soft edges.
            if (x == 0 || x == 7) && (y == 0 || y == 7) {
                continue;
            }
            let min = rect.min + egui::vec2(x as f32 * cell.x, y as f32 * cell.y);
            painter.rect_filled(Rect::from_min_size(min, cell), Rounding::ZERO, color);
        }
    }
}

pub fn block_icon(painter: &egui::Painter, rect: Rect) {
    pixels(painter, rect, &BLOCK, Color32::from_rgb(0x80, 0x88, 0x40));
}

/// One square of the instance grid: icon on top, name centered below.
pub fn tile(ui: &mut egui::Ui, p: &Palette, name: &str, face: &Face, side: f32, selected: bool, running: bool) -> Response {
    let size = egui::vec2(side + 64.0, side + 60.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, name));
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let painter = ui.painter();
    if response.hovered() || response.has_focus() {
        painter.rect_filled(rect, Rounding::same(8.0), p.hover);
    }

    let icon = Rect::from_center_size(egui::pos2(rect.center().x, rect.min.y + 10.0 + side / 2.0), egui::vec2(side, side));
    face.paint(painter, icon);
    if selected {
        painter.rect_stroke(icon.expand(4.0), Rounding::same(8.0), Stroke::new(2.0_f32, p.accent));
    }
    if running {
        painter.circle_filled(icon.right_bottom(), 6.0, p.accent);
        painter.circle_stroke(icon.right_bottom(), 6.0, Stroke::new(2.0_f32, p.background));
    }

    let color = if selected { p.ink } else { p.text };
    let mut job = LayoutJob::simple(name.to_owned(), FontId::proportional(12.5), color, size.x - 14.0);
    job.wrap.max_rows = 2;
    job.halign = Align::Center;
    let galley = ui.fonts(|f| f.layout_job(job));
    let pos = egui::pos2(rect.center().x, rect.min.y + side + 20.0);
    if selected {
        let label = galley.rect.translate(pos.to_vec2()).expand2(egui::vec2(6.0, 2.0));
        painter.rect_filled(label, Rounding::same(4.0), p.accent);
    }
    painter.galley(pos, galley, color);
    response
}

/// Collapsible group title with a hairline running to the edge.
pub fn group_header(ui: &mut egui::Ui, p: &Palette, name: &str, open: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 26.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::CollapsingHeader, true, name));
    let painter = ui.painter();
    let color = if response.hovered() || response.has_focus() { p.text } else { p.muted };
    let c = egui::pos2(rect.min.x + 10.0, rect.center().y);
    let chevron = if open {
        [c + egui::vec2(-4.0, -2.0), c + egui::vec2(0.0, 2.0), c + egui::vec2(4.0, -2.0)]
    } else {
        [c + egui::vec2(-2.0, -4.0), c + egui::vec2(2.0, 0.0), c + egui::vec2(-2.0, 4.0)]
    };
    painter.add(egui::Shape::line(chevron.to_vec(), Stroke::new(1.5_f32, color)));
    let text = painter.text(
        egui::pos2(rect.min.x + 22.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        FontId::proportional(12.5),
        color,
    );
    painter.hline((text.max.x + 10.0)..=(rect.max.x - 4.0), rect.center().y, Stroke::new(1.0_f32, p.border));
    response
}

#[derive(Clone, Copy)]
pub enum Icon {
    Add,
    Folder,
    Settings,
    Console,
    Head,
    Version,
    Mods,
    Packs,
    Shaders,
    Notes,
    Worlds,
    Screenshots,
    Logs,
    Brush,
    Java,
    Update,
}

/// Sidebar entry: icon and label, filled with the accent when selected.
pub fn nav_item(ui: &mut egui::Ui, p: &Palette, icon: Icon, label: &str, selected: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, label));
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, Rounding::same(7.0), p.accent);
    } else {
        let hot = response.hovered() || response.has_focus();
        if hot {
            painter.rect_filled(rect, Rounding::same(7.0), p.hover);
        }
        let edge = if hot { p.accent } else { theme::outline(p) };
        painter.rect_stroke(rect.shrink(0.5), Rounding::same(7.0), Stroke::new(1.0_f32, edge));
    }
    let icon_rect = Rect::from_center_size(egui::pos2(rect.min.x + 19.0, rect.center().y), egui::vec2(16.0, 16.0));
    let color = if selected { p.ink } else { p.accent };
    styled_icon(painter, icon_rect, icon, color, selected, p);
    let text = if selected { p.ink } else { p.text };
    painter.text(egui::pos2(rect.min.x + 38.0, rect.center().y), egui::Align2::LEFT_CENTER, label, FontId::proportional(13.0), text);
    response
}

/// Draws an icon in the style chosen in Settings.
fn styled_icon(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32, selected: bool, p: &Palette) {
    // These two are pictures already and look the same in every style.
    let picture = matches!(icon, Icon::Head | Icon::Version);
    match theme::icon_style() {
        IconStyle::Outline => draw_icon(painter, rect, icon, color),
        IconStyle::Mono => draw_icon(painter, rect, icon, if selected { p.ink } else { p.text }),
        IconStyle::Tiles if picture => draw_icon(painter, rect, icon, color),
        IconStyle::Tiles => {
            let fill = rgb(match icon {
                Icon::Add => 0x7fc242,
                Icon::Folder => 0xf2b84b,
                Icon::Settings => 0x9aa7b4,
                Icon::Console | Icon::Logs => 0x6fd3c1,
                Icon::Mods => 0xff7a6b,
                Icon::Packs => 0xc79a6b,
                Icon::Shaders => 0xb08cff,
                Icon::Notes => 0xf2e27a,
                Icon::Worlds => 0x5aa9ff,
                Icon::Screenshots => 0xff8fc7,
                Icon::Brush => 0xff9f43,
                Icon::Java => 0xe8785a,
                _ => 0x8bd46a,
            });
            painter.rect_filled(rect.expand(3.0), Rounding::same(5.0), fill);
            draw_icon(painter, rect.shrink(1.0), icon, Color32::from_rgb(0x10, 0x12, 0x14));
        }
    }
}

fn draw_icon(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let line = Stroke::new(1.6_f32, color);
    let at = |x: f32, y: f32| rect.min + egui::vec2(x * rect.width(), y * rect.height());
    match icon {
        Icon::Add => {
            painter.rect_stroke(rect.shrink(1.0), Rounding::same(3.0), line);
            painter.line_segment([at(0.5, 0.28), at(0.5, 0.72)], line);
            painter.line_segment([at(0.28, 0.5), at(0.72, 0.5)], line);
        }
        Icon::Folder => {
            let outline = vec![at(0.05, 0.18), at(0.4, 0.18), at(0.52, 0.32), at(0.95, 0.32), at(0.95, 0.85), at(0.05, 0.85)];
            painter.add(egui::Shape::closed_line(outline, line));
        }
        Icon::Settings => {
            for (y, knob) in [(0.2, 0.65), (0.5, 0.3), (0.8, 0.6)] {
                painter.line_segment([at(0.05, y), at(0.95, y)], line);
                painter.circle_filled(at(knob, y), 2.6, color);
            }
        }
        Icon::Console => {
            painter.rect_stroke(rect.shrink(1.0), Rounding::same(3.0), line);
            painter.add(egui::Shape::line(vec![at(0.24, 0.32), at(0.44, 0.5), at(0.24, 0.68)], line));
            painter.line_segment([at(0.52, 0.7), at(0.76, 0.7)], line);
        }
        Icon::Head => pixels(painter, rect, &HEAD, Color32::from_rgb(0x8a, 0x62, 0x48)),
        Icon::Brush => {
            painter.line_segment([at(0.92, 0.08), at(0.46, 0.54)], Stroke::new(3.0_f32, color));
            painter.circle_filled(at(0.3, 0.7), rect.width() * 0.19, color);
            painter.line_segment([at(0.2, 0.78), at(0.06, 0.95)], line);
        }
        Icon::Java => {
            painter.add(egui::Shape::closed_line(vec![at(0.12, 0.44), at(0.7, 0.44), at(0.62, 0.92), at(0.2, 0.92)], line));
            painter.add(egui::Shape::line(vec![at(0.7, 0.52), at(0.92, 0.56), at(0.86, 0.74), at(0.66, 0.74)], line));
            for x in [0.28, 0.52] {
                painter.add(egui::Shape::line(vec![at(x, 0.3), at(x + 0.08, 0.2), at(x, 0.1)], line));
            }
        }
        Icon::Update => {
            painter.line_segment([at(0.5, 0.08), at(0.5, 0.64)], line);
            painter.add(egui::Shape::line(vec![at(0.28, 0.44), at(0.5, 0.66), at(0.72, 0.44)], line));
            painter.add(egui::Shape::line(vec![at(0.1, 0.72), at(0.1, 0.92), at(0.9, 0.92), at(0.9, 0.72)], line));
        }
        Icon::Version => block_icon(painter, rect),
        Icon::Mods => {
            let points = (0..10)
                .map(|i| {
                    let a = std::f32::consts::PI * (i as f32 / 5.0 - 0.5);
                    let r = if i % 2 == 0 { 0.52 } else { 0.22 } * rect.width();
                    rect.center() + egui::vec2(a.cos(), a.sin()) * r
                })
                .collect();
            painter.add(egui::Shape::closed_line(points, line));
        }
        Icon::Packs => {
            painter.rect_stroke(Rect::from_min_max(at(0.08, 0.3), at(0.92, 0.9)), Rounding::same(2.0), line);
            painter.add(egui::Shape::line(vec![at(0.34, 0.3), at(0.34, 0.1), at(0.66, 0.1), at(0.66, 0.3)], line));
        }
        Icon::Shaders => {
            let hex = vec![at(0.5, 0.04), at(0.92, 0.27), at(0.92, 0.73), at(0.5, 0.96), at(0.08, 0.73), at(0.08, 0.27)];
            painter.add(egui::Shape::closed_line(hex, line));
            for end in [at(0.92, 0.27), at(0.08, 0.27), at(0.5, 0.96)] {
                painter.line_segment([at(0.5, 0.5), end], line);
            }
        }
        Icon::Notes | Icon::Logs => {
            painter.rect_stroke(Rect::from_min_max(at(0.16, 0.05), at(0.84, 0.95)), Rounding::same(2.0), line);
            let right = if matches!(icon, Icon::Notes) { 0.68 } else { 0.52 };
            for y in [0.3, 0.5, 0.7] {
                painter.line_segment([at(0.32, y), at(right, y)], line);
            }
        }
        Icon::Worlds => {
            painter.circle_stroke(rect.center(), rect.width() * 0.46, line);
            painter.line_segment([at(0.04, 0.5), at(0.96, 0.5)], line);
            painter.add(egui::Shape::ellipse_stroke(rect.center(), egui::vec2(rect.width() * 0.2, rect.height() * 0.46), line));
        }
        Icon::Screenshots => {
            painter.rect_stroke(Rect::from_min_max(at(0.05, 0.12), at(0.95, 0.88)), Rounding::same(2.0), line);
            painter.add(egui::Shape::line(vec![at(0.16, 0.74), at(0.42, 0.46), at(0.58, 0.64), at(0.68, 0.54), at(0.84, 0.74)], line));
            painter.circle_filled(at(0.68, 0.32), 1.8, color);
        }
    }
}

/// Flat toolbar button: icon then label, lit only on hover.
pub fn tool_button(ui: &mut egui::Ui, p: &Palette, icon: Icon, label: &str) -> Response {
    let galley = ui.painter().layout_no_wrap(label.to_owned(), FontId::proportional(13.0), p.text);
    let size = egui::vec2(galley.size().x + 44.0, 32.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    let hot = response.hovered() || response.has_focus();
    if hot {
        ui.painter().rect_filled(rect, Rounding::same(7.0), p.hover);
    }
    let edge = if hot { p.accent } else { theme::outline(p) };
    ui.painter().rect_stroke(rect.shrink(0.5), Rounding::same(7.0), Stroke::new(1.0_f32, edge));
    let icon_rect = Rect::from_center_size(egui::pos2(rect.min.x + 18.0, rect.center().y), egui::vec2(16.0, 16.0));
    styled_icon(ui.painter(), icon_rect, icon, p.accent, false, p);
    let text_pos = egui::pos2(rect.min.x + 34.0, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(text_pos, galley, p.text);
    response
}

/// "13h 13min"
pub fn short_time(seconds: u64) -> String {
    match (seconds / 3600, seconds % 3600 / 60) {
        (0, 0) => format!("{seconds}s"),
        (0, m) => format!("{m}min"),
        (h, m) => format!("{h}h {m}min"),
    }
}

/// Relative time between two Unix timestamps in milliseconds.
pub fn ago(then_ms: u64, now_ms: u64) -> String {
    let seconds = now_ms.saturating_sub(then_ms) / 1000;
    let (count, unit) = match seconds {
        0..=59 => return "just now".into(),
        60..=3599 => (seconds / 60, "minute"),
        3600..=86_399 => (seconds / 3600, "hour"),
        _ => (seconds / 86_400, "day"),
    };
    format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" })
}

/// Sort key that compares digit runs as numbers, so 1.8.9 comes before 1.21.
pub fn natural_key(name: &str) -> String {
    let mut key = String::new();
    let mut digits = String::new();
    // The trailing NUL flushes a number at the end of the name.
    for c in name.to_lowercase().chars().chain(['\0']) {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        if !digits.is_empty() {
            key.push_str(&format!("{digits:0>12}"));
            digits.clear();
        }
        key.push(c);
    }
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_versions_numerically() {
        assert!(natural_key("1.8.9") < natural_key("1.21.1"));
        assert!(natural_key("1.21.11") < natural_key("1.21.11 - 2"));
    }

    #[test]
    fn formats_times() {
        assert_eq!(short_time(45), "45s");
        assert_eq!(short_time(824), "13min");
        assert_eq!(short_time(47_580), "13h 13min");
        assert_eq!(ago(0, 30_000), "just now");
        assert_eq!(ago(0, 3_600_000), "1 hour ago");
        assert_eq!(ago(0, 172_800_000), "2 days ago");
    }
}
