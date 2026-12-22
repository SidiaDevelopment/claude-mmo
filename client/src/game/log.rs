//! The message log at the edge of the screen.

use std::collections::VecDeque;

const MAX_LINES: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Info,
    /// Something good happened: loot.
    Gain,
    /// A request was refused, or something bad happened.
    Problem,
}

#[derive(Debug, Clone)]
pub struct Line {
    pub text: String,
    pub tone: Tone,
    pub time: f64,
    /// How often the same line came in a row.
    pub count: u32,
}

#[derive(Debug, Default)]
pub struct MessageLog {
    lines: VecDeque<Line>,
}

impl MessageLog {
    pub fn add(&mut self, tone: Tone, text: impl Into<String>, now: f64) {
        let text = text.into();
        if let Some(last) = self.lines.back_mut() {
            if last.text == text && now - last.time < 5.0 {
                last.count += 1;
                last.time = now;
                return;
            }
        }
        self.lines.push_back(Line {
            text,
            tone,
            time: now,
            count: 1,
        });
        while self.lines.len() > MAX_LINES {
            self.lines.pop_front();
        }
    }

    /// Lines younger than `seconds`, at most `max`, oldest first.
    pub fn recent(&self, now: f64, seconds: f64, max: usize) -> impl Iterator<Item = &Line> {
        let skip = self.lines.len().saturating_sub(max);
        self.lines
            .iter()
            .skip(skip)
            .filter(move |l| now - l.time < seconds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeats_are_counted_and_old_lines_disappear() {
        let mut log = MessageLog::default();
        log.add(Tone::Problem, "Too far away.", 1.0);
        log.add(Tone::Problem, "Too far away.", 2.0);
        log.add(Tone::Info, "Hello.", 3.0);
        let lines: Vec<_> = log.recent(3.0, 8.0, 6).collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].count, 2);
        assert_eq!(log.recent(10.5, 8.0, 6).count(), 1);
        assert_eq!(log.recent(3.0, 8.0, 1).count(), 1);
    }
}
