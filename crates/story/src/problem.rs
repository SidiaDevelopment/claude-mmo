use std::fmt;

use crate::NodeId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Severity {
    /// The story cannot be loaded.
    Error,
    /// It can, but something in it is probably not meant like that.
    Warning,
}

/// Something wrong with a story, in words for whoever draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub severity: Severity,
    /// The key of the story.
    pub story: String,
    /// None: it is about the story as a whole.
    pub node: Option<NodeId>,
    pub reason: String,
}

impl Problem {
    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }
}

/// `flour: node 3: there is no item "flower"`
impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: ", self.story)?;
        if let Some(node) = self.node {
            write!(f, "node {node}: ")?;
        }
        f.write_str(&self.reason)
    }
}
