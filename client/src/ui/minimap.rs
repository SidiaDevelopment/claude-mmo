//! The map around the character: a circle at the right edge of the screen, with north at
//! the top. The picture of the ground is a [`Chart`] of the map; on it is who and what is
//! near, as far as the server tells of it. The window with the whole map shows the same.

use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};

use engine::egui::{
    self, pos2, vec2, Align2, Color32, Painter, Pos2, Rect, Sense, Shape, Stroke, Vec2,
};
use engine::Vec3;
use gamedata::Shape as Ground;
use interface::{Placed, Values};
use protocol::{MapId, Mark};
use scenery::chart::{Chart, MARGIN};

use super::{theme, window, Action, Dock};
use crate::game::entities::{Entity, Kind};
use crate::game::goals::{Goal, Where};
use crate::game::World;
use crate::social::Social;
use crate::view::nameplates::{draw_mark, name_color, STEP};

/// Metres from the middle to the rim, from near to far. Never more than the picture has
/// around the map.
const REACHES: [f32; 4] = [20.0, 30.0, 42.0, MARGIN];
const USUAL: usize = 2;
/// Metres that the window with the whole map shows around it.
const AROUND: f32 = 8.0;
const CORNERS: u32 = 72;
/// Between the picture and the edge of the part.
const RIM: f32 = 5.0;
const INK: Color32 = Color32::from_rgb(24, 20, 14);
const PARTY: Color32 = Color32::from_rgb(110, 235, 120);
/// So close to the mouse, a marker says its name.
const TOUCH: f32 = 9.0;

/// Of a large map there is a second picture with more detail, of so many metres to each side
/// of the player, and another one when the player is so far from its middle.
const NEAR: f32 = 130.0;
const NEAR_OFF: f32 = 50.0;

/// What is kept between frames.
struct Minimap {
    map: Option<MapId>,
    /// Of the whole map.
    picture: Picture,
    /// Of what is near the player, on a large map. The old one stays until the new one is
    /// there.
    near: Picture,
    next: Option<Picture>,
    reach: usize,
    /// When they were worked out, and the goals.
    goals: Option<(f64, Arc<[Goal]>)>,
}

/// Seconds between two looks at where the quests lead.
const GOALS_EVERY: f64 = 0.25;

enum Picture {
    /// A thread works on it.
    Coming(Receiver<Chart>),
    There(Chart, egui::TextureHandle),
    /// It cannot be made; the markers are shown all the same.
    Missing,
}

impl Minimap {
    fn goals(&mut self, world: &World, now: f64) -> Arc<[Goal]> {
        match &self.goals {
            // Not if the clock was set back.
            Some((at, goals)) if (*at..*at + GOALS_EVERY).contains(&now) => goals.clone(),
            _ => {
                let goals: Arc<[Goal]> = world.goals().into();
                self.goals = Some((now, goals.clone()));
                goals
            }
        }
    }

    /// Has the picture of this map made, if it is another one, and takes it when it is done.
    fn follow(&mut self, ctx: &egui::Context, world: &World) {
        if self.map != Some(world.map.id) {
            self.map = Some(world.map.id);
            self.goals = None;
            self.picture = Picture::begin(ctx, world, Chart::of);
            (self.near, self.next) = (Picture::Missing, None);
        }
        self.picture.take(ctx, "minimap");
        if !scenery::is_large(&world.map) {
            return;
        }
        let me = engine::Vec2::new(world.own_drawn.x, world.own_drawn.z);
        let is_near = |at: engine::Vec2| (at - me).abs().max_element() < NEAR_OFF;
        if let Some(next) = &mut self.next {
            next.take(ctx, "minimap near");
            if !matches!(next, Picture::Coming(_)) {
                self.near = self.next.take().unwrap_or(Picture::Missing);
            }
        } else if !matches!(&self.near, Picture::There(chart, _) if is_near(chart.min + chart.size * 0.5))
        {
            let part = move |map: &gamedata::MapDef| Chart::between(map, me - NEAR, me + NEAR);
            self.next = Some(Picture::begin(ctx, world, part));
        }
    }
}

