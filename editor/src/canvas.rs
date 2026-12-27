//! The screen itself in the middle of the window: to look at closely, and to
//! choose, move and resize its elements on.

use engine::egui::{
    self, emath::TSTransform, pos2, vec2, Align2, Color32, CursorIcon, FontId, Id, Key, LayerId,
    Order, PointerButton, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2,
};
use interface::screen::{split, within, Kind, Layout as Places};
use interface::skin;

use crate::editing::{menu, Editing, Tab};
use crate::workspace::{Shared, CHOSEN};

/// Half the side of a handle, on the monitor.
const HANDLE: f32 = 5.0;
/// How near, on the monitor, an edge pulls at another.
const SNAP_REACH: f32 = 7.0;
const GUIDE: Color32 = Color32::from_rgb(255, 72, 176);

/// How the screen lies in the window: a point of it is at
/// `origin + point * scale`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub scale: f32,
    pub origin: Vec2,
}

/// A corner or side of the chosen element that is being pulled; `(0, 0)` is
/// the whole element.
pub type Grip = (i8, i8);

pub struct Drag {
    pub reference: String,
    pub grip: Grip,
    /// On the screen, not on the monitor.
    pub from: Pos2,
    pub rect: Rect,
}

/// The file of a component on its way from the list to the screen.
pub struct ComponentDrag(pub std::path::PathBuf);

/// The reference of an element that is dragged from the list of elements.
#[derive(Clone)]
pub struct ElementDrag(pub String);

/// The layer the screen is drawn on.
pub fn layer() -> LayerId {
    LayerId::new(Order::Middle, Id::unique("the screen"))
}

impl Editing {
    pub fn canvas(&mut self, ui: &mut Ui, shared: &mut Shared) {
        let space = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(space, Sense::click_and_drag());
        let area = self.area(shared);
        let room = space.shrink(36.0).size().max(vec2(64.0, 36.0));
        let fit_scale = (room.x / area.width()).min(room.y / area.height());
        let fit = View {
            scale: fit_scale,
            origin: (space.center() - area.size() * fit_scale * 0.5).to_vec2(),
        };
        let mut view = self.view.unwrap_or(fit);

        if let Some(at) = response.hover_pos() {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            let factor = pinch * (scroll * 0.004).exp();
            if (factor - 1.0).abs() > 1e-4 {
                let scale = (view.scale * factor).clamp(fit_scale * 0.25, 16.0);
                let at = at.to_vec2();
                view.origin = at - (at - view.origin) * (scale / view.scale);
                view.scale = scale;
                self.view = Some(view);
            }
        }
        let space_held =
            ui.input(|i| i.key_down(Key::Space)) && !ui.ctx().egui_wants_keyboard_input();
        let moving_view = response.dragged_by(PointerButton::Middle)
            || (space_held && response.dragged_by(PointerButton::Primary));
        if moving_view {
            view.origin += response.drag_delta();
            self.view = Some(view);
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        } else if space_held && response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
        }
        self.zoom_shown = view.scale;
        let scale = view.scale;
        let to_monitor = TSTransform::new(view.origin, scale);
        let to_screen = to_monitor.inverse();
        let visible = to_screen.mul_rect(space);

        ui.ctx().set_transform_layer(layer(), to_monitor);
        let builder = UiBuilder::new().layer_id(layer()).max_rect(area);
        let mut child = ui.new_child(builder);
        child.set_clip_rect(area.intersect(visible));
        child.set_style(shared.game_style.clone());
        backdrop(&child, area);
        interface::design(&mut child, &self.shown(shared), area, &self.preview);

