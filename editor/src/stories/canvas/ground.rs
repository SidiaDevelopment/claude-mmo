//! What lies under and over the boxes: groups with their frames, folded
//! groups, notes, and the small map in the corner.

use engine::egui::{
    pos2, vec2, Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, TextFormat,
};
use story::file::StoryFile;
use story::Note;

use super::{lane_color, Canvas, Extra, Look, Scene, Under, View, SMALL};
use crate::stories::boxes::corner;
use crate::stories::groups::{self, rgb, Block};
use crate::stories::paint::{self, elided, Light, PAPER};
use crate::workspace::CHOSEN;

/// How big the small map is in the window, at most.
const MAP: [f32; 2] = [290.0, 170.0];
/// The least size of a note.
pub const LEAST_NOTE: [i32; 2] = [100, 60];
/// The corner of a note by which its size is changed.
const CORNER: f32 = 16.0;

pub fn note_rect(note: &Note) -> Rect {
    Rect::from_min_max(
        corner(note.at),
        corner([
            note.at[0].saturating_add(note.size[0]),
            note.at[1].saturating_add(note.size[1]),
        ]),
    )
}

/// The small map as it is in the window, and what of the canvas is on it.
#[derive(Clone, Copy)]
pub struct Map {
    pub rect: Rect,
    all: Rect,
}

impl Map {
    fn scale(&self) -> f32 {
        self.rect.width() / self.all.width()
    }

    fn put(&self, at: Pos2) -> Pos2 {
        self.rect.min + (at - self.all.min) * self.scale()
    }

    fn rect_of(&self, rect: Rect) -> Rect {
        Rect::from_min_max(self.put(rect.min), self.put(rect.max))
    }

    /// The place on the canvas behind one on the map.
    pub fn behind(&self, at: Pos2) -> Pos2 {
        self.all.min + (at - self.rect.min) / self.scale()
    }
}

impl Canvas {
    /// The map, if there is more than what the window shows.
    pub(super) fn small_map(&self, story: &StoryFile, view: View) -> Option<Map> {
        if !self.map {
            return None;
        }
        let nodes = story.nodes.iter().filter(|n| !self.folds.hides(n.id));
        let rects = nodes.map(|n| Rect::from_min_size(corner(n.at), self.boxes.size(n.id)));
        let blocks = self.folds.blocks.iter().map(|block| block.rect);
        let notes = story.canvas.notes.iter().map(note_rect);
        let all = rects.chain(blocks).chain(notes).reduce(Rect::union)?;
        if self.space.contains_rect(view.rect(all)) {
            return None;
        }
        let lanes = self.lanes.iter().copied();
        let all = lanes.fold(all, Rect::union).expand(60.0);
        let scale = (MAP[0] / all.width()).min(MAP[1] / all.height());
        let size = all.size() * scale;
        // Above the line that explains the colours.
        let end = self.space.max - vec2(12.0, 40.0);
        let rect = Rect::from_min_max(end - size, end);
        Some(Map { rect, all })
    }

