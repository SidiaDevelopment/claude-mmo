//! The side of the window on which a story is tried out.

use engine::egui::{self, Color32, RichText, Ui};
use interface::skin;
use story::file::Kind;
use story::{NodeId, Phase};

use super::library::Library;
use super::pick::{card, field, number, one_of, pick};
use super::tryit::{standing, Labels, Said, Try, Waiting};
use super::words::{self, Words};
use crate::workspace::CHOSEN;

pub fn show(ui: &mut Ui, play: &mut Try, library: &Library, index: usize) {
    let labels = Labels::of(library);
    if play.broken {
        card(ui, "Not possible yet", |ui| {
            ui.colored_label(
                skin::PROBLEM,
                "The story has errors, so it cannot be tried. They are listed at the bottom.",
            );
        });
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("try it")
        .auto_shrink(false)
        .show(ui, |ui| {
            happens(ui, play, &labels);
            conversation(ui, play, &labels);
            quests(ui, play, &labels, index);
            pretend(ui, play, &labels, index);
        });
}

fn happens(ui: &mut Ui, play: &mut Try, labels: &Labels) {
    card(ui, "What the player does", |ui| {
        let facts = labels.facts;
        let wide = egui::vec2(LABEL_BUTTON, 0.0);
        let button = |text: &str| egui::Button::new(text.to_owned()).min_size(wide);
        ui.horizontal(|ui| {
            let hint = "Begins a conversation, as a click on them does in the game";
            if ui.add(button("Speak to")).on_hover_text(hint).clicked() {
                play.talk(labels);
            }
            pick(ui, "try who", &mut play.who, &facts.who, &[]);
        });
        ui.horizontal(|ui| {
            if ui.add(button("Kill")).clicked() {
                play.kill(labels);
            }
            pick(ui, "try monster", &mut play.monster, &facts.monsters, &[]);
        });
        ui.horizontal(|ui| {
            if ui.add(button("Pick up")).clicked() {
                play.pick_up(labels);
            }
            pick(ui, "try item", &mut play.item, &facts.items, &[]);
        });
        ui.horizontal(|ui| {
            if ui.add(button("Go to")).clicked() {
                play.reach(labels);
            }
            pick(ui, "try spot", &mut play.spot, &facts.spots, &[]);
        });
        ui.horizontal(|ui| {
            let hint = "Forgets everything: a new character that has done nothing yet";
            if ui.button("Start over").on_hover_text(hint).clicked() {
                play.reset();
            }
            ui.checkbox(&mut play.all_stories, "With all other stories")
                .on_hover_text("As in the game, where a person can be in several stories");
        });
    });
}

const LABEL_BUTTON: f32 = 82.0;

fn conversation(ui: &mut Ui, play: &mut Try, labels: &Labels) {
    card(ui, "What happens", |ui| {
        egui::ScrollArea::vertical()
            .id_salt("record")
            .max_height(340.0)
            .min_scrolled_height(200.0)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if play.record.is_empty() {
                    ui.weak("Nothing yet. Speak to somebody to begin.");
                }
                for said in &play.record {
                    record(ui, said);
                }
            });
        let mut chosen = None;
        match &play.waiting {
            Waiting::Nothing => {}
            Waiting::Continue => {
                ui.add_space(4.0);
                if ui.button("Continue").clicked() {
                    play.go_on(labels);
                }
            }
            Waiting::Options(options) => {
                ui.add_space(4.0);
                for (i, option) in options.iter().enumerate() {
                    if answer(ui, i, &option.text) {
                        chosen = Some(i);
                    }
                }
            }
            Waiting::Topics(topics) => {
                ui.add_space(4.0);
                ui.weak("The player chooses what to speak about:");
                for (i, topic) in topics.iter().enumerate() {
                    if answer(ui, i, &topic.text) {
                        chosen = Some(i);
                    }
                }
            }
        }
        if let Some(place) = chosen {
            play.choose(place, labels);
        }
        if play.character.talk.is_some() && ui.small_button("Walk away").clicked() {
            play.leave();
        }
    });
}

fn answer(ui: &mut Ui, index: usize, text: &str) -> bool {
    let words = format!("{}.  {text}", index + 1);
    let button = egui::Button::new(words)
        .wrap()
        .min_size(egui::vec2(ui.available_width(), 0.0));
    ui.add(button).clicked()
}

fn record(ui: &mut Ui, said: &Said) {
    match said {
        Said::Line { speaker, text } => {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                ui.label(RichText::new(format!("{speaker}:")).color(skin::NPC_NAME));
                ui.label(text);
            });
        }
        Said::Player(text) => {
            ui.label(RichText::new(format!("> {text}")).color(skin::PLAYER_NAME));
        }
        Said::Effect(text) => {
            ui.label(RichText::new(format!("* {text}")).color(skin::GAIN));
        }
        Said::Message(text) => {
            ui.label(RichText::new(format!("On the screen: {text}")).color(CHOSEN));
        }
        Said::Problem(text) => {
            ui.label(RichText::new(text).color(skin::PROBLEM));
        }
    }
}

