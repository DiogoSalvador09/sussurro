//! The drawing on the Style page: a colourful banner with the apps' logos, and
//! a card per style with a message bubble. No settings are touched here.

use crate::style::{Kind, Style};
use eframe::egui::{self, Color32, CornerRadius, FontId, Mesh, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, pos2, text::LayoutJob, vec2};
use std::collections::HashMap;
use std::time::Instant;

pub struct Look {
    pub dark: bool,
    pub card: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub line: Color32,
    pub title: FontId,
    pub name: FontId,
    pub small: FontId,
    pub sample: FontId,
}

#[derive(Default)]
pub struct State {
    /// Logos at the screen's scale, and the banners' colours.
    logos: HashMap<(&'static str, usize), egui::TextureHandle>,
    banners: HashMap<&'static str, egui::TextureHandle>,
    /// When this kind of app was opened (the logos pop in).
    opened: Option<(Kind, Instant)>,
    /// A card was just picked: where the sparks start.
    burst: Option<(Pos2, Instant)>,
}

macro_rules! logos {
    ($($n:literal),*) => { &[$(($n, include_bytes!(concat!("../assets/apps/", $n, ".png")))),*] };
}
const PNGS: &[(&str, &[u8])] = logos!(
    "discord", "whatsapp", "telegram", "signal", "messenger", "instagram", "slack", "teams", "outlook", "thunderbird", "gmail", "proton-mail", "chrome", "vscode",
    "word", "notion", "obsidian"
);

/// (file, name) of the apps shown for each kind.
fn apps(kind: Kind) -> &'static [(&'static str, &'static str)] {
    match kind {
        Kind::Chat => &[("discord", "Discord"), ("whatsapp", "WhatsApp"), ("instagram", "Instagram"), ("telegram", "Telegram"), ("messenger", "Messenger"), ("signal", "Signal")],
        Kind::Work => &[("slack", "Slack"), ("teams", "Teams")],
        Kind::Email => &[("gmail", "Gmail"), ("outlook", "Outlook"), ("proton-mail", "Proton Mail"), ("thunderbird", "Thunderbird")],
        Kind::Other => &[("chrome", "Chrome"), ("word", "Word"), ("notion", "Notion"), ("vscode", "VS Code"), ("obsidian", "Obsidian")],
    }
}

fn key(kind: Kind) -> &'static str {
    match kind {
        Kind::Chat => "chat",
        Kind::Work => "work",
        Kind::Email => "email",
        Kind::Other => "other",
    }
}

/// The banner's three colours, left to right.
fn colours(kind: Kind) -> [[f32; 3]; 3] {
    match kind {
        Kind::Chat => [[62.0, 28.0, 150.0], [176.0, 38.0, 140.0], [250.0, 118.0, 62.0]],
        Kind::Work => [[10.0, 62.0, 84.0], [14.0, 124.0, 110.0], [120.0, 200.0, 96.0]],
        Kind::Email => [[120.0, 24.0, 46.0], [196.0, 60.0, 36.0], [250.0, 176.0, 60.0]],
        Kind::Other => [[24.0, 40.0, 120.0], [70.0, 74.0, 204.0], [60.0, 178.0, 220.0]],
    }
}

/// The colour of the chosen card, readable on the card in both themes.
fn accent(kind: Kind, dark: bool) -> Color32 {
    let (d, l) = match kind {
        Kind::Chat => ([0xC0, 0x84, 0xFF], [0x7C, 0x3A, 0xD6]),
        Kind::Work => ([0x3F, 0xC9, 0xA6], [0x0B, 0x7A, 0x66]),
        Kind::Email => ([0xFF, 0x8A, 0x5C], [0xBE, 0x42, 0x1C]),
        Kind::Other => ([0x7D, 0xA2, 0xFF], [0x38, 0x55, 0xD0]),
    };
    let c = if dark { d } else { l };
    Color32::from_rgb(c[0], c[1], c[2])
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t.clamp(0.0, 1.0)).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// 0..1 with a small overshoot, for things that pop in.
fn pop(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0) - 1.0;
    1.0 + 2.7 * t * t * t + 1.7 * t * t
}

