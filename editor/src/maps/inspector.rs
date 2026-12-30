//! The right side: every field of what is chosen, or of the map itself.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::RangeInclusive;

use engine::egui::{self, DragValue, RichText, Ui};
use gamedata::map::component::{Behaviour, Solid, Sway};
use gamedata::map::edit::{self, tidy, tidy_degrees, Entry, Head, MapEdit};
use gamedata::map::file::{MapFile, Thing, Water};
use gamedata::map::look::{Beyond, Border, Coast, Colour, Look, Way};
use gamedata::map::problem::At;
use gamedata::{Pose, Shape as Outline};

use super::acts;
use super::brush::{Mode, Paint, Shape, RADIUS};
use super::doc::Item;
use super::names::{self, Lists};
use super::shapes::Place;
use super::stage::Stage;
use super::store::Store;
use super::{severity, Maps};
use crate::shell::{self, BAD};
use crate::stories::pick::{card, field, one_of, pick};

#[derive(Default)]
pub struct State {
    /// The name of what is chosen wants the keyboard.
    pub focus_name: bool,
    /// A key that is being written, and what it belongs to.
    pub(super) key: Option<(At, String)>,
    /// How far down the side is, for pictures.
    pub scrolled: Option<f32>,
}

/// What a button on the side asks for.
pub(super) enum Wish {
    Frame,
    Delete,
    Duplicate,
    Group,
    Ungroup,
    Rename(At, String),
    Component(ids::AssetId),
    /// To another map, and there to a place.
    Travel(String, Place),
    Choose(Item),
    Inside(u32),
}

pub(super) const FAR: RangeInclusive<f32> = -4000.0..=4000.0;

const BEHAVIOURS: [Behaviour; 15] = [
    Behaviour::House,
    Behaviour::Tavern,
    Behaviour::Church,
    Behaviour::Mill,
    Behaviour::Sails,
    Behaviour::Fountain,
    Behaviour::Market,
    Behaviour::MarketStall,
    Behaviour::Stall,
    Behaviour::Tree,
    Behaviour::Boat,
    Behaviour::Pier,
    Behaviour::Rock,
    Behaviour::Stones,
    Behaviour::Posts,
];

pub(super) fn hash(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

pub(super) fn number(ui: &mut Ui, value: &mut f32, range: RangeInclusive<f32>, unit: &str) -> bool {
    let speed = match unit {
        "°" => 0.5,
        _ => 0.02,
    };
    let field = DragValue::new(value)
        .range(range)
        .speed(speed)
        .max_decimals(3)
        .suffix(if unit.is_empty() || unit == "°" {
            unit.to_owned()
        } else {
            format!(" {unit}")
        })
        .clamp_existing_to_range(false);
    let changed = ui.add_sized([74.0, 20.0], field).changed();
    if changed {
        *value = tidy(*value);
    }
    changed
}

pub(super) fn place(ui: &mut Ui, name: &str, at: &mut Place) {
    field(ui, name, |ui| {
        ui.weak("x");
        number(ui, &mut at[0], FAR, "");
        ui.weak("z");
        number(ui, &mut at[1], FAR, "");
    });
}

pub(super) fn metres(ui: &mut Ui, name: &str, value: &mut f32, range: RangeInclusive<f32>) {
    field(ui, name, |ui| number(ui, value, range, "m"));
}

pub(super) fn angle(ui: &mut Ui, name: &str, value: &mut f32) {
    field(ui, name, |ui| {
        if number(ui, value, -360.0..=360.0, "°") {
            *value = tidy_degrees(*value);
        }
        for (turn, sign) in [(-90.0, "-90"), (90.0, "+90")] {
            if ui.small_button(sign).clicked() {
                *value = tidy_degrees(*value + turn);
            }
        }
    });
}

pub(super) fn words(ui: &mut Ui, name: &str, text: &mut String, hint: &str, focus: &mut bool) {
    field(ui, name, |ui| {
        let edit = egui::TextEdit::singleline(text)
            .hint_text(hint)
            .desired_width(ui.available_width());
        let edit = ui.add(edit);
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            data.insert_temp(egui::Id::unique(("map field", name)), edit.rect);
        });
        if std::mem::take(focus) {
            edit.request_focus();
        }
    });
}

fn about(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).weak().small());
}

pub(super) fn solid(ui: &mut Ui, solid: &mut Solid) {
    let near = -500.0..=500.0;
    match solid {
        Solid::Box {
            center,
            half,
            height,
            yaw,
            soft,
            ..
        } => {
            field(ui, "Middle", |ui| {
                number(ui, &mut center[0], near.clone(), "");
                number(ui, &mut center[1], near, "");
            });
            field(ui, "Size", |ui| {
                for half in half.iter_mut() {
                    let mut whole = *half * 2.0;
                    if number(ui, &mut whole, 0.02..=1000.0, "m") {
                        *half = tidy(whole / 2.0);
                    }
                }
            });
            metres(ui, "Height", height, 0.02..=200.0);
            angle(ui, "Direction", yaw);
            how_it_blocks(ui, soft);
        }
        Solid::Cylinder {
            center,
            radius,
            height,
            soft,
        } => {
            field(ui, "Middle", |ui| {
                number(ui, &mut center[0], near.clone(), "");
                number(ui, &mut center[1], near, "");
            });
            metres(ui, "Radius", radius, 0.02..=500.0);
            metres(ui, "Height", height, 0.02..=200.0);
            how_it_blocks(ui, soft);
        }
    }
}