impl Picture {
    /// Has it made on a thread.
    fn begin(
        ctx: &egui::Context,
        world: &World,
        make: impl FnOnce(&gamedata::MapDef) -> Chart + Send + 'static,
    ) -> Self {
        let (done, coming) = channel();
        let (map, ctx) = (world.map.clone(), ctx.clone());
        let work = move || {
            // Nobody waits for it if the map was left meanwhile.
            let _ = done.send(make(&map));
            ctx.request_repaint();
        };
        let thread = std::thread::Builder::new().name("minimap".into());
        match thread.spawn(work) {
            Ok(_) => Self::Coming(coming),
            Err(problem) => {
                tracing::warn!(%problem, "no picture for the minimap");
                Self::Missing
            }
        }
    }

    /// Takes it when it is done.
    fn take(&mut self, ctx: &egui::Context, name: &str) {
        let Self::Coming(coming) = self else {
            return;
        };
        *self = match coming.try_recv() {
            Ok(chart) => {
                let image = egui::ColorImage::from_rgb(chart.pixels, chart.colors.as_flattened());
                let options = egui::TextureOptions::LINEAR;
                let texture = ctx.load_texture(name, image, options);
                Self::There(chart, texture)
            }
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                tracing::warn!("no picture for the minimap");
                Self::Missing
            }
        };
    }
}

/// The same for the minimap and the window, so that a map is worked out once.
fn kept(ctx: &egui::Context) -> Arc<Mutex<Minimap>> {
    let id = egui::Id::unique("minimap state");
    ctx.data_mut(|data| {
        let new = || {
            Arc::new(Mutex::new(Minimap {
                map: None,
                picture: Picture::Missing,
                near: Picture::Missing,
                next: None,
                reach: USUAL,
                goals: None,
            }))
        };
        data.get_temp_mut_or_insert_with(id, new).clone()
    })
}

/// The window with the whole map: the panel `map`.
pub fn window(
    ctx: &egui::Context,
    world: &World,
    social: &Social,
    now: f64,
    actions: &mut Vec<Action>,
) {
    let values = Values::new().text("map.name", &world.map.name);
    let clicked = window::show(ctx, "map", &values, |ui, part| {
        if part.part == "map" {
            whole(ui, world, social, now);
        }
    });
    let script: interface::script::Map = window::script(ctx, "map");
    if script.close.clicked(&clicked) {
        actions.push(Action::Toggle(Dock::Map));
    }
}

fn whole(ui: &mut egui::Ui, world: &World, social: &Social, now: f64) {
    let kept = kept(ui.ctx());
    let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
    kept.follow(ui.ctx(), world);
    let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    let view = View::whole(rect, world.map.min, world.map.max);
    let painter = ui.painter().with_clip_rect(rect);
    ground(&painter, &view, &kept.picture);
    let goals = kept.goals(world, now);
    let markers = draw(&painter, &view, world, social, &goals, now);
    for marker in markers.iter().filter(|m| m.look == Look::Portal) {
        let font = theme::display(painter.ctx(), 18.0);
        let below = marker.at.y < rect.center().y;
        let (off, align) = if below {
            (12.0, Align2::CENTER_TOP)
        } else {
            (-12.0, Align2::CENTER_BOTTOM)
        };
        let at = marker.at + vec2(0.0, off);
        theme::shadowed(&painter, at, align, &marker.name, font, theme::GOLD);
    }
    north(&painter, &view);
    let edge = Stroke::new(1.5, theme::TRIM);
    painter.rect_stroke(rect, 0.0, edge, egui::StrokeKind::Inside);
    hint(response, &view, &markers, &goals);
}

/// Everything that is on the ground. Returns the markers, for their names.
fn draw(
    painter: &Painter,
    view: &View,
    world: &World,
    social: &Social,
    goals: &[Goal],
    now: f64,
) -> Vec<Marker> {
    for area in goals.iter().flat_map(|goal| goal.place.areas()) {
        tint(painter, view, area);
    }
    let markers = markers(world, social, goals, view, now);
    for marker in &markers {
        marker.draw(painter);
    }
    let me = view.center + view.offset(world.own_drawn);
    own_arrow(painter, me, world.me.yaw());
    markers
}

