//! Conversations with NPCs and townspeople, and the quests, as the server
//! tells of them.
//!
//! TEMPORARY DISPLAY: until there are windows for it, what is said, what can
//! be chosen and how quests go is written to the message log, E goes on and
//! the number keys choose. The windows need only [`World::talk`],
//! [`World::quests`] and the methods here; what writes to the log
//! (`show_*`) can go then.

use protocol::{EntityId, GameEvent, GameRequest, QuestPhase, StoryId, TalkSpeaker, TALK_RANGE};
use story::Who;

use super::entities::{Entity, Kind};
use super::log::Tone;
use super::World;

/// The server is silent about a request to talk that it cannot grant, for
/// example because they just walked away. After so many seconds the player may ask again.
const ANSWER_LIMIT: f64 = 2.0;

/// The conversation that is open.
#[derive(Debug, Clone, PartialEq)]
pub struct Conversation {
    pub with: EntityId,
    pub name: String,
    /// What was said last: by whom, and the words. The narrator has no name.
    pub line: Option<(Option<String>, String)>,
    /// What can be chosen now. Empty: the line waits for "go on".
    pub options: Vec<String>,
    /// The server has not answered yet.
    pub waiting: bool,
    /// When it was asked for.
    since: f64,
}

/// How far a quest is. Its name and the text of its stages are in
/// `World::data.stories`.
#[derive(Debug, Clone, PartialEq)]
pub struct QuestState {
    pub phase: QuestPhase,
    pub stage: Option<u16>,
    /// One for each objective of the stage.
    pub counts: Vec<u16>,
}

impl Conversation {
    fn new(with: EntityId, name: String, since: f64) -> Self {
        Self {
            with,
            name,
            line: None,
            options: Vec::new(),
            waiting: true,
            since,
        }
    }
}

impl World {
    /// The conversation that a line or a choice belongs to. The end of the one
    /// before may have arrived after this one was asked for, and closed it.
    fn answered(&mut self, now: f64) -> Option<&mut Conversation> {
        self.answers += 1;
        if self.talk.is_none() {
            let (with, name) = self.talk_asked.clone()?;
            self.talk = Some(Conversation::new(with, name, now));
        }
        let talk = self.talk.as_mut()?;
        talk.waiting = false;
        talk.options.clear();
        Some(talk)
    }

    /// Whether there is a story that begins with this one.
    fn has_words(&self, entity: &Entity) -> bool {
        let who = match entity.kind {
            Kind::Npc { id, .. } => Who::Npc(id),
            Kind::Townsperson { person, .. } => Who::Person(person),
            _ => return false,
        };
        self.data.stories.can_talk(who)
    }

    /// The nearest one close enough to talk to.
    pub fn talker_in_reach(&self) -> Option<(EntityId, &Entity)> {
        self.nearest(|e| self.has_words(e))
            .filter(|(_, e)| self.distance_to(e) <= TALK_RANGE)
    }

    pub fn talk_to(&mut self, target: EntityId, now: f64) {
        let Some(entity) = self.entities.get(&target) else {
            return;
        };
        let name = entity.name.clone();
        let problem = if self.dead {
            "You are dead.".to_owned()
        } else if self.trade.open.is_some() {
            "You are trading.".to_owned()
        } else if self.distance_to(entity) > TALK_RANGE {
            format!("Walk closer to {name} to talk.")
        } else {
            self.talk = Some(Conversation::new(target, name.clone(), now));
            self.talk_asked = Some((target, name));
            self.requests.push(GameRequest::Talk { target });
            return;
        };
        self.refuse(problem, now);
    }

    /// After a line. While there is something to choose, shows that again.
    pub fn talk_on(&mut self, now: f64) {
        let Some(talk) = &mut self.talk else {
            return;
        };
        if !talk.options.is_empty() {
            return self.show_options(now);
        }
        if !talk.waiting {
            talk.waiting = true;
            self.requests.push(GameRequest::TalkContinue);
        } else if talk.line.is_none() && now > talk.since + ANSWER_LIMIT {
            let with = talk.with;
            self.talk = None;
            self.talk_to(with, now);
        }
    }

