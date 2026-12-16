//! The Insights page: speed, fixes, words and milestones, which kinds of app you
//! dictate into, and a day-by-day grid with your streak. Draws an [`Insights`]
//! (worked out once per history change in `insights::compute`) inside the
//! window's page scroll area; it has no scroll area of its own.

use crate::insights::{self, Badge, Category, CategoryStat, Glyph, Insights, thousands};
use eframe::egui::{self, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Margin, Painter, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, pos2, vec2};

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

/// What the page remembers between frames.
#[derive(Default, Clone, Copy)]
pub struct InsightsState {
    /// Day grid: 0 = the four weeks ending this week, 1 = the four before, ...
    pub grid_page: u32,
}

/// Below this content width the cards stack in one column.
const NARROW: f32 = 720.0;
const GAP: f32 = 12.0;
const RADIUS: u8 = 16;
const PAD: f32 = 18.0;
const ROW_H: f32 = 34.0;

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

fn card_bg(p: &Painter, l: &Look, r: Rect) {
    p.rect(r, CornerRadius::same(RADIUS), l.card, Stroke::new(1.0, l.line), StrokeKind::Inside);
}

/// A number that counts to its new value (like the stats on Home).
fn counted(ui: &egui::Ui, key: &str, n: u64) -> u64 {
    ui.ctx().animate_value_with_time(egui::Id::NULL.with(("insights-count", key)), n as f32, 0.25).round().max(0.0) as u64
}

