use super::TradeError;

/// The most gold a character can have: what a BIGINT column holds.
const MAX_GOLD: u64 = i64::MAX as u64;

/// What a trade does to the gold of one side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GoldChange {
    /// 0 if nothing changes; the database wants no audit row then.
    pub delta: i64,
    pub balance_after: u64,
}

/// Each side pays what it offered and gets what the other offered. The two
/// deltas always sum to zero.
pub(super) fn settle(balances: [u64; 2], offered: [u64; 2]) -> Result<[GoldChange; 2], TradeError> {
    let settle_one = |balance: u64, pays: u64, gets: u64| {
        let rest = balance.checked_sub(pays).ok_or(TradeError::NotEnoughGold)?;
        let balance_after = rest
            .checked_add(gets)
            .filter(|after| *after <= MAX_GOLD && balance <= MAX_GOLD)
            .ok_or(TradeError::TooMuchGold)?;
        // Both are at most MAX_GOLD here, so neither the casts nor the
        // difference can overflow.
        Ok(GoldChange {
            delta: balance_after as i64 - balance as i64,
            balance_after,
        })
    };
    Ok([
        settle_one(balances[0], offered[0], offered[1])?,
        settle_one(balances[1], offered[1], offered[0])?,
    ])
}
