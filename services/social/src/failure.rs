//! Why a request was not carried out.

use protocol::SocialError;

#[derive(Debug)]
pub enum Failure {
    /// The rules say no; the player is told why.
    Refused(SocialError),
    /// Someone else changed the same rows at the same moment. The whole
    /// transaction has to run again and decide anew.
    Conflict,
    Database(sqlx::Error),
}

impl From<SocialError> for Failure {
    fn from(error: SocialError) -> Self {
        Self::Refused(error)
    }
}

impl From<sqlx::Error> for Failure {
    fn from(error: sqlx::Error) -> Self {
        let code = error.as_database_error().and_then(|e| e.code());
        match code.as_deref() {
            // unique violation, serialization failure, deadlock
            Some("23505" | "40001" | "40P01") => Self::Conflict,
            _ => Self::Database(error),
        }
    }
}

/// Runs a transaction attempt again while it ends in `Failure::Conflict`.
macro_rules! retry {
    ($attempt:expr) => {{
        let mut attempts = 0;
        loop {
            attempts += 1;
            match $attempt.await {
                Err($crate::failure::Failure::Conflict) if attempts < 10 => {}
                result => break result,
            }
        }
    }};
}
pub(crate) use retry;
