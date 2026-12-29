//! What the server says. The only place that changes what the player sees of
//! the game.

use protocol::{
    ActionKind, EntityId, GameEvent, ItemRequest, LogoutEvent, MoveUpdate, SelfStats, SkillId,
    TradeClosed, TradeEvent,
};

use super::cues::{Cue, Sound};
use super::effects::{Corpse, Flare, HitKind, Spell};
use super::entities::{Entity, Kind};
use super::inventory::describe;
use super::log::Tone;
use super::names::{known, stack_name};
use super::{to_glam, Leaving, World};
use crate::text;
use gamedata::SkillEffect;

/// A skill reaching farther than this is thrown, not struck.
const MELEE: f32 = 5.0;

impl World {
    pub fn on_moves(&mut self, update: &MoveUpdate, now: f64) {
        self.clock.observe(update.tick, now);
        if let Some(ack) = &update.ack {
            // Also while dead: the server acknowledges steps that were still on
            // their way at the moment of death without applying them, so the
            // acks are what puts the body back where the server has it.
            self.me.acknowledge(&self.collision, update.tick, ack);
        }
        for m in &update.entities {
            // Unknown ids: the `Spawn` is still on its way, it is gone, or the
            // datagram is still about the map before.
            if let Some(entity) = self.entities.get_mut(&m.id) {
                entity.track.push(update.tick, to_glam(m.position), m.yaw);
            }
        }
    }

    pub fn on_event(&mut self, event: GameEvent, now: f64) {
        match event {
            GameEvent::Spawn(spawn) => {
                if spawn.id != self.you {
                    self.entities
                        .insert(spawn.id, Entity::new(&self.data, self.map.id, spawn));
                }
            }
            GameEvent::Despawn { id } => self.despawn(id, now),
            GameEvent::Attack {
                attacker,
                target,
                skill,
                damage,
                target_hp,
            } => self.on_attack(attacker, target, skill, damage, target_hp, now),
            GameEvent::Health { id, hp, max_hp } => self.on_health(id, hp, max_hp, now),
            GameEvent::Died { id, killer } => self.on_death(id, killer, now),
            GameEvent::Respawned { id, position, hp } => {
                if id == self.you {
                    self.dead = false;
                    self.stats.hp = hp;
                    self.me.teleport(to_glam(position));
                } else if let Some(entity) = self.entities.get_mut(&id) {
                    entity.dead = false;
                    entity.hp = hp;
                    entity.track.teleport(to_glam(position));
                }
            }
            GameEvent::ActionRejected { action, reason } => {
                match action {
                    ActionKind::StartAttack => self.attacking = false,
                    ActionKind::UseSkill => self.skills.rejected(),
                    ActionKind::PickUp | ActionKind::Respawn => {}
                }
                self.refuse(text::action_error(action, reason), now);
            }
            GameEvent::Stats(stats) => self.on_stats(stats, now),
            GameEvent::ItemResult { req, result } => {
                let asked = self.item_requests.close(req);
                match (result, asked) {
                    (Err(error), asked) => {
                        let what = asked.as_ref().map_or("change the inventory", describe);
                        self.refuse(text::item_error(what, error), now);
                    }
                    (Ok(()), Some(ItemRequest::Use { .. })) => {
                        self.block_potions(now);
                        let center = self.me.position();
                        self.effects.flare(Flare::Glow { center }, now);
                    }
                    (Ok(()), _) => {}
                }
            }
            GameEvent::InventoryChanged { upserts, removed } => {
                for (template, gained) in self.inventory.apply(upserts, &removed) {
                    let name = stack_name(&self.data, template, gained);
                    self.log
                        .add(Tone::Gain, format!("You received: {name}."), now);
                    self.cues.push(Cue::here(Sound::Loot));
                }
            }
            GameEvent::Appearance { id, weapon } => {
                if let Some(entity) = self.entities.get_mut(&id) {
                    if let Kind::Player {
                        weapon: current, ..
                    } = &mut entity.kind
                    {
                        *current = weapon;
                    }
                }
            }
            GameEvent::Doing { id, doing: new } => {
                let kind = self.entities.get_mut(&id).map(|e| &mut e.kind);
                if let Some(Kind::Townsperson { doing, .. }) = kind {
                    *doing = new;
                }
            }
            GameEvent::SkillUsed { caster, skill, at } => self.on_skill(caster, skill, at, now),
            GameEvent::XpGained { amount } => {
                let text = format!("You gained {amount} experience.");
                self.log.add(Tone::Gain, text, now);
                let at = self.me.position();
                self.effects
                    .add_text(at, format!("+{amount} XP"), HitKind::Reward, now);
            }
            GameEvent::LevelUp { id, level } => self.on_level(id, level, now),
            GameEvent::GoldLooted { amount } => {
                let text = format!("You looted {amount} gold.");
                self.log.add(Tone::Gain, text, now);
                self.cues.push(Cue::here(Sound::Coin));
            }
            GameEvent::ShopResult { req, result } => {
                let asked = self.shop_requests.close(req);
                match result {
                    Ok(()) => self.cues.push(Cue::here(Sound::Coin)),
                    Err(error) => {
                        let text = self.shop_error(asked, error);
                        self.refuse(text, now);
                    }
                }
            }
            GameEvent::Trade(event) => self.on_trade(&event, now),
            GameEvent::TalkLine { .. }
            | GameEvent::TalkOptions { .. }
            | GameEvent::TalkEnded { .. }
            | GameEvent::Quest { .. }
            | GameEvent::Notice { .. } => self.on_talk(event, now),
            GameEvent::Marks { marks } => self.on_marks(marks),
            GameEvent::Useful { objects } => self.useful = objects,
            GameEvent::QuestOffered {
                story,
                from,
                seconds,
            } => self.on_offer((story, from, seconds), now),
            GameEvent::StoriesReloaded => self.on_reload(),
            GameEvent::Logout(event) => self.on_logout(&event, now),
        }
    }

