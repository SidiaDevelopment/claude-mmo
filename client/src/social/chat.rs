//! The chat window's lines, and what a typed line means.

use std::collections::VecDeque;

use protocol::{ChatChannel, ChatScope, MAX_CHAT_LEN};

const MAX_LINES: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Message(ChatScope),
    /// About friends, party and guild; nobody said it.
    Notice,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub kind: Kind,
    /// `None` for notices.
    pub from: Option<String>,
    pub text: String,
    pub time: f64,
}

#[derive(Debug, Default)]
pub struct ChatLog {
    lines: VecDeque<Line>,
    last_whisper: Option<String>,
    /// Grows with every line, also when old ones are dropped.
    pub total: u64,
}

impl ChatLog {
    pub fn message(&mut self, scope: ChatScope, from: &str, text: &str, now: f64) {
        if scope == ChatScope::Whisper {
            self.last_whisper = Some(from.to_owned());
        }
        // The server allows no control characters; other servers might.
        let text = text.chars().filter(|c| !c.is_control()).collect();
        self.add(Kind::Message(scope), Some(from.to_owned()), text, now);
    }

    pub fn add(&mut self, kind: Kind, from: Option<String>, text: String, time: f64) {
        self.total += 1;
        self.lines.push_back(Line {
            kind,
            from,
            text,
            time,
        });
        while self.lines.len() > MAX_LINES {
            self.lines.pop_front();
        }
    }

    pub fn lines(&self) -> impl Iterator<Item = &Line> {
        self.lines.iter()
    }

    /// Who whispered to the player last, for `/r`.
    pub fn last_whisper(&self) -> Option<&str> {
        self.last_whisper.as_deref()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Parsed {
    Nothing,
    /// A command without text: only choose the channel.
    Switch(ChatChannel),
    Send(ChatChannel, String),
}

pub const COMMANDS: &str =
    "/a everyone, /m this map, /p party, /g guild, /w NAME whisper, /r reply";

/// Reads a typed line. `current` is the chosen channel, `last_whisper` whom
/// `/r` answers.
pub fn parse(
    line: &str,
    current: &ChatChannel,
    last_whisper: Option<&str>,
) -> Result<Parsed, String> {
    let line = line.trim();
    let (channel, text, command) = match line.strip_prefix('/') {
        None => (current.clone(), line, false),
        Some(rest) => {
            let (command, text) = split_word(rest);
            let (channel, text) = match command.to_ascii_lowercase().as_str() {
                "a" | "all" | "global" => (ChatChannel::Global, text),
                "m" | "map" => (ChatChannel::Map, text),
                "p" | "party" => (ChatChannel::Party, text),
                "g" | "guild" => (ChatChannel::Guild, text),
                "w" | "whisper" => {
                    let (to, text) = split_word(text);
                    if to.is_empty() {
                        return Err("Whisper to whom? Write /w NAME and your message.".into());
                    }
                    (whisper(to)?, text)
                }
                "r" | "reply" => {
                    let to = last_whisper.ok_or("Nobody has whispered to you yet.")?;
                    (whisper(to)?, text)
                }
                _ => return Err(format!("There is no command /{command}. Use {COMMANDS}.")),
            };
            (channel, text, true)
        }
    };
    if text.is_empty() {
        return Ok(if command {
            Parsed::Switch(channel)
        } else {
            Parsed::Nothing
        });
    }
    if text.len() > MAX_CHAT_LEN {
        return Err(format!(
            "That message is too long. It has {} characters, {MAX_CHAT_LEN} are allowed.",
            text.len()
        ));
    }
    if !protocol::is_valid_chat_text(text) {
        return Err("That message contains characters that cannot be sent.".into());
    }
    Ok(Parsed::Send(channel, text.to_owned()))
}

fn whisper(to: &str) -> Result<ChatChannel, String> {
    if protocol::is_valid_name(to) {
        Ok(ChatChannel::Whisper { to: to.to_owned() })
    } else {
        Err(format!("\"{to}\" is not a player's name."))
    }
}

fn split_word(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    match text.split_once(char::is_whitespace) {
        Some((word, rest)) => (word, rest.trim_start()),
        None => (text, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> Result<Parsed, String> {
        parse(line, &ChatChannel::Map, Some("Bob"))
    }

    fn send(channel: ChatChannel, text: &str) -> Result<Parsed, String> {
        Ok(Parsed::Send(channel, text.into()))
    }

    fn to(name: &str) -> ChatChannel {
        ChatChannel::Whisper { to: name.into() }
    }

    #[test]
    fn plain_text_goes_to_the_chosen_channel() {
        assert_eq!(read("  hi all "), send(ChatChannel::Map, "hi all"));
        assert_eq!(read("   "), Ok(Parsed::Nothing));
    }

    #[test]
    fn prefixes_choose_the_channel() {
        assert_eq!(read("/a hi"), send(ChatChannel::Global, "hi"));
        assert_eq!(read("/P  hi you"), send(ChatChannel::Party, "hi you"));
        assert_eq!(read("/g hi"), send(ChatChannel::Guild, "hi"));
        assert_eq!(read("/map hi"), send(ChatChannel::Map, "hi"));
        assert_eq!(
            read("/w Ann see you / there"),
            send(to("Ann"), "see you / there")
        );
        assert_eq!(read("/r ok"), send(to("Bob"), "ok"));
        assert_eq!(read("/g"), Ok(Parsed::Switch(ChatChannel::Guild)));
        assert_eq!(read("/w Ann"), Ok(Parsed::Switch(to("Ann"))));
    }

    #[test]
    fn mistakes_are_explained_and_nothing_is_sent() {
        assert!(read("/dance now").unwrap_err().contains("/dance"));
        assert!(read("/w").unwrap_err().contains("NAME"));
        assert!(read("/w b@d hi").unwrap_err().contains("not a player"));
        let nobody = parse("/r hi", &ChatChannel::Map, None);
        assert!(nobody.unwrap_err().contains("Nobody"));
        let long = "x".repeat(MAX_CHAT_LEN + 1);
        assert!(read(&long).unwrap_err().contains("too long"));
        assert!(read(&long[1..]).is_ok());
        assert!(read("a\u{7}b").is_err());
    }

    #[test]
    fn the_log_remembers_who_whispered_and_forgets_old_lines() {
        let mut log = ChatLog::default();
        log.message(ChatScope::Global, "Ann", "hi\nthere", 0.0);
        assert_eq!(log.last_whisper(), None);
        assert_eq!(log.lines().next().unwrap().text, "hithere");
        log.message(ChatScope::Whisper, "Bob", "psst", 1.0);
        log.message(ChatScope::WhisperTo { to: "Cid".into() }, "Me", "hey", 2.0);
        assert_eq!(log.last_whisper(), Some("Bob"));
        for _ in 0..MAX_LINES {
            log.add(Kind::Notice, None, "x".into(), 3.0);
        }
        assert_eq!(log.lines().count(), MAX_LINES);
        assert_eq!(log.total, MAX_LINES as u64 + 3);
    }
}