/// Says what is below the mouse.
fn hint(response: egui::Response, view: &View, markers: &[Marker], goals: &[Goal]) {
    let Some(mouse) = response.hover_pos() else {
        return;
    };
    let near = markers.iter().filter(|m| m.at.distance(mouse) <= TOUCH);
    let touched = near.min_by(|a, b| a.at.distance(mouse).total_cmp(&b.at.distance(mouse)));
    let name = touched.map(|marker| marker.name.as_str()).or_else(|| {
        let mouse = view.on_map(mouse)?;
        let is_there = |goal: &&Goal| goal.place.areas().iter().any(|a| a.contains(mouse));
        goals.iter().find(is_there).map(|goal| goal.name.as_str())
    });
    if let Some(name) = name {
        response.on_hover_text_at_pointer(name);
    }
}

pub fn show(ctx: &egui::Context, world: &World, social: &Social, place: &Placed, now: f64) {
    let kept = kept(ctx);
    let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
    kept.follow(ctx, world);

    place.area("minimap").show(ctx, |ui| {
        let (rect, response) = ui.allocate_exact_size(place.rect.size(), Sense::click());
        let view = View {
            center: rect.center(),
            radius: rect.size().min_elem() * 0.5 - RIM,
            middle: world.own_drawn,
            reach: REACHES[kept.reach],
            whole: None,
        };
        let painter = ui.painter();
        let picture = match &kept.near {
            // Only if all that is shown is on it.
            Picture::There(chart, _) if shows(chart, &view) => &kept.near,
            _ => &kept.picture,
        };
        ground(painter, &view, picture);
        north(painter, &view);
        let goals = kept.goals(world, now);
        let markers = draw(painter, &view, world, social, &goals, now);
        rim(painter, &view);

        let mut step = 0;
        if response.contains_pointer() {
            let wheel = ui.input(|input| {
                let turned = |event: &egui::Event| match event {
                    egui::Event::MouseWheel { delta, .. } => Some(delta.y),
                    _ => None,
                };
                input.events.iter().filter_map(turned).sum::<f32>()
            });
            if wheel != 0.0 {
                step = if wheel > 0.0 { -1 } else { 1 };
            }
        }
        for (name, side, by) in [("nearer", -1.0, -1), ("farther", 1.0, 1)] {
            let at = rect.center_bottom() + vec2(side * 15.0, -12.0);
            let button = Rect::from_center_size(at, vec2(26.0, 24.0));
            let id = ui.scope_id().with(name);
            let button_response = ui.interact(button, id, Sense::click());
            theme::slot(painter, button, button_response.hovered(), false);
            let color = if further(kept.reach, by) == kept.reach {
                theme::MUTED
            } else {
                theme::GOLD
            };
            let line = Stroke::new(2.0, color);
            painter.hline(at.x - 5.0..=at.x + 5.0, at.y, line);
            if by < 0 {
                painter.vline(at.x, at.y - 5.0..=at.y + 5.0, line);
            }
            if button_response.clicked() {
                step = by;
            }
        }
        kept.reach = further(kept.reach, step);

        hint(response, &view, &markers, &goals);
    });
}

fn further(reach: usize, step: isize) -> usize {
    reach.saturating_add_signed(step).min(REACHES.len() - 1)
}

/// Which part of the map is shown, and where on the screen.
struct View {
    center: Pos2,
    radius: f32,
    /// The place on the map in the middle.
    middle: Vec3,
    /// Metres from there to the rim.
    reach: f32,
    /// The rectangle that shows the whole map. None: it is a circle.
    whole: Option<Rect>,
}

impl View {
    /// As large as the map with some ground around it fits into a rectangle.
    fn whole(rect: Rect, min: [f32; 2], max: [f32; 2]) -> Self {
        let size = |i: usize| max[i] - min[i] + 2.0 * AROUND;
        let scale = (rect.width() / size(0)).min(rect.height() / size(1));
        let radius = rect.size().max_elem() * 0.5;
        let middle = |i: usize| (min[i] + max[i]) * 0.5;
        Self {
            center: rect.center(),
            radius,
            middle: Vec3::new(middle(0), 0.0, middle(1)),
            reach: radius / scale,
            whole: Some(rect),
        }
    }