    fn on_logout(&mut self, event: &LogoutEvent, now: f64) {
        self.leaving = match event {
            LogoutEvent::Started { seconds } => {
                self.stop_attack();
                Some(Leaving {
                    to: self.destination,
                    until: Some(now + f64::from(*seconds)),
                })
            }
            LogoutEvent::Cancelled { .. } | LogoutEvent::InCombat { .. } => None,
        };
        if let Some(why) = text::logout_problem(event) {
            self.refuse(why, now);
        }
    }

    fn on_stats(&mut self, stats: SelfStats, now: f64) {
        self.show_healing(stats.hp, now);
        self.stats = stats;
    }

    fn on_health(&mut self, id: EntityId, hp: u32, max_hp: u32, now: f64) {
        if id == self.you {
            self.show_healing(hp, now);
            self.stats.hp = hp;
            self.stats.max_hp = max_hp;
        } else if let Some(entity) = self.entities.get_mut(&id) {
            entity.hp = hp;
            entity.max_hp = max_hp;
        }
    }

    /// The number above the player's head. Not for slow regeneration.
    fn show_healing(&mut self, hp: u32, now: f64) {
        const WORTH_SHOWING: u32 = 10;
        let healed = hp.saturating_sub(self.stats.hp);
        if healed >= WORTH_SHOWING && !self.dead {
            let at = self.me.position();
            self.effects
                .add_text(at, format!("+{healed}"), HitKind::Healed, now);
        }
    }

    /// Where someone is on the screen now.
    fn seen_at(&self, id: EntityId, now: f64) -> Option<engine::Vec3> {
        if id == self.you {
            Some(self.me.position())
        } else {
            self.entities.get(&id).map(|e| self.drawn(e, now).0)
        }
    }

    fn on_skill(&mut self, caster: EntityId, skill: SkillId, at: Option<protocol::Vec3>, now: f64) {
        if caster == self.you {
            self.skills.used(skill, now);
        }
        let Some(center) = self.seen_at(caster, now) else {
            return;
        };
        self.cues.push(Cue::at(Sound::Skill, center));
        let def = known(&self.data.skills, skill);
        if let (Some(at), Some(vfx)) = (at, def.and_then(|s| s.vfx.clone())) {
            let target = self.on_ground(to_glam(at));
            self.spells.push(Spell {
                caster,
                vfx,
                target,
            });
        }
        match def.map(|s| (s.effect, s.range)) {
            Some((SkillEffect::Heal, _)) => self.effects.flare(Flare::Glow { center }, now),
            Some((SkillEffect::AreaDamage, radius)) => {
                self.effects.swing(caster, now);
                self.effects.flare(Flare::Burst { center, radius }, now);
            }
            Some((SkillEffect::Damage | SkillEffect::Blast, _)) | None => {
                self.effects.swing(caster, now)
            }
        }
    }

