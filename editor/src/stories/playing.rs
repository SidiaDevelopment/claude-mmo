//! The side of the window on which a story is tried out.

use engine::egui::{self, Color32, RichText, Ui};
use interface::skin;
use story::file::Kind;
use story::{Held, NodeId, Phase, SlotType, Who};

use super::inspector::duration;
use super::library::Library;
use super::pick::{card, field, number, one_of, pick};
use super::tryit::{standing, Labels, Said, Try, Waiting};
use super::words::{self, Words};
use crate::workspace::CHOSEN;

/// Returns the key of a story that is to be shown instead.
pub fn show(ui: &mut Ui, play: &mut Try, library: &Library, index: usize) -> Option<String> {
    let labels = Labels::of(library);
    if play.broken {
        card(ui, "Not possible yet", |ui| {
            ui.colored_label(
                skin::PROBLEM,
                "The story has errors, so it cannot be tried. They are listed at the bottom.",
            );
        });
        return None;
    }
    let mut open = None;
    if let Some(name) = play.searches() {
        card(ui, "One moment", |ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("Looking for the way to the start of \"{name}\"..."));
            });
        });
        open = play.arrive(&labels, false);
        ui.ctx().request_repaint();
    }
    let mut area = egui::ScrollArea::vertical().id_salt("try it");
    if let Some(scrolled) = play.scrolled {
        area = area.vertical_scroll_offset(scrolled);
    }
    area.auto_shrink(false).show(ui, |ui| {
        replay(ui, play, &labels);
        conversation(ui, play, &labels, &mut open);
        happens(ui, play, &labels);
        quests(ui, play, &labels, index);
        time(ui, play, &labels);
        storyline(ui, play, &labels, index, &mut open);
        party(ui, play, &labels, index);
        moments(ui, play);
        regards(ui, play, &labels, index);
        pretend(ui, play, &labels, index);
    });
    open
}

/// A way that was found when the story was walked through.
fn replay(ui: &mut Ui, play: &mut Try, labels: &Labels) {
    let Some(way) = &play.replay else {
        return;
    };
    let (at, many) = (way.at, way.steps.len());
    let mut to = None;
    let mut stop = false;
    card(ui, "The way that leads there", |ui| {
        ui.label(RichText::new(&way.title).color(CHOSEN));
        ui.weak("Before it, all quests are done that this one requires.");
        for (i, (words, _)) in way.steps.iter().enumerate() {
            let color = if i < at {
                skin::GAIN
            } else if i == at {
                Color32::WHITE
            } else {
                Color32::from_gray(150)
            };
            let words = RichText::new(format!("{}.  {words}", i + 1)).color(color);
            let step = ui.add(egui::Button::selectable(i == at, words).wrap());
            if step.on_hover_text("Goes until after this step").clicked() {
                to = Some(i + 1);
            }
        }
        ui.horizontal(|ui| {
            let next = egui::Button::new("Next step");
            if ui.add_enabled(at < many, next).clicked() {
                to = Some(at + 1);
            }
            let all = egui::Button::new("To its end");
            if ui.add_enabled(at < many, all).clicked() {
                to = Some(many);
            }
            if ui.button("From the start").clicked() {
                to = Some(0);
            }
            if ui.button("Close").clicked() {
                stop = true;
            }
        });
    });
    if let Some(step) = to {
        play.follow_to(step, labels);
    }
    if stop {
        play.reset();
        play.all_stories = true;
    }
}