    /// Whether something of this size is shown in full.
    fn shows(&self, at: Pos2, size: f32) -> bool {
        match self.whole {
            Some(rect) => rect.shrink(size * 0.5).contains(at),
            None => at.distance(self.center) <= self.radius - size * 0.5,
        }
    }

    /// From where to where the map is on a line across the screen.
    fn width_at(&self, y: f32) -> (f32, f32) {
        if let Some(rect) = self.whole {
            return (rect.left(), rect.right());
        }
        let half = half_width(self.radius, y - self.center.y);
        (self.center.x - half, self.center.x + half)
    }

    /// From the middle, on the screen. North (-Z) is up, east (+X) to the right.
    fn offset(&self, at: Vec3) -> Vec2 {
        vec2(at.x - self.middle.x, at.z - self.middle.z) * (self.radius / self.reach)
    }

    /// The place on the map, [x, z], below a point of the screen.
    fn on_map(&self, at: Pos2) -> Option<[f32; 2]> {
        let offset = (at - self.center) * (self.reach / self.radius);
        self.shows(at, 0.0)
            .then_some([self.middle.x + offset.x, self.middle.z + offset.y])
    }

    /// None if it is farther away than the rim.
    fn place(&self, at: Vec3, size: f32) -> Option<Pos2> {
        let at = self.center + self.offset(at);
        self.shows(at, size).then_some(at)
    }

    /// At the rim, in its direction, if it is farther away.
    fn place_or_rim(&self, at: Vec3, size: f32) -> Pos2 {
        let offset = self.offset(at);
        if let Some(rect) = self.whole {
            return rect.shrink(size * 0.5).clamp(self.center + offset);
        }
        let most = self.radius - size * 0.5;
        self.center + offset * (most / offset.length().max(most))
    }
}

/// Whether all that is in this view is on a picture.
fn shows(chart: &Chart, view: &View) -> bool {
    let middle = engine::Vec2::new(view.middle.x, view.middle.z);
    (middle - view.reach).cmpge(chart.min).all()
        && (middle + view.reach).cmple(chart.min + chart.size).all()
}

fn ground(painter: &Painter, view: &View, picture: &Picture) {
    match view.whole {
        Some(rect) => painter.rect_filled(rect, 0.0, INK),
        None => painter.circle_filled(view.center, view.radius + RIM, INK),
    };
    let Picture::There(chart, texture) = picture else {
        return;
    };
    if let Some(rect) = view.whole {
        let corner = |way: Vec2| {
            let off = way * view.reach / view.radius;
            let at = engine::Vec2::new(view.middle.x + off.x, view.middle.z + off.y);
            let part = chart.part(at);
            pos2(part.x, part.y)
        };
        let (from, to) = (rect.min - view.center, rect.max - view.center);
        let shown = Rect::from_min_max(corner(from), corner(to));
        painter.image(texture.id(), rect, shown, Color32::WHITE);
        return;
    }
    let mut mesh = egui::Mesh::with_texture(texture.id());
    let mut corner = |way: Vec2| {
        let at = engine::Vec2::new(
            view.middle.x + way.x * view.reach,
            view.middle.z + way.y * view.reach,
        );
        let part = chart.part(at);
        mesh.vertices.push(egui::epaint::Vertex {
            pos: view.center + way * view.radius,
            uv: pos2(part.x, part.y),
            color: Color32::WHITE,
        });
    };
    corner(Vec2::ZERO);
    for i in 0..CORNERS {
        let (sin, cos) = (i as f32 / CORNERS as f32 * std::f32::consts::TAU).sin_cos();
        corner(vec2(sin, cos));
    }
    for i in 0..CORNERS {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % CORNERS);
    }
    painter.add(Shape::mesh(mesh));
}

