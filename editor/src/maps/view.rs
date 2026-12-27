//! The scene with the mouse in it: choosing, moving, turning, and the camera.

use engine::egui::{self, pos2, vec2, Align2, Color32, FontId, PointerButton, Rect, Sense, Ui};
use engine::{Vec2, Vec3};
use gamedata::map::edit::{tidy, tidy_degrees, Entry};
use gamedata::map::problem::At;

use super::acts;
use super::brush::{Mode, Shape, Stroke, Work};
use super::camera::Lens;
use super::doc::Item;
use super::gizmo::{Gizmo, Handle, Hold, Pulled};
use super::lines::Lines;
use super::overlay::{self, Icon, CHOSEN, ICON};
use super::shapes::{self, Grip, Place};
use super::{InstanceDrag, Maps};

/// What the mouse is doing with a button held.
pub enum Drag {
    Handle {
        hold: Hold,
        /// The direction of what is turned, if it is only one.
        yaw: Option<f32>,
        /// Around this it turns and grows.
        middle: Place,
        tag: u64,
    },
    Grip {
        item: Item,
        grip: Grip,
        tag: u64,
    },
    /// Chooses what is in a frame. The things chosen before stay if `add`.
    Frame {
        from: Vec2,
        add: bool,
    },
    Orbit,
    Brush(Box<Stroke>),
}

/// What the mouse is over.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hover {
    handle: Option<Handle>,
    grip: Option<Grip>,
    pub icon: Option<Item>,
}

/// How near the mouse has to be to a square of a shape.
const GRIP: f32 = 9.0;

fn at(pos: egui::Pos2) -> Vec2 {
    Vec2::new(pos.x, pos.y)
}

fn nearest_icon(icons: &[Icon], mouse: Vec2) -> Option<Item> {
    let near = icons
        .iter()
        .map(|icon| (icon.item, icon.at.distance(mouse)));
    let near = near.filter(|(_, away)| *away < ICON + 1.0);
    near.min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(item, _)| item)
}

impl Maps {
    /// The one entry that is chosen.
    pub(super) fn single(&self) -> Option<(At, Entry)> {
        let doc = self.doc()?;
        match &doc.chosen[..] {
            [Item::Of(at)] => Some((*at, doc.map.entry(*at)?)),
            _ => None,
        }
    }

    /// The middle of what is chosen, for the handles. None if nothing of it can be moved.
    pub(super) fn middle_of_chosen(&self) -> Option<Place> {
        let doc = self.doc()?;
        let places = doc.chosen.iter().filter_map(|item| match item {
            Item::Spawn => Some(doc.map.spawn.at),
            Item::Of(at) => shapes::place(&doc.map.entry(*at)?),
        });
        shapes::middle(places)
    }

    fn gizmo(&self) -> Option<Gizmo> {
        if self.brushes.mode.is_some() {
            return None;
        }
        let (doc, stage) = (self.doc()?, self.stage()?);
        let middle = self.middle_of_chosen()?;
        let mut at = stage.on(middle);
        let things = doc.things();
        if let [n] = things[..] {
            if doc.chosen.len() == 1 {
                at.y += doc.map.thing(n).map_or(0.0, |thing| thing.lift);
            }
        }
        Some(Gizmo {
            at,
            tool: self.tool,
            lifts: !things.is_empty(),
        })
    }

    pub(super) fn frame_map(&mut self) {
        let room = self.room;
        let Some(doc) = self.doc_mut() else {
            return;
        };
        if let Some(view) = &mut doc.view {
            let height = view.look_at.y;
            let all = super::camera::View::of_map(doc.map.min, doc.map.max, height, &room);
            view.look_at = all.look_at;
            view.distance = all.distance;
        }
    }

    pub(super) fn frame_chosen(&mut self) {
        let around = self.around_chosen();
        let Some((middle, radius)) = around else {
            self.frame_map();
            return;
        };
        let room = self.room;
        if let Some(view) = self.doc_mut().and_then(|doc| doc.view.as_mut()) {
            view.frame(middle, radius, &room);
        }
    }

