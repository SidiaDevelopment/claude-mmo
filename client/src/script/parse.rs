//! Turns the text of a script into steps. Everything is checked here, so a
//! typing mistake is reported before anything runs.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use engine::KeyCode;

use super::condition::Condition;

const DEFAULT_STEP_TIMEOUT: Duration = Duration::from_secs(20);
const DEFAULT_OVERALL_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, PartialEq)]
pub enum Who {
    NearestMonster(Option<String>),
    Player(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// Log in; create the account first if there is none.
    Login {
        username: String,
        password: String,
    },
    /// Log in and accept any outcome.
    TryLogin {
        username: String,
        password: String,
    },
    Logout,
    Character(String),
    Enter,
    Leave,
    Wait(Duration),
    WaitUntil(Condition),
    Expect(Condition),
    /// Goes to the step after `end` if the condition holds.
    RepeatUntil {
        condition: Condition,
        end: usize,
    },
    /// Goes back to the `RepeatUntil`.
    End {
        start: usize,
    },
    WalkTo {
        x: f32,
        z: f32,
    },
    WalkToEntity {
        who: Who,
        stop: f32,
    },
    Hold {
        keys: Vec<KeyCode>,
        time: Duration,
    },
    Press(KeyCode),
    /// Degrees.
    Camera {
        yaw: f32,
        pitch: Option<f32>,
        distance: Option<f32>,
    },
    CameraBehind,
    Drag {
        right: f32,
        down: f32,
    },
    Scroll(f32),
    Target(Who),
    TargetTab,
    ClearTarget,
    Click(Who),
    ClickLoot,
    ClickGround,
    Attack,
    StopAttack,
    Skill,
    Kill(Option<String>),
    PickUp,
    PickUpAll,
    Inventory(bool),
    Help(bool),
    Equip(String),
    Unequip,
    MoveItem {
        template: String,
        slot: u16,
    },
    Destroy(String),
    Respawn,
    Screenshot(PathBuf),
    Exit,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScriptStep {
    pub step: Step,
    pub line: usize,
    pub text: String,
    pub timeout: Duration,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Script {
    pub steps: Vec<ScriptStep>,
    pub overall_timeout: Duration,
}

/// `variables` given on the command line win over `set` lines.
pub fn parse(text: &str, variables: &HashMap<String, String>) -> Result<Script> {
    let mut variables = variables.clone();
    let mut script = Script {
        steps: Vec::new(),
        overall_timeout: DEFAULT_OVERALL_TIMEOUT,
    };
    let mut timeout = DEFAULT_STEP_TIMEOUT;
    let mut open_loops = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        let at = || format!("script line {line}: {}", raw.trim());
        let words = raw.split('#').next().unwrap_or_default();
        let words = substitute(words, &variables).with_context(at)?;
        let words: Vec<&str> = words.split_whitespace().collect();
        let Some((name, rest)) = words.split_first() else {
            continue;
        };
        let mut args = Args { rest };
        match *name {
            "set" => {
                let key = args.word("a variable name").with_context(at)?.to_owned();
                let value = args.remaining("a value").with_context(at)?;
                variables.entry(key).or_insert(value);
            }
            "timeout" => timeout = args.seconds().with_context(at)?,
            "overall_timeout" => {
                script.overall_timeout = args.seconds().with_context(at)?;
            }
            _ => {
                let here = script.steps.len();
                let step = match *name {
                    "repeat_until" => {
                        open_loops.push((here, line));
                        let condition = condition(&mut args).with_context(at)?;
                        Step::RepeatUntil { condition, end: 0 }
                    }
                    "end" => {
                        let (start, _) = open_loops
                            .pop()
                            .context("`end` without `repeat_until`")
                            .with_context(at)?;
                        if let Step::RepeatUntil { end, .. } = &mut script.steps[start].step {
                            *end = here;
                        }
                        Step::End { start }
                    }
                    name => step(name, &mut args).with_context(at)?,
                };
                script.steps.push(ScriptStep {
                    step,
                    line,
                    text: words.join(" "),
                    timeout,
                });
            }
        }
        args.finish().with_context(at)?;
    }
    if let Some((_, line)) = open_loops.pop() {
        bail!("script line {line}: `repeat_until` without `end`");
    }
    ensure!(!script.steps.is_empty(), "the script has no steps");
    Ok(script)
}

fn step(name: &str, args: &mut Args) -> Result<Step> {
    Ok(match name {
        "login" | "try_login" => {
            let username = args.word("a user name")?.to_owned();
            let password = args.word("a password")?.to_owned();
            if name == "login" {
                Step::Login { username, password }
            } else {
                Step::TryLogin { username, password }
            }
        }
        "logout" => Step::Logout,
        "character" => {
            let name = args.word("a character name")?;
            ensure!(
                protocol::is_valid_name(name),
                "{name:?} is not allowed as a character name"
            );
            Step::Character(name.to_owned())
        }
        "enter" => Step::Enter,
        "leave" => Step::Leave,
        "wait" => Step::Wait(args.seconds()?),
        "wait_until" => Step::WaitUntil(condition(args)?),
        "expect" => Step::Expect(condition(args)?),
        "walk_to" => Step::WalkTo {
            x: args.number("x")?,
            z: args.number("z")?,
        },
        "walk_to_monster" => {
            // The key is optional, and so is the distance after it.
            let key = args.optional_word();
            Step::WalkToEntity {
                who: Who::NearestMonster(key),
                stop: args.optional_number("a distance")?.unwrap_or(1.8),
            }
        }
        "walk_to_player" => Step::WalkToEntity {
            who: Who::Player(args.word("a player name")?.to_owned()),
            stop: args.optional_number("a distance")?.unwrap_or(2.0),
        },
        "hold" => {
            let keys = args.word("keys such as w or w,d")?;
            Step::Hold {
                keys: keys.split(',').map(key).collect::<Result<_>>()?,
                time: args.seconds()?,
            }
        }
        "press" => Step::Press(key(args.word("a key")?)?),
        "camera" => Step::Camera {
            yaw: args.number("yaw in degrees")?,
            pitch: args.optional_number("pitch in degrees")?,
            distance: args.optional_number("a distance")?,
        },
        "camera_behind" => Step::CameraBehind,
        "drag" => Step::Drag {
            right: args.number("movement to the right")?,
            down: args.number("movement down")?,
        },
        "scroll" => Step::Scroll(args.number("wheel steps")?),
        "target" | "click" => {
            let what = args.word("nearest, tab, clear, loot, ground or player NAME")?;
            match (name, what) {
                ("target", "tab") => Step::TargetTab,
                ("target", "clear") => Step::ClearTarget,
                ("click", "loot") => Step::ClickLoot,
                ("click", "ground") => Step::ClickGround,
                (_, "nearest" | "player") => {
                    let who = if what == "nearest" {
                        Who::NearestMonster(args.optional_word())
                    } else {
                        Who::Player(args.word("a player name")?.to_owned())
                    };
                    if name == "target" {
                        Step::Target(who)
                    } else {
                        Step::Click(who)
                    }
                }
                _ => bail!("cannot {name} {what:?}"),
            }
        }
        "attack" => Step::Attack,
        "stop_attack" => Step::StopAttack,
        "skill" => Step::Skill,
        "kill" => Step::Kill(args.optional_word()),
        "pickup" => Step::PickUp,
        "pickup_all" => Step::PickUpAll,
        "inventory" | "help" => {
            let open = match args.word("open or close")? {
                "open" => true,
                "close" => false,
                other => bail!("expected open or close, not {other:?}"),
            };
            if name == "inventory" {
                Step::Inventory(open)
            } else {
                Step::Help(open)
            }
        }
        "equip" => Step::Equip(args.word("an item template")?.to_owned()),
        "unequip" => Step::Unequip,
        "move_item" => Step::MoveItem {
            template: args.word("an item template")?.to_owned(),
            slot: args.whole("a bag slot")?.try_into().context("bag slot")?,
        },
        "destroy" => Step::Destroy(args.word("an item template")?.to_owned()),
        "respawn" => Step::Respawn,
        "screenshot" => Step::Screenshot(args.remaining("a file name")?.into()),
        "exit" => Step::Exit,
        _ => bail!("unknown step {name:?}"),
    })
}

fn condition(args: &mut Args) -> Result<Condition> {
    let name = args.word("a condition")?;
    Ok(match name {
        "not" => Condition::Not(Box::new(condition(args)?)),
        "at_login" => Condition::AtLogin,
        "at_characters" => Condition::AtCharacters,
        "in_world" => Condition::InWorld,
        "player" => Condition::Player(
            args.word("a player name")?.to_owned(),
            args.optional_number("a distance")?,
        ),
        "monster" => Condition::Monster(args.optional_word()),
        "loot" => Condition::Loot,
        "has_target" => Condition::HasTarget,
        "target_dead" => Condition::TargetDead,
        "attacking" => Condition::Attacking,
        "dead" => Condition::Dead,
        "item" => Condition::Item(args.word("an item template")?.to_owned()),
        "equipped" => Condition::Equipped(args.word("an item template")?.to_owned()),
        "hp_below" => Condition::HpBelow(args.whole("health")?),
        "hp_above" => Condition::HpAbove(args.whole("health")?),
        "attack_above" => Condition::AttackAbove(args.whole("attack")?),
        "near" => Condition::Near {
            x: args.number("x")?,
            z: args.number("z")?,
            radius: args.optional_number("a radius")?.unwrap_or(0.5),
        },
        _ => bail!("unknown condition {name:?}"),
    })
}

fn key(name: &str) -> Result<KeyCode> {
    Ok(match name.to_ascii_lowercase().as_str() {
        "w" => KeyCode::KeyW,
        "a" => KeyCode::KeyA,
        "s" => KeyCode::KeyS,
        "d" => KeyCode::KeyD,
        "f" => KeyCode::KeyF,
        "e" => KeyCode::KeyE,
        "i" => KeyCode::KeyI,
        "h" => KeyCode::KeyH,
        "r" => KeyCode::KeyR,
        "1" => KeyCode::Digit1,
        "tab" => KeyCode::Tab,
        "esc" => KeyCode::Escape,
        other => bail!("unknown key {other:?}"),
    })
}

/// Replaces `${name}`.
fn substitute(text: &str, variables: &HashMap<String, String>) -> Result<String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("${") {
        let (name, after) = after.split_once('}').context("`${` without `}`")?;
        out += before;
        out += variables
            .get(name)
            .with_context(|| format!("variable {name:?} is not set; use --var {name}=VALUE"))?;
        rest = after;
    }
    Ok(out + rest)
}

struct Args<'a> {
    rest: &'a [&'a str],
}