    pub(super) fn draw_map(&self, painter: &Painter, scene: &Scene) {
        let Some(map) = self.small_map(scene.story, scene.view) else {
            return;
        };
        let painter = painter.with_clip_rect(map.rect.expand(2.0).intersect(self.space));
        let edge = Stroke::new(1.0, Color32::from_gray(96));
        painter.rect(
            map.rect.expand(1.0),
            4.0,
            Color32::from_rgba_unmultiplied(16, 16, 19, 236),
            edge,
            StrokeKind::Outside,
        );
        for (lane, frame) in self.plan.lanes.iter().zip(&self.lanes) {
            let color = lane_color(lane.part);
            let edge = Stroke::new(1.0, color.gamma_multiply(0.5));
            let rect = map.rect_of(*frame);
            painter.rect(
                rect,
                1.0,
                color.gamma_multiply(0.12),
                edge,
                StrokeKind::Inside,
            );
        }
        let least = |rect: Rect| Rect::from_min_size(rect.min, rect.size().max(vec2(2.0, 2.0)));
        for note in &scene.story.canvas.notes {
            let color = rgb(&note.colour).gamma_multiply(0.45);
            painter.rect_filled(least(map.rect_of(note_rect(note))), 0.0, color);
        }
        for (drawn, node) in self.boxes.all.iter().zip(&scene.story.nodes) {
            if self.folds.hides(node.id) {
                continue;
            }
            let color = match drawn.type_ {
                Some(type_) => paint::type_color(type_).gamma_multiply(0.8),
                None => paint::color(drawn.group).lerp_to_gamma(Color32::WHITE, 0.25),
            };
            let chosen = scene.look.chosen.contains(&node.id);
            let color = if chosen { CHOSEN } else { color };
            painter.rect_filled(least(map.rect_of(drawn.rect(node.at))), 0.0, color);
        }
        for block in &self.folds.blocks {
            let color = self.block_color(scene.story, block);
            painter.rect_filled(least(map.rect_of(block.rect)), 0.0, color);
        }
        let shown = Rect::from_min_max(
            scene.view.to_canvas(self.space.min),
            scene.view.to_canvas(self.space.max),
        );
        let shown = map.rect_of(shown).intersect(map.rect);
        painter.rect(
            shown,
            1.0,
            Color32::from_white_alpha(14),
            Stroke::new(1.5, Color32::WHITE),
            StrokeKind::Inside,
        );
    }

    fn block_color(&self, story: &StoryFile, block: &Block) -> Color32 {
        let mut groups = story.canvas.groups.iter();
        let group = groups.find(|group| group.id == block.group);
        rgb(group.map_or("", |group| &group.colour))
    }

    /// What of a group or a note is at a place that no box is at.
    pub(super) fn under_block(&self, at: Pos2) -> Option<Under> {
        let mut blocks = self.folds.blocks.iter().rev();
        let block = blocks.find(|block| block.rect.contains(at))?;
        let fold = Rect::from_min_size(block.rect.min, vec2(groups::FOLD, groups::TITLE));
        Some(if fold.contains(at) {
            Under::Fold(block.group)
        } else {
            Under::Group(block.group)
        })
    }

    pub(super) fn under_title(&self, at: Pos2) -> Option<Under> {
        for (id, frame) in self.frames.iter().rev() {
            let bar = Rect::from_min_size(frame.min, vec2(frame.width(), groups::TITLE));
            if bar.contains(at) {
                let on_fold = at.x < frame.min.x + groups::FOLD;
                return Some(if on_fold {
                    Under::Fold(*id)
                } else {
                    Under::Group(*id)
                });
            }
        }
        None
    }

    pub(super) fn under_note(&self, story: &StoryFile, at: Pos2) -> Option<Under> {
        let mut notes = story.canvas.notes.iter().rev();
        let note = notes.find(|note| note_rect(note).contains(at))?;
        let rect = note_rect(note);
        let end = Rect::from_min_max(rect.max - vec2(CORNER, CORNER), rect.max);
        Some(if end.contains(at) {
            Under::Corner(note.id)
        } else {
            Under::Note(note.id)
        })
    }

    /// The frames of the groups that are not folded, below everything else.
    pub(super) fn draw_groups(&self, painter: &Painter, scene: &Scene) {
        let view = scene.view;
        for (id, frame) in &self.frames {
            let rect = view.rect(*frame);
            if !rect.intersects(self.space) {
                continue;
            }
            let mut groups = scene.story.canvas.groups.iter();
            let Some(group) = groups.find(|group| group.id == *id) else {
                continue;
            };
            let color = rgb(&group.colour);
            let chosen = scene.look.on == Some(Extra::Group(*id));
            let into = scene.into_group == Some(*id);
            let hot = matches!(scene.hovered, Under::Group(on) | Under::Fold(on) if on == *id);
            let edge = if chosen || into {
                Stroke::new(2.5, CHOSEN)
            } else {
                let color = if hot {
                    color.lerp_to_gamma(Color32::WHITE, 0.3)
                } else {
                    color
                };
                Stroke::new(1.5, color)
            };
            let fill = color.gamma_multiply(if into { 0.25 } else { 0.12 });
            painter.rect(rect, 8.0 * view.scale, fill, edge, StrokeKind::Inside);
            let high = groups::TITLE * view.scale;
            let bar = Rect::from_min_size(rect.min, vec2(rect.width(), high));
            let round = 8.0 * view.scale;
            painter.rect_filled(bar.shrink(1.0), round, color.gamma_multiply(0.42));
        }
    }