    /// A ball around everything that is chosen.
    fn around_chosen(&self) -> Option<(Vec3, f32)> {
        let (doc, stage) = (self.doc()?, self.stage()?);
        let mut around: Option<(Vec3, Vec3)> = None;
        let mut add = |low: Vec3, high: Vec3| {
            let (a, b) = around.unwrap_or((low, high));
            around = Some((a.min(low), b.max(high)));
        };
        for item in &doc.chosen {
            match item {
                Item::Spawn => {
                    let at = stage.on(doc.map.spawn.at);
                    let far = Vec3::splat(doc.map.spawn.radius);
                    add(at - far, at + far);
                }
                Item::Of(At::Thing(n)) => {
                    if let Some((low, high)) = stage.bounds(*n) {
                        add(low, high);
                    }
                }
                Item::Of(at) => {
                    let Some(entry) = doc.map.entry(*at) else {
                        continue;
                    };
                    let outline = shapes::outline_of(&entry);
                    for at in &outline {
                        let at = stage.on(*at);
                        add(at, at);
                    }
                    if outline.is_empty() {
                        if let Some(at) = overlay::place_of(stage, &entry) {
                            let at = stage.on(at);
                            add(at - Vec3::splat(2.0), at + Vec3::splat(2.0));
                        }
                    }
                }
            }
        }
        let (low, high) = around?;
        Some(((low + high) * 0.5, (high - low).length() * 0.5))
    }

    /// The middle of the window.
    pub(super) fn viewport(&mut self, ui: &mut Ui) {
        let rect = ui.available_rect_before_wrap();
        let window = ui.ctx().content_rect();
        self.room = crate::effects::Room {
            window: [window.width(), window.height()],
            free: [rect.left(), rect.top(), rect.right(), rect.bottom()],
        };
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        #[cfg(test)]
        ui.ctx()
            .data_mut(|data| data.insert_temp(egui::Id::unique(("map", "view")), rect));
        if self.walk.is_some() {
            self.walk_on(ui, &response, rect);
            return;
        }
        let mouse = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|_| response.contains_pointer() || response.dragged() || self.drag.is_some());
        self.steer(ui, &response, mouse);
        self.look_from_here();

