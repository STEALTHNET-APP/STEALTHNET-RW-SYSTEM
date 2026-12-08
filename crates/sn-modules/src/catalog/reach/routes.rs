use super::store::{self, NodeView, Point};
use super::{Settings, Via};
use crate::catalog::web::{Admin, WebError};
use crate::context::ModuleContext;
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use sn_domain::access::Permission;
use sn_domain::module::ModuleId;

pub fn admin(ctx: ModuleContext) -> Router {
    Router::new().route("/status", get(status)).with_state(ctx)
}

#[derive(Serialize)]
struct Status {
    via: &'static str,
    proxy: Option<String>,
    every: i64,
    fails_to_block: i32,
    point: Point,
    nodes: Vec<NodeView>,
}

async fn status(State(ctx): State<ModuleContext>, admin: Admin) -> Result<Json<Status>, WebError> {
    admin.require(Permission::Infrastructure)?;
    let settings = Settings::from_config(&ctx.core.module_config(ModuleId::Reach));
    let mut conn = ctx.store.conn().await?;
    Ok(Json(Status {
        via: match settings.via {
            Via::Proxy => "proxy",
            Via::Direct => "direct",
        },
        proxy: settings
            .proxy()
            .ok()
            .flatten()
            .map(|proxy| proxy.server().to_string()),
        every: settings.every,
        fails_to_block: super::FAILS_TO_BLOCK,
        point: store::point(&mut conn).await?.unwrap_or_default(),
        nodes: store::nodes(&mut conn).await?,
    }))
}
