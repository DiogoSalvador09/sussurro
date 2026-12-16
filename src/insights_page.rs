//! The Insights page: time saved up top, a calendar of the last six months,
//! where you talk and your speed over time. Draws an [`Insights`] (worked out
//! once per history change in `insights::compute`) inside the window's page
//! scroll area; it has no scroll area of its own.

use crate::i18n::t;
use crate::insights::{self, CategoryStat, Figures, Insights, duration_text, thousands};
use crate::tf;
use eframe::egui::{self, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Galley, Margin, Painter, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind, pos2, vec2};
use std::sync::Arc;

/// The window's colours, handed in by `ui.rs` (its palette is private there).
#[derive(Clone, Copy)]
pub struct Look {
    pub card: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub subtle: Color32,
    pub line: Color32,
    pub hover: Color32,
}

/// Which numbers the page shows.
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Span {
    Recent,
    #[default]
    All,
}

/// What the page remembers between frames.
#[derive(Default, Clone, Copy)]
pub struct InsightsState {
    /// Calendar: 0 = the weeks ending this week, 1 = the page before, ...
    pub grid_page: u32,
    pub span: Span,
}

/// Below this content width the cards stack in one column.
const NARROW: f32 = 720.0;
const GAP: f32 = 14.0;
const RADIUS: u8 = 16;
const PAD_X: f32 = 22.0;
const PAD_Y: f32 = 20.0;
/// Calendar cells: between these sizes, rounded 3, at least 4 apart.
const CELL_MIN: f32 = 10.0;
const CELL_MAX: f32 = 22.0;
const CELL_GAP: f32 = 4.0;
/// Width of the M / W / F column left of the calendar, and the space after it.
const DAYS_W: f32 = 14.0;
const DAYS_GAP: f32 = 8.0;
const TODAY: Color32 = Color32::from_rgb(0xE5, 0x48, 0x4D);
/// Rows in "Where you talk".
const TOP_CATEGORIES: usize = 5;
const ROW_H: f32 = 26.0;
const SPARK_H: f32 = 70.0;

// The window registers these families (Segoe UI Semibold / Bold).
fn semi(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semi".into()))
}
fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}
fn body(size: f32) -> FontId {
    FontId::proportional(size)
}

fn dark(l: &Look) -> bool {
    l.ink.r() as u32 + l.ink.g() as u32 + l.ink.b() as u32 > 384
}

/// The calendar's five shades, empty to busiest.
fn heat(l: &Look, band: u8) -> Color32 {
    let hex = if dark(l) { [0x20, 0x3A, 0x6A, 0xA6, 0xF2] } else { [0xED, 0xCF, 0x9C, 0x5E, 0x11] };
    let v = hex[band.min(4) as usize];
    // The light ramp is very slightly warm, like the mockup's.
    if dark(l) { Color32::from_gray(v) } else { Color32::from_rgb(v, v, v.saturating_sub(if v > 0x20 { 2 } else { 0 })) }
}

/// Category colours for the stacked bar, most words first.
fn cat_shade(l: &Look, i: usize) -> Color32 {
    let rest: [u8; 5] = if dark(l) { [0x9A, 0x6A, 0x4A, 0x36, 0x2A] } else { [0x5E, 0x8C, 0xB4, 0xCF, 0xE2] };
    if i == 0 { l.ink } else { Color32::from_gray(rest[(i - 1).min(4)]) }
}

fn card_bg(p: &Painter, l: &Look, r: Rect) {
    p.rect(r, CornerRadius::same(RADIUS), l.card, Stroke::new(1.0, l.line), StrokeKind::Inside);
}

/// Space between two allocated blocks, net of the layout's own item spacing.
fn gap(ui: &mut egui::Ui, g: f32) {
    ui.add_space(g - ui.spacing().item_spacing.y);
}

/// A number that counts to its new value (like the stats on Home).
fn counted(ui: &egui::Ui, key: &str, n: f64) -> f64 {
    ui.ctx().animate_value_with_time(egui::Id::NULL.with(("insights-count", key)), n as f32, 0.25).max(0.0) as f64
}

/// Big numbers sit tighter than body text.
fn tight(p: &Painter, text: String, font: FontId, color: Color32) -> Arc<Galley> {
    let spacing = -0.025 * font.size;
    let mut job = egui::text::LayoutJob::default();
    job.append(&text, 0.0, egui::TextFormat { font_id: font, color, extra_letter_spacing: spacing, ..Default::default() });
    p.layout_job(job)
}

