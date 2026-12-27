//! What is behind the login and character screens: a slow flight around the
//! map where new characters begin. Until that map is loaded, a picture of it
//! from the last run is shown instead, and the map takes its place softly.

use std::path::PathBuf;
use std::rc::Rc;

use engine::egui::{self, Align2, Color32, FontId};
use engine::{Camera, Context, Vec3};
use gamedata::{GameData, MapDef};
use scenery::grass::GrassOptions;
use scenery::scene::Scenery;

use crate::ui::theme;

/// Radians per second.
const TURN: f64 = 0.03;
/// Where the flight begins. The picture for the next run is taken from here.
const BEGIN: f64 = 0.6;
/// Seconds in which the map takes the place of its picture.
const FADE: f64 = 0.8;
/// Behind the forms while there is neither a map nor a picture of it.
pub const DARK: Color32 = Color32::from_rgb(14, 15, 17);
/// In the folder of what was imported: it can be thrown away as well.
const PICTURE: &str = "backdrop.png";
/// Of the letters of the title.
const TITLE_SIZE: f32 = 58.0;

pub struct Backdrop {
    /// `None` if the data has no start map (which loading the data prevents).
    map: Option<MapDef>,
    scenery: Option<Rc<Scenery>>,
    center: Vec3,
    /// On the clock of the engine, when the flight began.
    since: f64,
    /// The map as it looked in the last run.
    picture: Option<egui::TextureHandle>,
    /// Where that picture is kept; `None`: nowhere.
    file: Option<PathBuf>,
    /// This run has taken its picture.
    taken: bool,
}

impl Backdrop {
    /// `remembers`: whether a picture of the last run is shown, and one taken
    /// for the next. Scripts neither see nor leave one.
    pub fn new(egui: &egui::Context, data: &GameData, remembers: bool) -> Self {
        let map = data.maps.get(data.game.world.start_map);
        let file = engine::import::cache().filter(|_| remembers);
        let file = file.map(|folder| folder.join(PICTURE));
        Self {
            center: map.map_or(Vec3::ZERO, |m| Vec3::new(m.spawn[0], 2.0, m.spawn[1])),
            map: map.cloned(),
            scenery: None,
            since: 0.0,
            picture: file.as_ref().and_then(|file| last_picture(egui, file)),
            file,
            taken: false,
        }
    }

    /// The map that is shown, as long as its scenery is still missing.
    pub fn wanted(&self) -> Option<&MapDef> {
        self.map.as_ref().filter(|_| self.scenery.is_none())
    }

    /// The scenery is there. `now`: when the flight begins, on the clock of the
    /// engine.
    pub fn arrive(&mut self, scenery: Rc<Scenery>, now: f64) {
        self.scenery = Some(scenery);
        self.since = now;
    }

    /// The scenery of a map was built again because its files have changed.
    /// The flight goes on.
    pub fn replace(&mut self, map: protocol::MapId, scenery: &Rc<Scenery>) {
        let shown = self.map.as_ref().is_some_and(|shown| shown.id == map);
        if shown && self.scenery.is_some() {
            self.scenery = Some(scenery.clone());
        }
    }

    /// The scenery that is shown, for whoever changes it where it is.
    pub fn scenery_mut(&mut self) -> &mut Option<Rc<Scenery>> {
        &mut self.scenery
    }

    /// The file for a picture of the map alone, if this is the moment to take
    /// one: the frame is then to be drawn with [`Self::show_alone`] and without
    /// anything else. Ask when the forms change anyway.
    pub fn picture_wanted(&mut self) -> Option<PathBuf> {
        let file = self.file.clone().filter(|_| self.scenery.is_some());
        file.filter(|_| !std::mem::replace(&mut self.taken, true))
    }

    pub fn is_picture(&self, path: &std::path::Path) -> bool {
        self.file.as_deref() == Some(path)
    }

    /// The map as at the beginning of the flight, and nothing in front of it.
    pub fn show_alone(&self, ctx: &mut Context, grass: GrassOptions) {
        self.draw(ctx, grass, BEGIN);
    }

    /// `titled`: with the name of the game.
    pub fn show(&self, ctx: &mut Context, grass: GrassOptions, titled: bool) {
        let passed = ctx.elapsed() - self.since;
        self.draw(ctx, grass, BEGIN + passed * TURN);
        let egui = ctx.egui();
        let painter = egui.layer_painter(egui::LayerId::background());
        let all = egui.content_rect();
        let shown = match &self.scenery {
            Some(_) => (passed / FADE).clamp(0.0, 1.0) as f32,
            None => 0.0,
        };
        if shown < 1.0 {
            let cover = Color32::WHITE.gamma_multiply(1.0 - shown);
            match &self.picture {
                Some(picture) => {
                    let uv = covering(picture.resolution_vec2(), all.size());
                    painter.image(picture.id(), all, uv, cover);
                }
                None => {
                    painter.rect_filled(all, 0.0, DARK.gamma_multiply(1.0 - shown));
                }
            }
        }
        if titled {
            title(&painter, title_place(all), 1.0, [1.0; 3]);
        }
    }

    fn draw(&self, ctx: &mut Context, grass: GrassOptions, angle: f64) {
        let angle = angle.rem_euclid(std::f64::consts::TAU) as f32;
        let offset = Vec3::new(angle.sin() * 26.0, 9.0, angle.cos() * 26.0);
        ctx.set_camera(Camera::look_at(self.center + offset, self.center));
        if let Some(scenery) = &self.scenery {
            let time = ctx.elapsed();
            scenery.draw(ctx, self.center, grass, time);
        }
    }
}