/// Colours the part of an area that is shown.
fn tint(painter: &Painter, view: &View, area: &Ground) {
    // In stripes, because an area can have any shape.
    const STRIPE: f32 = 1.5;
    let on_screen = |[x, z]: [f32; 2]| view.center + view.offset(Vec3::new(x, view.middle.y, z));
    let mut mesh = egui::Mesh::default();
    let color = STEP.gamma_multiply(0.28);
    for i in 0..(2.0 * view.radius / STRIPE) as usize {
        let top = view.center.y - view.radius + i as f32 * STRIPE;
        let y = top + STRIPE * 0.5;
        let (left, right) = view.width_at(y);
        for (from, to) in crossings(area, y, &on_screen, view.radius / view.reach) {
            let (from, to) = (from.max(left), to.min(right));
            if from < to {
                let stripe = Rect::from_min_max(pos2(from, top), pos2(to, top + STRIPE));
                mesh.add_colored_rect(stripe, color);
            }
        }
    }
    painter.add(Shape::mesh(mesh));
    let line = Stroke::new(1.5, STEP);
    let border = outline(area);
    for (a, b) in border.iter().zip(border.iter().cycle().skip(1)) {
        let ends = [on_screen(*a), on_screen(*b)];
        // In short pieces, so that it ends at the rim.
        let parts = (ends[0].distance(ends[1]) / 3.0).ceil().max(1.0) as usize;
        let at = |part: usize| ends[0].lerp(ends[1], part as f32 / parts as f32);
        for part in 0..parts {
            let piece = [at(part), at(part + 1)];
            if piece.iter().all(|p| view.shows(*p, 0.0)) {
                painter.line_segment(piece, line);
            }
        }
    }
}

/// Of a circle, so far above or below its middle.
fn half_width(radius: f32, off: f32) -> f32 {
    (radius * radius - off * off).max(0.0).sqrt()
}

/// From where to where a line across the screen is in an area.
fn crossings(
    area: &Ground,
    y: f32,
    on_screen: &impl Fn([f32; 2]) -> Pos2,
    scale: f32,
) -> Vec<(f32, f32)> {
    match area {
        Ground::Circle { center, radius } => {
            let middle = on_screen(*center);
            let half = half_width(radius * scale, y - middle.y);
            vec![(middle.x - half, middle.x + half)]
        }
        Ground::Polygon(corners) => {
            let corners: Vec<Pos2> = corners.iter().map(|c| on_screen(*c)).collect();
            let sides = corners.iter().zip(corners.iter().cycle().skip(1));
            let crossed = sides.filter(|(a, b)| (a.y > y) != (b.y > y));
            let mut at: Vec<f32> = crossed
                .map(|(a, b)| a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y))
                .collect();
            at.sort_unstable_by(f32::total_cmp);
            at.as_chunks()
                .0
                .iter()
                .map(|[from, to]| (*from, *to))
                .collect()
        }
    }
}

fn outline(area: &Ground) -> Vec<[f32; 2]> {
    match area {
        Ground::Circle { center, radius } => {
            let corner = |i| {
                let (sin, cos) = (i as f32 / CORNERS as f32 * std::f32::consts::TAU).sin_cos();
                [center[0] + sin * radius, center[1] + cos * radius]
            };
            (0..CORNERS).map(corner).collect()
        }
        Ground::Polygon(corners) => corners.clone(),
    }
}

fn rim(painter: &Painter, view: &View) {
    let ring = |radius, width, color| {
        painter.circle_stroke(view.center, radius, Stroke::new(width, color));
    };
    ring(view.radius + 1.0, 4.0, INK);
    ring(view.radius + 2.0, 2.5, theme::TRIM);
    ring(view.radius + 3.5, 1.0, theme::TRIM_LIGHT);
}

fn north(painter: &Painter, view: &View) {
    let top = view.whole.map_or(view.radius, |rect| rect.height() * 0.5);
    let at = view.center - vec2(0.0, top - 9.0);
    let font = theme::display(painter.ctx(), 16.0);
    theme::shadowed(painter, at, Align2::CENTER_CENTER, "N", font, theme::GOLD);
}