    /// `option`: from 0. False if there is nothing like that to choose.
    pub fn choose(&mut self, option: u8) -> bool {
        let Some(talk) = &mut self.talk else {
            return false;
        };
        if usize::from(option) >= talk.options.len() {
            return false;
        }
        talk.options.clear();
        talk.waiting = true;
        self.requests.push(GameRequest::TalkChoose { option });
        true
    }

    /// False if there was no conversation.
    pub fn leave_talk(&mut self) -> bool {
        let talks = self.talk.take().is_some();
        self.talk_asked = None;
        if talks {
            self.requests.push(GameRequest::TalkLeave);
        }
        talks
    }

    pub(super) fn on_talk(&mut self, event: GameEvent, now: f64) {
        match event {
            GameEvent::TalkLine { speaker, text } => {
                let name = match speaker {
                    TalkSpeaker::Player => Some(self.name.clone()),
                    TalkSpeaker::Narrator => None,
                    TalkSpeaker::Entity(id) => Some(
                        self.entities
                            .get(&id)
                            .map_or("?".into(), |e| e.name.clone()),
                    ),
                };
                if let Some(talk) = self.answered(now) {
                    talk.line = Some((name.clone(), text.clone()));
                    self.show_line(name.as_deref(), &text, now);
                }
            }
            GameEvent::TalkOptions { options } => {
                if let Some(talk) = self.answered(now) {
                    talk.options = options;
                    self.show_options(now);
                }
            }
            GameEvent::TalkEnded { shop } => {
                self.answers += 1;
                // Nothing was said: somebody without a word for the player now.
                if let Some(talk) = self.talk.take().filter(|_| shop.is_none()) {
                    if talk.line.is_none() && talk.options.is_empty() {
                        let text = format!("{} has nothing to say.", talk.name);
                        self.log.add(Tone::Info, text, now);
                    }
                }
                if let Some(npc) = shop {
                    self.open_shop(npc, now);
                }
            }
            GameEvent::Quest {
                story,
                phase,
                stage,
                counts,
            } => {
                let state = QuestState {
                    phase,
                    stage,
                    counts,
                };
                let before = self.quests.insert(story, state.clone());
                // Those told on entering are no news.
                if before.is_some() || self.now > 0.0 {
                    self.show_quest(story, &state, now);
                }
            }
            GameEvent::Notice { text } => self.log.add(Tone::Gain, text, now),
            _ => {}
        }
    }

    // --- Temporary: see the top of the file. ----------------------------------

    fn show_line(&mut self, name: Option<&str>, text: &str, now: f64) {
        let text = match name {
            Some(name) => format!("{name}: {text}  [E]"),
            None => format!("{text}  [E]"),
        };
        self.log.add(Tone::Info, text, now);
    }

    fn show_options(&mut self, now: f64) {
        let options = self.talk.iter().flat_map(|t| &t.options).enumerate();
        let lines: Vec<String> = options.map(|(i, o)| format!("[{}] {o}", i + 1)).collect();
        for line in lines {
            self.log.add(Tone::Info, line, now);
        }
    }

    fn show_quest(&mut self, story: StoryId, state: &QuestState, now: f64) {
        let Some(story) = self.data.stories.get(story) else {
            return;
        };
        let text = match state.phase {
            QuestPhase::Done => "done".to_owned(),
            QuestPhase::Failed => "given up".to_owned(),
            QuestPhase::Active => {
                let stage = state.stage.and_then(|s| story.stage(story::NodeId(s)));
                let Some(stage) = stage else {
                    return;
                };
                let counts = stage.objectives.iter().zip(&state.counts);
                let counts: Vec<_> = counts
                    .map(|(o, count)| format!("{count}/{}", o.count))
                    .collect();
                counts.join(", ")
            }
        };
        if !text.is_empty() {
            let line = format!("Quest \"{}\": {text}", story.name);
            self.log.add(Tone::Gain, line, now);
        }
    }
}