impl<'a> Args<'a> {
    fn next(&mut self) -> Option<&'a str> {
        let (first, rest) = self.rest.split_first()?;
        self.rest = rest;
        Some(first)
    }

    fn word(&mut self, what: &str) -> Result<&'a str> {
        self.next().with_context(|| format!("expected {what}"))
    }

    /// The next word unless it is a number.
    fn optional_word(&mut self) -> Option<String> {
        let next = self.rest.first()?;
        if next.parse::<f32>().is_ok() {
            return None;
        }
        self.next().map(str::to_owned)
    }

    fn remaining(&mut self, what: &str) -> Result<String> {
        ensure!(!self.rest.is_empty(), "expected {what}");
        Ok(std::mem::take(&mut self.rest).join(" "))
    }

    fn number(&mut self, what: &str) -> Result<f32> {
        let word = self.word(what)?;
        let number: f32 = word
            .parse()
            .with_context(|| format!("{word:?} is not a number ({what})"))?;
        ensure!(number.is_finite(), "{word:?} is not a number ({what})");
        Ok(number)
    }

    fn optional_number(&mut self, what: &str) -> Result<Option<f32>> {
        if self.rest.is_empty() {
            return Ok(None);
        }
        self.number(what).map(Some)
    }

    fn whole(&mut self, what: &str) -> Result<u32> {
        let word = self.word(what)?;
        word.parse()
            .with_context(|| format!("{word:?} is not a whole number ({what})"))
    }

    fn seconds(&mut self) -> Result<Duration> {
        let seconds = self.number("seconds")?;
        Duration::try_from_secs_f32(seconds).context("seconds must not be negative")
    }

    fn finish(self) -> Result<()> {
        ensure!(self.rest.is_empty(), "too much: {:?}", self.rest.join(" "));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(text: &str) -> Vec<Step> {
        let script = parse(text, &HashMap::new()).unwrap();
        script.steps.into_iter().map(|s| s.step).collect()
    }

    fn error(text: &str) -> String {
        format!("{:#}", parse(text, &HashMap::new()).unwrap_err())
    }

    #[test]
    fn reads_steps_comments_and_timeouts() {
        let text = "# a comment\n\nlogin Alice secret123\ntimeout 5\n  wait 1.5 # rest\n\
                    overall_timeout 60\nscreenshot shots/a b.png\n";
        let script = parse(text, &HashMap::new()).unwrap();
        assert_eq!(script.overall_timeout, Duration::from_secs(60));
        assert_eq!(script.steps.len(), 3);
        assert_eq!(script.steps[0].timeout, DEFAULT_STEP_TIMEOUT);
        assert_eq!(script.steps[1].timeout, Duration::from_secs(5));
        assert_eq!(script.steps[1].line, 5);
        assert_eq!(
            script.steps[1].step,
            Step::Wait(Duration::from_millis(1500))
        );
        let path = PathBuf::from("shots/a b.png");
        assert_eq!(script.steps[2].step, Step::Screenshot(path));
    }

    #[test]
    fn optional_arguments() {
        let monster = |key: Option<&str>, stop| Step::WalkToEntity {
            who: Who::NearestMonster(key.map(str::to_owned)),
            stop,
        };
        assert_eq!(
            steps("walk_to_monster\nwalk_to_monster 3\nwalk_to_monster wolf 4"),
            [
                monster(None, 1.8),
                monster(None, 3.0),
                monster(Some("wolf"), 4.0)
            ]
        );
        assert_eq!(
            steps("wait_until not player Bob 3"),
            [Step::WaitUntil(Condition::Not(Box::new(
                Condition::Player("Bob".into(), Some(3.0))
            )))]
        );
    }

    #[test]
    fn loops_know_both_ends() {
        let s = steps("repeat_until item x\nrepeat_until dead\nwait 1\nend\nkill\nend\nexit");
        assert!(matches!(s[0], Step::RepeatUntil { end: 5, .. }));
        assert!(matches!(s[1], Step::RepeatUntil { end: 3, .. }));
        assert_eq!(s[3], Step::End { start: 1 });
        assert_eq!(s[5], Step::End { start: 0 });
        assert!(error("repeat_until dead\nwait 1").contains("without `end`"));
        assert!(error("end").contains("without `repeat_until`"));
    }

    #[test]
    fn variables() {
        let text = "set name Alice\nlogin ${name} pw${name}1\n";
        let login = |name: &str| Step::Login {
            username: name.into(),
            password: format!("pw{name}1"),
        };
        assert_eq!(steps(text), [login("Alice")]);
        let given = HashMap::from([("name".to_owned(), "Bob".to_owned())]);
        assert_eq!(parse(text, &given).unwrap().steps[0].step, login("Bob"));
        assert!(error("login ${who} x").contains("--var who=VALUE"));
    }

    #[test]
    fn mistakes_name_the_line() {
        for (text, expected) in [
            ("wait 1\ndance", "script line 2: dance"),
            ("walk_to 1", "expected z"),
            ("walk_to 1 north", "not a number"),
            ("wait NaN", "not a number"),
            ("wait -1", "negative"),
            ("exit now", "too much"),
            ("wait_until rain", "unknown condition"),
            ("hold q 1", "unknown key"),
            ("character 1x", "not allowed"),
            ("# nothing", "no steps"),
        ] {
            let error = error(text);
            assert!(error.contains(expected), "{text}: {error}");
        }
    }
}