    fn on_attack(
        &mut self,
        attacker: EntityId,
        target: EntityId,
        skill: Option<SkillId>,
        damage: u32,
        target_hp: u32,
        now: f64,
    ) {
        if target == self.you {
            self.stats.hp = target_hp;
        } else if let Some(entity) = self.entities.get_mut(&target) {
            entity.hp = target_hp;
        }
        let def = skill.and_then(|id| self.data.skills.get(id));
        // Of a blast the blow was long ago.
        if def.is_none_or(|s| s.effect != SkillEffect::Blast) {
            self.effects.swing(attacker, now);
        }
        self.effects.hit(target, now);
        let Some(at) = self.seen_at(target, now) else {
            return;
        };
        let thrown = def.is_some_and(|s| s.effect == SkillEffect::Damage && s.range > MELEE);
        if let (true, Some(from)) = (thrown, self.seen_at(attacker, now)) {
            self.effects.flare(Flare::Bolt { from, to: at }, now);
        }
        let (kind, sound) = match (attacker == self.you, target == self.you, skill) {
            (_, true, _) => (HitKind::Taken, Sound::Hurt),
            (true, _, Some(_)) => (HitKind::DealtSkill, Sound::Hit),
            (true, _, None) => (HitKind::Dealt, Sound::Hit),
            _ => (HitKind::Other, Sound::Hit),
        };
        self.cues.push(Cue::at(sound, at));
        self.effects.add_text(at, damage.to_string(), kind, now);
    }

    fn on_level(&mut self, id: EntityId, level: u8, now: f64) {
        if let Some(center) = self.seen_at(id, now) {
            self.effects.flare(Flare::Glow { center }, now);
            self.cues.push(Cue::at(Sound::LevelUp, center));
        }
        if id == self.you {
            self.stats.level = level;
            let text = format!("You reached level {level}!");
            self.log.add(Tone::Gain, text, now);
            let text = "You are stronger now. Health and mana are restored.";
            self.announce(format!("Level {level}"), text.into(), now);
        } else if let Some(entity) = self.entities.get_mut(&id) {
            let text = format!("{} reached level {level}.", entity.name);
            if let Kind::Player { level: shown, .. } = &mut entity.kind {
                *shown = level;
            }
            self.log.add(Tone::Info, text, now);
        }
    }

    fn on_trade(&mut self, event: &TradeEvent, now: f64) {
        let asked = self.trade.asked.as_ref().map(|a| a.name.clone());
        let open = self.trade.open.as_ref().map(|t| t.name.clone());
        let name = open.or(asked);
        match event {
            TradeEvent::Invited { name, .. } => {
                let text = format!("{name} wants to trade with you.");
                self.log.add(Tone::Info, text, now);
            }
            TradeEvent::Opened { name, .. } => {
                // Both windows need the same place and the same bag.
                self.shop = None;
                let text = format!("You are trading with {name}.");
                self.log.add(Tone::Info, text, now);
            }
            TradeEvent::Updated(_) => {}
            TradeEvent::Closed { reason } => {
                let text = text::trade_closed(*reason, name.as_deref());
                if *reason == TradeClosed::Completed {
                    self.cues.push(Cue::here(Sound::Coin));
                    self.log.add(Tone::Gain, text, now);
                } else {
                    self.refuse(text, now);
                }
            }
            TradeEvent::Rejected { reason } => {
                self.refuse(text::trade_error(*reason), now);
            }
        }
        let invite_seconds = self.invite_seconds();
        self.trade.on_event(event, invite_seconds, now);
    }

    fn on_death(&mut self, id: EntityId, killer: Option<EntityId>, now: f64) {
        if let Some(at) = self.seen_at(id, now) {
            self.cues.push(Cue::at(Sound::Death, at));
        }
        if id == self.you {
            self.dead = true;
            self.banner = None;
            self.announced.clear();
            self.stats.hp = 0;
            // The server ends the attack by itself.
            self.attacking = false;
            let killer = killer.and_then(|k| self.entities.get(&k));
            let text = match killer {
                Some(killer) => format!("You were killed by: {}.", killer.name),
                None => "You died.".to_owned(),
            };
            self.log.add(Tone::Problem, text, now);
            return;
        }
        if self.target == Some(id) {
            self.target_died = true;
            self.attacking = false;
        }
        if let Some(entity) = self.entities.get_mut(&id) {
            entity.dead = true;
            entity.hp = 0;
            if killer == Some(self.you) {
                let text = format!("You killed: {}.", entity.name);
                self.log.add(Tone::Info, text, now);
            }
        }
    }

    fn despawn(&mut self, id: EntityId, now: f64) {
        self.marks.remove(&id);
        let Some(entity) = self.entities.remove(&id) else {
            return;
        };
        if self.target == Some(id) {
            self.target = None;
            self.attacking = false;
        }
        if let Kind::Monster { id: monster, .. } = &entity.kind {
            if entity.dead {
                let (position, yaw) = self.drawn(&entity, now);
                self.effects.corpses.push(Corpse {
                    id,
                    monster: *monster,
                    position,
                    yaw,
                    start: now,
                });
            }
        }
    }
}