/// For a shape of a component. A wall of a map is never stretched.
pub(super) fn when_stretched(ui: &mut Ui, solid: &mut Solid) {
    if let Solid::Box { rigid, .. } = solid {
        field(ui, "Stretched", |ui| {
            ui.radio_value(rigid, false, "with the instance");
            ui.radio_value(rigid, true, "never");
        });
    }
}

fn how_it_blocks(ui: &mut Ui, soft: &mut bool) {
    field(ui, "Blocks", |ui| {
        ui.radio_value(soft, false, "everybody");
        ui.radio_value(soft, true, "only the people")
            .on_hover_text("Players walk through it, the people of the map go around it");
    });
}

fn thing_fields(ui: &mut Ui, thing: &mut Thing) {
    place(ui, "Place", &mut thing.at);
    angle(ui, "Direction", &mut thing.yaw);
    field(ui, "Lift", |ui| {
        number(ui, &mut thing.lift, -100.0..=200.0, "m");
        ui.weak("above the ground");
    });
    field(ui, "Size", |ui| {
        number(ui, &mut thing.scale, 0.01..=100.0, "x");
    });
    field(ui, "Climb", |ui| {
        number(ui, &mut thing.slope, -3.0..=3.0, "");
        ui.weak("m up for each metre");
    });
    field(ui, "Length", |ui| {
        number(ui, &mut thing.stretch, 0.01..=100.0, "x");
        ui.weak("only along itself");
    });
}

/// What an instance has of its own instead of what its component says.
/// Its model, what it does and how it moves, each of which it may have or not. `usual`: what
/// it is when it is ticked.
pub(super) fn does_and_moves(
    ui: &mut Ui,
    thing: &mut Thing,
    lists: &Lists,
    [model, does, moves]: [&str; 3],
    usual: (Option<&str>, Option<Behaviour>, Option<Sway>),
) {
    let set = &mut thing.set;
    let mut has = set.model.is_some();
    if ui.checkbox(&mut has, model).changed() {
        let first = lists.models.first().map(|model| model.key.clone());
        let usual = usual.0.map(str::to_owned);
        set.model = usual.or(first).filter(|_| has);
    }
    if let Some(model) = &mut set.model {
        pick(ui, "own model", model, &lists.models, &[]);
    }
    let mut has = set.behaviour.is_some();
    if ui.checkbox(&mut has, does).changed() {
        set.behaviour = has.then(|| usual.1.unwrap_or(Behaviour::House));
    }
    if let Some(behaviour) = &mut set.behaviour {
        let all = BEHAVIOURS.map(|b| (b, super::shelf::behaviour_name(b)));
        one_of(ui, "own behaviour", 240.0, behaviour, &all, "unknown");
    }
    let mut has = set.sway.is_some();
    if ui.checkbox(&mut has, moves).changed() {
        set.sway = has.then(|| usual.2.unwrap_or([0.1, 0.02, 0.0]));
    }
    if let Some([strength, flutter, still]) = &mut set.sway {
        field(ui, "How far", |ui| number(ui, strength, 0.0..=100.0, ""));
        field(ui, "Trembles", |ui| number(ui, flutter, 0.0..=100.0, ""));
        field(ui, "Still below", |ui| number(ui, still, 0.0..=100.0, "m"));
    }
}

fn own(ui: &mut Ui, thing: &mut Thing, store: &Store, lists: &Lists) {
    let Some(component) = store.base.components.get(thing.is) else {
        return;
    };
    about(ui, "What is not ticked here is as in its component.");
    let words = [
        "Another model",
        "Does something else",
        "Moves otherwise in the wind",
    ];
    let usual = (
        component.model.as_deref(),
        component.behaviour,
        component.sway,
    );
    does_and_moves(ui, thing, lists, words, usual);
    let set = &mut thing.set;
    let mut has = set.solid.is_some();
    if ui.checkbox(&mut has, "Blocks otherwise").changed() {
        set.solid = has.then(|| component.solid.clone());
    }
    if let Some(solids) = &mut set.solid {
        if solids.is_empty() {
            about(ui, "Everybody can walk through it.");
        }
        let mut gone = None;
        for (i, one) in solids.iter_mut().enumerate() {
            ui.push_id(i, |ui| {
                ui.separator();
                solid(ui, one);
                when_stretched(ui, one);
                if ui.small_button("Remove").clicked() {
                    gone = Some(i);
                }
            });
        }
        if let Some(i) = gone {
            solids.remove(i);
        }
        ui.horizontal(|ui| {
            if ui.small_button("+ Box").clicked() {
                solids.push(Solid::Box {
                    center: [0.0; 2],
                    half: [0.5; 2],
                    height: 1.0,
                    yaw: 0.0,
                    soft: false,
                    rigid: false,
                });
            }
            if ui.small_button("+ Cylinder").clicked() {
                solids.push(Solid::Cylinder {
                    center: [0.0; 2],
                    radius: 0.5,
                    height: 1.0,
                    soft: false,
                });
            }
        });
    }
}