fn banner(kind: Kind) -> egui::ColorImage {
    const W: usize = 380;
    const H: usize = 60;
    let c = colours(kind);
    let mut px = Vec::with_capacity(W * H);
    for y in 0..H {
        for x in 0..W {
            let (u, v) = (x as f32 / W as f32, y as f32 / H as f32);
            // Soft waves, so it reads as light and not as a flat ramp.
            let w = u + 0.10 * (v * 3.4 + u * 5.0).sin() - 0.10 * (1.0 - v);
            let t = (w * 1.25 - 0.12).clamp(0.0, 1.0) * 2.0;
            let (a, b, k) = if t < 1.0 { (c[0], c[1], t) } else { (c[1], c[2], t - 1.0) };
            let k = k * k * (3.0 - 2.0 * k);
            let glow = 0.14 * (-((u - 0.62).powi(2) * 14.0 + (v - 0.1).powi(2) * 3.0)).exp();
            let ch = |i: usize| ((a[i] + (b[i] - a[i]) * k) + 255.0 * glow).clamp(0.0, 255.0) as u8;
            px.push(Color32::from_rgb(ch(0), ch(1), ch(2)));
        }
    }
    egui::ColorImage::new([W, H], px)
}

impl State {
    /// The sample's logo, `size` points wide, `grow` times bigger.
    fn logo(&mut self, ui: &egui::Ui, name: &'static str, centre: Pos2, size: f32, grow: f32) {
        let px = (size * ui.ctx().pixels_per_point()).round().max(8.0) as usize;
        let tex = match self.logos.get(&(name, px)) {
            Some(t) => t.clone(),
            None => {
                let Some(img) = PNGS.iter().find(|p| p.0 == name).and_then(|p| crate::ui::shrink_png(p.1, px)) else { return };
                let t = ui.ctx().load_texture(format!("app-{name}-{px}"), img, egui::TextureOptions::LINEAR);
                self.logos.insert((name, px), t.clone());
                t
            }
        };
        egui::Image::new(&tex).paint_at(ui, Rect::from_center_size(centre, vec2(size, size) * grow));
    }

    /// A logo on a white disc, like an app's badge.
    fn badge(&mut self, ui: &egui::Ui, name: &'static str, centre: Pos2, radius: f32, grow: f32, ring: Color32) {
        if grow <= 0.02 {
            return;
        }
        ui.painter().circle_filled(centre, (radius + 2.0) * grow, ring);
        ui.painter().circle_filled(centre, radius * grow, Color32::WHITE);
        self.logo(ui, name, centre, (radius * 1.22).round(), grow);
    }

