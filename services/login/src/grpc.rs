//! Internal API for gateways.

use rpc::login::login_internal_server::LoginInternal;
use rpc::login::{RedeemTicketReply, RedeemTicketRequest};
use sqlx::PgPool;
use tonic::{Request, Response, Status};

use crate::tickets;

pub struct Internal {
    pool: PgPool,
}

impl Internal {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[tonic::async_trait]
impl LoginInternal for Internal {
    async fn redeem_ticket(
        &self,
        request: Request<RedeemTicketRequest>,
    ) -> Result<Response<RedeemTicketReply>, Status> {
        match tickets::redeem(&self.pool, &request.get_ref().ticket).await {
            Ok(Some(account)) => Ok(Response::new(RedeemTicketReply {
                account_id: account.to_string(),
            })),
            Ok(None) => Err(Status::not_found("unknown, expired or used ticket")),
            Err(e) => {
                tracing::error!("cannot redeem a ticket: {e}");
                Err(Status::unavailable("database unavailable"))
            }
        }
    }
}