        let places = self.doc.screen.layout(area);
        let pointer = response.hover_pos().map(|at| to_screen * at);
        shared.pointer = pointer.filter(|at| area.contains(*at));
        let grip_reach = (HANDLE + 3.0) / scale;
        let grip_room = 6.0 * HANDLE / scale;
        let over_grip = |at: Pos2, rect: Rect| {
            grips(rect, grip_room)
                .into_iter()
                .find(|(_, center)| (*center - at).abs().max_elem() <= grip_reach)
                .map(|(grip, _)| grip)
        };
        let chosen_rect = self
            .doc
            .selected
            .as_deref()
            .and_then(|chosen| places.rect(chosen));

        if response.drag_started_by(PointerButton::Primary) && !space_held {
            let from = ui.input(|i| i.pointer.press_origin());
            if let Some(from) = from.map(|at| to_screen * at) {
                let grip = chosen_rect.and_then(|rect| over_grip(from, rect));
                let reference = match (grip, chosen_rect) {
                    (Some(_), _) => self.doc.selected.clone(),
                    (None, Some(rect)) if rect.contains(from) => self.doc.selected.clone(),
                    _ => under(&places, from).into_iter().next(),
                };
                self.drag = reference.and_then(|reference| {
                    let rect = places.rect(&reference)?;
                    Some(Drag {
                        reference,
                        grip: grip.unwrap_or((0, 0)),
                        from,
                        rect,
                    })
                });
                if let Some(drag) = &self.drag {
                    self.doc.selected = Some(drag.reference.clone());
                }
            }
        }
        // A component that is dragged here from the list is instance where it is let go.
        if let Some(dropped) = response.dnd_release_payload::<ComponentDrag>() {
            match shared.component_files.get(&dropped.0) {
                Some(id) => self.instance(*id, pointer, shared),
                None => shared.note = "This is not a component of the interface.".to_owned(),
            }
        }
        self.guides.clear();
        if let (Some(drag), Some(at)) = (&self.drag, pointer) {
            if response.dragged_by(PointerButton::Primary) {
                let (coarse, free) = ui.input(|i| (i.modifiers.shift, i.modifiers.alt));
                let mut rect = pulled(drag, at, if coarse { 10.0 } else { 1.0 });
                if shared.snap && !free {
                    let others = neighbours(&places, &drag.reference);
                    let snapped = snap(rect, drag.grip, &others, SNAP_REACH / scale);
                    rect = snapped.0;
                    self.guides = snapped.1;
                }
                let reference = drag.reference.clone();
                self.doc.set_rect(&reference, rect, area);
            }
        }
        if response.drag_stopped() {
            self.drag = None;
        }
        if response.double_clicked() {
            let on = pointer.and_then(|at| under(&places, at).into_iter().next());
            if let Some(on) = on {
                self.focus_text = true;
                self.tab = Tab::Element;
                self.doc.selected = Some(on);
            }
        } else if response.clicked() {
            // Again on the same spot: what lies below.
            let all = pointer.map(|at| under(&places, at)).unwrap_or_default();
            let now = self.doc.selected.as_ref();
            let next = now.and_then(|now| all.iter().position(|r| r == now));
            let next = next.map_or(0, |index| (index + 1) % all.len().max(1));
            self.doc.selected = all.into_iter().nth(next);
        }
        if response.secondary_clicked() {
            self.menu_at = pointer;
            let inside = pointer
                .zip(chosen_rect)
                .is_some_and(|(at, rect)| rect.contains(at));
            if !inside {
                self.doc.selected = pointer.and_then(|at| under(&places, at).into_iter().next());
            }
        }
        let mut asked = None;
        response.context_menu(|ui| {
            let chosen = self.doc.selected.as_deref();
            let chosen = chosen.and_then(|c| self.doc.screen.find(c));
            asked = menu(ui, self.catalogue(), chosen, shared.clipboard.is_some());
        });
        if let Some(ask) = asked {
            self.apply(ask, shared);
        }