pub fn draw(ui: &mut egui::Ui, l: &Look, ins: &Insights, state: &mut InsightsState) {
    ui.label(RichText::new("Insights").font(bold(28.0)).color(l.ink));
    ui.add(egui::Label::new(RichText::new("How you use Sussurro, worked out on this PC from your history.").font(body(14.0)).color(l.muted)).wrap());
    ui.add_space(20.0);

    let w = ui.available_width();
    let wide = w >= NARROW;
    let col = (w - GAP * 3.0) / 4.0;

    // Row 1: speed | fixes | words (wide).
    let h1 = 176.0;
    if wide {
        let (row, _) = ui.allocate_exact_size(vec2(w, h1), Sense::hover());
        let a = Rect::from_min_size(row.min, vec2(col, h1));
        let b = Rect::from_min_size(row.min + vec2(col + GAP, 0.0), vec2(col, h1));
        let c = Rect::from_min_max(row.min + vec2(2.0 * (col + GAP), 0.0), row.max);
        speed_card(ui, l, a, ins);
        fixes_card(ui, l, b, ins);
        words_card(ui, l, c, ins);
    } else {
        for i in 0..3 {
            let (r, _) = ui.allocate_exact_size(vec2(w, h1), Sense::hover());
            match i {
                0 => speed_card(ui, l, r, ins),
                1 => fixes_card(ui, l, r, ins),
                _ => words_card(ui, l, r, ins),
            }
            ui.add_space(GAP - ui.spacing().item_spacing.y);
        }
    }
    if wide {
        ui.add_space(GAP - ui.spacing().item_spacing.y);
    }

    // Row 2: desktop usage (wide) | apps used over the day grid.
    let rows = usage_rows(ins);
    let usage_h = 64.0 + rows.len() as f32 * ROW_H + PAD;
    let apps_h = 58.0;
    let half = if wide { col * 2.0 + GAP } else { w };
    let cell = grid_cell(half);
    let streak_h = streak_height(cell);
    if wide {
        let h = usage_h.max(apps_h + GAP + streak_h);
        let (row, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        let a = Rect::from_min_size(row.min, vec2(half, h));
        let apps = Rect::from_min_size(pos2(row.right() - half, row.top()), vec2(half, apps_h));
        let streak = Rect::from_min_max(pos2(row.right() - half, row.top() + apps_h + GAP), row.max);
        usage_card(ui, l, a, &rows, ins);
        apps_card(ui, l, apps, ins);
        streak_card(ui, l, streak, cell, ins, state);
    } else {
        let (a, _) = ui.allocate_exact_size(vec2(w, usage_h), Sense::hover());
        usage_card(ui, l, a, &rows, ins);
        ui.add_space(GAP - ui.spacing().item_spacing.y);
        let (apps, _) = ui.allocate_exact_size(vec2(w, apps_h), Sense::hover());
        apps_card(ui, l, apps, ins);
        ui.add_space(GAP - ui.spacing().item_spacing.y);
        let (streak, _) = ui.allocate_exact_size(vec2(w, streak_h), Sense::hover());
        streak_card(ui, l, streak, cell, ins, state);
    }
    ui.add_space(8.0);
}

// ---------------------------------------------------------------- row 1 ----

fn speed_card(ui: &egui::Ui, l: &Look, r: Rect, ins: &Insights) {
    let p = ui.painter();
    card_bg(p, l, r);
    let x = r.left() + PAD;
    p.text(pos2(x, r.top() + PAD), Align2::LEFT_TOP, "Speed", semi(13.0), l.muted);
    let num = match ins.wpm {
        Some(n) => thousands(counted(ui, "wpm", n as u64)),
        None => "—".into(),
    };
    let nr = p.text(pos2(x, r.top() + 44.0), Align2::LEFT_TOP, num, semi(40.0), l.ink);
    p.text(pos2(x, nr.bottom() + 2.0), Align2::LEFT_TOP, "words per minute", body(13.0), l.muted);
    let foot = if ins.wpm.is_some() { "Last 30 days" } else { "Dictate to measure" };
    p.text(pos2(x, r.bottom() - PAD), Align2::LEFT_BOTTOM, foot, body(12.0), l.faint);
}

fn fixes_card(ui: &egui::Ui, l: &Look, r: Rect, ins: &Insights) {
    let p = ui.painter();
    card_bg(p, l, r);
    let x = r.left() + PAD;
    p.text(pos2(x, r.top() + PAD), Align2::LEFT_TOP, "Fixes", semi(13.0), l.muted);
    let n = ins.fixes.total();
    let nr = p.text(pos2(x, r.top() + 44.0), Align2::LEFT_TOP, thousands(counted(ui, "fixes", n)), semi(40.0), l.ink);
    let label = if n == 1 { "fix made by Sussurro" } else { "fixes made by Sussurro" };
    p.text(pos2(x, nr.bottom() + 2.0), Align2::LEFT_TOP, label, body(13.0), l.muted);
    // Only the kinds that happened, at the bottom.
    let mut y = r.bottom() - PAD;
    for (name, v) in [("Words corrected", ins.fixes.corrected), ("Dictionary fixes", ins.fixes.dictionary)] {
        if v == 0 {
            continue;
        }
        p.text(pos2(x, y), Align2::LEFT_BOTTOM, name, body(12.0), l.muted);
        p.text(pos2(r.right() - PAD, y), Align2::RIGHT_BOTTOM, thousands(v), semi(12.0), l.ink);
        y -= 18.0;
    }
}

fn words_card(ui: &egui::Ui, l: &Look, r: Rect, ins: &Insights) {
    let p = ui.painter();
    card_bg(p, l, r);
    let x = r.left() + PAD;
    p.text(pos2(x, r.top() + PAD), Align2::LEFT_TOP, "Words dictated", semi(13.0), l.muted);
    if let Some(b) = &ins.total_badge {
        badge(p, l, pos2(r.right() - PAD, r.top() + PAD - 3.0), b);
    }
    let nr = p.text(pos2(x, r.top() + 44.0), Align2::LEFT_TOP, thousands(counted(ui, "total", ins.total_words)), semi(40.0), l.ink);
    p.text(pos2(x, nr.bottom() + 2.0), Align2::LEFT_TOP, "words in total", body(13.0), l.muted);
    // The milestone picture on the right, the sentence along the bottom.
    let g = Rect::from_center_size(pos2(r.right() - PAD - 34.0, r.center().y + 2.0), vec2(60.0, 60.0));
    glyph(p, g, ins.glyph.unwrap_or(Glyph::Paper), if ins.glyph.is_some() { l.ink } else { l.subtle });
    let line = if ins.total_words == 0 { "Your first dictation starts the count.".to_string() } else { ins.milestone.clone() };
    let galley = p.layout(line, body(14.0), l.ink, (g.left() - x - 12.0).max(80.0));
    p.galley(pos2(x, r.bottom() - PAD - galley.size().y), galley, l.ink);
}

/// A small rounded tag, right-aligned at `right_top`.
fn badge(p: &Painter, l: &Look, right_top: Pos2, b: &Badge) {
    let color = if b.up { l.ink } else { l.muted };
    let g = p.layout_no_wrap(b.text.clone(), semi(12.0), color);
    let r = Rect::from_min_size(pos2(right_top.x - g.size().x - 16.0, right_top.y), vec2(g.size().x + 16.0, g.size().y + 6.0));
    p.rect(r, CornerRadius::same(10), Color32::TRANSPARENT, Stroke::new(1.0, l.line), StrokeKind::Inside);
    p.galley(r.min + vec2(8.0, 3.0), g, color);
}

/// Simple line drawings for the milestone tiers: a page, an envelope, a book, a
/// stack of books.
fn glyph(p: &Painter, r: Rect, g: Glyph, ink: Color32) {
    let s = Stroke::new(1.5, ink);
    let c = r.center();
    let line = |a: Pos2, b: Pos2| p.line_segment([a, b], s);
    match g {
        Glyph::Paper => {
            let (w, h, fold) = (38.0, 48.0, 10.0);
            let tl = pos2(c.x - w / 2.0, c.y - h / 2.0);
            let pts = vec![
                tl,
                pos2(tl.x + w - fold, tl.y),
                pos2(tl.x + w, tl.y + fold),
                pos2(tl.x + w, tl.y + h),
                pos2(tl.x, tl.y + h),
                tl,
            ];
            p.add(egui::Shape::line(pts, s));
            p.add(egui::Shape::line(vec![pos2(tl.x + w - fold, tl.y), pos2(tl.x + w - fold, tl.y + fold), pos2(tl.x + w, tl.y + fold)], s));
            for (i, len) in [24.0f32, 28.0, 20.0, 26.0].into_iter().enumerate() {
                let y = tl.y + 18.0 + i as f32 * 7.0;
                line(pos2(tl.x + 6.0, y), pos2(tl.x + 6.0 + len.min(w - 12.0), y));
            }
        }
        Glyph::Envelope => {
            let e = Rect::from_center_size(c, vec2(52.0, 36.0));
            p.rect_stroke(e, CornerRadius::same(3), s, StrokeKind::Middle);
            p.add(egui::Shape::line(vec![e.left_top() + vec2(2.0, 2.0), pos2(c.x, c.y + 4.0), e.right_top() + vec2(-2.0, 2.0)], s));
            line(e.left_bottom() + vec2(3.0, -3.0), pos2(c.x - 8.0, c.y));
            line(e.right_bottom() + vec2(-3.0, -3.0), pos2(c.x + 8.0, c.y));
        }
        Glyph::Book => {
            let b = Rect::from_center_size(c, vec2(38.0, 48.0));
            p.rect_stroke(b, CornerRadius::same(3), s, StrokeKind::Middle);
            line(pos2(b.left() + 7.0, b.top()), pos2(b.left() + 7.0, b.bottom()));
            // Title block on the cover.
            p.rect_stroke(Rect::from_min_size(pos2(b.left() + 13.0, b.top() + 10.0), vec2(19.0, 9.0)), CornerRadius::same(1), Stroke::new(1.0, ink), StrokeKind::Middle);
        }
        Glyph::Stack => {
            // Three books lying flat, slightly offset.
            for (i, (w, dx)) in [(52.0, 0.0), (46.0, 4.0), (50.0, -2.0)].iter().enumerate() {
                let h = 13.0;
                let top = c.y + 20.0 - (i as f32 + 1.0) * (h + 2.0) + 2.0;
                let b = Rect::from_min_size(pos2(c.x - w / 2.0 + dx, top), vec2(*w, h));
                p.rect_stroke(b, CornerRadius::same(2), s, StrokeKind::Middle);
                line(pos2(b.left() + 6.0, b.top()), pos2(b.left() + 6.0, b.bottom()));
                line(pos2(b.right() - 14.0, b.center().y), pos2(b.right() - 6.0, b.center().y));
            }
        }
    }
}

// ---------------------------------------------------------------- usage ----

/// The categories shown: used ones by words, then the ones to try. "Other"
/// isn't something to try, so it's left out while empty.
fn usage_rows(ins: &Insights) -> Vec<&CategoryStat> {
    ins.categories.iter().filter(|c| c.words > 0 || c.cat != Category::Other).collect()
}

fn usage_card(ui: &mut egui::Ui, l: &Look, r: Rect, rows: &[&CategoryStat], ins: &Insights) {
    let p = ui.painter().clone();
    card_bg(&p, l, r);
    let x = r.left() + PAD;
    p.text(pos2(x, r.top() + PAD), Align2::LEFT_TOP, "Desktop usage", semi(15.0), l.ink);
    p.text(pos2(x, r.top() + PAD + 22.0), Align2::LEFT_TOP, "Share of your words by kind of app", body(12.5), l.muted);
    let label_w = 132.0_f32.min((r.width() - 2.0 * PAD) * 0.4);
    let pct_w = 44.0;
    let mut y = r.top() + 64.0;
    for (i, c) in rows.iter().enumerate() {
        let row = Rect::from_min_size(pos2(r.left() + 8.0, y), vec2(r.width() - 16.0, ROW_H));
        let mid = row.center().y;
        if c.words == 0 {
            p.text(pos2(x, mid), Align2::LEFT_CENTER, c.cat.label(), body(14.0), l.muted);
            p.text(pos2(r.right() - PAD, mid), Align2::RIGHT_CENTER, "Try ›", body(13.0), l.faint);
        } else {
            let resp = ui.interact(row, egui::Id::NULL.with(("insights-usage", i)), Sense::hover());
            if resp.hovered() {
                p.rect_filled(row, CornerRadius::same(8), l.hover);
            }
            p.text(pos2(x, mid), Align2::LEFT_CENTER, c.cat.label(), body(14.0), l.ink);
            let track = Rect::from_min_max(pos2(x + label_w, mid - 4.0), pos2(r.right() - PAD - pct_w, mid + 4.0));
            p.rect_filled(track, CornerRadius::same(4), l.line);
            let share = ui.ctx().animate_value_with_time(egui::Id::NULL.with(("insights-share", c.cat)), c.share, 0.3);
            let fill_w = (track.width() * share.clamp(0.0, 1.0)).max(8.0);
            p.rect_filled(Rect::from_min_size(track.min, vec2(fill_w, track.height())), CornerRadius::same(4), l.ink);
            let pct = (c.share * 100.0).round() as u32;
            let pct = if pct == 0 { "<1%".to_string() } else { format!("{pct}%") };
            p.text(pos2(r.right() - PAD, mid), Align2::RIGHT_CENTER, pct, semi(13.0), l.ink);
            if resp.hovered() {
                usage_details(ui, l, c, ins);
            }
        }
        y += ROW_H;
    }
}

fn usage_details(ui: &egui::Ui, l: &Look, c: &CategoryStat, _ins: &Insights) {
    let Some(at) = ui.ctx().pointer_hover_pos() else { return };
    tooltip(ui, l, "insights-usage-tip", at, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(c.cat.label()).font(semi(14.0)).color(l.ink));
            ui.add_space(4.0);
            ui.label(RichText::new(c.level.label()).font(semi(11.5)).color(l.muted));
        });
        ui.label(RichText::new(format!("{} words", thousands(c.words))).font(body(13.0)).color(l.ink));
        ui.add_space(4.0);
        let month = c.badge.as_ref().map(|b| b.text.clone()).unwrap_or_else(|| "—".into());
        let rows = [
            ("Time saved", minutes_text(c.minutes_saved)),
            ("This month", month),
            ("Dictations", thousands(c.dictations)),
            ("Average", format!("{} words each", thousands(c.avg_words))),
        ];
        for (k, v) in rows {
            detail_row(ui, l, k, &v);
        }
    });
}