fn quests(ui: &mut Ui, play: &Try, labels: &Labels, index: usize) {
    if play.character.quests.iter().next().is_none() {
        return;
    }
    card(ui, "Quest log", |ui| {
        for (id, quest) in play.character.quests.iter() {
            let Some(story) = labels.story(id) else {
                continue;
            };
            ui.horizontal(|ui| {
                ui.strong(&story.name);
                ui.weak(standing(quest));
            });
            let node = quest.stage.and_then(|id| super::graph::node(story, id));
            let Some(Kind::Stage {
                text, objectives, ..
            }) = node.map(|node| &node.kind)
            else {
                continue;
            };
            let vars = &play.character.vars;
            let mut shown = text.replace("{player}", &play.character.player);
            for var in super::graph::vars_in(text) {
                let value = vars.get(&(id, var)).copied().unwrap_or(0);
                shown = shown.replace(&super::graph::var_mark(var), &value.to_string());
            }
            // Known only of the open story.
            let values = labels.library.position(&story.key) == Some(index);
            for (from, says) in play.lit.values.iter().filter(|_| values) {
                shown = shown.replace(&super::graph::box_mark(*from), &says.text);
            }
            ui.label(shown);
            let words = Words {
                story,
                facts: labels.facts,
            };
            for (i, objective) in objectives.iter().enumerate() {
                let count = quest.counts.get(i).copied().unwrap_or(0);
                let most = story.number_in(&objective.count).unwrap_or(1);
                let done = i64::from(count) >= most;
                let row = format!("{}: {count} of {most}", words.objective(objective));
                let color = if done {
                    skin::GAIN
                } else {
                    Color32::from_gray(190)
                };
                ui.colored_label(color, row);
            }
        }
    });
}

fn pretend(ui: &mut Ui, play: &mut Try, labels: &Labels, index: usize) {
    card(ui, "The pretended character", |ui| {
        let character = &mut play.character;
        field(ui, "Name", |ui| {
            ui.add(egui::TextEdit::singleline(&mut character.player).desired_width(140.0));
        });
        field(ui, "Level", |ui| {
            number(ui, &mut character.level, 1..=1000);
            ui.label("Gold");
            number(ui, &mut character.gold, 0..=1_000_000_000);
        });
        field(ui, "Hour", |ui| {
            number(ui, &mut character.hour, 0..=23);
            ui.label("Weather");
            let all = words::WEATHERS.map(|w| (w, words::weather(w).to_owned()));
            one_of(ui, "try weather", 110.0, &mut character.weather, &all, "?");
        });
        ui.checkbox(&mut character.bag_full, "The bag is full");
    });
    card(ui, "Carries", |ui| {
        let mut items: Vec<_> = play.character.items.iter().map(|(i, n)| (*i, *n)).collect();
        items.retain(|(_, count)| *count > 0);
        items.sort();
        let mut now = None;
        for (item, count) in &items {
            ui.horizontal(|ui| {
                let mut new = *count;
                number(ui, &mut new, 0..=9999);
                ui.label(format!("x {}", labels.item(*item)));
                if new != *count {
                    now = Some((*item, new));
                }
            });
        }
        if items.is_empty() {
            ui.weak("Nothing. \"Pick up\" above adds something.");
        }
        if let Some((item, count)) = now {
            play.carry(item, count);
        }
    });
    let Some(story) = labels.library.entries[index].story() else {
        return;
    };
    if !story.vars.is_empty() {
        card(ui, "Variables of this story", |ui| {
            for var in &story.vars {
                ui.horizontal(|ui| {
                    let value = play.character.vars.entry((story.id, var.id)).or_insert(0);
                    number(ui, value, i32::MIN..=i32::MAX);
                    ui.label(&var.name);
                });
            }
        });
    }
    card(ui, "Quests", |ui| {
        let stories = labels.library.entries.iter().filter_map(|e| e.story());
        for quest in stories.filter(|story| story.quest.is_some()) {
            let stood = play.character.quests.get(quest.id);
            let before = stood.map_or((Phase::None, None), |quest| (quest.phase, quest.stage));
            let words = Words {
                story: quest,
                facts: labels.facts,
            };
            let mut states: Vec<((Phase, Option<NodeId>), String)> = words::PHASES
                .iter()
                .map(|phase| ((*phase, None), words::phase(*phase).to_owned()))
                .collect();
            let stages = quest.nodes.iter();
            let stages = stages.filter(|node| matches!(node.kind, Kind::Stage { .. }));
            states.extend(stages.map(|node| {
                let name = format!("in stage {}", words.stage(None, node.id, 34));
                ((Phase::Active, Some(node.id)), name)
            }));
            let mut state = before;
            ui.label(&quest.name);
            if one_of(
                ui,
                ("try quest", quest.id.0),
                300.0,
                &mut state,
                &states,
                "?",
            ) {
                play.set_quest(quest.id, state.0, state.1);
            }
        }
    });
}