        // Over the screen: outlines, what is chosen, what the mouse is on.
        let places = self.doc.screen.layout(area);
        // Not cut off at the edge of the screen, as what is on it.
        let painter = egui::Painter::new(ui.ctx().clone(), layer(), visible);
        let thin = 1.0 / scale;
        painter.rect_stroke(
            area,
            0.0,
            Stroke::new(thin, Color32::from_white_alpha(70)),
            StrokeKind::Outside,
        );
        for (reference, rect) in &places.order {
            let group = self
                .doc
                .screen
                .find(reference)
                .is_some_and(|e| e.kind == Kind::Group);
            if shared.outlines || group {
                let line = Stroke::new(thin, Color32::from_white_alpha(110));
                painter.extend(Shape::dashed_line(
                    &corners(*rect),
                    line,
                    5.0 * thin,
                    4.0 * thin,
                ));
            }
            if shared.outlines {
                let (_, name) = split(reference);
                let at = rect.left_top() + vec2(3.0, 2.0) * thin;
                let font = FontId::proportional(11.0 * thin);
                let color = Color32::from_white_alpha(200);
                skin::shadowed(&painter, at, Align2::LEFT_TOP, name, font, color);
            }
        }
        if self.drag.is_none() && !moving_view {
            let on = pointer.and_then(|at| under(&places, at).into_iter().next());
            if let Some(rect) = on.as_deref().and_then(|r| places.rect(r)) {
                let line = Stroke::new(thin, Color32::from_white_alpha(170));
                painter.rect_stroke(rect, 0.0, line, StrokeKind::Outside);
            }
        }
        for guide in &self.guides {
            painter.line_segment(*guide, Stroke::new(thin, GUIDE));
        }
        let Some(chosen) = self.doc.selected.clone() else {
            return;
        };
        let (Some(rect), Some(element)) = (places.rect(&chosen), self.doc.screen.find(&chosen))
        else {
            return;
        };
        let from = places.hang_point(&chosen, element);
        let to = element.anchor.align().pos_in_rect(&rect);
        painter.line_segment([from, to], Stroke::new(thin, CHOSEN.gamma_multiply(0.7)));
        painter.circle_filled(from, 4.0 * thin, CHOSEN);
        painter.rect_stroke(
            rect,
            0.0,
            Stroke::new(2.0 * thin, CHOSEN),
            StrokeKind::Outside,
        );
        for (grip, center) in grips(rect, grip_room) {
            let square = Rect::from_center_size(center, Vec2::splat(2.0 * HANDLE * thin));
            painter.rect_filled(square, 0.0, Color32::BLACK);
            painter.rect_filled(square.shrink(thin), 0.0, CHOSEN);
            let pulling = self.drag.as_ref().is_some_and(|drag| drag.grip == grip);
            if pulling || pointer.is_some_and(|at| over_grip(at, rect) == Some(grip)) {
                ui.ctx().set_cursor_icon(cursor(grip));
            }
        }
        // The name and size, above the element or below it where there is
        // no room above.
        let words = format!(
            "{}   {:.0} x {:.0}",
            self.full(&chosen),
            rect.width(),
            rect.height()
        );
        let font = FontId::proportional(12.5 * thin);
        let gap = 7.0 * thin;
        let above = rect.top() - 22.0 * thin >= visible.top();
        let (at, align) = if above {
            (rect.left_top() - vec2(0.0, gap), Align2::LEFT_BOTTOM)
        } else {
            (rect.left_bottom() + vec2(0.0, gap), Align2::LEFT_TOP)
        };
        let galley = painter.layout_no_wrap(words, font, Color32::BLACK);
        let plate = align.anchor_size(at, galley.size() + vec2(10.0, 4.0) * thin);
        painter.rect_filled(plate, 3.0 * thin, CHOSEN);
        painter.galley(plate.min + vec2(5.0, 2.0) * thin, galley, Color32::BLACK);
    }
}

fn corners(rect: Rect) -> [Pos2; 5] {
    [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
        rect.left_top(),
    ]
}

