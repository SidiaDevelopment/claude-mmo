use crate::{NodeId, VarId};

/// A text with places to be filled in: `{player}`, `{var:<id>}` and
/// `{box:<id>}`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Text(Vec<Part>);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Plain(String),
    Player,
    Shown(Shown),
}

/// A number that a text shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    Var(VarId),
    /// What a value box gives.
    Box(NodeId),
}

impl Text {
    /// Also says everything that is wrong with it.
    pub(crate) fn parse(text: &str) -> (Self, Vec<String>) {
        let (mut pieces, mut problems) = (Vec::new(), Vec::new());
        let mut rest = text;
        while let Some(start) = rest.find(['{', '}']) {
            let (plain, from) = rest.split_at(start);
            if !plain.is_empty() {
                pieces.push(Part::Plain(plain.to_owned()));
            }
            let end = from.find('}').filter(|_| from.starts_with('{'));
            let Some(end) = end else {
                problems.push("a { or } in a text without its other half".to_owned());
                return (Self(pieces), problems);
            };
            let name = &from[1..end];
            let number = name.split_once(':');
            let number = number.and_then(|(what, id)| Some((what, id.parse().ok()?)));
            match (name, number) {
                ("player", _) => pieces.push(Part::Player),
                (_, Some(("var", id))) => pieces.push(Part::Shown(Shown::Var(VarId(id)))),
                (_, Some(("box", id))) => pieces.push(Part::Shown(Shown::Box(NodeId(id)))),
                _ => problems.push(format!(
                    "{{{name}}} in a text means nothing; there are {{player}}, {{var:<id>}} \
                     and {{box:<id>}}"
                )),
            }
            rest = &from[end + 1..];
        }
        if !rest.is_empty() {
            pieces.push(Part::Plain(rest.to_owned()));
        }
        (Self(pieces), problems)
    }

    /// The numbers that it shows.
    pub fn shows(&self) -> impl Iterator<Item = Shown> + '_ {
        self.0.iter().filter_map(|piece| match piece {
            Part::Shown(shown) => Some(*shown),
            _ => None,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Writes the numbers into it that are always the same.
    pub(crate) fn settle(&mut self, number: impl Fn(Shown) -> Option<i64>) {
        for piece in &mut self.0 {
            if let Part::Shown(shown) = piece {
                if let Some(number) = number(*shown) {
                    *piece = Part::Plain(number.to_string());
                }
            }
        }
    }

    /// `numbers`: one for each that it [shows](Self::shows), in order. One that
    /// is missing is a "?".
    pub fn fill_in(&self, player: &str, numbers: &[i64]) -> String {
        let mut numbers = numbers.iter();
        self.fill(player, |_| {
            let number = numbers.next();
            number.map_or_else(|| "?".into(), i64::to_string)
        })
    }

    /// `number`: how a number is shown that belongs to the story of the text.
    pub fn fill(&self, player: &str, mut number: impl FnMut(Shown) -> String) -> String {
        let mut filled = String::new();
        for piece in &self.0 {
            match piece {
                Part::Plain(text) => filled.push_str(text),
                Part::Player => filled.push_str(player),
                Part::Shown(shown) => filled.push_str(&number(*shown)),
            }
        }
        filled
    }
}

/// The boxes that a text as it is in the file shows.
pub(crate) fn boxes(text: &str) -> Vec<NodeId> {
    let mut boxes = Vec::new();
    replace_boxes(text, |id| {
        boxes.push(id);
        None
    });
    boxes
}

/// Something else in the places of boxes in a text as it is in the file. None
/// leaves it as it is.
pub(crate) fn replace_boxes(text: &str, mut to: impl FnMut(NodeId) -> Option<String>) -> String {
    const BEGIN: &str = "{box:";
    let (mut done, mut rest) = (String::new(), text);
    while let Some(start) = rest.find(BEGIN) {
        let id = &rest[start + BEGIN.len()..];
        let end = id.find('}');
        let id = end.and_then(|end| id[..end].parse().ok()).map(NodeId);
        let new = id.and_then(&mut to);
        let after = start + BEGIN.len() + end.filter(|_| id.is_some()).map_or(0, |end| end + 1);
        match new {
            Some(new) => {
                done.push_str(&rest[..start]);
                done.push_str(&new);
            }
            None => done.push_str(&rest[..after]),
        }
        rest = &rest[after..];
    }
    done.push_str(rest);
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_filled_in() {
        let (mut text, problems) = Text::parse("{player}, that makes {var:3} of {box:4}.");
        assert!(problems.is_empty());
        let shows = [Shown::Var(VarId(3)), Shown::Box(NodeId(4))];
        assert_eq!(text.shows().collect::<Vec<_>>(), shows);
        let fill = |text: &Text| {
            text.fill("{var:3}", |shown| match shown {
                Shown::Var(id) => format!("-{id}"),
                Shown::Box(id) => format!("+{id}"),
            })
        };
        assert_eq!(fill(&text), "{var:3}, that makes -3 of +4.");
        text.settle(|shown| (shown == shows[1]).then_some(80));
        assert_eq!(fill(&text), "{var:3}, that makes -3 of 80.");
        assert!(Text::parse("").0.is_empty());
    }

    #[test]
    fn mistakes_are_found() {
        for (text, count) in [
            ("{name} and {var:x} and {}", 3),
            ("{player", 1),
            ("player}", 1),
            ("{var:70000}", 1),
            ("{box:} {box:-1} {bax:1}", 3),
        ] {
            assert_eq!(Text::parse(text).1.len(), count, "{text}");
        }
    }

    #[test]
    fn boxes_in_a_text_are_found_and_replaced() {
        let text = "{box:1}{box:x} é {box:22} {box:";
        assert_eq!(boxes(text), [NodeId(1), NodeId(22)]);
        let new = replace_boxes(text, |id| (id.0 == 22).then(|| "{box:5}".into()));
        assert_eq!(new, "{box:1}{box:x} é {box:5} {box:");
    }
}
