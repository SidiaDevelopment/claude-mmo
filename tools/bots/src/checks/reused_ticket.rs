//! `bots check reused-ticket`: a login ticket opens one session, once.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use netclient::ConnectError;
use protocol::HelloReject;
use tokio::sync::Barrier;
use tokio::task::JoinSet;

use crate::backend::Backend;
use crate::bot::{Account, Bot};
use crate::crew::Crew;
use crate::fighter::Style;

const ROUNDS: usize = 10;
const AT_ONCE: usize = 8;

pub async fn run(backend: &'static Backend) -> Result<String> {
    let expired = tokio::spawn(expired(backend));
    sequential(backend).await?;
    let refused = simultaneous(backend).await?;
    let waited = expired.await.context("a bot crashed")??;
    println!("a ticket used after {waited} s was refused");
    Ok(format!(
        "1 + {ROUNDS} tickets reused, {} second uses refused, 1 expired ticket refused",
        refused + 1
    ))
}

/// Whether a use of a ticket was refused as it should be. Any other failure
/// is an error, so that an outage does not look like a refusal.
fn is_refused(result: Result<netclient::Session>) -> Result<bool> {
    match result {
        Ok(_) => Ok(false),
        Err(error) => match error.downcast_ref() {
            Some(ConnectError::Rejected(HelloReject::BadTicket)) => Ok(true),
            _ => Err(error),
        },
    }
}

async fn sequential(backend: &'static Backend) -> Result<()> {
    let account = Account::register(backend).await?;
    let ticket = account.ticket(backend).await?;
    let session = account.connect_with(backend, &ticket).await?;
    let mut bot = Bot::with_session(backend, account.clone(), session);
    bot.create_character().await?;
    bot.enter_world().await?;

    let mut crew = Crew::new(Style {
        peaceful: true,
        ..Style::default()
    });
    let home = bot.me()?.position;
    crew.add_at(bot, home)?;
    tokio::time::sleep(Duration::from_secs(1)).await;
    ensure!(
        is_refused(account.connect_with(backend, &ticket).await)?,
        "the same ticket worked a second time"
    );
    let walked = crew.logs()[0].walked;
    tokio::time::sleep(Duration::from_secs(3)).await;
    crew.ensure_alive().await?;
    let silence = crew.ensure_undisturbed(0, Duration::from_secs(1))?;
    let more = crew.logs()[0].walked - walked;
    ensure!(
        more > 1.0,
        "the first session stopped moving after the second use of its ticket"
    );
    println!(
        "second use refused; the first session walked on {more:.1} m, longest pause between updates {} ms",
        silence.as_millis()
    );
    for bot in crew.dismiss().await? {
        bot.disconnect().await;
    }
    Ok(())
}

async fn simultaneous(backend: &'static Backend) -> Result<usize> {
    let mut refused = 0;
    for round in 1..=ROUNDS {
        let account = Account::register(backend).await?;
        let ticket = account.ticket(backend).await?;
        let barrier = Arc::new(Barrier::new(AT_ONCE));
        let mut attempts = JoinSet::new();
        for _ in 0..AT_ONCE {
            let (account, ticket, barrier) = (account.clone(), ticket.clone(), barrier.clone());
            attempts.spawn(async move {
                barrier.wait().await;
                account.connect_with(backend, &ticket).await
            });
        }
        let mut winners = Vec::new();
        while let Some(result) = attempts.join_next().await {
            match result.context("a bot crashed")? {
                Ok(session) => winners.push(session),
                Err(error) => refused += usize::from(is_refused(Err(error))?),
            }
        }
        if winners.len() != 1 {
            bail!(
                "round {round}: {} of {AT_ONCE} simultaneous uses of one ticket worked",
                winners.len()
            );
        }
        for session in winners {
            let mut bot = Bot::with_session(backend, account.clone(), session);
            bot.ping().await.context("the session that won")?;
            bot.disconnect().await;
        }
    }
    println!("{ROUNDS} rounds of {AT_ONCE} simultaneous uses: exactly one worked each time, {refused} were refused");
    Ok(refused)
}

async fn expired(backend: &'static Backend) -> Result<u64> {
    let account = Account::register(backend).await?;
    let ticket = account.ticket(backend).await?;
    let wait = ticket.expires_in_secs + 2;
    ensure!(
        wait < 300,
        "tickets are valid for {} s, which is far too long",
        ticket.expires_in_secs
    );
    tokio::time::sleep(Duration::from_secs(wait)).await;
    ensure!(
        is_refused(account.connect_with(backend, &ticket).await)?,
        "a ticket still worked after {wait} s"
    );
    Ok(wait)
}
