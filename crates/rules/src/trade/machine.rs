//! The states of a trade, without items or gold and without any heap memory,
//! so that a model checker can explore it completely (see `proofs.rs`).

use super::TradeError;

/// One of the two parties of a trade.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    A,
    B,
}

impl Side {
    pub const BOTH: [Side; 2] = [Side::A, Side::B];

    pub fn other(self) -> Side {
        match self {
            Side::A => Side::B,
            Side::B => Side::A,
        }
    }

    /// Position in the pairs of this crate: A is 0, B is 1.
    pub fn index(self) -> usize {
        match self {
            Side::A => 0,
            Side::B => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TradeStatus {
    Open,
    /// The plan has been handed out. Final.
    Completed,
    /// Nothing changes hands. Final.
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Machine {
    pub(super) status: TradeStatus,
    /// Increases with every change of an offer and never repeats.
    pub(super) version: u32,
    /// Who has confirmed the current version.
    pub(super) confirmed: [bool; 2],
}

impl Machine {
    pub fn new() -> Self {
        Self {
            status: TradeStatus::Open,
            version: 1,
            confirmed: [false; 2],
        }
    }

    pub fn check_open(&self) -> Result<(), TradeError> {
        match self.status {
            TradeStatus::Open => Ok(()),
            TradeStatus::Completed | TradeStatus::Cancelled => Err(TradeError::Closed),
        }
    }

    /// One of the offers is replaced.
    pub fn change_offer(&mut self) -> Result<(), TradeError> {
        self.check_open()?;
        // Starting over at a used version could make an old confirmation count.
        self.version = self
            .version
            .checked_add(1)
            .ok_or(TradeError::TooManyChanges)?;
        self.confirmed = [false; 2];
        Ok(())
    }

    pub fn confirm(&mut self, side: Side, version: u32) -> Result<(), TradeError> {
        self.check_open()?;
        if version != self.version {
            return Err(TradeError::StaleVersion);
        }
        self.confirmed[side.index()] = true;
        Ok(())
    }

    /// Both have confirmed, so the trade may complete.
    pub fn check_ready(&self) -> Result<(), TradeError> {
        self.check_open()?;
        if self.confirmed == [true; 2] {
            Ok(())
        } else {
            Err(TradeError::NotConfirmed)
        }
    }

    pub fn complete(&mut self) -> Result<(), TradeError> {
        self.check_ready()?;
        self.status = TradeStatus::Completed;
        Ok(())
    }

    pub fn cancel(&mut self) -> Result<(), TradeError> {
        self.check_open()?;
        self.status = TradeStatus::Cancelled;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_is_never_used_again() {
        let mut machine = Machine {
            version: u32::MAX,
            ..Machine::new()
        };
        machine.confirm(Side::A, u32::MAX).unwrap();
        let before = machine.clone();
        assert_eq!(machine.change_offer(), Err(TradeError::TooManyChanges));
        assert_eq!(machine, before);
    }
}
