//! Who is in a party with whom, as the social service says. Needed only to
//! share experience: the core never waits for social and works on with what
//! it last heard.

use std::collections::HashMap;
use std::time::Duration;

use rpc::social::party_update::Update;
use rpc::social::social_directory_client::SocialDirectoryClient;
use rpc::social::{PartyMembership, WatchPartiesRequest};
use svc_common::AttachSecret;
use tokio::sync::mpsc::UnboundedSender;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::Channel;
use tonic::Status;
use uuid::Uuid;

use crate::sim::Control;

type Client = SocialDirectoryClient<InterceptedService<Channel, AttachSecret>>;

const RETRY_FIRST: Duration = Duration::from_millis(250);
const RETRY_LONGEST: Duration = Duration::from_secs(5);
/// A stream that does not even bring its snapshot in this time is useless.
const SNAPSHOT_LIMIT: Duration = Duration::from_secs(10);
/// With many parties the snapshot is larger than the 4 MB tonic allows.
const MAX_MESSAGE: usize = 64 * 1024 * 1024;

/// Party id by character. Characters without a party are not in it.
pub type Parties = HashMap<Uuid, Uuid>;

#[derive(Debug, Clone, PartialEq)]
pub enum PartyChange {
    /// Replaces everything known before.
    All(Parties),
    One {
        character: Uuid,
        party: Option<Uuid>,
    },
}

impl PartyChange {
    pub fn apply(self, parties: &mut Parties) {
        match self {
            PartyChange::All(all) => *parties = all,
            PartyChange::One {
                character,
                party: Some(party),
            } => {
                parties.insert(character, party);
            }
            PartyChange::One {
                character,
                party: None,
            } => {
                parties.remove(&character);
            }
        }
    }
}

pub fn connect(url: &str, secret: &str) -> anyhow::Result<Client> {
    let channel = svc_common::lazy_channel(url)?;
    let secret = AttachSecret::new(secret)?;
    Ok(SocialDirectoryClient::with_interceptor(channel, secret)
        .max_decoding_message_size(MAX_MESSAGE))
}

/// Passes on all party changes, for ever. Reconnects when the stream ends.
pub async fn watch_parties(mut client: Client, core_id: String, sim: UnboundedSender<Control>) {
    let mut retry = RETRY_FIRST;
    loop {
        let mut connected = false;
        let ended = watch_once(&mut client, &core_id, &sim, &mut connected).await;
        if connected {
            retry = RETRY_FIRST;
        }
        let reason = ended.err().map(|e| e.to_string()).unwrap_or_default();
        tracing::warn!(
            reason,
            "not connected to social; the known parties stay as they are"
        );
        tokio::time::sleep(retry).await;
        retry = (retry * 2).min(RETRY_LONGEST);
    }
}

async fn watch_once(
    client: &mut Client,
    core_id: &str,
    sim: &UnboundedSender<Control>,
    connected: &mut bool,
) -> Result<(), Status> {
    let too_slow = |_| Status::deadline_exceeded("no answer");
    let request = WatchPartiesRequest {
        core_id: core_id.to_owned(),
    };
    let opened = tokio::time::timeout(SNAPSHOT_LIMIT, client.watch_parties(request)).await;
    let mut stream = opened.map_err(too_slow)??.into_inner();
    loop {
        let next = if *connected {
            stream.message().await?
        } else {
            let first = tokio::time::timeout(SNAPSHOT_LIMIT, stream.message()).await;
            first.map_err(too_slow)??
        };
        let Some(update) = next else { return Ok(()) };
        let change = match update.update {
            Some(Update::Snapshot(snapshot)) => {
                if !*connected {
                    tracing::info!(members = snapshot.members.len(), "watching parties");
                }
                let members = snapshot.members.iter().filter_map(parse);
                PartyChange::All(members.filter_map(|(c, p)| Some((c, p?))).collect())
            }
            Some(Update::Membership(membership)) => match parse(&membership) {
                Some((character, party)) => PartyChange::One { character, party },
                None => continue,
            },
            None => continue,
        };
        *connected = true;
        let _ = sim.send(Control::Parties(change));
    }
}

/// None if an id is malformed.
fn parse(membership: &PartyMembership) -> Option<(Uuid, Option<Uuid>)> {
    let character = Uuid::parse_str(&membership.character_id).ok()?;
    let party = match membership.party_id.as_str() {
        "" => None,
        id => Some(Uuid::parse_str(id).ok()?),
    };
    Some((character, party))
}
