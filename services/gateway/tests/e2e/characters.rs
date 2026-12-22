//! Creating and listing characters, and the separation of accounts.

use protocol::*;
use sqlx::PgPool;
use uuid::Uuid;

use crate::support::*;

fn failed(error: WorldError) -> ServerMsg {
    ServerMsg::WorldRequestFailed { error }
}

#[sqlx::test(migrations = "../../migrations")]
async fn create_and_list(pool: PgPool) {
    let env = Env::new(pool).await;
    env.register("Alice").await;
    let mut alice = env.log_in("Alice").await;
    alice.send(&ClientMsg::ListCharacters).await;
    assert_eq!(alice.recv().await, ServerMsg::Characters { list: vec![] });

    let mut create = async |name: &str| {
        alice
            .send(&ClientMsg::CreateCharacter { name: name.into() })
            .await;
        alice.recv().await
    };
    for name in [
        "",
        "ab",
        "way too long a name for this",
        "1st",
        "a b c",
        "\0\0\0\0",
    ] {
        assert_eq!(
            create(name).await,
            failed(WorldError::InvalidName),
            "{name:?}"
        );
    }
    let mut created = Vec::new();
    for name in ["Aaa", "Bbb", "Ccc"] {
        let ServerMsg::CharacterCreated { character } = create(name).await else {
            panic!("not created")
        };
        assert_eq!(
            (character.name.as_str(), character.map.as_str()),
            (name, "meadow")
        );
        created.push(character);
    }
    assert_eq!(create("aAA").await, failed(WorldError::NameTaken));
    let ServerMsg::CharacterCreated { character } = create("Ddd").await else {
        panic!("not created")
    };
    created.push(character);
    assert_eq!(create("Eee").await, failed(WorldError::TooManyCharacters));

    // Requests sent in one go are answered in order.
    alice.send(&ClientMsg::ListCharacters).await;
    alice.send(&ClientMsg::Ping { nonce: 5 }).await;
    assert_eq!(alice.recv().await, ServerMsg::Characters { list: created });
    assert_eq!(alice.recv().await, ServerMsg::Pong { nonce: 5 });
}

#[sqlx::test(migrations = "../../migrations")]
async fn other_accounts_characters_are_out_of_reach(pool: PgPool) {
    let (env, core) = Env::with_core(pool).await;
    let (_alice, hers) = env.player("Alice").await;
    let (mut bob, his) = env.player("Bob").await;
    assert_eq!(
        bob.request_enter(hers).await,
        failed(WorldError::NoSuchCharacter)
    );
    assert_eq!(
        bob.request_enter(Uuid::new_v4()).await,
        failed(WorldError::NoSuchCharacter)
    );
    assert_eq!(env.owner(hers).await, (None, 0));
    assert_eq!(core.events(), []);

    bob.send(&ClientMsg::ListCharacters).await;
    let ServerMsg::Characters { list } = bob.recv().await else {
        panic!("no list")
    };
    assert_eq!(list.iter().map(|c| c.id).collect::<Vec<_>>(), [his]);
}
