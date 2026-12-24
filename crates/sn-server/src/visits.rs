use crate::error::ApiError;
use crate::state::AppState;
use crate::web::{UNSEARCHABLE, escape_html};
use axum::Router;
use axum::extract::State;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use sn_domain::counters::{Counters, Place, Service};
use sn_services::bot_content::Document;

pub const FRAME_PATH: &str = "/api/public/visits";
const SCRIPT_PATH: &str = "/api/public/visits.js";
const SCRIPT: &str = include_str!("visits.js");
pub const MARK: &str = "sn-visits";

const METRIKA_ZONES: [&str; 18] = [
    "ru", "az", "by", "co.il", "com", "com.am", "com.ge", "com.tr", "ee", "fr", "kg", "kz", "lt",
    "lv", "md", "tj", "tm", "uz",
];
const METRIKA_EXTRA: [&str; 3] = ["mc.webvisor.com", "mc.webvisor.org", "yastatic.net"];
const GOOGLE_TAG: &str = "https://www.googletagmanager.com";
const GOOGLE_DATA: &str = "https://*.google-analytics.com";
const GOOGLE_COLLECT: &str = "https://*.google.com";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(FRAME_PATH, get(frame))
        .route(SCRIPT_PATH, get(script))
}

fn metrika_hosts() -> impl Iterator<Item = String> {
    METRIKA_ZONES
        .iter()
        .map(|zone| format!("mc.yandex.{zone}"))
        .chain(METRIKA_EXTRA.iter().map(ToString::to_string))
}

pub fn frame_policy(counters: &Counters) -> String {
    let mut script = vec!["'self'".to_string()];
    let mut img = Vec::new();
    let mut connect = Vec::new();
    if counters.id(Service::Metrika).is_some() {
        let hosts: Vec<String> = metrika_hosts()
            .map(|host| format!("https://{host}"))
            .collect();
        script.extend(hosts.iter().cloned());
        img.extend(hosts.iter().cloned());
        connect.extend(hosts);
        connect.extend(metrika_hosts().map(|host| format!("wss://{host}")));
    }
    if counters.id(Service::Google).is_some() {
        script.push(GOOGLE_TAG.to_string());
        img.extend([GOOGLE_TAG, GOOGLE_DATA].map(str::to_string));
        connect.extend([GOOGLE_TAG, GOOGLE_DATA, GOOGLE_COLLECT].map(str::to_string));
    }
    format!(
        "default-src 'none'; script-src {}; img-src {}; connect-src {}; base-uri 'none'; \
         form-action 'none'; frame-ancestors 'self'",
        script.join(" "),
        img.join(" "),
        connect.join(" ")
    )
}

pub fn page_tag(counters: &Counters, documents: &[Document]) -> Option<String> {
    if !counters.active() {
        return None;
    }
    let pages: Vec<&str> = documents
        .iter()
        .filter(|document| document.is_page())
        .filter_map(|document| document.path.as_deref())
        .collect();
    let content = serde_json::json!({
        "landing": counters.in_place(Place::Landing),
        "cabinet": counters.in_place(Place::Cabinet),
        "ask": counters.ask_consent,
        "pages": pages,
    });
    Some(format!(
        "  <meta name=\"{MARK}\" content=\"{}\">\n  ",
        escape_html(&content.to_string())
    ))
}

fn frame_html(counters: &Counters) -> String {
    let mut marks = String::new();
    for (name, service) in [("metrika", Service::Metrika), ("google", Service::Google)] {
        if let Some(id) = counters.id(service) {
            marks.push_str(&format!(" data-{name}=\"{}\"", escape_html(id)));
        }
    }
    format!(
        "<!doctype html>\n<html{marks}><head><meta charset=\"utf-8\"><title></title>\
         <script src=\"{SCRIPT_PATH}\"></script></head><body></body></html>\n"
    )
}

async fn frame(State(state): State<AppState>) -> Response {
    let settings = state.services.settings();
    let counters = &settings.counters;
    if !counters.active() {
        return ApiError::not_found().into_response();
    }
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8".to_string()),
            (header::CACHE_CONTROL, "no-store".to_string()),
            (header::CONTENT_SECURITY_POLICY, frame_policy(counters)),
            (header::X_FRAME_OPTIONS, "SAMEORIGIN".to_string()),
            (header::REFERRER_POLICY, "strict-origin".to_string()),
            (
                header::HeaderName::from_static("x-robots-tag"),
                UNSEARCHABLE.to_string(),
            ),
        ],
        frame_html(counters),
    )
        .into_response()
}

async fn script(State(state): State<AppState>) -> Response {
    if !state.services.settings().counters.active() {
        return ApiError::not_found().into_response();
    }
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        SCRIPT,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use sn_domain::counters::Counter;

    fn counters(metrika: &str, google: &str) -> Counters {
        let counter = |id: &str| Counter {
            id: id.to_string(),
            ..Counter::default()
        };
        Counters {
            metrika: counter(metrika),
            google: counter(google),
            ask_consent: false,
        }
    }

    #[test]
    fn политика_посредника_пускает_только_включённые_счётчики() {
        let metrika = frame_policy(&counters("98765432", ""));
        assert!(metrika.starts_with("default-src 'none'; script-src 'self' https://mc.yandex.ru "));
        assert!(metrika.contains(" wss://mc.yandex.ru "), "{metrika}");
        assert!(!metrika.contains("google"), "{metrika}");
        let google = frame_policy(&counters("", "G-EXAMPLE123"));
        assert_eq!(
            google,
            "default-src 'none'; script-src 'self' https://www.googletagmanager.com; \
             img-src https://www.googletagmanager.com https://*.google-analytics.com; \
             connect-src https://www.googletagmanager.com https://*.google-analytics.com \
             https://*.google.com; base-uri 'none'; form-action 'none'; frame-ancestors 'self'"
        );
        let both = frame_policy(&counters("98765432", "G-EXAMPLE123"));
        for part in ["https://mc.yandex.ru", GOOGLE_TAG] {
            assert!(both.contains(part), "{both}");
        }
        for policy in [metrika, google, both] {
            assert!(!policy.contains("unsafe"), "{policy}");
            assert!(!policy.contains("frame-src"), "{policy}");
        }
    }

    #[test]
    fn метка_страницы_появляется_только_с_номером_и_без_самого_номера() {
        assert_eq!(page_tag(&Counters::default(), &[]), None);
        assert_eq!(page_tag(&counters("1);alert(1", ""), &[]), None);
        let mut both = counters("98765432", "G-EXAMPLE123");
        both.google.cabinet = false;
        let tag = page_tag(&both, &[]).unwrap();
        assert!(tag.contains("name=\"sn-visits\""), "{tag}");
        assert!(
            tag.contains("&quot;landing&quot;:[&quot;metrika&quot;,&quot;google&quot;]"),
            "{tag}"
        );
        assert!(
            tag.contains("&quot;cabinet&quot;:[&quot;metrika&quot;]"),
            "{tag}"
        );
        assert!(
            !tag.contains("98765432") && !tag.contains("EXAMPLE"),
            "{tag}"
        );
    }
}