    /// Their names: over the lines, so that they can be read.
    pub(super) fn draw_group_names(&self, painter: &Painter, scene: &Scene) {
        let view = scene.view;
        for (id, frame) in &self.frames {
            let rect = view.rect(*frame);
            if !rect.intersects(self.space) {
                continue;
            }
            let mut groups = scene.story.canvas.groups.iter();
            let Some(group) = groups.find(|group| group.id == *id) else {
                continue;
            };
            let small = view.scale < SMALL;
            let size = (14.0 * view.scale).clamp(11.0, 22.0);
            let high = (groups::TITLE * view.scale).max(4.0);
            let middle = rect.top() + high * 0.5;
            let mut x = rect.left() + 8.0;
            if !small {
                triangle(
                    painter,
                    pos2(rect.left() + 12.0 * view.scale, middle),
                    view.scale,
                    false,
                );
                x = rect.left() + groups::FOLD * view.scale;
            }
            let room = (rect.right() - x - 6.0).max(16.0);
            let font = FontId::proportional((size * 2.0).floor() / 2.0);
            let name = if group.name.trim().is_empty() {
                "Group"
            } else {
                &group.name
            };
            let name = elided(painter, name, font, Color32::WHITE, room);
            let mut at = pos2(x, middle - name.size().y * 0.5);
            if small {
                // On the frame, with ground of its own.
                at.y = rect.top() - name.size().y * 0.5;
                let back = Rect::from_min_size(at, name.size()).expand2(vec2(4.0, 0.0));
                let color = PAPER.lerp_to_gamma(rgb(&group.colour), 0.45);
                painter.rect_filled(back, 3.0, color);
            }
            painter.galley(at, name, Color32::WHITE);
        }
    }

    pub(super) fn draw_blocks(&self, painter: &Painter, scene: &Scene, ppp: f32) {
        let view = scene.view;
        for block in &self.folds.blocks {
            let rect = view.rect(block.rect);
            if !rect.expand(20.0).intersects(self.space) {
                continue;
            }
            let color = self.block_color(scene.story, block);
            let chosen = scene.look.on == Some(Extra::Group(block.group));
            let hot =
                matches!(scene.hovered, Under::Group(on) | Under::Fold(on) if on == block.group);
            let edge = match (chosen, hot) {
                (true, _) => Stroke::new(2.5, CHOSEN),
                (_, true) => Stroke::new(2.0, Color32::from_gray(210)),
                _ => Stroke::new(1.5, color.lerp_to_gamma(Color32::WHITE, 0.2)),
            };
            let round = 7.0 * view.scale;
            // Two more edges behind it: there is more in it than one box.
            for by in [6.0, 3.0] {
                let back = rect.translate(vec2(by, by) * view.scale);
                let color = PAPER.lerp_to_gamma(color, 0.35);
                painter.rect(back, round, color, Stroke::NONE, StrokeKind::Inside);
            }
            let body = Color32::from_rgb(34, 34, 38).lerp_to_gamma(color, 0.12);
            painter.rect(rect, round, body, edge, StrokeKind::Inside);
            let high = groups::TITLE * view.scale;
            let bar = Rect::from_min_size(rect.min, vec2(rect.width(), high)).shrink(1.0);
            painter.rect_filled(bar, round, color.lerp_to_gamma(Color32::BLACK, 0.25));
            let middle = rect.top() + high * 0.5;
            triangle(
                painter,
                pos2(rect.left() + 12.0 * view.scale, middle),
                view.scale,
                true,
            );
            for pin in &block.pins {
                let at = view.to_window(pin.at);
                match pin.type_ {
                    Some(type_) => {
                        let color = paint::type_color(type_);
                        paint::mark(painter, at, view.scale, type_, color, true, Light::Normal);
                    }
                    None => paint::pin(painter, at, view.scale, true, false),
                }
            }
            if let Some(font) = paint::font(14.0, view.scale, ppp) {
                let mut groups = scene.story.canvas.groups.iter();
                let group = groups.find(|group| group.id == block.group);
                let name = group.map_or("", |group| group.name.trim());
                let many = format!("{} boxes", block.many);
                let gray = Color32::from_gray(225);
                let small = FontId::proportional(font.size * 0.8);
                let end = pos2(rect.right() - 8.0 * view.scale, middle);
                let many = painter.text(end, Align2::RIGHT_CENTER, many, small, gray);
                let x = rect.left() + groups::FOLD * view.scale;
                let room = (many.left() - x - 8.0).max(10.0);
                let name = if name.is_empty() { "Group" } else { name };
                let name = elided(painter, name, font, Color32::WHITE, room);
                let at = pos2(x, middle - name.size().y * 0.5);
                painter.galley(at, name, Color32::WHITE);
            }
            let Some(font) = paint::font(11.5, view.scale, ppp) else {
                continue;
            };
            let both = |out: bool| block.pins.iter().any(|pin| pin.out == out);
            let share = if both(true) && both(false) { 0.5 } else { 1.0 };
            let room = (rect.width() * share - 14.0 * view.scale).max(10.0);
            for pin in &block.pins {
                let color = Color32::from_gray(215);
                let name = elided(painter, &pin.name, font.clone(), color, room);
                let at = view.to_window(pin.at);
                let by = 9.0 * view.scale;
                let x = if pin.out {
                    at.x - by - name.size().x
                } else {
                    at.x + by
                };
                painter.galley(pos2(x, at.y - name.size().y * 0.5), name, color);
            }
        }
    }