/// The middle of the title above the forms.
pub fn title_place(all: egui::Rect) -> egui::Pos2 {
    all.min + all.size() * egui::vec2(0.5, 0.13)
}

/// The name of the game. `large`: so many times its usual size. `shown`: how much is to be
/// seen of each letter, 0 to 1.
pub fn title(painter: &egui::Painter, at: egui::Pos2, large: f32, shown: [f32; 3]) {
    // Of two sizes only, or every frame in which it grows would need letters of its own.
    let laid = if large > 1.0 { 2.0 } else { 1.0 };
    for (offset, color) in [(3.0, Color32::from_black_alpha(150)), (0.0, Color32::WHITE)] {
        let mut job = egui::text::LayoutJob::default();
        for (letter, shown) in ["M ", "M ", "O"].into_iter().zip(shown) {
            let font = FontId::proportional(TITLE_SIZE * laid);
            let format = egui::TextFormat::simple(font, color.gamma_multiply(shown));
            job.append(letter, 0.0, format);
        }
        let text = painter.layout_job(job);
        let middle = text.rect.center().to_vec2();
        let mut shape = egui::Shape::galley(egui::Pos2::ZERO, text, color);
        let scale = large / laid;
        let to = at + egui::Vec2::splat(offset * large) - middle * scale;
        shape.transform(egui::emath::TSTransform::new(to.to_vec2(), scale));
        painter.add(shape);
    }
}

/// The part of a picture, as texture coordinates, that fills a window of
/// another shape without being stretched.
fn covering(picture: egui::Vec2, window: egui::Vec2) -> egui::Rect {
    let whole = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    if picture.min_elem() <= 0.0 || window.min_elem() <= 0.0 {
        return whole;
    }
    let wider = (picture.x / picture.y) / (window.x / window.y);
    let part = if wider > 1.0 {
        egui::vec2(1.0 / wider, 1.0)
    } else {
        egui::vec2(1.0, wider)
    };
    egui::Rect::from_center_size(whole.center(), part)
}

/// A picture that cannot be read is as good as none.
fn last_picture(egui: &egui::Context, file: &std::path::Path) -> Option<egui::TextureHandle> {
    let bytes = std::fs::read(file).ok()?;
    let (width, height, pixels) = assets::decode_png(&bytes)
        .inspect_err(|error| tracing::warn!("{}: {error:#}", file.display()))
        .ok()?;
    let mut size = [width as usize, height as usize];
    let mut pixels = pixels;
    // The interface takes no larger pictures; behind a form a coarser one will do.
    let largest = egui.input(|input| input.max_texture_side);
    while size[0].max(size[1]) > largest.max(1) {
        (size, pixels) = halved(size, &pixels);
    }
    let image = egui::ColorImage::from_rgba_unmultiplied(size, &pixels);
    Some(egui.load_texture("backdrop", image, egui::TextureOptions::LINEAR))
}

/// A picture of half the width and height (rounded down), of RGBA.
fn halved([width, height]: [usize; 2], pixels: &[u8]) -> ([usize; 2], Vec<u8>) {
    let size = [width / 2, height / 2];
    let mut half = Vec::with_capacity(size[0] * size[1] * 4);
    for y in 0..size[1] {
        for x in 0..size[0] {
            for channel in 0..4 {
                let at = |dx: usize, dy: usize| {
                    u32::from(pixels[((y * 2 + dy) * width + x * 2 + dx) * 4 + channel])
                };
                half.push(((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8);
            }
        }
    }
    (size, half)
}

/// The screen while a map is loaded: its name, and dots that move, so that it
/// is seen that the client has not stopped.
pub fn loading(egui: &egui::Context, map: &str, now: f64) {
    let painter = egui.layer_painter(egui::LayerId::background());
    let all = egui.content_rect();
    painter.rect_filled(all, 0.0, DARK);
    let middle = all.center();
    painter.text(
        middle - egui::vec2(0.0, 22.0),
        Align2::CENTER_CENTER,
        map,
        FontId::proportional(theme::TITLE_SIZE * 1.6),
        theme::TITLE,
    );
    let dots = ".".repeat(1 + (now * 2.5) as usize % 3);
    painter.text(
        middle + egui::vec2(-52.0, 30.0),
        Align2::LEFT_CENTER,
        format!("Loading{dots}"),
        FontId::proportional(theme::BODY),
        theme::MUTED,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halving_a_picture_takes_the_mean_of_four_and_drops_an_odd_edge() {
        // Three wide, two high; the third column is left out.
        let row = |a: u8, b: u8| [[a; 4], [b; 4], [255; 4]].concat();
        let pixels = [row(10, 20), row(30, 40)].concat();
        assert_eq!(halved([3, 2], &pixels), ([1, 1], vec![25; 4]));
    }

    #[test]
    fn a_picture_of_another_shape_is_cut_not_stretched() {
        let whole = covering(egui::vec2(2560.0, 1440.0), egui::vec2(1280.0, 720.0));
        assert_eq!(whole.size(), egui::vec2(1.0, 1.0));
        // A wide picture in a square window loses its sides.
        let cut = covering(egui::vec2(2000.0, 1000.0), egui::vec2(500.0, 500.0));
        assert_eq!((cut.width(), cut.height()), (0.5, 1.0));
        assert_eq!(cut.center(), egui::pos2(0.5, 0.5));
        let cut = covering(egui::vec2(1000.0, 1000.0), egui::vec2(1000.0, 500.0));
        assert_eq!((cut.width(), cut.height()), (1.0, 0.5));
    }
}