fn minutes_text(m: f64) -> String {
    if m < 1.0 {
        "under a minute".into()
    } else if m < 90.0 {
        format!("{:.0} minutes", m)
    } else {
        format!("{:.1} hours", m / 60.0)
    }
}

fn detail_row(ui: &mut egui::Ui, l: &Look, k: &str, v: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(k).font(body(12.5)).color(l.muted));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(v).font(semi(12.5)).color(l.ink));
        });
    });
}

/// A details card next to the pointer, above everything.
fn tooltip(ui: &egui::Ui, l: &Look, id: &str, at: Pos2, add: impl FnOnce(&mut egui::Ui)) {
    egui::Area::new(egui::Id::NULL.with(id))
        .order(egui::Order::Tooltip)
        .fixed_pos(at + vec2(14.0, 14.0))
        .constrain(true)
        .interactable(false)
        .show(ui.ctx(), |ui| {
            Frame::new()
                .fill(l.card)
                .stroke(Stroke::new(1.0, l.line))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(14))
                .shadow(egui::epaint::Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(40) })
                .show(ui, |ui| {
                    ui.set_width(220.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    add(ui);
                });
        });
}

// ------------------------------------------------------- apps and streak ----

fn apps_card(ui: &egui::Ui, l: &Look, r: Rect, ins: &Insights) {
    let p = ui.painter();
    card_bg(p, l, r);
    p.text(pos2(r.left() + PAD, r.center().y), Align2::LEFT_CENTER, "Total apps used", body(14.0), l.muted);
    p.text(pos2(r.right() - PAD, r.center().y), Align2::RIGHT_CENTER, thousands(ins.apps_used), semi(18.0), l.ink);
}