/// Which mark of which instance something belongs to, or that it is free. `None`: nothing
/// was chosen. `Some(None)`: it is to be free.
fn belongs(
    ui: &mut Ui,
    store: &Store,
    map: &MapFile,
    stage: &Stage,
    of: Option<(u32, &str)>,
    around: Place,
) -> Option<Option<(u32, String)>> {
    let mut chosen = None;
    let name = |n: u32, mark: &str| {
        let thing = names::item(store, map, Item::Of(At::Thing(n)));
        format!("{} of {thing} ({n})", names::words(mark))
    };
    let shown = of.map_or_else(|| "nothing, it is free".to_owned(), |(n, m)| name(n, m));
    field(ui, "Belongs to", |ui| {
        egui::ComboBox::from_id_salt("belongs to")
            .selected_text(shown)
            .width(ui.available_width())
            .truncate()
            .height(360.0)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(of.is_none(), "nothing, it is free")
                    .clicked()
                {
                    chosen = Some(None);
                }
                ui.separator();
                ui.weak("The nearest places of instances");
                for near in acts::marks_near(stage, around, 14) {
                    let is = of == Some((near.thing, near.mark.as_str()));
                    let mark = names::words(&near.mark);
                    let text = format!(
                        "{mark} of {} ({}), {:.1} m away",
                        near.name, near.thing, near.distance
                    );
                    if ui.selectable_label(is, text).clicked() {
                        chosen = Some(Some((near.thing, near.mark)));
                    }
                }
            });
    });
    chosen
}

fn colour(ui: &mut Ui, name: &str, colour: &mut Colour) {
    field(ui, name, |ui| {
        let Colour(number) = *colour;
        let mut rgb = [16, 8, 0].map(|shift| (number >> shift & 255) as u8);
        if ui.color_edit_button_srgb(&mut rgb).changed() {
            *colour = Colour(rgb.iter().fold(0, |sum, part| sum << 8 | u32::from(*part)));
        }
    });
}

fn light(ui: &mut Ui, name: &str, light: &mut [f32; 3]) {
    field(ui, name, |ui| {
        // The button rounds what it shows, also when nobody touches it.
        let mut shown = *light;
        if ui.color_edit_button_rgb(&mut shown).changed() {
            *light = shown.map(tidy);
        }
    });
}

fn slider(ui: &mut Ui, name: &str, value: &mut f32, range: RangeInclusive<f32>, hint: &str) {
    let response = field(ui, name, |ui| {
        ui.spacing_mut().slider_width = 150.0;
        // Nothing is rounded before somebody moves it: the map would count as changed.
        let slider = egui::Slider::new(value, range)
            .clamping(egui::SliderClamping::Never)
            .custom_formatter(|value, _| format!("{value:.2}"));
        ui.add(slider)
    });
    if response.changed() {
        *value = tidy(*value);
    }
    response.on_hover_text(hint);
}

fn look_fields(ui: &mut Ui, look: &mut Look) {
    card(ui, "Sky and light", |ui| {
        slider(
            ui,
            "Clouds",
            &mut look.clouds,
            0.0..=1.0,
            "Thin, high clouds",
        );
        slider(
            ui,
            "Thick clouds",
            &mut look.thick_clouds,
            0.0..=1.0,
            "Clouds with a body, that throw shadows",
        );
        field(ui, "Clouds drift", |ui| {
            number(ui, &mut look.cloud_wind[0], -200.0..=200.0, "");
            number(ui, &mut look.cloud_wind[1], -200.0..=200.0, "");
            ui.weak("m/s");
        });
        slider(
            ui,
            "Brightness",
            &mut look.exposure,
            0.2..=3.0,
            "Of the whole picture",
        );
        light(ui, "From above", &mut look.sky_light);
        light(ui, "From below", &mut look.ground_light);
        colour(ui, "Plain sky", &mut look.sky);
        about(
            ui,
            "The plain sky is for players who turned the calculated one off.",
        );
    });
    card(ui, "Air", |ui| {
        slider(
            ui,
            "Haze",
            &mut look.haze,
            0.0..=4.0,
            "How soon the air hides what is far away",
        );
        colour(ui, "Fog", &mut look.fog);
        field(ui, "Fog begins", |ui| {
            number(ui, &mut look.fog_start, 1.0..=90.0, "m");
            ui.weak("away");
        });
        slider(
            ui,
            "Wind",
            &mut look.wind,
            0.0..=1.0,
            "In the plants, on a fair day",
        );
        field(ui, "Weather", |ui| {
            let edit = egui::TextEdit::singleline(&mut look.weather).desired_width(120.0);
            ui.add(edit)
                .on_hover_text("Any word. Maps with the same word have the same weather.");
        });
    });
    card(ui, "Around the map", |ui| {
        field(ui, "Beyond it", |ui| {
            ui.radio_value(&mut look.beyond, Beyond::Forest, "forest");
            ui.radio_value(&mut look.beyond, Beyond::Grass, "grass");
        });
        field(ui, "Its edge", |ui| {
            ui.radio_value(&mut look.border, Border::Fence, "a fence");
            ui.radio_value(&mut look.border, Border::Open, "nothing");
        });
        field(ui, "Chance", |ui| {
            let seed = DragValue::new(&mut look.seed).speed(1.0);
            ui.add_sized([100.0, 20.0], seed)
                .on_hover_text("Where flowers and trees stand follows from this number");
            if ui.button("Roll").clicked() {
                look.seed = look
                    .seed
                    .wrapping_mul(0x0019_660d)
                    .wrapping_add(0x3c6e_f35f);
            }
        });
        let mut sea = look.coast.is_some();
        if ui.checkbox(&mut sea, "The sea lies in the south").changed() {
            look.coast = sea.then_some(Coast {
                middle: 0.0,
                edge: 30.0,
                way: Way {
                    x: 0.0,
                    width: 3.0,
                    length: 8.0,
                },
            });
        }
        if let Some(coast) = &mut look.coast {
            metres(ui, "Land ends at z", &mut coast.edge, FAR);
            metres(ui, "Planks at x", &mut coast.way.x, FAR);
            metres(ui, "Planks wide", &mut coast.way.width, 0.5..=30.0);
            metres(ui, "Planks long", &mut coast.way.length, 0.5..=60.0);
        }
    });
}