/// What happens by itself, and when.
fn time(ui: &mut Ui, play: &mut Try, labels: &Labels) {
    card(ui, "Time", |ui| {
        let now = play.character.now;
        let shown = |seconds: u64| duration(i64::try_from(seconds).unwrap_or(i64::MAX));
        for (id, quest) in play.character.quests.iter() {
            if let (Some(deadline), Some(story)) = (quest.deadline, labels.story(id)) {
                let left = shown(deadline.saturating_sub(now));
                let words = format!("{left} left for the stage of \"{}\"", story.name);
                ui.label(RichText::new(words).strong().color(skin::PROBLEM));
            }
        }
        for (at, run) in &play.character.later {
            let name = labels
                .story(run.story)
                .map_or("", |story| story.name.as_str());
            let left = shown(at.saturating_sub(now));
            ui.colored_label(CHOSEN, format!("\"{name}\" goes on in {left}"));
        }
        let next = play.next_in();
        if next.is_none() {
            ui.weak("Nothing waits for a time.");
        }
        let mut pass = None;
        ui.horizontal(|ui| {
            ui.label("Let pass");
            for (seconds, name) in [(1, "1 s"), (10, "10 s"), (60, "1 min")] {
                if ui.button(name).clicked() {
                    pass = Some(seconds);
                }
            }
            let until = ui.add_enabled(next.is_some(), egui::Button::new("Until then"));
            let hint = "Until the next thing happens by itself";
            if until.on_hover_text(hint).clicked() {
                pass = next;
            }
        });
        if let Some(seconds) = pass {
            play.pass(seconds, labels);
        }
    });
}

/// The quests of the same storyline, in their order.
fn storyline(
    ui: &mut Ui,
    play: &mut Try,
    labels: &Labels,
    index: usize,
    open: &mut Option<String>,
) {
    let entry = &labels.library.entries[index];
    let quest = entry.story().and_then(|story| story.quest.as_ref());
    let Some(quest) = quest else {
        return;
    };
    let line = quest.line.trim();
    let mut quests: Vec<_> = labels
        .library
        .stories()
        .filter_map(|story| Some((story.quest.as_ref()?, story)))
        .filter(|(other, story)| {
            other.line.trim() == line && !line.is_empty() || story.key == entry.key
        })
        .collect();
    quests.sort_by_key(|(quest, story)| (quest.order, story.id));
    card(ui, "The whole storyline", |ui| {
        ui.weak(if line.is_empty() {
            "This quest is in no storyline.".to_owned()
        } else {
            format!("\"{line}\", with one character from quest to quest")
        });
        let mut jump = None;
        for (number, (_, story)) in quests.iter().enumerate() {
            ui.horizontal(|ui| {
                let stood = play.character.quests.get(story.id);
                let phase = stood.map_or(Phase::None, |quest| quest.phase);
                let color = match phase {
                    Phase::Done => skin::GAIN,
                    Phase::Active => CHOSEN,
                    Phase::Failed => skin::PROBLEM,
                    Phase::None => Color32::from_gray(200),
                };
                let name = format!("{}. {}", number + 1, story.name);
                let name = RichText::new(name).color(color);
                let is_open = story.key == entry.key;
                let hint = "Shows its boxes. The character stays as it is.";
                let row = ui.selectable_label(is_open, name).on_hover_text(hint);
                if row.clicked() && !is_open {
                    *open = Some(story.key.clone());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let hint = "A new character does everything that comes before this quest, \
                                the shortest way";
                    let button = egui::Button::new("To its start").small();
                    let button = ui.add_enabled(play.searches().is_none(), button);
                    if button.on_hover_text(hint).clicked() {
                        jump = Some(story.key.clone());
                    }
                    ui.weak(words::phase(phase));
                });
            });
        }
        if let Some(key) = jump {
            play.jump_to_start(&key, labels);
        }
    });
}

/// Quests that are shared with a party.
fn party(ui: &mut Ui, play: &mut Try, labels: &Labels, index: usize) {
    let story = labels.library.entries[index].story();
    let quest = story.and_then(|story| story.quest.as_ref());
    let shares = quest.is_some_and(|quest| quest.share);
    if !shares && play.character.shared.is_empty() && play.friend.is_none() {
        return;
    }
    card(ui, "The party", |ui| {
        let mut joins = None;
        for entry in &play.character.shared {
            let name = labels.story(entry.story);
            let name = name.map_or("", |story| story.name.as_str());
            if ui
                .button(format!("Somebody says yes to \"{name}\""))
                .on_hover_text("Another character in the party joins the quest")
                .clicked()
            {
                joins = Some(*entry);
            }
        }
        if let Some(entry) = joins {
            play.friend_joins(entry, labels);
        }
        if shares {
            let hint = "Somebody else in the party has begun it, and asks this character";
            let button = ui.button("Join this quest from somebody else");
            if button.on_hover_text(hint).clicked() {
                play.join(labels);
            }
        }
        let mut change = false;
        if let Some(friend) = &play.friend {
            ui.separator();
            ui.strong(&friend.player);
            for (id, quest) in friend.quests.iter() {
                let name = labels.story(id).map_or("", |story| story.name.as_str());
                ui.label(format!("{name}: {}", standing(quest)));
            }
            change = ui.button(format!("Go on as {}", friend.player)).clicked();
        }
        if change {
            play.change_places();
        }
    });
}

