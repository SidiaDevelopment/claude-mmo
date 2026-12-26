use crate::VarId;

/// A text with places to be filled in: `{player}` and `{var:<id>}`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Text(Vec<Piece>);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    Plain(String),
    Player,
    Var(VarId),
}

impl Text {
    /// Also says everything that is wrong with it.
    pub(crate) fn parse(text: &str) -> (Self, Vec<String>) {
        let (mut pieces, mut problems) = (Vec::new(), Vec::new());
        let mut rest = text;
        while let Some(start) = rest.find(['{', '}']) {
            let (plain, from) = rest.split_at(start);
            if !plain.is_empty() {
                pieces.push(Piece::Plain(plain.to_owned()));
            }
            let end = from.find('}').filter(|_| from.starts_with('{'));
            let Some(end) = end else {
                problems.push("a { or } in a text without its other half".to_owned());
                return (Self(pieces), problems);
            };
            let name = &from[1..end];
            let var = name.strip_prefix("var:").map(str::parse);
            match (name, var) {
                ("player", _) => pieces.push(Piece::Player),
                (_, Some(Ok(id))) => pieces.push(Piece::Var(VarId(id))),
                _ => problems.push(format!(
                    "{{{name}}} in a text means nothing; there are {{player}} and {{var:<id>}}"
                )),
            }
            rest = &from[end + 1..];
        }
        if !rest.is_empty() {
            pieces.push(Piece::Plain(rest.to_owned()));
        }
        (Self(pieces), problems)
    }

    pub(crate) fn vars(&self) -> impl Iterator<Item = VarId> + '_ {
        self.0.iter().filter_map(|piece| match piece {
            Piece::Var(id) => Some(*id),
            _ => None,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `var`: the value of a variable of the story that the text belongs to.
    pub fn fill(&self, player: &str, var: impl Fn(VarId) -> i32) -> String {
        self.with(player, |id| var(id).to_string())
    }

    pub(crate) fn with(&self, player: &str, var: impl Fn(VarId) -> String) -> String {
        let mut filled = String::new();
        for piece in &self.0 {
            match piece {
                Piece::Plain(text) => filled.push_str(text),
                Piece::Player => filled.push_str(player),
                Piece::Var(id) => filled.push_str(&var(*id)),
            }
        }
        filled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_filled_in() {
        let (text, problems) = Text::parse("{player}, that makes {var:3} of {var:4}.");
        assert!(problems.is_empty());
        let filled = text.fill("{var:3}", |v| i32::from(v.0) * -10);
        assert_eq!(filled, "{var:3}, that makes -30 of -40.");
        assert_eq!(text.vars().collect::<Vec<_>>(), [VarId(3), VarId(4)]);
        assert!(Text::parse("").0.is_empty());
    }

    #[test]
    fn mistakes_are_found() {
        for (text, count) in [
            ("{name} and {var:x} and {}", 3),
            ("{player", 1),
            ("player}", 1),
            ("{var:70000}", 1),
        ] {
            assert_eq!(Text::parse(text).1.len(), count, "{text}");
        }
    }
}