impl Maps {
    /// How the brush is set that is on.
    fn brush_card(&mut self, ui: &mut Ui, mode: Mode) {
        let Some((is_painted, has_heights)) = self
            .doc()
            .map(|doc| (doc.ground.painted.is_some(), doc.ground.terrain.is_some()))
        else {
            return;
        };
        shell::header(
            ui,
            match mode {
                Mode::Paint => "Paint the ground",
                Mode::Shape => "Shape the ground",
            },
            |_| {},
        );
        if !has_heights || (mode == Mode::Paint && !is_painted) {
            ui.add_space(6.0);
            if has_heights {
                ui.label("The paths of this map follow from its portals.");
                ui.add_space(4.0);
                let about = "It looks the same at first. After that the paths are as painted, \
                             wherever the portals are.";
                if ui.button("Paint it by hand").on_hover_text(about).clicked() {
                    self.paint_by_hand();
                }
            } else {
                ui.label("This map has no heights.");
            }
            return;
        }
        let brushes = &mut self.brushes;
        card(ui, "Brush", |ui| {
            let choose = |ui: &mut Ui, is: bool, name: &str, about: &str| {
                let button = egui::Button::new(name).selected(is);
                let button = ui.add_sized([ui.available_width(), 26.0], button);
                #[cfg(test)]
                ui.ctx().data_mut(|data| {
                    data.insert_temp(egui::Id::unique(("map brush", name)), button.rect);
                });
                button.on_hover_text(about).clicked()
            };
            match mode {
                Mode::Paint => {
                    for (paint, name, about) in Paint::ALL {
                        if choose(ui, brushes.paint == paint, name, about) {
                            brushes.paint = paint;
                        }
                    }
                }
                Mode::Shape => {
                    for (shape, name, about) in Shape::ALL {
                        if choose(ui, brushes.shape == shape, name, about) {
                            brushes.shape = shape;
                        }
                    }
                }
            }
        });
        card(ui, "How it is applied", |ui| {
            if let Some(tip) = brushes.tip() {
                let slider = |ui: &mut Ui, name: &str, slider: egui::Slider, about: &str| {
                    let there = field(ui, name, |ui| {
                        ui.spacing_mut().slider_width = 150.0;
                        ui.add(slider)
                    });
                    there.on_hover_text(about);
                };
                let radius = egui::Slider::new(&mut tip.radius, RADIUS)
                    .logarithmic(true)
                    .max_decimals(2)
                    .suffix(" m");
                slider(ui, "Radius", radius, "Keys [ and ]");
                let part = |value| {
                    egui::Slider::new(value, 0.0..=1.0)
                        .custom_formatter(|v, _| format!("{:.0} %", v * 100.0))
                        .custom_parser(|text| {
                            let number = text.trim().trim_end_matches('%').trim();
                            number.parse::<f64>().ok().map(|v| v / 100.0)
                        })
                };
                let about = match mode {
                    Mode::Paint => "With less there are gaps in it",
                    Mode::Shape => "How quickly the height changes",
                };
                slider(ui, "Strength", part(&mut tip.strength), about);
                slider(
                    ui,
                    "Softness",
                    part(&mut tip.softness),
                    "How gently it ends at its edge",
                );
            }
            if mode == Mode::Shape && brushes.shape == Shape::Flatten {
                field(ui, "Height", |ui| {
                    let mut fixed = brushes.level.is_some();
                    if ui
                        .checkbox(&mut fixed, "Fixed")
                        .on_hover_text("Shift + click takes it from the ground")
                        .changed()
                    {
                        brushes.level = fixed.then_some(0.0);
                    }
                    match &mut brushes.level {
                        Some(level) => {
                            number(ui, level, FAR, "m");
                        }
                        None => {
                            ui.weak("where the stroke begins");
                        }
                    }
                });
            }
        });
    }

    pub(super) fn inspect(&mut self, ui: &mut Ui) {
        if let Some(mode) = self.brushes.mode {
            self.brush_card(ui, mode);
            return;
        }
        let Some(doc) = self.doc() else {
            shell::header(ui, "Inspector", |_| {});
            return;
        };
        let map = doc.map.clone();
        let chosen = doc.chosen.clone();
        let title = match &chosen[..] {
            [] if self.is_bench() => "Component",
            [] => "Map",
            [Item::Spawn] => "Players appear here",
            [Item::Of(at)] if self.is_bench() => super::bench::kind(*at),
            [Item::Of(at)] => map.entry(*at).as_ref().map_or("Map", names::kind),
            _ => "Several",
        };
        shell::header(ui, title, |_| {});
        let mut wish = None;
        // Fields are one step back each, however many letters or metres.
        let field = ui.memory(|memory| memory.focused());
        let tag = hash((&chosen, field, ui.ctx().dragged_id()));
        let mut area = egui::ScrollArea::vertical()
            .id_salt("map inspector")
            .auto_shrink(false);
        if let Some(to) = self.inspector.scrolled {
            area = area.vertical_scroll_offset(to);
        }
        area.show(ui, |ui| {
            let edit = match &chosen[..] {
                [] => self.whole_map(ui, &map),
                [Item::Spawn] => spawn(ui, &map),
                [Item::Of(at)] => self.one(ui, &map, *at, &mut wish),
                many => self.several(ui, &map, many, &mut wish),
            };
            if let Some((edit, doc)) = edit.zip(self.doc_mut()) {
                doc.adjust(tag, edit);
            }
        });
        // The name of nothing, or of what has none.
        self.inspector.focus_name = false;
        match wish {
            None => {}
            Some(Wish::Frame) => self.frame_chosen(),
            Some(Wish::Delete) => self.delete(),
            Some(Wish::Duplicate) => self.duplicate(),
            Some(Wish::Group) => self.group(),
            Some(Wish::Ungroup) => self.ungroup(),
            Some(Wish::Rename(at, key)) => self.rename(at, &key),
            Some(Wish::Component(id)) => {
                self.lower = super::Lower::Components;
                self.shelf.choose(id);
            }
            Some(Wish::Travel(map, to)) => self.go_to = Some((map, to)),
            Some(Wish::Choose(item)) => {
                if let Some(doc) = self.doc_mut() {
                    doc.choose(vec![item]);
                }
                self.tree.reveal = Some(item);
            }
            Some(Wish::Inside(group)) => {
                if let Some(doc) = self.doc_mut() {
                    doc.inside = Some(group);
                }
            }
        }
    }