/// The character, pointing where it looks.
fn own_arrow(painter: &Painter, at: Pos2, yaw: f32) {
    // Yaw 0 looks along +Z, which is down here, and 90 degrees along +X.
    let ahead = vec2(yaw.sin(), yaw.cos());
    let side = ahead.rot90();
    // The same shape twice, the larger one as the edge. Each half is convex.
    for (tip, back, wide, notch, color) in [
        (14.0, 11.0, 10.0, 6.5, INK),
        (10.0, 7.5, 6.5, 3.5, Color32::WHITE),
    ] {
        for wing in [side, -side] {
            let corners = vec![
                at + ahead * tip,
                at - ahead * back + wing * wide,
                at - ahead * notch,
            ];
            painter.add(Shape::convex_polygon(corners, color, Stroke::NONE));
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Marker {
    at: Pos2,
    look: Look,
    name: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Look {
    Dot(f32, Color32),
    /// A ring, as the portal is one.
    Portal,
    /// As above the head of somebody.
    Mark(Mark),
}

impl Marker {
    fn draw(&self, painter: &Painter) {
        match self.look {
            Look::Dot(radius, color) => {
                painter.circle_filled(self.at, radius + 1.5, INK);
                painter.circle_filled(self.at, radius, color);
            }
            Look::Portal => {
                let ring = |width, color| {
                    painter.circle_stroke(self.at, 5.5, Stroke::new(width, color));
                };
                ring(6.0, INK);
                ring(3.0, theme::PORTAL_NAME);
            }
            Look::Mark(mark) => draw_mark(painter, self.at, 17.0, mark),
        }
    }
}

/// Those that matter most are drawn last, on top.
fn markers(world: &World, social: &Social, goals: &[Goal], view: &View, now: f64) -> Vec<Marker> {
    let mut markers = Vec::new();
    // Portals and what is of use for a quest are known however far away they are.
    for portal in &world.map.portal {
        let [x, z] = portal.center;
        let at = view.place_or_rim(Vec3::new(x, 0.0, z), 14.0);
        let (look, name) = (Look::Portal, portal.name.clone());
        markers.push((0, Marker { at, look, name }));
    }
    for object in world.useful_objects() {
        let at = view.place_or_rim(world.place_of(object), 20.0);
        let (look, name) = (Look::Mark(Mark::Step), object.name.clone());
        markers.push((5, Marker { at, look, name }));
    }
    for goal in goals {
        let at = match &goal.place {
            Where::Point(at) => Some(*at),
            // An area that is seen needs no mark; else one shows the way to the nearest.
            Where::Areas(_) if view.whole.is_some() => None,
            Where::Areas(areas) => {
                let me = [view.middle.x, view.middle.z];
                let nearest = areas.iter().map(|area| nearest(area, me));
                let far = |[x, z]: [f32; 2]| (x - me[0]).hypot(z - me[1]);
                let nearest = nearest.min_by(|a, b| far(*a).total_cmp(&far(*b)));
                nearest.filter(|at| far(*at) > view.reach * 0.95)
            }
        };
        markers.extend(at.map(|[x, z]| {
            let at = view.place_or_rim(Vec3::new(x, 0.0, z), 20.0);
            let (look, name) = (Look::Mark(Mark::Step), goal.name.clone());
            (5, Marker { at, look, name })
        }));
    }
    for (id, entity) in &world.entities {
        let mark = world.mark(*id);
        let Some((order, look)) = look(entity, mark, social) else {
            continue;
        };
        let size = match look {
            Look::Dot(radius, _) => radius * 2.0,
            _ => 20.0,
        };
        let (position, _) = world.drawn(entity, now);
        let at = match look {
            // Somebody with something for a quest is worth a walk.
            Look::Mark(_) => Some(view.place_or_rim(position, size)),
            _ => view.place(position, size),
        };
        let name = entity.name.clone();
        markers.extend(at.map(|at| (order, Marker { at, look, name })));
    }
    markers.sort_by(|(a, one), (b, other)| a.cmp(b).then_with(|| one.name.cmp(&other.name)));
    markers.into_iter().map(|(_, marker)| marker).collect()
}

/// The point of an area that is nearest to a place.
fn nearest(area: &Ground, from: [f32; 2]) -> [f32; 2] {
    if area.contains(from) {
        return from;
    }
    let from = engine::Vec2::from(from);
    match area {
        Ground::Circle { center, radius } => {
            let center = engine::Vec2::from(*center);
            (center + (from - center).normalize_or_zero() * *radius).to_array()
        }
        Ground::Polygon(corners) => {
            let sides = corners.iter().zip(corners.iter().cycle().skip(1));
            let points = sides.map(|(a, b)| {
                let (a, b) = (engine::Vec2::from(*a), engine::Vec2::from(*b));
                let part = (from - a).dot(b - a) / (b - a).length_squared().max(1e-6);
                a.lerp(b, part.clamp(0.0, 1.0))
            });
            let nearest = points.min_by(|a, b| a.distance(from).total_cmp(&b.distance(from)));
            nearest.unwrap_or(from).to_array()
        }
    }
}

/// How somebody is shown, and how far on top.
fn look(entity: &Entity, mark: Mark, social: &Social) -> Option<(u8, Look)> {
    if !matches!(mark, Mark::Nothing | Mark::Talk) {
        return Some((5, Look::Mark(mark)));
    }
    let color = name_color(&entity.kind);
    Some(match entity.kind {
        // The map has them.
        Kind::Portal { .. } => return None,
        Kind::Monster { .. } if entity.dead => return None,
        Kind::Loot { yours: false, .. } => return None,
        Kind::Townsperson { .. } => (1, Look::Dot(2.0, Color32::from_gray(205))),
        Kind::Loot { .. } => (2, Look::Dot(2.5, color)),
        Kind::Npc { .. } => (3, Look::Dot(4.0, theme::GOLD)),
        Kind::Monster { elite: true, .. } => (3, Look::Dot(5.0, theme::ENEMY_HEALTH)),
        Kind::Monster { .. } => (2, Look::Dot(3.5, theme::ENEMY_HEALTH)),
        Kind::Player { .. } if social.is_in_party(&entity.name) => (4, Look::Dot(4.5, PARTY)),
        Kind::Player { .. } => (3, Look::Dot(3.5, color)),
    })
}

#[cfg(test)]
mod tests {
    use protocol::{EntityId, EntityKind, GameEvent};

    use super::*;
    use crate::game::testing::{merchant, shared, spawn, world_on};

    fn view(middle: Vec3) -> View {
        View {
            center: pos2(100.0, 100.0),
            radius: 60.0,
            middle,
            reach: 30.0,
            whole: None,
        }
    }

    #[test]
    fn north_is_up_and_east_to_the_right() {
        let view = view(Vec3::new(5.0, 0.0, 5.0));
        let place = |x, z| view.place(Vec3::new(x, 3.0, z), 0.0);
        assert_eq!(place(5.0, -5.0), Some(pos2(100.0, 80.0)));
        assert_eq!(place(15.0, 5.0), Some(pos2(120.0, 100.0)));
        assert_eq!(place(5.0, -40.0), None);
        let far = view.place_or_rim(Vec3::new(5.0, 0.0, -400.0), 10.0);
        assert!(far.distance(pos2(100.0, 45.0)) < 0.01, "{far}");
    }

    #[test]
    fn the_window_has_every_corner_of_the_map_in_it() {
        let rect = Rect::from_min_size(pos2(50.0, 80.0), vec2(772.0, 794.0));
        for map in ["town", "meadow"] {
            let w = world_on(map);
            let ([west, north], [east, south]) = (w.map.min, w.map.max);
            let view = View::whole(rect, w.map.min, w.map.max);
            for (x, z) in [(west, north), (east, north), (west, south), (east, south)] {
                let at = view.place(Vec3::new(x, 0.0, z), 20.0).expect("it is shown");
                let [back_x, back_z] = view.on_map(at).unwrap();
                assert!((back_x - x).abs() + (back_z - z).abs() < 0.01);
            }
            assert_eq!(view.on_map(pos2(49.0, 100.0)), None);
        }
    }

    #[test]
    fn far_portals_and_quests_are_at_the_rim_and_others_are_not_shown() {
        let mut w = world_on("town");
        w.on_event(merchant(5, 1.0), 0.0);
        let person = shared().people["town"].persons["baker"].id;
        let doing = shared().activities["sell"].id;
        let baker = EntityKind::Townsperson { person, doing };
        w.on_event(spawn(6, 50.0, baker), 0.0);
        let names = |w: &World| {
            let shown = markers(w, &Social::default(), &w.goals(), &view(w.own_drawn), 0.0);
            shown.into_iter().map(|m| m.name).collect::<Vec<_>>()
        };
        let baker = w.entities[&EntityId(6)].name.clone();
        let shown = names(&w);
        assert_eq!(shown.len(), 2, "{shown:?}");
        assert_eq!(shown[0], w.map.portal[0].name);
        assert!(!shown.contains(&baker));
        let marks = vec![(EntityId(6), Mark::New)];
        w.on_event(GameEvent::Marks { marks }, 0.0);
        assert_eq!(names(&w).last(), Some(&baker));
    }

    #[test]
    fn an_area_is_coloured_where_it_is_and_pointed_at_from_afar() {
        // A U, open to the north.
        let corners = [
            [0., 0.],
            [4., 0.],
            [4., 6.],
            [8., 6.],
            [8., 0.],
            [12., 0.],
            [12., 10.],
            [0., 10.],
        ];
        let area = Ground::Polygon(corners.to_vec());
        let same = |[x, z]: [f32; 2]| pos2(x, z);
        assert_eq!(crossings(&area, 3.0, &same, 1.0), [(0., 4.), (8., 12.)]);
        assert_eq!(crossings(&area, 8.0, &same, 1.0), [(0., 12.)]);
        assert!(crossings(&area, 11.0, &same, 1.0).is_empty());
        assert_eq!(nearest(&area, [2.0, 2.0]), [2.0, 2.0], "inside");
        assert_eq!(nearest(&area, [20.0, 5.0]), [12.0, 5.0]);

        let goal = Goal {
            name: "Go there".into(),
            place: Where::Areas(vec![area]),
        };
        let w = world_on("meadow");
        let count = |x| {
            let view = view(Vec3::new(x, 0.0, 5.0));
            let shown = markers(
                &w,
                &Social::default(),
                std::slice::from_ref(&goal),
                &view,
                0.0,
            );
            shown.iter().filter(|m| m.name == goal.name).count()
        };
        assert_eq!((count(30.0), count(80.0)), (0, 1));
    }

    #[test]
    fn the_wheel_and_the_buttons_change_what_is_shown() {
        let ctx = egui::Context::default();
        theme::fonts(&ctx);
        let world = world_on("meadow");
        let place = Placed {
            reference: "minimap".into(),
            part: "minimap".into(),
            rect: Rect::from_min_size(pos2(300.0, 100.0), vec2(250.0, 250.0)),
            anchor: interface::Anchor::TopRight,
        };
        let frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                events,
                ..Default::default()
            };
            let show = |ui: &mut egui::Ui| {
                show(ui.ctx(), &world, &Social::default(), &place, 0.0);
            };
            ctx.run_ui(input, show).textures_delta.clear();
            let id = egui::Id::unique("minimap state");
            let kept: Arc<Mutex<Minimap>> = ctx.data(|data| data.get_temp(id)).unwrap();
            let reach = kept.lock().unwrap().reach;
            reach
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let wheel = |up| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, up),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        };
        let middle = place.rect.center();
        // New areas take some frames to find their size.
        for _ in 0..3 {
            assert_eq!(frame(vec![egui::Event::PointerMoved(middle)]), USUAL);
        }
        assert_eq!(frame(vec![wheel(1.0)]), USUAL - 1);
        assert_eq!(frame(vec![wheel(-1.0)]), USUAL);
        let farther = place.rect.center_bottom() + vec2(15.0, -12.0);
        frame(vec![egui::Event::PointerMoved(farther)]);
        frame(vec![button(farther, true)]);
        assert_eq!(frame(vec![button(farther, false)]), USUAL + 1);
        frame(vec![egui::Event::PointerMoved(pos2(50.0, 50.0))]);
        assert_eq!(frame(vec![wheel(1.0)]), USUAL + 1, "that is the camera's");
    }

    #[test]
    fn the_steps_of_the_zoom_end() {
        assert_eq!(further(0, -1), 0);
        assert_eq!(further(USUAL, 1), USUAL + 1);
        assert_eq!(further(REACHES.len() - 1, 1), REACHES.len() - 1);
    }
}
