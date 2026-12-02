use crate::error::{ApiError, ApiResult};
use crate::extract::{CurrentAdmin, CurrentClient};
use crate::state::AppState;
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum::response::sse::{Event, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use sn_domain::access::Permission;
use sn_services::support::live::{Delivery, LiveStream, Refused};
use std::convert::Infallible;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub const PATH: &str = "/support/events";
pub const PING_EVERY: Duration = Duration::from_secs(20);
pub const LIFETIME: Duration = Duration::from_secs(15 * 60);
const LIFETIME_SPREAD_SECS: u64 = 5 * 60;

pub fn admin_routes() -> Router<AppState> {
    Router::new().route(PATH, get(admin_events))
}

pub fn client_routes() -> Router<AppState> {
    Router::new().route(PATH, get(client_events))
}

async fn admin_events(admin: CurrentAdmin, State(state): State<AppState>) -> ApiResult<Response> {
    admin.require_session()?;
    admin.require(Permission::Support)?;
    let stream = state
        .services
        .support_live()
        .admin(admin.0.admin_id)
        .map_err(refused)?;
    Ok(events(stream, state.shutdown.clone()))
}

async fn client_events(
    client: CurrentClient,
    State(state): State<AppState>,
) -> ApiResult<Response> {
    let stream = state
        .services
        .support_live()
        .client(client.0.client_id)
        .map_err(refused)?;
    Ok(events(stream, state.shutdown.clone()))
}

fn refused(reason: Refused) -> ApiError {
    match reason {
        Refused::Busy => ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "support.live_busy",
            "Открыто слишком много вкладок с перепиской: в этой новые сообщения появятся с задержкой",
        ),
        Refused::Full => ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "support.live_full",
            "Сервер сейчас не держит новые подключения: новые сообщения появятся с задержкой",
        ),
    }
}

struct Feed {
    stream: LiveStream,
    shutdown: CancellationToken,
    until: tokio::time::Instant,
    greeted: bool,
}

fn lifetime() -> Duration {
    let spread = u64::from(uuid::Uuid::new_v4().as_fields().0) % LIFETIME_SPREAD_SECS;
    LIFETIME + Duration::from_secs(spread)
}

fn frame(name: &str, data: &str) -> Event {
    Event::default().event(name).data(data)
}

fn events(stream: LiveStream, shutdown: CancellationToken) -> Response {
    let feed = Feed {
        stream,
        shutdown,
        until: tokio::time::Instant::now() + lifetime(),
        greeted: false,
    };
    let body = futures_util::stream::unfold(feed, |mut feed| async move {
        if !feed.greeted {
            feed.greeted = true;
            return Some((Ok::<_, Infallible>(frame("ready", "{}")), feed));
        }
        let event = tokio::select! {
            biased;
            () = feed.shutdown.cancelled() => None,
            () = tokio::time::sleep_until(feed.until) => None,
            delivery = feed.stream.next() => match delivery {
                Delivery::Changes(changes) => Some(frame(
                    "tickets",
                    &serde_json::to_string(&changes).unwrap_or_else(|_| "[]".into()),
                )),
                Delivery::Resync => Some(frame("resync", "{}")),
                Delivery::Closed => None,
            },
            () = tokio::time::sleep(PING_EVERY) => Some(Event::default().comment("ping")),
        };
        event.map(|event| (Ok(event), feed))
    });
    let mut response = Sse::new(body).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache, no-transform"),
    );
    headers.insert(
        HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    response
}