    /// What is wrong with an entry, right at the top.
    pub(super) fn wrong(&self, ui: &mut Ui, item: Item) {
        let checked = self
            .store
            .checked
            .iter()
            .flat_map(|checked| &checked.problems);
        for found in checked.filter(|f| f.map == self.open && f.item == Some(item)) {
            ui.label(RichText::new(names::words(&found.reason)).color(severity(found)));
        }
    }

    fn whole_map(&mut self, ui: &mut Ui, map: &MapFile) -> Option<MapEdit> {
        if self.is_bench() {
            return self.whole_component(ui, map);
        }
        self.wrong(ui, Item::Of(At::Map));
        let mut head = Head::of(map);
        let before = head.clone();
        card(ui, "Map", |ui| {
            words(
                ui,
                "Name",
                &mut head.name,
                "as players read it",
                &mut self.inspector.focus_name,
            );
            field(ui, "File", |ui| {
                ui.weak(format!("{}.map, number {}", map.key, map.id.0));
            });
            field(ui, "Safe", |ui| {
                ui.checkbox(&mut head.safe, "nobody can be hurt here")
                    .on_hover_text("Its ground is cobbles where nothing else is painted");
            });
            place(ui, "From", &mut head.min);
            place(ui, "To", &mut head.max);
            place(ui, "Players at", &mut head.spawn.at);
            metres(ui, "within", &mut head.spawn.radius, 0.1..=100.0);
            let [width, depth] = [0, 1].map(|i| head.max[i] - head.min[i]);
            about(ui, &format!("{width:.0} x {depth:.0} m, north is above"));
        });
        look_fields(ui, &mut head.look);
        (head != before).then(|| edit::change_head(head))
    }

    fn several(
        &mut self,
        ui: &mut Ui,
        map: &MapFile,
        items: &[Item],
        wish: &mut Option<Wish>,
    ) -> Option<MapEdit> {
        let things: Vec<&Thing> = items
            .iter()
            .filter_map(|item| match item {
                Item::Of(At::Thing(n)) => map.thing(*n),
                _ => None,
            })
            .collect();
        ui.add_space(6.0);
        ui.strong(match (things.len(), items.len() - things.len()) {
            (many, 0) => format!("{many} instances"),
            (0, others) => format!("{others} entries"),
            (many, others) => format!("{many} instances and {others} others"),
        });
        if self.is_bench() {
            tools(ui, false, false, wish);
            return None;
        }
        let inside = self.doc().and_then(|doc| doc.inside);
        let group = things.first().and_then(|thing| map.whole(thing.n, inside));
        let one_group = group.filter(|group| {
            let all = map.things_in(*group);
            all.len() == things.len() && things.iter().all(|thing| all.contains(&thing.n))
        });
        let mut named = None;
        if let Some(group) = one_group {
            ui.add_space(4.0);
            field(ui, "Group", |ui| {
                let old = map.group(group).and_then(|group| group.name.as_ref());
                let mut name = old.cloned().unwrap_or_default();
                let usual = super::tree::group_name(&self.store.base, map, group);
                let edit = egui::TextEdit::singleline(&mut name)
                    .hint_text(usual)
                    .desired_width(150.0);
                if ui.add(edit).changed() {
                    named = Some(gamedata::map::groups::name_group(map, group, &name));
                }
                if ui.small_button("Go inside").clicked() {
                    *wish = Some(Wish::Inside(group));
                }
            });
        }
        if named.is_some() {
            return named;
        }
        tools(ui, things.len() > 1, group.is_some(), wish);
        let first = *things.first()?;
        let mut like = first.clone();
        card(ui, "All of them", |ui| {
            let same = |of: fn(&Thing) -> f32| things.iter().all(|t| of(t) == of(first));
            let one = |ui: &mut Ui, name: &str, value: &mut f32, range, unit, same: bool| {
                field(ui, name, |ui| {
                    number(ui, value, range, unit);
                    if !same {
                        ui.weak("they differ");
                    }
                });
            };
            one(
                ui,
                "Direction",
                &mut like.yaw,
                -360.0..=360.0,
                "°",
                same(|t| t.yaw),
            );
            one(
                ui,
                "Lift",
                &mut like.lift,
                -100.0..=200.0,
                "m",
                same(|t| t.lift),
            );
            one(
                ui,
                "Size",
                &mut like.scale,
                0.01..=100.0,
                "x",
                same(|t| t.scale),
            );
            about(ui, "A number that is changed here is given to all of them.");
        });
        let numbers: Vec<u32> = things.iter().map(|thing| thing.n).collect();
        (like != *first).then(|| {
            let changed = edit::change_things(map, &numbers, |thing| {
                if like.yaw != first.yaw {
                    thing.yaw = tidy_degrees(like.yaw);
                }
                if like.lift != first.lift {
                    thing.lift = like.lift;
                }
                if like.scale != first.scale {
                    thing.scale = like.scale;
                }
            });
            changed.unwrap_or_default()
        })
    }