/// What was worth to be kept, to go back to it.
fn moments(ui: &mut Ui, play: &mut Try) {
    card(ui, "Go back to", |ui| {
        let mut back = None;
        for (i, moment) in play.moments.iter().enumerate().rev() {
            let name = egui::Button::selectable(false, moment.name.as_str()).truncate();
            if ui.add(name).clicked() {
                back = Some(i);
            }
        }
        if play.moments.is_empty() {
            ui.weak("Each stage of a quest is kept here as soon as it is reached.");
        }
        if ui
            .button("Remember this moment")
            .on_hover_text("To come back to it later")
            .clicked()
        {
            let number = play.moments.len() + 1;
            play.keep(format!("Moment {number}"));
        }
        if let Some(index) = back {
            play.go_back(index);
        }
    });
}

/// What people think of the character.
fn regards(ui: &mut Ui, play: &mut Try, labels: &Labels, index: usize) {
    let mut people: Vec<Who> = play.character.regards.keys().copied().collect();
    if let Some(story) = labels.library.entries[index].story() {
        for node in &story.nodes {
            for slot in node.kind.slots() {
                if let (SlotType::Person, Held::Key(key)) = (slot.takes, &slot.holds) {
                    people.extend(labels.names.who(key));
                }
            }
        }
    }
    people.sort();
    people.dedup();
    if people.is_empty() {
        return;
    }
    card(ui, "What people think of the player", |ui| {
        ui.weak("From -100 to 100. Nobody thinks anything at first: 0.");
        for who in people {
            ui.horizontal(|ui| {
                let regard = play.character.regards.get(&who).copied().unwrap_or(0);
                let mut now = regard;
                number(ui, &mut now, -story::MAX_REGARD..=story::MAX_REGARD);
                if now != regard {
                    play.character.regards.insert(who, now);
                }
                ui.label(labels.who(who));
            });
        }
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
            if ui.add(button("Enter")).clicked() {
                play.enter(labels);
            }
            pick(ui, "try area", &mut play.area, &facts.areas, &[]);
        });
        ui.horizontal(|ui| {
            if ui.add(button("Use")).clicked() {
                play.use_object(labels);
            }
            pick(ui, "try object", &mut play.object, &facts.objects, &[]);
        });
        for escort in play.character.escorts.clone() {
            let name = labels.who(Who::Person(escort.who));
            ui.horizontal(|ui| {
                ui.label(format!("{name} follows:"));
                if ui.button("has arrived").clicked() {
                    play.follower(escort.who, true, labels);
                }
                if ui.button("is lost").clicked() {
                    play.follower(escort.who, false, labels);
                }
            });
        }
        ui.horizontal(|ui| {
            let back = egui::Button::new("One step back");
            if ui.add_enabled(play.can_step_back(), back).clicked() {
                play.step_back();
            }
            let hint = "Whoever follows is lost then, and what waits for a time is forgotten";
            let out = ui.button("Leave the game and return");
            if out.on_hover_text(hint).clicked() {
                play.log_out(labels);
            }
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

fn conversation(ui: &mut Ui, play: &mut Try, labels: &Labels, open: &mut Option<String>) {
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
        if let Some(key) = play.elsewhere(labels) {
            let name = labels.library.position(&key);
            let name = name.map_or("", |i| labels.library.entries[i].name());
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(CHOSEN, format!("This is in \"{name}\"."));
                if ui.small_button("Show its boxes").clicked() {
                    *open = Some(key);
                }
            });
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
            if let Some(deadline) = quest.deadline {
                let left = deadline.saturating_sub(play.character.now);
                let left = duration(i64::try_from(left).unwrap_or(i64::MAX));
                ui.colored_label(skin::PROBLEM, format!("{left} left"));
            }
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
        ui.checkbox(
            &mut character.busy,
            "Whoever is to follow is with somebody else",
        );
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
        let stories = labels.library.stories();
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