    pub(super) fn draw_notes(&self, painter: &Painter, story: &StoryFile, look: &Look, view: View) {
        for note in &story.canvas.notes {
            let rect = view.rect(note_rect(note));
            if !rect.intersects(self.space) {
                continue;
            }
            let color = rgb(&note.colour);
            let chosen = look.on == Some(Extra::Note(note.id));
            let edge = if chosen {
                Stroke::new(2.5, CHOSEN)
            } else {
                Stroke::new(1.0, color.gamma_multiply(0.9))
            };
            let round = 5.0 * view.scale;
            let ground = PAPER.lerp_to_gamma(color, 0.28);
            painter.rect(rect, round, ground, edge, StrokeKind::Inside);
            // The corner to pull at.
            let end = rect.max - vec2(3.0, 3.0) * view.scale;
            let by = 10.0 * view.scale;
            let corner = vec![end, end - vec2(by, 0.0), end - vec2(0.0, by)];
            painter.add(Shape::convex_polygon(
                corner,
                color.gamma_multiply(0.8),
                Stroke::NONE,
            ));
            let size = ((13.0 * view.scale) * 4.0).floor() / 4.0;
            if size < 4.0 {
                continue;
            }
            let (words, gray) = if note.text.trim().is_empty() {
                ("Write something at the side", Color32::from_gray(150))
            } else {
                (note.text.as_str(), Color32::from_gray(232))
            };
            let inside = rect.shrink(9.0 * view.scale);
            let format = TextFormat::simple(FontId::proportional(size), gray);
            let mut job = engine::egui::text::LayoutJob::single_section(words.to_owned(), format);
            job.wrap.max_width = inside.width().max(1.0);
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a cast stops at the ends"
            )]
            let rows = (inside.height() / (size * 1.2)).floor().max(1.0) as usize;
            job.wrap.max_rows = rows;
            let text = painter.layout_job(job);
            let clip = rect.intersect(painter.clip_rect());
            painter.with_clip_rect(clip).galley(inside.min, text, gray);
        }
    }
}

/// Down: it is open. To the right: it is folded.
fn triangle(painter: &Painter, at: Pos2, scale: f32, folded: bool) {
    let by = (5.0 * scale).max(3.0);
    let points = if folded {
        [vec2(-0.7, -1.0), vec2(0.9, 0.0), vec2(-0.7, 1.0)]
    } else {
        [vec2(-1.0, -0.7), vec2(1.0, -0.7), vec2(0.0, 0.9)]
    };
    let points = points.map(|point| at + point * by).to_vec();
    painter.add(Shape::convex_polygon(points, Color32::WHITE, Stroke::NONE));
}