    fn one(
        &mut self,
        ui: &mut Ui,
        map: &MapFile,
        at: At,
        wish: &mut Option<Wish>,
    ) -> Option<MapEdit> {
        if self.is_bench() {
            return self.of_component(ui, map, at, wish);
        }
        let before = map.entry(at)?;
        let mut entry = before.clone();
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let name = names::item(&self.store, map, Item::Of(at));
            ui.label(RichText::new(name).size(16.0).strong());
        });
        self.wrong(ui, Item::Of(at));
        let grouped = matches!(&entry, Entry::Thing(thing) if thing.group.is_some());
        tools(ui, false, grouped, wish);
        let mut focus = std::mem::take(&mut self.inspector.focus_name);
        let stage = self.stages.get(&self.open)?;
        let (store, lists) = (&self.store, &self.lists);
        let key = &mut self.inspector.key;
        let days = &mut self.days;
        let around = super::overlay::place_of(stage, &entry).unwrap_or_default();
        match &mut entry {
            Entry::Thing(thing) => {
                card(ui, "Instance", |ui| {
                    field(ui, "Component", |ui| {
                        let name = names::component(&store.base, thing.is, &thing.name);
                        let link = ui.link(name).on_hover_text("Show it in the list below");
                        if link.clicked() {
                            *wish = Some(Wish::Component(thing.is));
                        }
                    });
                    field(ui, "Number", |ui| ui.weak(thing.n.to_string()));
                    field(ui, "Group", |ui| match &mut thing.group {
                        Some(group) => {
                            ui.add(DragValue::new(group).range(1..=u32::MAX).speed(0.05));
                            if ui.small_button("Take out").clicked() {
                                thing.group = None;
                            }
                        }
                        None => {
                            ui.weak("none");
                        }
                    });
                    thing_fields(ui, thing);
                });
                card(ui, "Different from its component", |ui| {
                    own(ui, thing, store, lists);
                });
                users(ui, store, map, at, wish);
            }
            Entry::Wall(one) => card(ui, "Shape", |ui| {
                solid(ui, one);
                about(ui, "It is not seen in the game.");
            }),
            Entry::Spawner(e) => card(ui, "Monsters", |ui| {
                field(ui, "Which", |ui| {
                    pick(ui, "monster", &mut e.monster, &lists.monsters, &[]);
                });
                field(ui, "How many", |ui| {
                    ui.add(DragValue::new(&mut e.count).range(1..=200).speed(0.05));
                });
                place(ui, "Middle", &mut e.at);
                metres(ui, "Radius", &mut e.radius, 0.1..=500.0);
            }),
            Entry::Portal(e) => card(ui, "Portal", |ui| {
                words(ui, "Name", &mut e.name, "To the town", &mut focus);
                place(ui, "Place", &mut e.at);
                metres(ui, "Radius", &mut e.radius, 0.1..=50.0);
                field(ui, "Leads to", |ui| {
                    pick(ui, "target map", &mut e.map, &lists.maps, &[]);
                });
                place(ui, "Arrival", &mut e.to);
                let button = ui.button("Go to the other side");
                if button
                    .on_hover_text("Opens that map where one arrives")
                    .clicked()
                {
                    *wish = Some(Wish::Travel(e.map.clone(), e.to));
                }
            }),
            Entry::Npc(e) => card(ui, "NPC", |ui| {
                field(ui, "Who", |ui| {
                    pick(ui, "npc", &mut e.npc, &lists.npcs, &[])
                });
                place(ui, "Place", &mut e.at);
                angle(ui, "Looks to", &mut e.yaw);
            }),
            Entry::Area(e) => card(ui, "Area", |ui| {
                words(
                    ui,
                    "Name",
                    &mut e.name,
                    "as in a sentence: the quay",
                    &mut focus,
                );
                key_field(ui, key, at, &e.key, wish);
                match &mut e.shape {
                    Outline::Circle { center, radius } => {
                        place(ui, "Middle", center);
                        metres(ui, "Radius", radius, 0.1..=1000.0);
                    }
                    Outline::Polygon(corners) => {
                        field(ui, "Corners", |ui| ui.label(corners.len().to_string()));
                        about(
                            ui,
                            "Drag a square to move a corner, and a dot between two for a new \
                             one. Del removes the corner that was clicked.",
                        );
                    }
                }
                let round = matches!(e.shape, Outline::Circle { .. });
                let change = if round {
                    ui.small_button("Make it an outline")
                } else {
                    ui.small_button("Make it a circle")
                };
                if change.clicked() {
                    e.shape = other_shape(&e.shape);
                }
            }),
            Entry::Object(e) => card(ui, "Object of stories", |ui| {
                words(
                    ui,
                    "Name",
                    &mut e.name,
                    "as in a sentence: the well",
                    &mut focus,
                );
                key_field(ui, key, at, &e.key, wish);
                let mut has = e.model.is_some();
                if ui.checkbox(&mut has, "Has a model of its own").changed() {
                    let first = lists.models.first().map(|model| model.key.clone());
                    e.model = first.filter(|_| has);
                }
                if let Some(model) = &mut e.model {
                    pick(ui, "object model", model, &lists.models, &[]);
                }
                let mut chosen = None;
                field(ui, "Belongs to", |ui| {
                    let name = |n: u32| {
                        let thing = names::item(store, map, Item::Of(At::Thing(n)));
                        format!("{thing} ({n})")
                    };
                    let shown = e.of.map_or_else(|| "nothing, it is free".to_owned(), name);
                    egui::ComboBox::from_id_salt("object of")
                        .selected_text(shown)
                        .width(ui.available_width())
                        .truncate()
                        .show_ui(ui, |ui| {
                            let free = ui.selectable_label(e.of.is_none(), "nothing, it is free");
                            if free.clicked() {
                                chosen = Some(None);
                            }
                            for n in nearest_things(map, around, 14) {
                                if ui.selectable_label(e.of == Some(n), name(n)).clicked() {
                                    chosen = Some(Some(n));
                                }
                            }
                        });
                });
                match chosen {
                    Some(Some(n)) => {
                        (e.of, e.at, e.yaw) = (Some(n), None, 0.0);
                    }
                    Some(None) if e.of.is_some() => acts::free_object(stage, e),
                    _ => {}
                }
                if let Some(at) = &mut e.at {
                    place(ui, "Place", at);
                }
                angle(ui, "Direction", &mut e.yaw);
            }),
            Entry::Spot(e) => {
                card(ui, "Spot", |ui| {
                    words(
                        ui,
                        "Name",
                        &mut e.name,
                        "as in a sentence: the anvil",
                        &mut focus,
                    );
                    key_field(ui, key, at, &e.key, wish);
                    let of = e.of.zip(e.mark.as_deref());
                    match belongs(ui, store, map, stage, of, around) {
                        Some(Some((n, mark))) => {
                            (e.of, e.mark, e.at, e.yaw) = (Some(n), Some(mark), None, 0.0);
                            e.beside.clear();
                        }
                        Some(None) if e.of.is_some() => acts::free_spot(stage, e),
                        _ => {}
                    }
                    match &mut e.at {
                        Some(at) => {
                            place(ui, "Place", at);
                            angle(ui, "Looks to", &mut e.yaw);
                            beside(ui, *at, &mut e.beside);
                        }
                        None => about(ui, "It moves together with that instance."),
                    }
                });
                card(ui, "What is done here", |ui| {
                    field(ui, "Doing", |ui| {
                        pick(ui, "doing", &mut e.doing, &lists.activities, &[]);
                    });
                    field(ui, "They", |ui| {
                        ui.radio_value(&mut e.pose, Pose::Ground, "stand");
                        ui.radio_value(&mut e.pose, Pose::Seat, "sit");
                    });
                    ui.checkbox(&mut e.roof, "Under a roof")
                        .on_hover_text("People go on here while it rains");
                });
                users(ui, store, map, at, wish);
            }
            Entry::Person(e) => {
                card(ui, "Person", |ui| {
                    words(ui, "Name", &mut e.name, "", &mut focus);
                    words(ui, "Does", &mut e.role, "blacksmith", &mut false);
                    key_field(ui, key, at, &e.key, wish);
                    super::days::kind(ui, e);
                    ui.add_space(4.0);
                    super::days::has_home(ui, e, around.map(tidy));
                    if let Some(home) = &mut e.home {
                        let of = home.of.zip(home.mark.as_deref());
                        match belongs(ui, store, map, stage, of, around) {
                            Some(Some((n, mark))) => {
                                (home.of, home.mark, home.at) = (Some(n), Some(mark), None);
                            }
                            Some(None) if home.of.is_some() => {
                                (home.of, home.mark) = (None, None);
                                home.at = Some(around.map(tidy));
                            }
                            _ => {}
                        }
                        if let Some(at) = &mut home.at {
                            place(ui, "Place", at);
                        }
                    }
                });
                super::days::fields(ui, map, lists, e, days);
            }
            Entry::Water(water) => card(ui, "Water", |ui| match water {
                Water::Stream { line, width, depth } => {
                    metres(ui, "Width", width, 0.2..=100.0);
                    metres(ui, "Depth", depth, 0.02..=20.0);
                    field(ui, "Points", |ui| ui.label(line.len().to_string()));
                    about(
                        ui,
                        "Drag a square to move a point, and a dot between two for a new one. \
                         The ground is not dug out for it.",
                    );
                    egui::CollapsingHeader::new("The height of its bed").show(ui, |ui| {
                        for (i, point) in line.iter_mut().enumerate() {
                            field(ui, &format!("Point {}", i + 1), |ui| {
                                number(ui, &mut point[2], -100.0..=200.0, "m");
                            });
                        }
                    });
                }
                Water::Pond { at, half, level } => {
                    place(ui, "Middle", at);
                    field(ui, "Size", |ui| {
                        for half in half.iter_mut() {
                            let mut whole = *half * 2.0;
                            if number(ui, &mut whole, 0.2..=1000.0, "m") {
                                *half = tidy(whole / 2.0);
                            }
                        }
                    });
                    metres(ui, "Its water at", level, -100.0..=200.0);
                    about(ui, "The ground is not dug out for it.");
                }
            }),
            Entry::Bridge(e) => card(ui, "Bridge", |ui| {
                place(ui, "From", &mut e.min);
                place(ui, "To", &mut e.max);
                about(
                    ui,
                    "Where people can walk over water. What is seen of the bridge is an instance.",
                );
            }),
        }
        (entry != before).then(|| MapEdit {
            changed: vec![(at, entry)],
            ..MapEdit::default()
        })
    }
}