pub fn draw(ui: &mut egui::Ui, l: &Look, ins: &Insights, state: &mut InsightsState) {
    let w = ui.available_width();
    let empty = ins.all.dictations == 0;
    header(ui, l, w, state, !empty);
    gap(ui, 18.0);
    if empty {
        empty_card(ui, l, w);
        ui.add_space(8.0);
        return;
    }
    let f = match state.span {
        Span::Recent => &ins.recent,
        Span::All => &ins.all,
    };
    hero(ui, l, w, f, state.span);
    gap(ui, GAP);
    calendar_card(ui, l, w, ins, state);
    gap(ui, GAP);
    if w >= NARROW {
        let half = (w - GAP) / 2.0;
        let h = where_height(f).max(speed_height());
        let (row, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        where_card(ui, l, Rect::from_min_size(row.min, vec2(half, h)), f, state.span);
        speed_card(ui, l, Rect::from_min_max(pos2(row.right() - half, row.top()), row.max), ins);
    } else {
        let (a, _) = ui.allocate_exact_size(vec2(w, where_height(f)), Sense::hover());
        where_card(ui, l, a, f, state.span);
        gap(ui, GAP);
        let (b, _) = ui.allocate_exact_size(vec2(w, speed_height()), Sense::hover());
        speed_card(ui, l, b, ins);
    }
    ui.add_space(8.0);
}

// --------------------------------------------------------------- header ----

fn header(ui: &mut egui::Ui, l: &Look, w: f32, state: &mut InsightsState, with_switch: bool) {
    let (row, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
    let p = ui.painter().clone();
    p.text(pos2(row.left(), row.center().y), Align2::LEFT_CENTER, t("Insights"), bold(28.0), l.ink);
    if !with_switch {
        return;
    }
    // "30 days | All time": a small segmented control on the right.
    let opts = [(Span::Recent, t("30 days")), (Span::All, t("All time"))];
    let galleys: Vec<_> = opts
        .iter()
        .map(|&(s, t)| if s == state.span { p.layout_no_wrap(t.into(), semi(13.0), l.ink) } else { p.layout_no_wrap(t.into(), body(13.0), l.muted) })
        .collect();
    let pill_h = 26.0;
    let widths: Vec<f32> = galleys.iter().map(|g| g.size().x + 24.0).collect();
    let outer_w = widths.iter().sum::<f32>() + 2.0 + 6.0;
    let outer = Rect::from_min_size(pos2(row.right() - outer_w, row.center().y - (pill_h + 6.0) / 2.0), vec2(outer_w, pill_h + 6.0));
    p.rect(outer, CornerRadius::same(10), Color32::TRANSPARENT, Stroke::new(1.0, l.line), StrokeKind::Inside);
    let mut x = outer.left() + 3.0;
    for (i, (&(span, _), g)) in opts.iter().zip(galleys).enumerate() {
        let r = Rect::from_min_size(pos2(x, outer.top() + 3.0), vec2(widths[i], pill_h));
        let on = span == state.span;
        let resp = ui.interact(r, egui::Id::NULL.with(("insights-span", i)), Sense::click());
        if on {
            p.rect_filled(r, CornerRadius::same(7), l.hover);
        } else if resp.hovered() {
            p.rect_filled(r, CornerRadius::same(7), l.hover.gamma_multiply(0.5));
        }
        p.galley(r.center() - g.size() / 2.0, g, l.ink);
        focus_ring(&p, &resp, r, 7, l.ink);
        if !on && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            state.span = span;
        }
        x += widths[i] + 2.0;
    }
}

// ----------------------------------------------------------------- hero ----

fn hero(ui: &mut egui::Ui, l: &Look, w: f32, f: &Figures, span: Span) {
    let (pad_x, pad_y) = (26.0, 24.0);
    let inner_w = w - 2.0 * pad_x;
    let p = ui.painter().clone();
    let key = if span == Span::All { "saved-all" } else { "saved-30" };
    let label = p.layout_no_wrap(t("Time saved by talking").into(), semi(13.0), l.muted);
    let big = tight(&p, duration_text(counted(ui, key, f.minutes_saved)), bold(52.0), l.ink);
    let figs: Vec<(Arc<Galley>, Arc<Galley>)> = [
        (f.wpm.map_or("—".to_string(), |n| thousands(n as u64)), t("words a minute")),
        (thousands(f.words), t("words in total")),
        (thousands(f.fixes), t("fixes made")),
    ]
    .into_iter()
    .map(|(n, t)| (tight(&p, n, bold(24.0), l.ink), p.layout_no_wrap(t.into(), body(12.0), l.muted)))
    .collect();
    let fig_w: Vec<f32> = figs.iter().map(|(a, b)| a.size().x.max(b.size().x)).collect();
    let figs_w = fig_w.iter().sum::<f32>() + 28.0 * (figs.len() - 1) as f32;
    let fig_h = figs[0].0.size().y + 2.0 + figs[0].1.size().y;
    let side = inner_w - figs_w - 28.0 >= 300.0;
    let left_w = if side { inner_w - figs_w - 28.0 } else { inner_w };
    let sub = if f.words == 0 {
        t("Nothing dictated in the last 30 days.").to_string()
    } else {
        // Keep "6 h 7 min" on one line.
        let time = duration_text(f.typing_minutes).replace(' ', "\u{A0}");
        if f.words == 1 {
            tf!("Typing the same {n} word at 40 a minute would have taken {time}.", n = thousands(f.words), time = time)
        } else {
            tf!("Typing the same {n} words at 40 a minute would have taken {time}.", n = thousands(f.words), time = time)
        }
    };
    let sub = p.layout(sub, body(14.0), l.muted, left_w);
    // The big number's line box is tall: pull the text around it in.
    let big_top = label.size().y + 2.0;
    let sub_top = big_top + big.size().y + 2.0;
    let left_h = sub_top + sub.size().y;
    let h = pad_y * 2.0 + if side { left_h } else { left_h + 22.0 + fig_h };

    let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    card_bg(&p, l, r);
    let o = r.min + vec2(pad_x, pad_y);
    p.galley(o, label, l.muted);
    p.galley(o + vec2(-2.0, big_top), big, l.ink);
    p.galley(o + vec2(0.0, sub_top), sub, l.muted);
    // The three figures: bottom right, or under the rest when there's no room.
    let (mut x, bottom) = if side { (r.right() - pad_x - figs_w, o.y + left_h - 2.0) } else { (o.x, r.bottom() - pad_y) };
    for ((num, lab), fw) in figs.into_iter().zip(fig_w) {
        let lab_top = bottom - lab.size().y;
        p.galley(pos2(x, lab_top - 2.0 - num.size().y), num, l.ink);
        p.galley(pos2(x, lab_top), lab, l.muted);
        x += fw + 28.0;
    }
}

// ------------------------------------------------------------- calendar ----

/// Columns, cell size and gap for a calendar `avail` wide: 26 weeks whenever
/// cells of the minimum size fit, otherwise as many of the latest as do.
fn calendar_fit(avail: f32) -> (i64, f32, f32) {
    let max_weeks = insights::GRID_WEEKS;
    let weeks = (((avail + CELL_GAP) / (CELL_MIN + CELL_GAP)).floor() as i64).clamp(1, max_weeks);
    let n = weeks as f32;
    let cell = ((avail - (n - 1.0) * CELL_GAP) / n).clamp(CELL_MIN, CELL_MAX);
    // Spread any leftover into the gaps so the calendar fills the card.
    let g = if weeks > 1 { ((avail - n * cell) / (n - 1.0)).clamp(CELL_GAP, 7.0) } else { CELL_GAP };
    (weeks, cell, g)
}

fn streak_title(ins: &Insights) -> String {
    match ins.streak {
        0 => t("Start a streak today").into(),
        1 => t("1 day so far").into(),
        n => tf!("{n} days in a row", n = n),
    }
}

fn calendar_card(ui: &mut egui::Ui, l: &Look, w: f32, ins: &Insights, state: &mut InsightsState) {
    let inner_w = w - 2.0 * PAD_X;
    let (weeks, cell, cg) = calendar_fit(inner_w - DAYS_W - DAYS_GAP);
    let title_h = 24.0;
    let months_h = 20.0;
    let grid_h = 7.0 * cell + 6.0 * cg;
    let h = PAD_Y + title_h + 12.0 + months_h + grid_h + PAD_Y + 2.0;
    let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let p = ui.painter().clone();
    card_bg(&p, l, r);
    let x = r.left() + PAD_X;
    let right = r.right() - PAD_X;
    let base = r.top() + PAD_Y + 20.0;

    // "32 days in a row  Longest 32", the legend on the right.
    let title = p.text(pos2(x, base), Align2::LEFT_BOTTOM, streak_title(ins), semi(17.0), l.ink);
    if ins.longest_streak > 0 {
        p.text(pos2(title.right() + 10.0, base - 1.0), Align2::LEFT_BOTTOM, tf!("Longest {n}", n = ins.longest_streak), body(13.0), l.muted);
    }
    let mid = base - 10.0;
    let more = p.text(pos2(right, mid), Align2::RIGHT_CENTER, t("More"), body(11.0), l.muted);
    let mut lx = more.left() - 4.0;
    for b in (0..5u8).rev() {
        p.rect_filled(Rect::from_min_size(pos2(lx - 10.0, mid - 5.0), vec2(10.0, 10.0)), CornerRadius::same(2), heat(l, b));
        lx -= 14.0;
    }
    let less = p.text(pos2(lx, mid), Align2::RIGHT_CENTER, t("Less"), body(11.0), l.muted);

    // Paging back, six months at a time, once there's history to page to.
    let max_page = insights::max_page(ins.today, ins.first_day, weeks);
    state.grid_page = state.grid_page.min(max_page);
    if max_page > 0 {
        let next = Rect::from_center_size(pos2(less.left() - 22.0, mid), vec2(24.0, 24.0));
        let prev = Rect::from_center_size(pos2(next.center().x - 26.0, mid), vec2(24.0, 24.0));
        if arrow(ui, l, prev, "insights-prev", "‹", state.grid_page < max_page) {
            state.grid_page += 1;
        }
        if arrow(ui, l, next, "insights-next", "›", state.grid_page > 0) {
            state.grid_page -= 1;
        }
    }

    let start = insights::grid_start(ins.today, state.grid_page, weeks);
    let gx = x + DAYS_W + DAYS_GAP;
    let my = r.top() + PAD_Y + title_h + 12.0;
    for (col, name) in insights::month_labels(start, weeks) {
        p.text(pos2(gx + col as f32 * (cell + cg), my), Align2::LEFT_TOP, name, body(11.0), l.muted);
    }
    let gy = my + months_h;
    for (row, d) in [(1, t("M")), (3, t("W")), (5, t("F"))] {
        p.text(pos2(x, gy + row as f32 * (cell + cg) + cell / 2.0), Align2::LEFT_CENTER, d, body(10.0), l.faint);
    }
    let mut hovered: Option<(i64, Rect)> = None;
    for col in 0..weeks {
        for wd in 0..7 {
            let day = start + col * 7 + wd;
            if day > ins.today {
                continue; // the rest of this week hasn't happened
            }
            let cr = Rect::from_min_size(pos2(gx + col as f32 * (cell + cg), gy + wd as f32 * (cell + cg)), vec2(cell, cell));
            let words = ins.days.get(&day).map_or(0, |d| d.words);
            p.rect_filled(cr, CornerRadius::same(3), heat(l, insights::band(words)));
            if day == ins.today {
                p.rect_stroke(cr, CornerRadius::same(3), Stroke::new(1.5, TODAY), StrokeKind::Outside);
            }
            if ui.interact(cr, egui::Id::NULL.with(("insights-day", day)), Sense::hover()).hovered() {
                hovered = Some((day, cr));
            }
        }
    }
    if let Some((day, cr)) = hovered {
        p.rect_stroke(cr, CornerRadius::same(3), Stroke::new(1.0, l.muted), StrokeKind::Outside);
        let d = ins.days.get(&day).cloned().unwrap_or_default();
        tooltip(ui, l, "insights-day-tip", cr.center_top() - vec2(0.0, 8.0), Align2::CENTER_BOTTOM, 170.0, |ui| {
            ui.label(RichText::new(insights::day_title(day, ins.today)).font(semi(13.0)).color(l.ink));
            ui.add_space(4.0);
            detail_row(ui, l, t("Words"), &thousands(d.words));
            detail_row(ui, l, t("Apps"), &thousands(d.apps.len() as u64));
            detail_row(ui, l, t("Most in"), d.top_app().unwrap_or("—"));
        });
    }
}

/// A round ‹ or › button; false (and greyed) when there's nowhere to go.
fn arrow(ui: &mut egui::Ui, l: &Look, r: Rect, id: &str, glyph: &str, enabled: bool) -> bool {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let resp = ui.interact(r, egui::Id::NULL.with(id), sense);
    let p = ui.painter();
    if enabled && resp.hovered() {
        p.rect_filled(r, CornerRadius::same(12), l.hover);
    }
    p.text(r.center() - vec2(0.0, 1.0), Align2::CENTER_CENTER, glyph, semi(16.0), if enabled { l.ink } else { l.subtle });
    let resp = if enabled { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
    focus_ring(p, &resp, r, 12, l.ink);
    enabled && resp.clicked()
}

/// Keyboard focus: a thin ring just outside the control (like the window's).
fn focus_ring(p: &Painter, resp: &egui::Response, r: Rect, radius: u8, color: Color32) {
    if resp.has_focus() {
        p.rect_stroke(r.expand(2.0), CornerRadius::same(radius), Stroke::new(1.5, color), StrokeKind::Middle);
    }
}

// -------------------------------------------------------- where you talk ----

fn where_height(f: &Figures) -> f32 {
    let rows = f.categories.len().clamp(1, TOP_CATEGORIES) as f32;
    PAD_Y + 20.0 + 14.0 + 10.0 + 16.0 + rows * ROW_H + 6.0 + 16.0 + PAD_Y
}

fn where_card(ui: &mut egui::Ui, l: &Look, r: Rect, f: &Figures, span: Span) {
    let p = ui.painter().clone();
    card_bg(&p, l, r);
    let x = r.left() + PAD_X;
    let right = r.right() - PAD_X;
    let mut y = r.top() + PAD_Y;
    p.text(pos2(x, y), Align2::LEFT_TOP, t("Where you talk"), semi(15.0), l.ink);
    y += 20.0 + 14.0;

    if f.categories.is_empty() {
        p.text(pos2(x, y), Align2::LEFT_TOP, t("Nothing in the last 30 days."), body(13.0), l.muted);
        return;
    }
    // One bar split by category, 2 px apart, round at the ends.
    let n = f.categories.len();
    let bar_w = right - x - 2.0 * (n - 1) as f32;
    let mut bx = x;
    for (i, c) in f.categories.iter().enumerate() {
        let sw = if i == n - 1 { right - bx } else { (bar_w * c.share).max(2.0) };
        let (lft, rgt) = (if i == 0 { 5 } else { 0 }, if i == n - 1 { 5 } else { 0 });
        let cr = CornerRadius { nw: lft, sw: lft, ne: rgt, se: rgt };
        p.rect_filled(Rect::from_min_size(pos2(bx, y), vec2(sw.max(1.0), 10.0)), cr, cat_shade(l, i));
        bx += sw + 2.0;
    }
    y += 10.0 + 16.0;

    for (i, c) in f.categories.iter().take(TOP_CATEGORIES).enumerate() {
        let row = Rect::from_min_size(pos2(x - 8.0, y - 4.0), vec2(right - x + 16.0, ROW_H - 2.0));
        let resp = ui.interact(row, egui::Id::NULL.with(("insights-usage", span == Span::All, i)), Sense::hover());
        if resp.hovered() {
            p.rect_filled(row, CornerRadius::same(6), l.hover);
        }
        let mid = row.center().y;
        p.rect_filled(Rect::from_center_size(pos2(x + 4.0, mid), vec2(8.0, 8.0)), CornerRadius::same(2), cat_shade(l, i));
        p.text(pos2(x + 18.0, mid), Align2::LEFT_CENTER, c.cat.label(), body(13.0), l.ink);
        let pct = (c.share * 100.0).round() as u32;
        let pct = if pct == 0 { "<1%".to_string() } else { format!("{pct}%") };
        p.text(pos2(right, mid), Align2::RIGHT_CENTER, pct, body(13.0), l.ink);
        p.text(pos2(right - 44.0, mid), Align2::RIGHT_CENTER, thousands(c.words), body(13.0), l.muted);
        if resp.hovered() {
            usage_details(ui, l, c, row);
        }
        y += ROW_H;
    }
    let apps = if f.apps == 1 { t("1 app in total").to_string() } else { tf!("{n} apps in total", n = thousands(f.apps)) };
    p.text(pos2(x, y + 6.0), Align2::LEFT_TOP, apps, body(12.0), l.muted);
}

fn usage_details(ui: &egui::Ui, l: &Look, c: &CategoryStat, row: Rect) {
    let at = ui.ctx().pointer_hover_pos().map_or(row.right_top(), |p| pos2(p.x + 14.0, row.bottom() + 4.0));
    tooltip(ui, l, "insights-usage-tip", at, Align2::LEFT_TOP, 220.0, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(c.cat.label()).font(semi(14.0)).color(l.ink));
            ui.add_space(4.0);
            ui.label(RichText::new(c.level.label()).font(semi(11.5)).color(l.muted));
        });
        let words = if c.words == 1 { t("1 word").to_string() } else { tf!("{n} words", n = thousands(c.words)) };
        ui.label(RichText::new(words).font(body(13.0)).color(l.ink));
        ui.add_space(4.0);
        let month = c.badge.as_ref().map_or_else(|| "—".to_string(), |b| b.text.clone());
        detail_row(ui, l, t("Time saved"), &duration_text(c.minutes_saved));
        detail_row(ui, l, t("This month"), &month);
        detail_row(ui, l, t("Dictations"), &thousands(c.dictations));
        detail_row(ui, l, t("Average"), &tf!("{n} words each", n = thousands(c.avg_words)));
    });
}