    /// The banner: what this style is for, and the apps' logos. `still`: no movement.
    pub fn banner(&mut self, ui: &mut egui::Ui, look: &Look, kind: Kind, title: &str, line: &str, still: bool) {
        if self.opened.is_none_or(|o| o.0 != kind) {
            self.opened = Some((kind, Instant::now()));
            self.burst = None;
        }
        let since = if still { 9.0 } else { self.opened.map_or(9.0, |o| o.1.elapsed().as_secs_f32()) };
        const PAD: f32 = 22.0;
        const R: f32 = 19.0;
        const STEP: f32 = 32.0;
        let list = apps(kind);
        let row_w = R * 2.0 + STEP * (list.len() - 1) as f32;
        let avail = ui.available_width();
        let text_w = (avail - PAD * 3.0 - row_w).max(120.0);
        let head = ui.painter().layout(title.to_string(), look.title.clone(), Color32::WHITE, text_w);
        let sub = ui.painter().layout(line.to_string(), look.small.clone(), Color32::from_white_alpha(225), text_w);
        let text_h = head.size().y + 3.0 + sub.size().y;
        let (rect, _) = ui.allocate_exact_size(vec2(avail, (text_h + 40.0).max(92.0)), Sense::hover());
        let tex = self.banners.entry(key(kind)).or_insert_with(|| ui.ctx().load_texture(format!("banner-{}", key(kind)), banner(kind), egui::TextureOptions::LINEAR)).clone();
        egui::Image::new(&tex).corner_radius(CornerRadius::same(14)).paint_at(ui, rect);
        let top = pos2(rect.left() + PAD, rect.center().y - text_h / 2.0);
        let head_h = head.size().y;
        ui.painter().galley(top, head, Color32::WHITE);
        ui.painter().galley(top + vec2(0.0, head_h + 3.0), sub, Color32::WHITE);
        // The logos, one over the other; the one under the pointer comes forward.
        let at = |i: usize| pos2(rect.right() - PAD - row_w + R + STEP * i as f32, rect.center().y);
        let mut front = None;
        for (i, (file, name)) in list.iter().enumerate() {
            let resp = ui.interact(Rect::from_center_size(at(i), vec2(STEP, R * 2.0)), ui.scope_id().with(("app", *file)), Sense::hover()).on_hover_text(*name);
            let hov = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.12);
            let grow = pop((since - 0.05 * i as f32) / 0.32) * (1.0 + 0.16 * hov);
            if resp.hovered() {
                front = Some((*file, i, grow));
            } else {
                self.badge(ui, file, at(i), R, grow, Color32::from_black_alpha(40));
            }
        }
        if let Some((file, i, grow)) = front {
            self.badge(ui, file, at(i), R, grow, Color32::from_black_alpha(40));
        }
        if since < 0.7 {
            ui.ctx().request_repaint();
        }
    }

    /// Three cards side by side (one under the other in a narrow window), all as
    /// tall as the tallest; the whole card is the button. True when the choice changed.
    pub fn cards(&mut self, ui: &mut egui::Ui, look: &Look, kind: Kind, value: &mut Style, cards: &[(Style, &str, &str, &str); 3]) -> bool {
        const GAP: f32 = 12.0;
        const PAD: f32 = 16.0;
        const IN: f32 = 13.0;
        const BADGE: f32 = 15.0;
        let before = *value;
        let accent = accent(kind, look.dark);
        // The letters and marks that make the difference.
        let mark = if look.dark { Color32::from_rgb(0xFF, 0xA9, 0x47) } else { Color32::from_rgb(0xB4, 0x50, 0x00) };
        let bubble_fill = mix(look.card, accent, if look.dark { 0.16 } else { 0.11 });
        let avail = ui.available_width();
        let row = avail >= 540.0;
        let w = if row { (avail - GAP * 2.0) / 3.0 } else { avail };
        let inner = w - PAD * 2.0;
        let laid: Vec<_> = cards
            .iter()
            .map(|(_, name, what, sample)| {
                let p = ui.painter();
                let mut job = LayoutJob::default();
                job.wrap.max_width = inner - IN * 2.0;
                for (part, on) in marked(sample) {
                    job.append(&part, 0.0, egui::TextFormat::simple(look.sample.clone(), if on { mark } else { look.ink }));
                }
                // The name leaves room for the tick.
                (p.layout(name.to_string(), look.name.clone(), look.ink, inner - 26.0), p.layout(what.to_string(), look.small.clone(), look.muted, inner), p.layout_job(job))
            })
            .collect();
        let head = laid.iter().map(|(n, d, _)| n.size().y + 4.0 + d.size().y).fold(0.0, f32::max);
        let text = laid.iter().map(|(_, _, s)| s.size().y).fold(0.0, f32::max);
        // The badge hangs from the bubble's corner, like who sent it.
        let h = PAD * 2.0 + head + 16.0 + text + IN * 2.0 + BADGE + 4.0;
        let total = if row { vec2(avail, h) } else { vec2(avail, h * 3.0 + GAP * 2.0) };
        let (area, _) = ui.allocate_exact_size(total, Sense::hover());
        let list = apps(kind);
        for (i, ((style, name, ..), (g_name, g_what, g_sample))) in cards.iter().zip(laid).enumerate() {
            let k = i as f32;
            let at = if row { area.min + vec2(k * (w + GAP), 0.0) } else { area.min + vec2(0.0, k * (h + GAP)) };
            let base = Rect::from_min_size(at, vec2(w, h));
            let id = ui.scope_id().with(("style-card", style.key()));
            let resp = ui.interact(base, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let on = before == *style;
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, *name));
            let hov = ui.ctx().animate_bool_with_time(id.with("hover"), resp.hovered(), 0.12);
            let sel = ui.ctx().animate_bool_with_time(id.with((key(kind), "on")), on, 0.22);
            // It lifts a little under the pointer.
            let rect = base.translate(vec2(0.0, -2.0 * hov));
            let painter = ui.painter().clone();
            let quiet = mix(look.line, accent, 0.55 * hov);
            painter.rect(rect, CornerRadius::same(14), look.card, Stroke::new(1.0 + sel, mix(quiet, accent, sel)), StrokeKind::Inside);
            let top = rect.min + vec2(PAD, PAD);
            let name_h = g_name.size().y;
            painter.galley(top, g_name, look.ink);
            painter.galley(top + vec2(0.0, name_h + 4.0), g_what, look.muted);
            let bubble = Rect::from_min_size(pos2(rect.left() + PAD, top.y + head + 16.0), vec2(inner, text + IN * 2.0));
            painter.rect_filled(bubble, CornerRadius { nw: 14, ne: 14, sw: 14, se: 4 }, bubble_fill);
            painter.galley(bubble.min + vec2(IN, IN), g_sample, look.ink);
            self.badge(ui, list[i % list.len()].0, pos2(bubble.right() - BADGE - 6.0, bubble.bottom() + 3.0), BADGE, 1.0, look.card);
            let c = pos2(rect.right() - PAD - 10.0, top.y + name_h / 2.0);
            if sel > 0.0 {
                let g = pop(sel);
                painter.circle_filled(c, 10.0 * g, accent);
                let v = |x: f32, y: f32| c + vec2(x, y) * g;
                painter.line(vec![v(-4.2, 0.2), v(-1.2, 3.2), v(4.4, -3.2)], Stroke::new(2.0 * g, look.card));
            }
            if resp.has_focus() {
                painter.rect_stroke(rect.expand(3.0), CornerRadius::same(17), Stroke::new(1.5, look.ink), StrokeKind::Middle);
            }
            if resp.clicked() {
                *value = *style;
                if !on {
                    self.burst = Some((c, Instant::now()));
                }
            }
        }
        self.sparks(ui, kind);
        *value != before
    }

    /// A small burst from the tick when you pick a card.
    fn sparks(&mut self, ui: &egui::Ui, kind: Kind) {
        const SECS: f32 = 0.65;
        const N: usize = 18;
        let Some((from, at)) = self.burst else { return };
        let t = at.elapsed().as_secs_f32() / SECS;
        if t >= 1.0 {
            self.burst = None;
            return;
        }
        let c = colours(kind);
        let out = 1.0 - (1.0 - t).powi(3);
        for i in 0..N {
            let turn = i as f32 / N as f32 * std::f32::consts::TAU;
            // Uneven, but the same each time.
            let far = 26.0 + 30.0 * ((i * 7 % 11) as f32 / 10.0);
            let p = from + vec2(turn.cos(), turn.sin()) * far * out + vec2(0.0, 26.0 * t * t);
            let col = match i % 4 {
                3 => Color32::from_rgb(0xFF, 0xC2, 0x4A),
                n => mix(Color32::from_rgb(c[n][0] as u8, c[n][1] as u8, c[n][2] as u8), Color32::WHITE, 0.25),
            };
            let size = (if i % 2 == 0 { 3.0 } else { 2.2 }) * (1.0 - t * 0.6);
            let col = col.gamma_multiply(1.0 - t * t);
            if i % 3 == 0 {
                let mut m = Mesh::default();
                m.add_colored_rect(Rect::from_center_size(p, vec2(size * 1.8, size * 1.8)), col);
                ui.painter().add(Shape::mesh(m));
            } else {
                ui.painter().circle_filled(p, size, col);
            }
        }
        ui.ctx().request_repaint();
    }
}

