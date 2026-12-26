//! Conversations with NPCs and townspeople, as the server tells of them. The
//! window is `ui/dialogue.rs`.

use protocol::{EntityId, GameEvent, GameRequest, TalkSpeaker, TALK_RANGE};
use story::Who;

use super::entities::{Entity, Kind};
use super::log::Tone;
use super::quests::QuestState;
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
    /// What can be chosen. Empty: the line waits for "go on". They stay until the
    /// server has answered the choice.
    pub options: Vec<String>,
    /// The server has not answered yet.
    pub waiting: bool,
    /// When it was asked for.
    since: f64,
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

    /// Something was said. Before that nobody knows whether they have a word for
    /// the player at all, and there is no window.
    pub fn is_open(&self) -> bool {
        self.line.is_some() || !self.options.is_empty()
    }

    /// One of the options can be chosen now.
    pub fn can_choose(&self) -> bool {
        !self.waiting && !self.options.is_empty()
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

    /// Whether there is a story that begins with this one, now or at another
    /// time. Whether they have something to say now is what the marks tell, but
    /// those come a moment later.
    pub fn has_words(&self, entity: &Entity) -> bool {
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

    /// After a line. While there is something to choose, does nothing.
    pub fn talk_on(&mut self, now: f64) {
        let Some(talk) = &mut self.talk else {
            return;
        };
        if !talk.options.is_empty() {
            return;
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
        if talk.waiting || usize::from(option) >= talk.options.len() {
            return false;
        }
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

    /// Forgets a question that the server did not answer. If it does so later,
    /// the conversation begins all the same.
    pub(super) fn expire_talk(&mut self, now: f64) {
        let unanswered = |talk: &Conversation| !talk.is_open() && now > talk.since + ANSWER_LIMIT;
        if self.talk.as_ref().is_some_and(unanswered) {
            self.talk = None;
        }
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
                    talk.line = Some((name, text));
                }
            }
            GameEvent::TalkOptions { options } => {
                if let Some(talk) = self.answered(now) {
                    talk.options = options;
                }
            }
            GameEvent::TalkEnded { shop } => {
                self.answers += 1;
                // Nothing was said: somebody without a word for the player now.
                if let Some(talk) = self.talk.take().filter(|_| shop.is_none()) {
                    if !talk.is_open() {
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
                values,
                time_left,
            } => {
                let state = QuestState {
                    phase,
                    stage,
                    counts,
                    values,
                    until: time_left.map(|left| now + f64::from(left)),
                    changed: 0,
                };
                self.on_quest(story, state, now);
            }
            GameEvent::Notice { text } => self.on_notice(text, now),
            _ => {}
        }
    }
}