fn detail_row(ui: &mut egui::Ui, l: &Look, k: &str, v: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(k).font(body(12.5)).color(l.muted));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(v).font(semi(12.5)).color(l.ink));
        });
    });
}

/// A details card with its `pivot` corner at `at`, above everything.
fn tooltip(ui: &egui::Ui, l: &Look, id: &str, at: Pos2, pivot: Align2, width: f32, add: impl FnOnce(&mut egui::Ui)) {
    egui::Area::new(egui::Id::NULL.with(id))
        .order(egui::Order::Tooltip)
        .pivot(pivot)
        .fixed_pos(at)
        .constrain(true)
        .interactable(false)
        .show(ui.ctx(), |ui| {
            Frame::new()
                .fill(l.card)
                .stroke(Stroke::new(1.0, l.line))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::symmetric(14, 12))
                .shadow(egui::epaint::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(60) })
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing.y = 3.0;
                    add(ui);
                });
        });
}

// ---------------------------------------------------------------- speed ----

fn speed_height() -> f32 {
    PAD_Y + 20.0 + 12.0 + 40.0 + 12.0 + SPARK_H + 12.0 + 15.0 + PAD_Y
}

fn speed_card(ui: &egui::Ui, l: &Look, r: Rect, ins: &Insights) {
    let p = ui.painter();
    card_bg(p, l, r);
    let x = r.left() + PAD_X;
    let right = r.right() - PAD_X;
    let mut y = r.top() + PAD_Y;
    // The last 30 days; your all-time speed when you haven't dictated lately.
    let (wpm, range) = match (ins.recent.wpm, ins.all.wpm) {
        (Some(n), _) => (Some(n), t("Last 30 days")),
        (None, Some(n)) => (Some(n), t("All time")),
        _ => (None, t("Last 30 days")),
    };
    p.text(pos2(x, y), Align2::LEFT_TOP, t("Speed"), semi(15.0), l.ink);
    p.text(pos2(right, y + 2.0), Align2::RIGHT_TOP, range, body(12.0), l.muted);
    y += 20.0 + 12.0;

    let num = tight(p, wpm.map_or("—".to_string(), |n| thousands(counted(ui, "wpm", n as f64).round() as u64)), bold(30.0), l.ink);
    let num_size = num.size();
    p.galley(pos2(x, y), num, l.ink);
    let words = match wpm {
        Some(n) => tf!("words a minute · {x} typing", x = insights::times_typing(n)),
        None => t("words a minute").into(),
    };
    // Share the number's baseline.
    p.text(pos2(x + num_size.x + 8.0, y + num_size.y * 0.8), Align2::LEFT_BOTTOM, words, body(13.0), l.muted);
    y += 40.0 + 12.0;

    let chart = Rect::from_min_size(pos2(x, y), vec2(right - x, SPARK_H));
    if ins.speed.len() < 3 || ins.recent.wpm.is_none() {
        let g = p.layout(t("Dictate on a few more days to see your speed over time.").into(), body(13.0), l.muted, chart.width());
        p.galley(pos2(x, chart.center().y - g.size().y / 2.0), g, l.muted);
        return;
    }
    sparkline(p, l, chart, &ins.speed, ins.recent.wpm.unwrap_or(0) as f32);
    p.text(pos2(x, chart.bottom() + 12.0), Align2::LEFT_TOP, t("Dashed line: your average"), body(11.0), l.faint);
}