/// The world behind the screen, roughly: sky and grass.
fn backdrop(ui: &Ui, area: Rect) {
    let horizon = area.top() + area.height() * 0.42;
    let sky = Rect::from_min_max(area.min, pos2(area.right(), horizon));
    let ground = Rect::from_min_max(pos2(area.left(), horizon), area.max);
    let painter = ui.painter();
    painter.add(skin::gradient(
        sky,
        Color32::from_rgb(96, 150, 204),
        Color32::from_rgb(176, 206, 226),
    ));
    painter.add(skin::gradient(
        ground,
        Color32::from_rgb(112, 160, 74),
        Color32::from_rgb(72, 120, 52),
    ));
}

/// The elements that `at` is on, the one drawn last first.
fn under(places: &Places, at: Pos2) -> Vec<String> {
    let on = places
        .order
        .iter()
        .rev()
        .filter(|(_, rect)| rect.contains(at));
    on.map(|(reference, _)| reference.clone()).collect()
}

/// What a dragged element can snap to: what it is in, and its siblings.
fn neighbours(places: &Places, reference: &str) -> Vec<Rect> {
    let (parent, _) = split(reference);
    let mut all = vec![places.parent_rect(reference)];
    for (other, rect) in &places.order {
        if split(other).0 == parent && !within(other, reference) {
            all.push(*rect);
        }
    }
    all
}

/// The places to pull an element by: its corners, and the middles of the
/// sides that are at least `room` long.
fn grips(rect: Rect, room: f32) -> Vec<(Grip, Pos2)> {
    let mut grips = Vec::with_capacity(8);
    for y in -1..=1_i8 {
        for x in -1..=1_i8 {
            // On a short side the corners are enough, and close together.
            let fits = (x != 0 || rect.width() >= room) && (y != 0 || rect.height() >= room);
            if (x, y) != (0, 0) && fits {
                let part = |side: i8| 0.5 + 0.5 * f32::from(side);
                let at = rect.min + vec2(rect.width() * part(x), rect.height() * part(y));
                grips.push(((x, y), at));
            }
        }
    }
    grips
}

fn cursor(grip: Grip) -> CursorIcon {
    match grip {
        (0, _) => CursorIcon::ResizeVertical,
        (_, 0) => CursorIcon::ResizeHorizontal,
        (x, y) if x == y => CursorIcon::ResizeNwSe,
        _ => CursorIcon::ResizeNeSw,
    }
}

/// Where the dragged element is with the mouse at `at`: moved as a whole, or
/// with the pulled sides moved. Whole steps only.
fn pulled(drag: &Drag, at: Pos2, step: f32) -> Rect {
    let delta = ((at - drag.from) / step).round() * step;
    let mut rect = drag.rect;
    match drag.grip {
        (0, 0) => rect = rect.translate(delta),
        (x, y) => {
            if x < 0 {
                rect.min.x = (rect.min.x + delta.x).min(rect.max.x - 1.0);
            } else if x > 0 {
                rect.max.x = (rect.max.x + delta.x).max(rect.min.x + 1.0);
            }
            if y < 0 {
                rect.min.y = (rect.min.y + delta.y).min(rect.max.y - 1.0);
            } else if y > 0 {
                rect.max.y = (rect.max.y + delta.y).max(rect.min.y + 1.0);
            }
        }
    }
    rect
}

/// The left, middle and right of a rectangle (`x`), or its top, middle and
/// bottom.
fn lines(rect: Rect, x: bool) -> [f32; 3] {
    if x {
        [rect.left(), rect.center().x, rect.right()]
    } else {
        [rect.top(), rect.center().y, rect.bottom()]
    }
}

/// The nearest line of `others` to one of `mine`, within `reach`: how far to
/// move, and the rectangle the line is of.
fn nearest(mine: &[f32], others: &[Rect], x: bool, reach: f32) -> Option<(f32, Rect)> {
    let mut best: Option<(f32, Rect)> = None;
    for other in others {
        for line in lines(*other, x) {
            for own in mine {
                let by = line - own;
                if by.abs() <= reach && best.is_none_or(|(least, _)| by.abs() < least.abs()) {
                    best = Some((by, *other));
                }
            }
        }
    }
    best
}