fn spawn(ui: &mut Ui, map: &MapFile) -> Option<MapEdit> {
    let mut head = Head::of(map);
    card(ui, "Where players appear", |ui| {
        place(ui, "Place", &mut head.spawn.at);
        metres(ui, "Radius", &mut head.spawn.radius, 0.1..=100.0);
        about(
            ui,
            "New characters, and those who died, stand somewhere in this circle.",
        );
    });
    (head != Head::of(map)).then(|| edit::change_head(head))
}

/// What can be done with what is chosen.
pub(super) fn tools(ui: &mut Ui, can_group: bool, grouped: bool, wish: &mut Option<Wish>) {
    ui.horizontal_wrapped(|ui| {
        let mut one = |ui: &mut Ui, on: bool, name: &str, key: &str, what: Wish| {
            if on && ui.small_button(name).on_hover_text(key).clicked() {
                *wish = Some(what);
            }
        };
        one(ui, true, "Look at it", "F", Wish::Frame);
        one(ui, true, "Duplicate", "Ctrl+D", Wish::Duplicate);
        one(ui, can_group, "Group", "Ctrl+G", Wish::Group);
        one(ui, grouped, "Ungroup", "Ctrl+Shift+G", Wish::Ungroup);
        one(ui, true, "Delete", "Del", Wish::Delete);
    });
}