/// Daily speed as a line (days without a timed dictation are skipped, so the
/// line runs straight across them), a faint fill under it, the average dashed,
/// and a dot on the latest day.
fn sparkline(p: &Painter, l: &Look, r: Rect, series: &[(i64, f32)], avg: f32) {
    let (d0, d1) = (series[0].0, series[series.len() - 1].0);
    let lo = series.iter().map(|s| s.1).fold(avg, f32::min);
    let hi = series.iter().map(|s| s.1).fold(avg, f32::max);
    let pad = ((hi - lo) * 0.15).max(5.0);
    let (lo, hi) = (lo - pad, hi + pad);
    let y_of = |v: f32| r.bottom() - (v - lo) / (hi - lo) * r.height();
    let x_of = |d: i64| r.left() + (d - d0) as f32 / (d1 - d0).max(1) as f32 * r.width();
    let pts: Vec<Pos2> = series.iter().map(|&(d, v)| pos2(x_of(d), y_of(v))).collect();

    let mut mesh = egui::Mesh::default();
    let fill = l.ink.gamma_multiply(0.07);
    for w in pts.windows(2) {
        let i = mesh.vertices.len() as u32;
        for v in [w[0], w[1], pos2(w[1].x, r.bottom()), pos2(w[0].x, r.bottom())] {
            mesh.colored_vertex(v, fill);
        }
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i, i + 2, i + 3);
    }
    p.add(Shape::mesh(mesh));
    let ay = y_of(avg);
    p.extend(Shape::dashed_line(&[pos2(r.left(), ay), pos2(r.right(), ay)], Stroke::new(1.0, l.muted), 3.0, 4.0));
    let last = *pts.last().unwrap_or(&r.right_center());
    p.add(Shape::line(pts, Stroke::new(1.75, l.ink)));
    p.circle_filled(last, 3.5, l.ink);
}