        let painter = ui.painter_at(rect);
        let lens = self.lens;
        let mouse = mouse.map(at);
        if self.script.is_none() {
            self.pointer = mouse.and_then(|mouse| {
                let ray = lens.ray(mouse);
                self.stage()?.ground_under(&ray)
            });
        }
        self.drop_component(ui, &response);
        let icons = assets::laps::timed("overlays", || self.overlays(&painter, &lens, rect));
        if self.script.is_none() || self.hover == Hover::default() {
            self.hover = Hover::default();
            if let Some(mouse) = mouse.filter(|_| response.contains_pointer()) {
                self.hover = self.over(&lens, &icons, mouse);
            }
        }
        if self.brushes.mode.is_some() {
            self.hover = Hover::default();
            self.brush(ui, &response, &lens, mouse);
        } else {
            self.pull(ui, &response, &lens, &icons);
        }
        self.messages(ui, &painter, rect);
    }

    /// The camera of this frame.
    pub(super) fn look_from_here(&mut self) {
        let room = self.room;
        let Some(index) = self.index() else {
            return;
        };
        let stage = self.stages.get(&self.open);
        if let Some(view) = &mut self.store.docs[index].view {
            if let Some(stage) = stage {
                view.stay_above(|x, z| stage.height(x, z));
            }
            self.lens = Lens::new(view.camera(&room), &room);
        }
    }

    /// Turning, moving and flying.
    fn steer(&mut self, ui: &Ui, response: &egui::Response, mouse: Option<egui::Pos2>) {
        let orbits = matches!(self.drag, Some(Drag::Orbit));
        let seconds = ui.input(|i| i.stable_dt).min(0.1);
        let by = response.drag_delta();
        let by = Vec2::new(by.x, by.y);
        let (lens, height) = (self.lens, self.room.window[1]);
        let towards = mouse.and_then(|mouse| self.stage()?.ground_under(&lens.ray(at(mouse))));
        let Some(view) = self.doc_mut().and_then(|doc| doc.view.as_mut()) else {
            return;
        };
        if orbits {
            view.orbit(by);
        }
        if response.dragged_by(PointerButton::Secondary) {
            view.look(by);
        }
        if response.dragged_by(PointerButton::Middle) {
            view.pan(by, height);
        }
        let held = response.is_pointer_button_down_on()
            && ui.input(|i| i.pointer.button_down(PointerButton::Secondary));
        if held && !ui.ctx().egui_wants_keyboard_input() {
            let (way, hurry) = ui.input(|i| {
                let axis = |plus, minus| {
                    f32::from(i8::from(i.key_down(plus)) - i8::from(i.key_down(minus)))
                };
                let way = Vec3::new(
                    axis(egui::Key::D, egui::Key::A),
                    axis(egui::Key::E, egui::Key::Q),
                    axis(egui::Key::W, egui::Key::S),
                );
                (way, i.modifiers.shift)
            });
            if way != Vec3::ZERO {
                view.fly(way, seconds, hurry);
                ui.ctx().request_repaint();
            }
        }
        if response.contains_pointer() {
            let scrolled = ui.input(|i| i.smooth_scroll_delta().y);
            if scrolled != 0.0 {
                view.zoom(scrolled, towards);
            }
        }
    }

    /// Draws what is over the scene. Where the signs are.
    fn overlays(&mut self, painter: &egui::Painter, lens: &Lens, rect: Rect) -> Vec<Icon> {
        let Some((doc, stage)) = self.doc().zip(self.stage()) else {
            return Vec::new();
        };
        let mut lines = Lines::new(lens, rect.expand(20.0));
        let mut show = self.show;
        // What is looked for has to be seen.
        show.spots |= self.is_picking();
        let view = overlay::View {
            store: &self.store,
            map: &doc.map,
            stage,
            show: &show,
            chosen: &doc.chosen,
            walkers: self.store.walkers(doc.key()),
            folk: if self.lower == super::Lower::Days {
                self.folk()
            } else {
                Vec::new()
            },
            grid: self.snap.grid,
        };
        let icons = view.draw(&mut lines);
        #[cfg(test)]
        for icon in &icons {
            let at = Rect::from_center_size(pos2(icon.at.x, icon.at.y), egui::Vec2::ZERO);
            let id = egui::Id::unique(("sign", format!("{:?}", icon.item).as_str()));
            painter.ctx().data_mut(|data| data.insert_temp(id, at));
        }
        // The same object twice: once for the ground, once for its place in the window.
        let on_ground = std::mem::replace(&mut lines, Lines::new(lens, rect));
        on_ground.paint(painter);
        let hover = self.hover.icon;
        view.signs(painter, &lines, &icons, hover);
        let one = self.single().filter(|_| self.brushes.mode.is_none());
        if let Some((_, entry)) = &one {
            let active = match &self.drag {
                Some(Drag::Grip { grip, .. }) => Some(*grip),
                _ => self.hover.grip,
            };
            overlay::grips(painter, &lines, stage, entry, active, doc.point);
        }
        if let Some(gizmo) = self.gizmo() {
            let active = match &self.drag {
                Some(Drag::Handle { hold, .. }) => Some(hold.handle),
                _ => self.hover.handle,
            };
            gizmo.draw(painter, lens, active);
        }
        icons
    }

    fn over(&self, lens: &Lens, icons: &[Icon], mouse: Vec2) -> Hover {
        let handle = self.gizmo().and_then(|gizmo| gizmo.hit(lens, mouse));
        let grip = self
            .single()
            .zip(self.stage())
            .and_then(|((_, entry), stage)| {
                let grips = shapes::grips(&entry).into_iter().filter_map(|(grip, at)| {
                    let at = lens.on_window(stage.on(at))?;
                    let away = at.distance(mouse);
                    (away < GRIP).then_some((grip, away))
                });
                grips
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(grip, _)| grip)
            });
        Hover {
            // The squares lie over the arrows.
            handle: handle.filter(|_| grip.is_none()),
            grip,
            icon: nearest_icon(icons, mouse).filter(|_| handle.is_none() && grip.is_none()),
        }
    }

    /// What the brush that is on does, and why it does nothing here.
    fn brush_work(&self, turned: bool) -> Result<Work, &'static str> {
        let (Some(doc), Some(mode)) = (self.doc(), self.brushes.mode) else {
            return Err("");
        };
        match mode {
            Mode::Paint if doc.ground.painted.is_none() => {
                Err("The ground of this map is not painted yet.")
            }
            Mode::Shape if doc.ground.terrain.is_none() => Err("This map has no heights."),
            Mode::Paint => Ok(Work::Paint(self.brushes.paint)),
            Mode::Shape => {
                let shape = self.brushes.shape;
                let shape = if turned { shape.turned() } else { shape };
                Ok(Work::Shape(shape, self.brushes.level.unwrap_or(f32::NAN)))
            }
        }
    }

    /// A brush is on: the left button goes over the ground with it.
    fn brush(&mut self, ui: &Ui, response: &egui::Response, lens: &Lens, mouse: Option<Vec2>) {
        let (modifiers, pressed, down, seconds) = ui.input(|i| {
            let down = i.pointer.button_down(PointerButton::Primary);
            let pressed = i.pointer.button_pressed(PointerButton::Primary);
            (i.modifiers, pressed, down, i.stable_dt.min(0.1))
        });
        let held = down && response.is_pointer_button_down_on();
        // Scripts hold a brush without a button.
        if !held && self.drag.is_some() && self.script.is_none() {
            self.finish_change();
        }
        if held && pressed && self.drag.is_none() {
            let place = mouse.and_then(|mouse| self.stage()?.ground_under(&lens.ray(mouse)));
            if modifiers.alt {
                self.drag = Some(Drag::Orbit);
            } else if let Some(at) = place {
                self.begin_stroke(at, modifiers.shift);
            }
        }
        if let Some(Drag::Brush(stroke)) = &self.drag {
            let at = mouse.and_then(|mouse| {
                let ray = lens.ray(mouse);
                let far = scenery::raycast::ground(&ray, 1500.0, |x, z| stroke.height(x, z))?;
                Some(ray.at(far))
            });
            if let Some(at) = at.filter(|at| at.is_finite()) {
                self.stroke_to([at.x, at.z], seconds);
            }
            // It goes on while the mouse stands still.
            ui.ctx().request_repaint();
        }
        self.brush_ring(&ui.painter_at(response.rect), lens);
    }

    pub(super) fn begin_stroke(&mut self, at: Vec3, turned: bool) {
        let work = match self.brush_work(turned) {
            Ok(work) => work,
            Err(why) => {
                why.clone_into(&mut self.note);
                return;
            }
        };
        let height = self.seen_height(at.x, at.z);
        let work = match work {
            Work::Shape(Shape::Flatten, _) if turned => {
                self.brushes.level = Some(tidy(height));
                self.note = format!("Flattens to {height:.2} m.");
                // Nothing more until the button is up.
                self.drag = Some(Drag::Frame {
                    from: Vec2::ZERO,
                    add: true,
                });
                return;
            }
            Work::Shape(shape, level) if level.is_nan() => Work::Shape(shape, height),
            work => work,
        };
        self.gestures += 1;
        let tag = self.gestures;
        let Some(tip) = self.brushes.tip().copied() else {
            return;
        };
        let stroke = self.doc().and_then(|doc| {
            let ground = doc.map.terrain.as_ref()?;
            Stroke::begin(tag, work, tip, &doc.ground, [ground.low, ground.high])
        });
        self.drag = stroke.map(|stroke| Drag::Brush(Box::new(stroke)));
    }

    pub(super) fn stroke_to(&mut self, to: Place, seconds: f32) {
        let Some(Drag::Brush(stroke)) = &mut self.drag else {
            return;
        };
        assets::laps::timed("brush", || stroke.go(to, seconds));
        let (tag, now) = (stroke.tag, stroke.now.clone());
        if let Some(doc) = self.doc_mut() {
            doc.paint(tag, now);
        }
    }

    /// Of the ground as it is drawn.
    fn seen_height(&self, x: f32, z: f32) -> f32 {
        let painted = self.doc().and_then(|doc| doc.ground.painted.as_ref());
        match painted {
            Some(painted) => painted.ground.height_at(x, z),
            None => self.stage().map_or(0.0, |stage| stage.height(x, z)),
        }
    }

    /// The edge of the brush, and with a soft one also where it begins to fade.
    fn brush_ring(&mut self, painter: &egui::Painter, lens: &Lens) {
        let is_shape = self.brushes.mode == Some(Mode::Shape);
        let Some((tip, at)) = self.brushes.tip().copied().zip(self.pointer) else {
            return;
        };
        let mut lines = Lines::new(lens, painter.clip_rect());
        let mut ring = |radius: f32, width: f32, color: Color32| {
            let around = shapes::circle([at.x, at.z], radius);
            let around = around.iter().map(|[x, z]| {
                let height = self.seen_height(*x, *z);
                Vec3::new(*x, height + 0.04, *z)
            });
            let around: Vec<Vec3> = around.collect();
            // Dark below light: it is seen on stones and on grass.
            lines.path(&around, width + 2.0, Color32::from_black_alpha(130));
            lines.path(&around, width, color);
        };
        ring(tip.radius, 2.0, Color32::WHITE);
        let inner = tip.radius * (1.0 - tip.softness);
        if is_shape && tip.softness > 0.02 && inner > 0.1 {
            ring(inner, 1.0, Color32::from_white_alpha(150));
        }
        lines.paint(painter);
    }

    /// Clicks, and what is held.
    fn pull(&mut self, ui: &Ui, response: &egui::Response, lens: &Lens, icons: &[Icon]) {
        let modifiers = ui.input(|i| i.modifiers);
        let mouse = response.interact_pointer_pos().map(at);
        if response.drag_started_by(PointerButton::Primary) {
            let origin = ui.input(|i| i.pointer.press_origin()).map(at);
            if let Some(from) = origin.or(mouse) {
                self.take(lens, icons, from, modifiers);
            }
        }
        if let Some(mouse) = mouse.filter(|_| response.dragged_by(PointerButton::Primary)) {
            self.drag_to(lens, mouse, modifiers.command);
            if let Some(Drag::Frame { from, .. }) = &self.drag {
                let frame = Rect::from_two_pos(pos2(from.x, from.y), pos2(mouse.x, mouse.y));
                let painter = ui.painter_at(response.rect);
                painter.rect(
                    frame,
                    0.0,
                    CHOSEN.gamma_multiply(0.14),
                    egui::Stroke::new(1.5, CHOSEN),
                    egui::StrokeKind::Inside,
                );
            }
        }
        if response.drag_stopped_by(PointerButton::Primary) {
            if let (Some(Drag::Frame { from, add }), Some(mouse)) = (&self.drag, mouse) {
                let (from, add) = (*from, *add);
                self.choose_in(lens, icons, from, mouse, add);
            }
            self.finish_change();
        }
        if response.double_clicked_by(PointerButton::Primary) {
            if let Some(mouse) = mouse {
                self.enter_group(lens, mouse);
            }
        } else if response.clicked_by(PointerButton::Primary) {
            if let Some(mouse) = mouse {
                self.click(lens, icons, mouse, modifiers);
            }
        }
    }

    /// What is taken hold of where the button went down.
    fn take(&mut self, lens: &Lens, icons: &[Icon], from: Vec2, modifiers: egui::Modifiers) {
        self.gestures += 1;
        let tag = self.gestures;
        if modifiers.alt {
            self.drag = Some(Drag::Orbit);
            return;
        }
        let over = self.over(lens, icons, from);
        if let (Some(grip), Some((at, _))) = (over.grip, self.single()) {
            let item = Item::Of(at);
            self.drag = Some(Drag::Grip { item, grip, tag });
            if let Some(doc) = self.doc_mut() {
                doc.point = match grip {
                    Grip::Point(i) => Some(i),
                    Grip::Between(i) => Some(i + 1),
                    _ => None,
                };
            }
            return;
        }
        if let (Some(handle), Some(gizmo)) = (over.handle, self.gizmo()) {
            let yaw = match self.doc().map(|doc| &doc.chosen[..]) {
                Some([Item::Of(at)]) => {
                    let entry = self.doc().and_then(|doc| doc.map.entry(*at));
                    entry.as_ref().and_then(shapes::yaw_of)
                }
                _ => None,
            };
            self.drag = Some(Drag::Handle {
                hold: gizmo.hold(handle, lens, from),
                yaw,
                middle: [gizmo.at.x, gizmo.at.z],
                tag,
            });
            return;
        }
        // A sign is pulled over the ground without looking for its arrows.
        if let Some(item) = over.icon {
            if let Some(doc) = self.doc_mut() {
                if !doc.chosen.contains(&item) {
                    doc.choose(vec![item]);
                }
            }
            if let Some(gizmo) = self.gizmo() {
                self.drag = Some(Drag::Handle {
                    hold: gizmo.hold(Handle::Ground, lens, from),
                    yaw: None,
                    middle: [gizmo.at.x, gizmo.at.z],
                    tag,
                });
            }
            return;
        }
        self.drag = Some(Drag::Frame {
            from,
            add: modifiers.shift || modifiers.command,
        });
    }

    fn drag_to(&mut self, lens: &Lens, mouse: Vec2, free: bool) {
        let mut snap = self.snap;
        snap.on &= !free;
        let ground = self
            .stage()
            .and_then(|stage| stage.ground_under(&lens.ray(mouse)));
        let Some(index) = self.index() else {
            return;
        };
        match &self.drag {
            Some(Drag::Handle {
                hold,
                yaw,
                middle,
                tag,
            }) => {
                let Some(pulled) = hold.pulled(lens, mouse, &snap, *yaw) else {
                    return;
                };
                let doc = &mut self.store.docs[index];
                let chosen = doc.chosen.clone();
                let middle = *middle;
                doc.since_start(*tag, |map| {
                    shapes::change(map, &chosen, |entry| pull_entry(entry, middle, pulled))
                });
                self.note = said(pulled);
            }
            Some(Drag::Grip { item, grip, tag }) => {
                let Some(ground) = ground else {
                    return;
                };
                let to = snap.place([ground.x, ground.z]);
                let (item, grip) = (*item, *grip);
                self.store.docs[index].since_start(*tag, |map| {
                    shapes::change(map, &[item], |entry| shapes::pull(entry, grip, to))
                });
            }
            _ => {}
        }
    }

    /// The entry or the thing at a place of the window.
    fn at(&self, lens: &Lens, icons: &[Icon], mouse: Vec2) -> Option<Item> {
        if let Some(item) = nearest_icon(icons, mouse) {
            return Some(item);
        }
        let hit = self.stage()?.hit(&lens.ray(mouse))?;
        Some(Item::Of(At::Thing(hit.thing)))
    }

    pub(super) fn click(
        &mut self,
        lens: &Lens,
        icons: &[Icon],
        mouse: Vec2,
        modifiers: egui::Modifiers,
    ) {
        if self.is_picking() {
            self.picked(nearest_icon(icons, mouse));
            return;
        }
        // A corner of the chosen area.
        if let Some(Grip::Point(i)) = self.over(lens, icons, mouse).grip {
            if let Some(doc) = self.doc_mut() {
                doc.point = Some(i);
            }
            return;
        }
        let found = self.at(lens, icons, mouse);
        let Some(doc) = self.doc_mut() else {
            return;
        };
        let items = match found {
            Some(Item::Of(At::Thing(n))) => {
                // Out as far as that lies in the same group.
                let around = doc
                    .map
                    .groups_around(doc.map.thing(n).and_then(|t| t.group));
                let inside = doc.map.groups_around(doc.inside).into_iter();
                doc.inside = inside.into_iter().find(|group| around.contains(group));
                acts::with_group(&doc.map, n, doc.inside)
            }
            Some(item) => vec![item],
            None => {
                if !modifiers.shift && !modifiers.command {
                    doc.inside = None;
                    doc.choose(Vec::new());
                }
                return;
            }
        };
        self.tree.reveal = items.first().copied();
        self.choose(items, modifiers);
    }

    /// Chooses these alone, or with Shift besides the others, or with Ctrl one way or the
    /// other.
    pub(super) fn choose(&mut self, items: Vec<Item>, modifiers: egui::Modifiers) {
        let Some(doc) = self.doc_mut() else {
            return;
        };
        let mut chosen = doc.chosen.clone();
        if modifiers.command && items.iter().all(|item| chosen.contains(item)) {
            chosen.retain(|item| !items.contains(item));
        } else if modifiers.command || modifiers.shift {
            for item in items {
                if !chosen.contains(&item) {
                    chosen.push(item);
                }
            }
        } else {
            chosen = items;
        }
        doc.choose(chosen);
    }

    fn enter_group(&mut self, lens: &Lens, mouse: Vec2) {
        let hit = self.stage().and_then(|stage| stage.hit(&lens.ray(mouse)));
        let Some((hit, doc)) = hit.zip(self.doc_mut()) else {
            return;
        };
        if let Some(group) = doc.map.whole(hit.thing, doc.inside) {
            doc.inside = Some(group);
            doc.choose(acts::with_group(&doc.map, hit.thing, doc.inside));
            self.note = "Inside of the group. Esc goes out again.".to_owned();
        }
    }

    /// Everything whose middle is in a frame.
    fn choose_in(&mut self, lens: &Lens, icons: &[Icon], from: Vec2, to: Vec2, add: bool) {
        let frame = Rect::from_two_pos(pos2(from.x, from.y), pos2(to.x, to.y));
        let inside = |at: Vec2| frame.contains(pos2(at.x, at.y));
        let Some((doc, stage)) = self.doc().zip(self.stage()) else {
            return;
        };
        let mut items = if add { doc.chosen.clone() } else { Vec::new() };
        let mut known: std::collections::HashSet<Item> = items.iter().copied().collect();
        for (n, middle, _) in stage.balls() {
            if doc.map.thing(n).is_none() || !lens.on_window(middle).is_some_and(inside) {
                continue;
            }
            if known.contains(&Item::Of(At::Thing(n))) {
                continue;
            }
            for item in acts::with_group(&doc.map, n, doc.inside) {
                if known.insert(item) {
                    items.push(item);
                }
            }
        }
        for icon in icons.iter().filter(|icon| inside(icon.at)) {
            if known.insert(icon.item) {
                items.push(icon.item);
            }
        }
        if let Some(doc) = self.doc_mut() {
            doc.choose(items);
        }
    }

    /// A component from the list is held over the scene, or let go.
    fn drop_component(&mut self, ui: &Ui, response: &egui::Response) {
        if self.script.is_some() && self.ghost.is_some() {
            return;
        }
        let held = egui::DragAndDrop::payload::<InstanceDrag>(ui.ctx());
        let Some(InstanceDrag(id)) = held.as_deref().copied() else {
            self.ghost = None;
            return;
        };
        let place = self.pointer.filter(|_| response.contains_pointer());
        let Some(place) = place else {
            self.ghost = None;
            return;
        };
        let snap = !ui.input(|i| i.modifiers.command);
        self.hold_over(id, [place.x, place.z], snap);
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        if ui.input(|i| i.pointer.any_released()) {
            egui::DragAndDrop::clear_payload(ui.ctx());
            if let Some(thing) = self.ghost.take() {
                self.place(thing);
            }
        }
    }

    pub(super) fn hold_over(&mut self, id: ids::AssetId, at: Place, snapped: bool) {
        let mut snap = self.snap;
        snap.on &= snapped;
        self.ghost = acts::instance(&self.store, id, snap.place(at), 0.0);
    }

    /// What is said over the scene.
    pub(super) fn messages(&self, ui: &Ui, painter: &egui::Painter, rect: Rect) {
        let say = |lines: &[(&str, f32)]| {
            let mut at = rect.center() - vec2(0.0, 14.0);
            let around = Rect::from_center_size(rect.center(), vec2(620.0, 84.0));
            painter.rect_filled(around, 8.0, Color32::from_black_alpha(190));
            for (text, size) in lines {
                let font = FontId::proportional(*size);
                let color = Color32::from_gray(230);
                painter.text(at, Align2::CENTER_CENTER, text, font, color);
                at.y += 28.0;
            }
        };
        let problem = self.stage().and_then(|stage| stage.problem.as_ref());
        if let Some(problem) = problem {
            say(&[("The scene cannot be drawn", 18.0), (problem, 13.0)]);
        } else if let Some(progress) = self.loading() {
            self.loading_panel(painter, rect, progress);
            ui.ctx().request_repaint();
        }
        let inside = self.doc().and_then(|doc| doc.inside);
        if inside.is_some() && self.walk.is_none() {
            let text = "Inside of a group.  Esc goes out.";
            let at = Vec2::new(rect.left() + 14.0, rect.top() + 18.0);
            overlay::label(painter, at, text, CHOSEN);
        }
    }

    /// How far the picture of the map is, over what is there of it already.
    fn loading_panel(&self, painter: &egui::Painter, rect: Rect, progress: assets::Progress) {
        let assets::Progress { what, done, of } = progress;
        let size = vec2(300.0, 62.0);
        let top = pos2(rect.center().x, rect.top() + 16.0);
        let panel = Rect::from_min_size(top - vec2(size.x * 0.5, 0.0), size);
        painter.rect_filled(panel, 6.0, Color32::from_black_alpha(200));
        let inner = panel.shrink2(vec2(14.0, 10.0));
        let name = self.doc().map_or("", |doc| doc.map.name.as_str());
        let (light, grey) = (Color32::from_gray(235), Color32::from_gray(170));
        let text = |at, align, text: &str, size, color| {
            painter.text(at, align, text, FontId::proportional(size), color);
        };
        let title = format!("Loading {name}");
        text(inner.left_top(), Align2::LEFT_TOP, &title, 14.0, light);
        let row = inner.top() + 19.0;
        let left = pos2(inner.left(), row);
        text(left, Align2::LEFT_TOP, what, 12.5, grey);
        if of > 0 {
            let count = format!("{done} of {of}");
            let right = pos2(inner.right(), row);
            text(right, Align2::RIGHT_TOP, &count, 12.5, grey);
        }
        let track = Rect::from_min_max(pos2(inner.left(), inner.bottom() - 4.0), inner.max);
        painter.rect_filled(track, 2.0, Color32::from_gray(70));
        if of > 0 {
            let part = (done as f32 / of as f32).clamp(0.0, 1.0);
            let full = track.with_max_x(track.left() + track.width() * part);
            painter.rect_filled(full, 2.0, CHOSEN);
        }
    }

    /// Where a handle is in the window.
    #[cfg(test)]
    pub(super) fn grip(&self, handle: Handle) -> egui::Pos2 {
        let gizmo = self.gizmo().unwrap();
        let near = |x: f32, y: f32| {
            let at = self.lens.on_window(gizmo.at).unwrap() + Vec2::new(x, y);
            (gizmo.hit(&self.lens, at) == Some(handle)).then_some(pos2(at.x, at.y))
        };
        let steps = || (-60..60).map(|i| i as f32 * 2.0);
        let mut all = steps().flat_map(|x| steps().filter_map(move |y| near(x, y)));
        all.next().unwrap()
    }

    /// Where a place on the ground is in the window.
    #[cfg(test)]
    pub(super) fn window_of(&self, at: Place) -> egui::Pos2 {
        let place = self.stage().unwrap().on(at);
        let at = self.lens.on_window(place).unwrap();
        pos2(at.x, at.y)
    }
}

fn pull_entry(entry: &mut Entry, middle: Place, pulled: Pulled) {
    match pulled {
        Pulled::By(by) => shapes::move_entry(entry, by),
        Pulled::Turn(degrees) => shapes::turn_entry(entry, middle, degrees),
        Pulled::Factor(factor) => shapes::scale_entry(entry, middle, factor),
        Pulled::Lift(up) => {
            if let Entry::Thing(thing) = entry {
                thing.lift = tidy(thing.lift + up);
            }
        }
    }
}

fn said(pulled: Pulled) -> String {
    match pulled {
        Pulled::By([x, z]) => format!("Moved by {x:.2} and {z:.2} m"),
        Pulled::Lift(up) => format!("Lifted by {up:.2} m"),
        Pulled::Turn(degrees) => format!("Turned by {:.1}°", tidy_degrees(degrees)),
        Pulled::Factor(factor) => format!("{factor:.2} times as large"),
    }
}
