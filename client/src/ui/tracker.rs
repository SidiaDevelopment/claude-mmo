//! What the active quests ask for now, at the right edge of the screen in the
//! world, and the lines that tell what has changed.

use engine::egui::{self, pos2, vec2, Color32, FontId, Pos2, Rect, RichText, Sense};
use interface::Placed;

use super::quests::{objective_color, time_color};
use super::theme;
use crate::game::quests::{clock, News, QuestView, NEWS_SECONDS};
use crate::game::World;

/// More quests would take the view; the log has all of them.
const QUESTS: usize = 3;
const LINE: f32 = 16.0;

pub fn show(ctx: &egui::Context, world: &World, place: &Placed) {
    let ids = world.quests_sorted(true);
    if ids.is_empty() {
        return;
    }
    place
        .area("quest tracker")
        .interactable(false)
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            for quest in ids.iter().take(QUESTS).filter_map(|id| world.quest(*id)) {
                entry(ui, &quest, place.rect.width());
            }
            if ids.len() > QUESTS {
                let more = format!("and {} more (L)", ids.len() - QUESTS);
                let more = RichText::new(more).size(theme::TINY).color(theme::MUTED);
                theme::right(ui, |ui| ui.label(more));
            }
        });
}

/// A quest on a dark plate without a frame.
fn entry(ui: &mut egui::Ui, quest: &QuestView, width: f32) {
    let inside = width - 24.0;
    let painter = ui.painter();
    let mut lines = vec![(
        0.0,
        painter.layout(
            quest.name.clone(),
            theme::display(ui.ctx(), 17.5),
            theme::GOLD,
            inside,
        ),
    )];
    let font = FontId::proportional(LINE);
    let row = |text: String, color| painter.layout(text, font.clone(), color, inside - 10.0);
    if quest.objectives.is_empty() {
        // Without something to count, the text of the stage says what to do.
        if !quest.text.is_empty() {
            lines.push((10.0, row(quest.text.clone(), theme::TEXT)));
        }
    }
    for objective in &quest.objectives {
        lines.push((10.0, row(objective.label(), objective_color(objective))));
    }
    if let Some(left) = quest.time_left {
        let text = format!("Time left: {}", clock(left));
        lines.push((10.0, row(text, time_color(left))));
    }
    let gap = 3.0;
    let height: f32 = lines.iter().map(|(_, line)| line.size().y + gap).sum();
    let (rect, _) = ui.allocate_exact_size(vec2(width, height + 11.0), Sense::hover());
    let painter = ui.painter();
    theme::plate(painter, rect, 0.75);
    let strip = rect.with_min_x(rect.right() - 3.0);
    painter.rect_filled(strip, 0.0, theme::TRIM);
    let mut y = rect.top() + 6.0;
    for (indent, line) in lines {
        let at = pos2(rect.left() + 12.0 + indent, y);
        y += line.size().y + gap;
        painter.galley(at, line, theme::TEXT);
    }
}

/// The news, from `top` downwards around `x`. They fade.
pub fn news(ctx: &egui::Context, world: &World, now: f64, x: f32, top: f32, width: f32) {
    let painter = ctx.layer_painter(egui::LayerId::background());
    let mut y = top;
    for news in &world.news {
        let fade = fade(news, now);
        let font = FontId::proportional(22.0);
        let mut job = egui::text::LayoutJob::simple(
            news.text.clone(),
            font,
            Color32::from_rgb(255, 240, 205),
            width - 120.0,
        );
        job.halign = egui::Align::Center;
        let words = painter.layout_job(job);
        let height = words.size().y + 14.0;
        let band = Rect::from_center_size(Pos2::new(x, y + height * 0.5), vec2(width, height));
        theme::band(&painter, band, fade);
        let mut painter = painter.clone();
        painter.set_opacity(fade);
        painter.galley(pos2(x, y + 7.0), words, theme::TEXT);
        // Those below move up while it goes.
        let gone = ((now - news.start - NEWS_SECONDS + 0.3) / 0.3).clamp(0.0, 1.0) as f32;
        y += (height + 4.0) * (1.0 - gone);
    }
}

fn fade(news: &News, now: f64) -> f32 {
    let age = now - news.start;
    // Without a jump when a count takes the place of the last one.
    let begins = 0.35 + age * 4.0;
    begins.min((NEWS_SECONDS - 0.3 - age) * 1.5).clamp(0.0, 1.0) as f32
}