/// The key, which stories name: it changes only when all of it is written.
pub(super) fn key_field(
    ui: &mut Ui,
    writing: &mut Option<(At, String)>,
    at: At,
    key: &str,
    wish: &mut Option<Wish>,
) {
    field(ui, "Key", |ui| {
        let mut text = match writing {
            Some((of, text)) if *of == at => text.clone(),
            _ => key.to_owned(),
        };
        let sound = gamedata::map::is_key(&text);
        let color = if sound {
            ui.visuals().text_color()
        } else {
            BAD
        };
        let edit = egui::TextEdit::singleline(&mut text)
            .text_color(color)
            .desired_width(ui.available_width());
        let edit = ui.add(edit);
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            data.insert_temp(egui::Id::unique(("map field", "Key")), edit.rect);
        });
        if edit.has_focus() {
            *writing = Some((at, text));
        } else if edit.lost_focus() {
            *writing = None;
            if ui.input(|i| !i.key_pressed(egui::Key::Escape)) && text != key {
                *wish = Some(Wish::Rename(at, text));
            }
        }
        edit.on_hover_text("Stories go by it: small letters, digits and _");
    });
}

/// More places like a spot, for others who do the same there.
pub(super) fn beside(ui: &mut Ui, at: Place, beside: &mut Vec<Place>) {
    let mut gone = None;
    for (i, at) in beside.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            place(ui, "and at", at);
            if ui.small_button("X").on_hover_text("Remove").clicked() {
                gone = Some(i);
            }
        });
    }
    if let Some(i) = gone {
        beside.remove(i);
    }
    let more = ui.small_button("+ Another place beside it");
    if more
        .on_hover_text("For others who do the same there")
        .clicked()
    {
        let last = beside.last().copied().unwrap_or(at);
        beside.push([tidy(last[0] + 0.8), last[1]]);
    }
}

/// What on the map needs this one.
fn users(ui: &mut Ui, store: &Store, map: &MapFile, at: At, wish: &mut Option<Wish>) {
    let users = edit::users(map, at);
    if users.is_empty() {
        return;
    }
    let title = match at {
        At::Thing(_) => "What belongs to it",
        _ => "Who comes here",
    };
    card(ui, title, |ui| {
        for (user, _) in users {
            let name = names::item(store, map, Item::Of(user));
            if ui.link(name).clicked() {
                *wish = Some(Wish::Choose(Item::Of(user)));
            }
        }
    });
}

fn other_shape(shape: &Outline) -> Outline {
    match shape {
        Outline::Circle { center, radius } => {
            let corners = (0..8).map(|i| {
                let turn = std::f32::consts::TAU * i as f32 / 8.0;
                let (sin, cos) = turn.sin_cos();
                [
                    tidy(center[0] + radius * sin),
                    tidy(center[1] + radius * cos),
                ]
            });
            Outline::Polygon(corners.collect())
        }
        Outline::Polygon(corners) => {
            let center = super::shapes::middle(corners.iter().copied()).unwrap_or_default();
            let away = corners.iter();
            let away = away.map(|c| (c[0] - center[0]).hypot(c[1] - center[1]));
            Outline::Circle {
                center: center.map(tidy),
                radius: tidy(away.fold(0.1, f32::max)),
            }
        }
    }
}

fn nearest_things(map: &MapFile, at: Place, most: usize) -> Vec<u32> {
    let things = map.things.iter();
    let away = things.map(|t| ((t.at[0] - at[0]).hypot(t.at[1] - at[1]), t.n));
    let mut all: Vec<(f32, u32)> = away.collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    all.truncate(most);
    all.into_iter().map(|(_, n)| n).collect()
}