/// The sample in pieces; true for what the styles change: the first letter of
/// each sentence, the commas and the closing full stop.
fn marked(s: &str) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    let mut first = true;
    let n = s.chars().count();
    for (i, c) in s.chars().enumerate() {
        let on = (first && c.is_alphabetic()) || c == ',' || (c == '.' && i + 1 == n);
        if c.is_alphanumeric() {
            first = false;
        } else if matches!(c, '.' | '?' | '!') {
            first = true;
        }
        match out.last_mut() {
            Some((t, o)) if *o == on => t.push(c),
            _ => out.push((c.to_string(), on)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_what_the_styles_change() {
        let on = |s: &str| marked(s).into_iter().filter(|p| p.1).map(|p| p.0).collect::<Vec<_>>().join("|");
        assert_eq!(on("Hey, are you free? Let's do 12, if so."), "H|,|L|,|.");
        assert_eq!(on("hey are you free? let's do 12 if so"), "h|l");
        let s = "Olá, estás livre? Podemos ir às 12.";
        assert_eq!(marked(s).into_iter().map(|p| p.0).collect::<String>(), s);
    }

    #[test]
    fn every_app_has_its_logo() {
        for kind in [Kind::Chat, Kind::Work, Kind::Email, Kind::Other] {
            for (file, name) in apps(kind) {
                let png = PNGS.iter().find(|p| p.0 == *file).unwrap_or_else(|| panic!("no logo for {name}"));
                assert!(crate::ui::shrink_png(png.1, 24).is_some(), "{name}");
            }
        }
    }
}