/// Pulls the edges of `rect` that are being moved to the nearest edges and
/// middles of `others`. Returns the rectangle and a line for each pull.
pub fn snap(rect: Rect, grip: Grip, others: &[Rect], reach: f32) -> (Rect, Vec<[Pos2; 2]>) {
    let mut snapped = rect;
    let mut guides = Vec::new();
    let whole = grip == (0, 0);
    // Across.
    let mine: Vec<f32> = match grip.0 {
        _ if whole => lines(rect, true).to_vec(),
        x if x < 0 => vec![rect.left()],
        x if x > 0 => vec![rect.right()],
        _ => Vec::new(),
    };
    if let Some((by, other)) = nearest(&mine, others, true, reach) {
        if whole {
            snapped = snapped.translate(vec2(by, 0.0));
        } else if grip.0 < 0 {
            snapped.min.x += by;
        } else {
            snapped.max.x += by;
        }
        let at = mine.iter().map(|own| own + by).find(|x| {
            lines(other, true)
                .iter()
                .any(|line| (line - x).abs() < 0.01)
        });
        if let Some(x) = at {
            let (top, bottom) = (
                rect.top().min(other.top()),
                rect.bottom().max(other.bottom()),
            );
            guides.push([pos2(x, top), pos2(x, bottom)]);
        }
    }
    // Down.
    let mine: Vec<f32> = match grip.1 {
        _ if whole => lines(rect, false).to_vec(),
        y if y < 0 => vec![rect.top()],
        y if y > 0 => vec![rect.bottom()],
        _ => Vec::new(),
    };
    if let Some((by, other)) = nearest(&mine, others, false, reach) {
        if whole {
            snapped = snapped.translate(vec2(0.0, by));
        } else if grip.1 < 0 {
            snapped.min.y += by;
        } else {
            snapped.max.y += by;
        }
        let at = mine.iter().map(|own| own + by).find(|y| {
            lines(other, false)
                .iter()
                .any(|line| (line - y).abs() < 0.01)
        });
        if let Some(y) = at {
            let (left, right) = (
                rect.left().min(other.left()),
                rect.right().max(other.right()),
            );
            guides.push([pos2(left, y), pos2(right, y)]);
        }
    }
    (snapped, guides)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(pos2(x, y), vec2(w, h))
    }

    #[test]
    fn a_moved_element_snaps_to_edges_and_middles() {
        let other = rect(100.0, 100.0, 200.0, 50.0);
        // Its left edge is 4 from the other's, its top 3 below the other's bottom.
        let (snapped, guides) = snap(rect(104.0, 153.0, 80.0, 20.0), (0, 0), &[other], 6.0);
        assert_eq!(snapped, rect(100.0, 150.0, 80.0, 20.0));
        assert_eq!(guides.len(), 2);
        // Middle on middle.
        let (snapped, _) = snap(rect(162.0, 300.0, 80.0, 20.0), (0, 0), &[other], 6.0);
        assert_eq!(snapped.center().x, 200.0);
        assert_eq!(snapped.top(), 300.0);
        // Too far for anything.
        let far = rect(500.0, 500.0, 10.0, 10.0);
        assert_eq!(snap(far, (0, 0), &[other], 6.0), (far, Vec::new()));
    }

    #[test]
    fn only_the_pulled_side_snaps() {
        let other = rect(100.0, 100.0, 200.0, 50.0);
        let mine = rect(102.0, 200.0, 195.0, 20.0);
        let (snapped, guides) = snap(mine, (1, 0), &[other], 6.0);
        assert_eq!(snapped, rect(102.0, 200.0, 198.0, 20.0));
        assert_eq!(guides.len(), 1);
    }
}