const CELL_GAP: f32 = 6.0;

fn grid_cell(card_w: f32) -> f32 {
    ((card_w - 2.0 * PAD - 6.0 * CELL_GAP) / 7.0).clamp(18.0, 34.0)
}

fn streak_height(cell: f32) -> f32 {
    // title, longest, month + arrows, weekday letters, 4 rows of cells
    PAD + 24.0 + 26.0 + 30.0 + 18.0 + insights::GRID_WEEKS as f32 * (cell + CELL_GAP) - CELL_GAP + PAD
}

fn streak_card(ui: &mut egui::Ui, l: &Look, r: Rect, cell: f32, ins: &Insights, state: &mut InsightsState) {
    let p = ui.painter().clone();
    card_bg(&p, l, r);
    let x = r.left() + PAD;
    let right = r.right() - PAD;
    let mut y = r.top() + PAD;
    let title = if ins.streak > 1 { format!("{} day streak", ins.streak) } else { "Your days".to_string() };
    p.text(pos2(x, y), Align2::LEFT_TOP, title, semi(15.0), l.ink);
    y += 24.0;
    p.text(pos2(x, y + 9.0), Align2::LEFT_CENTER, "Longest streak", body(13.0), l.muted);
    let longest = match ins.longest_streak {
        0 => "—".to_string(),
        1 => "1 day".to_string(),
        n => format!("{} days", n),
    };
    p.text(pos2(right, y + 9.0), Align2::RIGHT_CENTER, longest, semi(13.0), l.ink);
    y += 26.0;

    // Month label and the arrows that page four weeks at a time.
    let max_page = insights::max_page(ins.today, ins.first_day);
    state.grid_page = state.grid_page.min(max_page);
    let start = insights::grid_start(ins.today, state.grid_page);
    let end = start + insights::GRID_WEEKS * 7 - 1;
    let label = if insights::month_title(start) == insights::month_title(end) {
        insights::month_title(end)
    } else {
        format!("{} – {}", insights::month_title(start), insights::month_title(end))
    };
    p.text(pos2(x, y + 12.0), Align2::LEFT_CENTER, label, semi(13.0), l.ink);
    let next = Rect::from_center_size(pos2(right - 12.0, y + 12.0), vec2(24.0, 24.0));
    let prev = Rect::from_center_size(pos2(right - 40.0, y + 12.0), vec2(24.0, 24.0));
    if arrow(ui, l, prev, "insights-prev", "‹", state.grid_page < max_page) {
        state.grid_page += 1;
    }
    if arrow(ui, l, next, "insights-next", "›", state.grid_page > 0) {
        state.grid_page -= 1;
    }
    y += 30.0;

    // Sun..Sat, centred over a grid as wide as its cells.
    let grid_w = 7.0 * cell + 6.0 * CELL_GAP;
    let gx = x + ((right - x) - grid_w).max(0.0) / 2.0;
    for (i, d) in ["S", "M", "T", "W", "T", "F", "S"].iter().enumerate() {
        let cx = gx + i as f32 * (cell + CELL_GAP) + cell / 2.0;
        p.text(pos2(cx, y + 6.0), Align2::CENTER_CENTER, *d, body(11.5), l.faint);
    }
    y += 18.0;
    let mut hovered: Option<i64> = None;
    for week in 0..insights::GRID_WEEKS {
        for wd in 0..7 {
            let day = start + week * 7 + wd;
            let cr = Rect::from_min_size(pos2(gx + wd as f32 * (cell + CELL_GAP), y + week as f32 * (cell + CELL_GAP)), vec2(cell, cell));
            if day > ins.today {
                continue; // the rest of this week hasn't happened
            }
            let words = ins.days.get(&day).map_or(0, |d| d.words);
            let shade = match insights::band(words) {
                0 => None,
                1 => Some(0.18),
                2 => Some(0.40),
                3 => Some(0.65),
                _ => Some(1.0),
            };
            match shade {
                Some(a) => p.rect_filled(cr, CornerRadius::same(6), l.ink.gamma_multiply(a)),
                None => p.rect(cr, CornerRadius::same(6), Color32::TRANSPARENT, Stroke::new(1.0, l.line), StrokeKind::Inside),
            };
            if day == ins.today {
                p.rect_stroke(cr.expand(2.0), CornerRadius::same(8), Stroke::new(1.0, l.muted), StrokeKind::Inside);
            }
            if ui.interact(cr, egui::Id::NULL.with(("insights-day", day)), Sense::hover()).hovered() {
                hovered = Some(day);
            }
        }
    }
    if let (Some(day), Some(at)) = (hovered, ui.ctx().pointer_hover_pos()) {
        let d = ins.days.get(&day).cloned().unwrap_or_default();
        tooltip(ui, l, "insights-day-tip", at, |ui| {
            ui.label(RichText::new(insights::day_title(day)).font(semi(13.5)).color(l.ink));
            ui.add_space(4.0);
            detail_row(ui, l, "Words", &thousands(d.words));
            detail_row(ui, l, "Apps used", &thousands(d.apps.len() as u64));
            detail_row(ui, l, "Top app", d.top_app().unwrap_or("—"));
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
    p.text(r.center() - vec2(0.0, 1.0), Align2::CENTER_CENTER, glyph, semi(18.0), if enabled { l.ink } else { l.subtle });
    let resp = if enabled { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
    enabled && resp.clicked()
}