// ---------------------------------------------------------------- empty ----

fn empty_card(ui: &mut egui::Ui, l: &Look, w: f32) {
    let p = ui.painter().clone();
    let text_w = (w - 60.0).min(380.0);
    let mut job = egui::text::LayoutJob::simple(
        t("Dictate a few times and Sussurro works out your speed, time saved and streak. It all stays on this PC.").into(),
        body(13.0),
        l.muted,
        text_w,
    );
    job.halign = egui::Align::Center;
    let text = p.layout_job(job);
    let (weeks, cell, cg) = (8, 10.0, 3.0);
    let grid = vec2(weeks as f32 * cell + (weeks - 1) as f32 * cg, 7.0 * cell + 6.0 * cg);
    let h = 36.0 + grid.y + 18.0 + 24.0 + 8.0 + text.size().y + 36.0;
    let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    card_bg(&p, l, r);
    let cx = r.center().x;
    let gy = r.top() + 36.0;
    let gx = cx - grid.x / 2.0;
    for c in 0..weeks {
        for d in 0..7 {
            let cr = Rect::from_min_size(pos2(gx + c as f32 * (cell + cg), gy + d as f32 * (cell + cg)), vec2(cell, cell));
            p.rect_filled(cr, CornerRadius::same(2), heat(l, 0));
        }
    }
    let ty = gy + grid.y + 18.0;
    p.text(pos2(cx, ty), Align2::CENTER_TOP, t("Your numbers show up here"), semi(17.0), l.ink);
    p.galley(pos2(cx, ty + 24.0 + 8.0), text, l.muted);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_fits_the_card() {
        // Wide: all 26 weeks, cells as big as they go, the gaps take the rest.
        let (weeks, cell, g) = calendar_fit(694.0);
        assert_eq!((weeks, cell), (26, 22.0));
        assert!((26.0 * cell + 25.0 * g - 694.0).abs() < 0.01);
        // Narrow: smaller cells, still 26 weeks.
        let (weeks, cell, _) = calendar_fit(430.0);
        assert_eq!(weeks, 26);
        assert!((CELL_MIN..CELL_MAX).contains(&cell));
        // Too narrow for 26 minimum cells: the latest weeks that fit.
        let (weeks, cell, _) = calendar_fit(200.0);
        assert_eq!(weeks, 14);
        assert!(cell >= CELL_MIN && 14.0 * cell + 13.0 * CELL_GAP <= 200.0);
    }
}
