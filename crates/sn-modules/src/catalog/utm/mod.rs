pub mod clicks;
pub mod links;
pub mod sources;
pub mod spend;
pub mod steps;
pub mod visit;

use crate::catalog::installation_currency;
use crate::catalog::start_param::Utm;
use crate::catalog::web::{Admin, WebError, drop_fields, json_value};
use crate::context::ModuleContext;
use crate::error::ModuleError;
use crate::module::Module;
use async_trait::async_trait;
use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::access::Permission;
use sn_domain::client::RegistrationSource;
use sn_domain::events::DomainEvent;
use sn_domain::ids::ClientId;
use sn_domain::module::ModuleId;
use sn_domain::money::{Currency, Money, Stars};
use sn_store::{Db, StoreResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupBy {
    Source,
    Campaign,
}

impl GroupBy {
    const fn columns(self) -> &'static str {
        match self {
            GroupBy::Source => "u.source AS source, NULL::text AS medium, NULL::text AS campaign",
            GroupBy::Campaign => "u.source AS source, u.medium AS medium, u.campaign AS campaign",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UtmRow {
    pub source: Option<String>,
    pub medium: Option<String>,
    pub campaign: Option<String>,
    pub clients: u32,
    pub paying_clients: u32,
    pub revenue: Money,
    pub stars: Stars,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LinkRef {
    pub id: i64,
    pub title: String,
    pub archived: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClientUtm {
    pub utm: Utm,
    pub start_param: String,
    pub registration_source: RegistrationSource,
    pub created_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<LinkRef>,
}

pub async fn record(
    db: &mut impl Db,
    client_id: ClientId,
    source: RegistrationSource,
    start_param: &str,
) -> StoreResult<bool> {
    let Some(utm) = Utm::parse(start_param) else {
        return Ok(false);
    };
    let done = sqlx::query(
        "INSERT INTO client_utm (client_id, source, medium, campaign, content, term, start_param, registration_source) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) ON CONFLICT (client_id) DO NOTHING",
    )
    .bind(client_id.0)
    .bind(&utm.source)
    .bind(&utm.medium)
    .bind(&utm.campaign)
    .bind(&utm.content)
    .bind(&utm.term)
    .bind(start_param.chars().take(256).collect::<String>())
    .bind(source.as_str())
    .execute(db.conn())
    .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn for_client(db: &mut impl Db, client_id: ClientId) -> StoreResult<Option<ClientUtm>> {
    type Row = (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        String,
        String,
        DateTime<Utc>,
    );
    let row: Option<Row> = sqlx::query_as(
        "SELECT source, medium, campaign, content, term, start_param, registration_source, created_at \
         FROM client_utm WHERE client_id = $1",
    )
    .bind(client_id.0)
    .fetch_optional(db.conn())
    .await?;
    row.map(
        |(source, medium, campaign, content, term, start_param, registration, created_at)| {
            Ok(ClientUtm {
                utm: Utm {
                    source,
                    medium,
                    campaign,
                    content,
                    term,
                },
                start_param,
                registration_source: RegistrationSource::parse(&registration)?,
                created_at,
                link: None,
            })
        },
    )
    .transpose()
}

fn count(value: i64) -> u32 {
    u32::try_from(value.max(0)).unwrap_or(u32::MAX)
}

pub async fn report(
    db: &mut impl Db,
    currency: Currency,
    from: Option<DateTime<Utc>>,
    to: Option<DateTime<Utc>>,
    group: GroupBy,
) -> StoreResult<Vec<UtmRow>> {
    type Row = (
        Option<String>,
        Option<String>,
        Option<String>,
        i64,
        i64,
        i64,
        i64,
    );
    let rows: Vec<Row> = sqlx::query_as(&format!(
        "WITH cohort AS ( \
            SELECT u.client_id, {} FROM client_utm u \
            WHERE ($2::timestamptz IS NULL OR u.created_at >= $2) AND ($3::timestamptz IS NULL OR u.created_at < $3) \
         ), money AS ( \
            SELECT p.client_id, \
              sum(CASE WHEN p.currency = $1 THEN p.amount_minor - p.refunded_minor ELSE 0 END)::bigint AS revenue, \
              sum(CASE WHEN p.currency = 'XTR' THEN p.amount_minor - p.refunded_minor ELSE 0 END)::bigint AS stars \
            FROM payments p JOIN cohort c ON c.client_id = p.client_id \
            WHERE p.status IN ('paid', 'partially_refunded', 'refunded') AND p.provider <> 'balance' \
            GROUP BY p.client_id \
         ) \
         SELECT c.source, c.medium, c.campaign, count(*)::bigint, \
           count(*) FILTER (WHERE m.revenue > 0 OR m.stars > 0)::bigint, \
           COALESCE(sum(m.revenue), 0)::bigint, COALESCE(sum(m.stars), 0)::bigint \
         FROM cohort c LEFT JOIN money m ON m.client_id = c.client_id \
         GROUP BY c.source, c.medium, c.campaign ORDER BY count(*) DESC, c.source NULLS LAST LIMIT 500",
        group.columns()
    ))
    .bind(currency.code())
    .bind(from)
    .bind(to)
    .fetch_all(db.conn())
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(source, medium, campaign, clients, paying, revenue, stars)| UtmRow {
                source,
                medium,
                campaign,
                clients: count(clients),
                paying_clients: count(paying),
                revenue: Money::new(revenue, currency),
                stars: Stars(stars),
            },
        )
        .collect())
}

#[derive(Deserialize)]
struct ReportQuery {
    #[serde(default)]
    from: Option<DateTime<Utc>>,
    #[serde(default)]
    to: Option<DateTime<Utc>>,
    #[serde(default)]
    group: Option<GroupBy>,
}

pub const MONEY_FIELDS: [&str; 2] = ["revenue", "stars"];

async fn report_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Query(query): Query<ReportQuery>,
) -> Result<Json<serde_json::Value>, WebError> {
    admin.require(Permission::Utm)?;
    admin.require_all_utm_links()?;
    let mut conn = ctx.store.conn().await?;
    let currency = installation_currency(&mut conn).await?;
    let rows = report(
        &mut conn,
        currency,
        query.from,
        query.to,
        query.group.unwrap_or(GroupBy::Campaign),
    )
    .await?;
    let mut value = json_value(&rows)?;
    if !admin.sees_money() {
        drop_fields(Some(&mut value), &MONEY_FIELDS);
    }
    Ok(Json(value))
}

async fn client_route(
    State(ctx): State<ModuleContext>,
    admin: Admin,
    Path(client_id): Path<ClientId>,
) -> Result<Json<Option<ClientUtm>>, WebError> {
    admin.require(Permission::ClientsRead)?;
    let mut conn = ctx.store.conn().await?;
    let scope = admin.utm_scope();
    let mut found = for_client(&mut conn, client_id)
        .await?
        .filter(|f| scope.tags(&f.utm));
    if let Some(f) = found.as_mut()
        && let Some(link) = links::by_tags_with_archived(&mut conn, &f.utm).await?
        && scope.link(&link)
    {
        f.link = Some(LinkRef {
            id: link.id,
            title: link.title,
            archived: link.archived_at.is_some(),
        });
    }
    Ok(Json(found))
}

pub struct UtmModule;

#[async_trait]
impl Module for UtmModule {
    fn id(&self) -> ModuleId {
        ModuleId::Utm
    }

    fn admin_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(
            Router::new()
                .route("/report", get(report_route))
                .route("/clients/{client_id}", get(client_route))
                .route("/list", get(steps::list_route))
                .route("/campaigns.xlsx", get(links::campaigns_route))
                .route("/links", get(links::links_route).post(links::create_route))
                .route(
                    "/links/{id}",
                    axum::routing::put(links::update_route).delete(links::archive_route),
                )
                .route(
                    "/links/{id}/archive",
                    axum::routing::post(links::archive_route),
                )
                .route(
                    "/links/{id}/restore",
                    axum::routing::post(links::restore_route),
                )
                .route("/links/{id}/purge", axum::routing::post(links::purge_route))
                .merge(spend::routes())
                .with_state(ctx),
        )
    }

    fn public_routes(&self, ctx: ModuleContext) -> Option<Router> {
        Some(visit::routes(ctx))
    }

    async fn on_event(&self, ctx: &ModuleContext, event: &DomainEvent) -> Result<(), ModuleError> {
        if let DomainEvent::ClientRegistered {
            client_id,
            source,
            start_param: Some(param),
        } = event
        {
            let mut conn = ctx.store.conn().await?;
            record(&mut conn, *client_id, *source, param).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::testing::{TestCore, client, context, order, paid_payment};
    use sn_domain::ids::{PeriodId, TariffId};
    use sn_domain::money::{Amount, PayCurrency};
    use sn_domain::order::{OrderKind, PurchaseIntent};
    use sn_domain::pricing::Quote;
    use sn_store::testing::test_store;

    fn empty_quote() -> Quote {
        Quote {
            currency: Currency::Usd,
            lines: Vec::new(),
            subtotal: Money::zero(Currency::Usd),
            discount: Money::zero(Currency::Usd),
            total: Money::zero(Currency::Usd),
            stars: None,
            days: 30,
            extra_devices: 0,
        }
    }

    #[tokio::test]
    async fn источник_пишется_при_регистрации_и_попадает_в_отчёт() {
        let Some(db) = test_store().await else {
            return;
        };
        let core = TestCore::new(&db.store);
        let ctx = context(&db.store, &core, Currency::Usd);
        let tiktok = client(&db.store).await;
        let tiktok_quiet = client(&db.store).await;
        let organic = client(&db.store).await;
        for (id, param) in [
            (tiktok, "s_tiktok__k_winter__ref_ABC"),
            (tiktok_quiet, "s_tiktok__k_winter"),
            (organic, "ref_ABC"),
        ] {
            UtmModule
                .on_event(
                    &ctx,
                    &DomainEvent::ClientRegistered {
                        client_id: id,
                        source: RegistrationSource::Bot,
                        start_param: Some(param.into()),
                    },
                )
                .await
                .unwrap();
        }
        let mut conn = db.store.conn().await.unwrap();
        let saved = for_client(&mut conn, tiktok).await.unwrap().unwrap();
        assert_eq!(saved.utm.source.as_deref(), Some("tiktok"));
        assert_eq!(saved.utm.campaign.as_deref(), Some("winter"));
        assert_eq!(saved.registration_source, RegistrationSource::Bot);
        assert!(for_client(&mut conn, organic).await.unwrap().is_none());
        drop(conn);
        let intent = PurchaseIntent::Subscription {
            tariff_id: TariffId(1),
            period_id: PeriodId(1),
            extra_devices: 0,
            target: None,
        };
        let first = order(
            &db.store,
            tiktok,
            OrderKind::New,
            intent.clone(),
            empty_quote(),
        )
        .await;
        paid_payment(
            &db.store,
            first.id,
            tiktok,
            "cryptopay",
            Amount::new(699, PayCurrency::Usd),
        )
        .await;
        let second = order(
            &db.store,
            tiktok,
            OrderKind::New,
            intent.clone(),
            empty_quote(),
        )
        .await;
        paid_payment(
            &db.store,
            second.id,
            tiktok,
            "stars",
            Amount::new(350, PayCurrency::Xtr),
        )
        .await;
        let third = order(&db.store, tiktok, OrderKind::New, intent, empty_quote()).await;
        paid_payment(
            &db.store,
            third.id,
            tiktok,
            "balance",
            Amount::new(299, PayCurrency::Usd),
        )
        .await;
        let mut conn = db.store.conn().await.unwrap();
        let rows = report(&mut conn, Currency::Usd, None, None, GroupBy::Campaign)
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row.source.as_deref(), Some("tiktok"));
        assert_eq!(row.campaign.as_deref(), Some("winter"));
        assert_eq!((row.clients, row.paying_clients), (2, 1));
        assert_eq!(row.revenue, Money::new(699, Currency::Usd));
        assert_eq!(row.stars, Stars(350));
        let by_source = report(&mut conn, Currency::Usd, None, None, GroupBy::Source)
            .await
            .unwrap();
        assert_eq!(by_source[0].campaign, None);
        drop(conn);
        db.cleanup().await;
    }

    fn marketer(
        admin_id: sn_domain::ids::AdminId,
        api_key: Option<i64>,
        extra: &[Permission],
    ) -> sn_domain::access::AdminPrincipal {
        let mut permissions = vec![Permission::Marketing];
        permissions.extend_from_slice(extra);
        sn_domain::access::AdminPrincipal {
            admin_id,
            role: sn_domain::access::AdminRole::Support,
            permissions,
            session_id: 1,
            api_key,
            utm_links: None,
            utm_sums: false,
            utm_sources: None,
            module_pages: Default::default(),
        }
    }

    async fn call(
        router: &Router,
        request: axum::http::Request<axum::body::Body>,
    ) -> serde_json::Value {
        use tower::ServiceExt;
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    fn get(
        path: &str,
        principal: &sn_domain::access::AdminPrincipal,
    ) -> axum::http::Request<axum::body::Body> {
        axum::http::Request::get(path)
            .extension(principal.clone())
            .body(axum::body::Body::empty())
            .unwrap()
    }

    #[tokio::test]
    async fn выручка_по_меткам_видна_только_с_правом_деньги() {
        let Some(db) = test_store().await else {
            return;
        };
        let core = TestCore::new(&db.store);
        let ctx = context(&db.store, &core, Currency::Usd);
        let tiktok = client(&db.store).await;
        UtmModule
            .on_event(
                &ctx,
                &DomainEvent::ClientRegistered {
                    client_id: tiktok,
                    source: RegistrationSource::Bot,
                    start_param: Some("s_tiktok__k_winter".into()),
                },
            )
            .await
            .unwrap();
        let intent = PurchaseIntent::Subscription {
            tariff_id: TariffId(1),
            period_id: PeriodId(1),
            extra_devices: 0,
            target: None,
        };
        let bought = order(&db.store, tiktok, OrderKind::New, intent, empty_quote()).await;
        paid_payment(
            &db.store,
            bought.id,
            tiktok,
            "cryptopay",
            Amount::new(699, PayCurrency::Usd),
        )
        .await;
        let registry = std::sync::Arc::new(
            crate::registry::ModuleRegistry::new(vec![std::sync::Arc::new(UtmModule)]).unwrap(),
        );
        let router = registry.admin_router(ctx.clone());
        let admin = {
            let mut conn = db.store.conn().await.unwrap();
            conn.admins()
                .create(&sn_store::NewAdmin {
                    email: "marketing@example.com".into(),
                    password_hash: "x".into(),
                    role: sn_domain::access::AdminRole::Support,
                    must_change_password: false,
                })
                .await
                .unwrap()
                .id
        };
        call(
            &router,
            axum::http::Request::post("/utm/links")
                .header("content-type", "application/json")
                .extension(marketer(admin, None, &[]))
                .body(axum::body::Body::from(
                    serde_json::json!({ "title": "Зима", "source": "tiktok", "campaign": "winter" })
                        .to_string(),
                ))
                .unwrap(),
        )
        .await;
        for principal in [marketer(admin, None, &[]), marketer(admin, Some(7), &[])] {
            let rows = call(&router, get("/utm/report", &principal)).await;
            assert_eq!(rows[0]["clients"], 1, "{rows}");
            assert_eq!(rows[0]["paying_clients"], 1, "{rows}");
            assert!(rows[0].get("revenue").is_none(), "{rows}");
            assert!(rows[0].get("stars").is_none(), "{rows}");
            let page = call(&router, get("/utm/links", &principal)).await;
            let stats = &page["links"][0]["stats"];
            assert!(stats.get("paid").is_some(), "{page}");
            assert!(stats.get("revenue").is_none(), "{page}");
            assert!(stats.get("revenue_all").is_none(), "{page}");
        }
        let rows = call(
            &router,
            get("/utm/report", &marketer(admin, None, &[Permission::Money])),
        )
        .await;
        assert_eq!(rows[0]["revenue"]["minor"], 699, "{rows}");
        assert_eq!(rows[0]["stars"], 0, "{rows}");
        let page = call(
            &router,
            get(
                "/utm/links",
                &marketer(admin, Some(7), &[Permission::Money]),
            ),
        )
        .await;
        assert!(page["links"][0]["stats"].get("revenue").is_some(), "{page}");
        assert!(
            page["links"][0]["stats"].get("revenue_all").is_some(),
            "{page}"
        );
        let support = sn_domain::access::AdminPrincipal {
            admin_id: admin,
            role: sn_domain::access::AdminRole::Support,
            permissions: vec![
                Permission::ClientsRead,
                Permission::ClientsWrite,
                Permission::Support,
            ],
            session_id: 1,
            api_key: None,
            utm_links: None,
            utm_sums: false,
            utm_sources: None,
            module_pages: Default::default(),
        };
        for path in [
            "/utm/report",
            "/utm/links",
            "/utm/list?step=arrived&source=tiktok&campaign=winter",
        ] {
            use tower::ServiceExt;
            let response = router.clone().oneshot(get(path, &support)).await.unwrap();
            assert_eq!(
                response.status(),
                axum::http::StatusCode::FORBIDDEN,
                "{path}"
            );
        }
        db.cleanup().await;
    }

    async fn send(
        router: &Router,
        request: axum::http::Request<axum::body::Body>,
    ) -> (axum::http::StatusCode, serde_json::Value) {
        use tower::ServiceExt;
        let response = router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        )
    }

    fn write(
        method: &str,
        path: &str,
        principal: &sn_domain::access::AdminPrincipal,
        body: serde_json::Value,
    ) -> axum::http::Request<axum::body::Body> {
        axum::http::Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .extension(principal.clone())
            .body(axum::body::Body::from(body.to_string()))
            .unwrap()
    }

    #[tokio::test]
    async fn бюджет_ссылки_виден_и_меняется_только_с_правом_деньги() {
        use axum::http::StatusCode;
        use serde_json::json;
        let Some(db) = test_store().await else {
            return;
        };
        let core = TestCore::new(&db.store);
        let ctx = context(&db.store, &core, Currency::Usd);
        let registry = std::sync::Arc::new(
            crate::registry::ModuleRegistry::new(vec![std::sync::Arc::new(UtmModule)]).unwrap(),
        );
        let router = registry.admin_router(ctx.clone());
        let admin = {
            let mut conn = db.store.conn().await.unwrap();
            conn.admins()
                .create(&sn_store::NewAdmin {
                    email: "budget@example.com".into(),
                    password_hash: "x".into(),
                    role: sn_domain::access::AdminRole::Support,
                    must_change_password: false,
                })
                .await
                .unwrap()
                .id
        };
        let money = marketer(admin, None, &[Permission::Money]);
        let plain = marketer(admin, None, &[]);
        let ivan = |budget: Option<serde_json::Value>| {
            let mut body = json!({ "title": "Блогер Иван", "source": "blog", "campaign": "ivan" });
            if let Some(b) = budget {
                body["budget"] = b;
            }
            body
        };
        let (status, made) = send(
            &router,
            write("POST", "/utm/links", &money, ivan(Some(json!(500_000)))),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{made}");
        assert_eq!(
            made["budget"],
            json!({ "minor": 500_000, "currency": "USD" })
        );
        let id = made["id"].as_i64().unwrap();
        let (status, other) = send(
            &router,
            write(
                "POST",
                "/utm/links",
                &plain,
                json!({ "title": "Анна", "source": "blog", "campaign": "anna", "budget": 100 }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{other}");
        assert!(other.get("budget").is_none(), "{other}");
        let stored: Vec<(i64, Option<i64>, Option<String>)> = {
            let mut conn = db.store.conn().await.unwrap();
            sqlx::query_as("SELECT id, budget_minor, budget_currency FROM utm_links ORDER BY id")
                .fetch_all(conn.conn())
                .await
                .unwrap()
        };
        assert_eq!(
            stored,
            vec![
                (id, Some(500_000), Some("USD".into())),
                (other["id"].as_i64().unwrap(), None, None)
            ]
        );
        let page = call(&router, get("/utm/links", &plain)).await;
        for row in page["links"].as_array().unwrap() {
            assert!(row["link"].get("budget").is_none(), "{page}");
            assert!(row.get("launch").is_none(), "{page}");
        }
        let path = format!("/utm/links/{id}");
        let (status, kept) = send(&router, write("PUT", &path, &plain, ivan(Some(json!(1))))).await;
        assert_eq!(status, StatusCode::OK, "{kept}");
        assert!(kept.get("budget").is_none(), "{kept}");
        let (_, kept) = send(&router, write("PUT", &path, &money, ivan(None))).await;
        assert_eq!(kept["budget"]["minor"], 500_000, "{kept}");
        let (_, changed) = send(
            &router,
            write("PUT", &path, &money, ivan(Some(json!(750_050)))),
        )
        .await;
        assert_eq!(changed["budget"]["minor"], 750_050, "{changed}");
        let page = call(&router, get("/utm/links", &money)).await;
        let row = page["links"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["link"]["id"] == id)
            .unwrap();
        assert_eq!(row["link"]["budget"]["minor"], 750_050, "{page}");
        let (_, cleared) = send(
            &router,
            write("PUT", &path, &money, ivan(Some(json!(null)))),
        )
        .await;
        assert!(cleared.get("budget").is_none(), "{cleared}");
        for wrong in [json!(0), json!(-5), json!(100_000_000_001_i64)] {
            let (status, body) = send(
                &router,
                write(
                    "POST",
                    "/utm/links",
                    &money,
                    json!({ "title": "Ошибка", "source": "blog", "campaign": "wrong", "budget": wrong }),
                ),
            )
            .await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
            assert_eq!(body["error"]["code"], "utm.budget", "{body}");
        }
        let list = "/utm/list?step=arrived&source=blog&campaign=ivan";
        let (status, _) = send(&router, get(list, &marketer(admin, Some(7), &[]))).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let reader = marketer(admin, Some(7), &[Permission::ClientsRead]);
        let (status, body) = send(&router, get(list, &reader)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["total"], 0, "{body}");
        let (status, _) = send(&router, get("/utm/list?step=bought&source=blog", &reader)).await;
        assert!(status.is_client_error());
        db.cleanup().await;
    }

    #[tokio::test]
    async fn рекламщик_видит_только_выбранные_ссылки_и_ничего_не_меняет() {
        use axum::http::StatusCode;
        use serde_json::json;
        let Some(db) = test_store().await else {
            return;
        };
        let core = TestCore::new(&db.store);
        let ctx = context(&db.store, &core, Currency::Usd);
        let mut clients = Vec::new();
        for start in ["s_tiktok__k_winter", "s_vk__k_spring", "s_forum__k_free"] {
            let id = client(&db.store).await;
            UtmModule
                .on_event(
                    &ctx,
                    &DomainEvent::ClientRegistered {
                        client_id: id,
                        source: RegistrationSource::Bot,
                        start_param: Some(start.into()),
                    },
                )
                .await
                .unwrap();
            clients.push(id);
        }
        let registry = std::sync::Arc::new(
            crate::registry::ModuleRegistry::new(vec![std::sync::Arc::new(UtmModule)]).unwrap(),
        );
        let router = registry.admin_router(ctx.clone());
        let admin = {
            let mut conn = db.store.conn().await.unwrap();
            conn.admins()
                .create(&sn_store::NewAdmin {
                    email: "ads@example.com".into(),
                    password_hash: "x".into(),
                    role: sn_domain::access::AdminRole::Custom,
                    must_change_password: false,
                })
                .await
                .unwrap()
                .id
        };
        let whole = marketer(admin, None, &[Permission::ClientsRead]);
        let mut ids = Vec::new();
        for (title, source, campaign) in [("Зима", "tiktok", "winter"), ("Весна", "vk", "spring")]
        {
            let (status, made) = send(
                &router,
                write(
                    "POST",
                    "/utm/links",
                    &whole,
                    json!({ "title": title, "source": source, "campaign": campaign }),
                ),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{made}");
            ids.push(made["id"].as_i64().unwrap());
        }
        crate::catalog::analytics::spans::refresh(&db.store, Currency::Usd, None)
            .await
            .unwrap();
        let page = call(&router, get("/utm/links", &whole)).await;
        assert_eq!(page["links"].as_array().unwrap().len(), 2, "{page}");
        assert_eq!(page["stray"].as_array().unwrap().len(), 1, "{page}");
        let scoped = |extra: &[Permission], api_key: Option<i64>| {
            let mut permissions = vec![Permission::Utm];
            permissions.extend_from_slice(extra);
            sn_domain::access::AdminPrincipal {
                admin_id: admin,
                role: sn_domain::access::AdminRole::Custom,
                permissions,
                session_id: 1,
                api_key,
                utm_links: Some(vec![ids[0]]),
                utm_sums: false,
                utm_sources: None,
                module_pages: Default::default(),
            }
        };
        for principal in [scoped(&[], None), scoped(&[], Some(7))] {
            let page = call(&router, get("/utm/links", &principal)).await;
            let links = page["links"].as_array().unwrap();
            assert_eq!(links.len(), 1, "{page}");
            assert_eq!(links[0]["link"]["id"], ids[0], "{page}");
            assert_eq!(links[0]["stats"]["registrations"], 1, "{page}");
            assert_eq!(page["stray"], json!([]), "{page}");
            let own = format!("/utm/links/{}", ids[0]);
            let other = format!("/utm/links/{}", ids[1]);
            let tags = json!({ "title": "Своя", "source": "ads", "campaign": "own" });
            for request in [
                write("POST", "/utm/links", &principal, tags.clone()),
                write("PUT", &own, &principal, tags.clone()),
                write("PUT", &other, &principal, tags.clone()),
                write("DELETE", &own, &principal, json!({})),
                write("POST", &format!("{other}/archive"), &principal, json!({})),
                get("/utm/report", &principal),
            ] {
                let path = request.uri().to_string();
                let (status, body) = send(&router, request).await;
                assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
            }
        }
        let stored: i64 = {
            let mut conn = db.store.conn().await.unwrap();
            sqlx::query_scalar("SELECT count(*) FROM utm_links WHERE archived_at IS NULL")
                .fetch_one(conn.conn())
                .await
                .unwrap()
        };
        assert_eq!(stored, 2);
        let reader = scoped(&[Permission::ClientsRead], None);
        let (status, body) = send(
            &router,
            get(
                "/utm/list?step=arrived&source=tiktok&campaign=winter",
                &reader,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["total"], 1, "{body}");
        for path in [
            "/utm/list?step=arrived&source=vk&campaign=spring",
            "/utm/list?step=arrived&source=forum&campaign=free",
            "/utm/list?step=arrived&source=tiktok",
        ] {
            let (status, body) = send(&router, get(path, &reader)).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
        }
        let mine = call(
            &router,
            get(&format!("/utm/clients/{}", clients[0].0), &reader),
        )
        .await;
        assert_eq!(mine["link"]["id"], ids[0], "{mine}");
        let foreign = call(
            &router,
            get(&format!("/utm/clients/{}", clients[1].0), &reader),
        )
        .await;
        assert!(foreign.get("link").is_none(), "{foreign}");
        let seen = call(
            &router,
            get(&format!("/utm/clients/{}", clients[1].0), &whole),
        )
        .await;
        assert_eq!(seen["link"]["id"], ids[1], "{seen}");
        db.cleanup().await;
    }

    #[tokio::test]
    async fn рекламщик_с_галочкой_сумм_видит_суммы_только_своих_ссылок() {
        use axum::http::StatusCode;
        use serde_json::json;
        let Some(db) = test_store().await else {
            return;
        };
        let core = TestCore::new(&db.store);
        let ctx = context(&db.store, &core, Currency::Usd);
        let intent = PurchaseIntent::Subscription {
            tariff_id: TariffId(1),
            period_id: PeriodId(1),
            extra_devices: 0,
            target: None,
        };
        let mut clients = Vec::new();
        for (start, paid) in [
            ("s_tiktok__k_winter", 699),
            ("s_vk__k_spring", 500),
            ("s_forum__k_free", 300),
        ] {
            let id = client(&db.store).await;
            UtmModule
                .on_event(
                    &ctx,
                    &DomainEvent::ClientRegistered {
                        client_id: id,
                        source: RegistrationSource::Bot,
                        start_param: Some(start.into()),
                    },
                )
                .await
                .unwrap();
            let bought = order(&db.store, id, OrderKind::New, intent.clone(), empty_quote()).await;
            paid_payment(
                &db.store,
                bought.id,
                id,
                "cryptopay",
                Amount::new(paid, PayCurrency::Usd),
            )
            .await;
            clients.push(id);
        }
        let registry = std::sync::Arc::new(
            crate::registry::ModuleRegistry::new(vec![std::sync::Arc::new(UtmModule)]).unwrap(),
        );
        let router = registry.admin_router(ctx.clone());
        let admin = {
            let mut conn = db.store.conn().await.unwrap();
            conn.admins()
                .create(&sn_store::NewAdmin {
                    email: "sums@example.com".into(),
                    password_hash: "x".into(),
                    role: sn_domain::access::AdminRole::Custom,
                    must_change_password: false,
                })
                .await
                .unwrap()
                .id
        };
        let money = marketer(admin, None, &[Permission::Money, Permission::ClientsRead]);
        let mut ids = Vec::new();
        for (title, source, campaign, budget) in [
            ("Зима", "tiktok", "winter", 100_000),
            ("Весна", "vk", "spring", 40_000),
        ] {
            let (status, made) = send(
                &router,
                write(
                    "POST",
                    "/utm/links",
                    &money,
                    json!({ "title": title, "source": source, "campaign": campaign, "budget": budget }),
                ),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{made}");
            ids.push(made["id"].as_i64().unwrap());
        }
        crate::catalog::analytics::spans::refresh(&db.store, Currency::Usd, None)
            .await
            .unwrap();
        let scoped = |sums: bool, api_key: Option<i64>| sn_domain::access::AdminPrincipal {
            admin_id: admin,
            role: sn_domain::access::AdminRole::Custom,
            permissions: vec![Permission::Utm, Permission::ClientsRead],
            session_id: 1,
            api_key,
            utm_links: Some(vec![ids[0]]),
            utm_sums: sums,
            utm_sources: None,
            module_pages: Default::default(),
        };
        for principal in [scoped(false, None), scoped(false, Some(7))] {
            let page = call(&router, get("/utm/links", &principal)).await;
            let links = page["links"].as_array().unwrap();
            assert_eq!(links.len(), 1, "{page}");
            assert_eq!(links[0]["stats"]["paid"], 1, "{page}");
            assert!(links[0]["stats"].get("revenue").is_none(), "{page}");
            assert!(links[0]["stats"].get("revenue_all").is_none(), "{page}");
            assert!(links[0].get("launch").is_none(), "{page}");
            assert!(links[0]["link"].get("budget").is_none(), "{page}");
        }
        for principal in [scoped(true, None), scoped(true, Some(7))] {
            let page = call(&router, get("/utm/links", &principal)).await;
            let links = page["links"].as_array().unwrap();
            assert_eq!(links.len(), 1, "{page}");
            assert_eq!(links[0]["link"]["id"], ids[0], "{page}");
            assert_eq!(links[0]["stats"]["revenue"], 699, "{page}");
            assert_eq!(links[0]["stats"]["revenue_all"], 699, "{page}");
            assert_eq!(links[0]["launch"]["revenue_all"], 699, "{page}");
            assert_eq!(
                links[0]["link"]["budget"],
                json!({ "minor": 100_000, "currency": "USD" }),
                "{page}"
            );
            assert_eq!(page["stray"], json!([]), "{page}");
            let page = call(&router, get("/utm/links?from=2020-01-01", &principal)).await;
            assert_eq!(page["links"][0]["launch"]["revenue_all"], 699, "{page}");
            let own = format!("/utm/links/{}", ids[0]);
            let tags = json!({ "title": "Своя", "source": "ads", "campaign": "own", "budget": 1 });
            for request in [
                write("POST", "/utm/links", &principal, tags.clone()),
                write("PUT", &own, &principal, tags.clone()),
                write("DELETE", &own, &principal, json!({})),
                write("POST", &format!("{own}/archive"), &principal, json!({})),
                get("/utm/report", &principal),
                get("/utm/list?step=paid&source=vk&campaign=spring", &principal),
            ] {
                let path = request.uri().to_string();
                let (status, body) = send(&router, request).await;
                assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
            }
            let (status, list) = send(
                &router,
                get(
                    "/utm/list?step=paid&source=tiktok&campaign=winter",
                    &principal,
                ),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{list}");
            assert_eq!(list["total"], 1, "{list}");
            assert!(list["items"][0].get("amount").is_none(), "{list}");
        }
        let stored: Vec<(String, Option<i64>)> = {
            let mut conn = db.store.conn().await.unwrap();
            sqlx::query_as(
                "SELECT title, budget_minor FROM utm_links WHERE archived_at IS NULL ORDER BY id",
            )
            .fetch_all(conn.conn())
            .await
            .unwrap()
        };
        assert_eq!(
            stored,
            vec![
                ("Зима".to_string(), Some(100_000)),
                ("Весна".to_string(), Some(40_000))
            ]
        );
        let unscoped = sn_domain::access::AdminPrincipal {
            utm_links: None,
            utm_sums: true,
            utm_sources: None,
            module_pages: Default::default(),
            ..scoped(true, None)
        };
        let page = call(&router, get("/utm/links", &unscoped)).await;
        assert_eq!(page["links"].as_array().unwrap().len(), 2, "{page}");
        assert!(page["links"][0]["stats"].get("revenue").is_none(), "{page}");
        assert!(page["links"][0]["link"].get("budget").is_none(), "{page}");
        assert!(page["stray"][0].get("revenue").is_none(), "{page}");
        let page = call(&router, get("/utm/links", &money)).await;
        assert_eq!(page["links"].as_array().unwrap().len(), 2, "{page}");
        assert_eq!(page["stray"][0]["revenue"], 300, "{page}");
        let (_, list) = send(
            &router,
            get("/utm/list?step=paid&source=tiktok&campaign=winter", &money),
        )
        .await;
        assert_eq!(list["items"][0]["amount"], 699, "{list}");
        db.cleanup().await;
    }

    #[tokio::test]
    async fn ссылка_в_архиве_считает_клиентов_возвращается_и_удаляется_совсем() {
        use axum::http::StatusCode;
        use serde_json::json;
        let Some(db) = test_store().await else {
            return;
        };
        let core = TestCore::new(&db.store);
        let ctx = context(&db.store, &core, Currency::Usd);
        let intent = PurchaseIntent::Subscription {
            tariff_id: TariffId(1),
            period_id: PeriodId(1),
            extra_devices: 0,
            target: None,
        };
        let mut clients = Vec::new();
        for (start, paid) in [
            ("s_tiktok__k_winter", 699),
            ("s_vk__k_spring", 500),
            ("s_forum__k_free", 300),
        ] {
            let id = client(&db.store).await;
            UtmModule
                .on_event(
                    &ctx,
                    &DomainEvent::ClientRegistered {
                        client_id: id,
                        source: RegistrationSource::Bot,
                        start_param: Some(start.into()),
                    },
                )
                .await
                .unwrap();
            let bought = order(&db.store, id, OrderKind::New, intent.clone(), empty_quote()).await;
            paid_payment(
                &db.store,
                bought.id,
                id,
                "cryptopay",
                Amount::new(paid, PayCurrency::Usd),
            )
            .await;
            clients.push(id);
        }
        let registry = std::sync::Arc::new(
            crate::registry::ModuleRegistry::new(vec![std::sync::Arc::new(UtmModule)]).unwrap(),
        );
        let router = registry.admin_router(ctx.clone());
        let admin = {
            let mut conn = db.store.conn().await.unwrap();
            conn.admins()
                .create(&sn_store::NewAdmin {
                    email: "archive@example.com".into(),
                    password_hash: "x".into(),
                    role: sn_domain::access::AdminRole::Custom,
                    must_change_password: false,
                })
                .await
                .unwrap()
                .id
        };
        let money = marketer(admin, None, &[Permission::Money, Permission::ClientsRead]);
        let mut ids = Vec::new();
        for (title, source, campaign, budget) in [
            ("Зима", "tiktok", "winter", 100_000),
            ("Весна", "vk", "spring", 40_000),
        ] {
            let (status, made) = send(
                &router,
                write(
                    "POST",
                    "/utm/links",
                    &money,
                    json!({ "title": title, "source": source, "campaign": campaign, "budget": budget }),
                ),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{made}");
            ids.push(made["id"].as_i64().unwrap());
        }
        {
            let mut conn = db.store.conn().await.unwrap();
            sqlx::query("UPDATE admins SET utm_links = $2 WHERE id = $1")
                .bind(admin.0)
                .bind(vec![ids[0], ids[1]])
                .execute(conn.conn())
                .await
                .unwrap();
        }
        crate::catalog::analytics::spans::refresh(&db.store, Currency::Usd, None)
            .await
            .unwrap();
        let winter = format!("/utm/links/{}", ids[0]);
        let spring = format!("/utm/links/{}", ids[1]);
        let (status, moved) = send(
            &router,
            write("POST", &format!("{winter}/archive"), &money, json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{moved}");
        assert_eq!(moved, json!({ "archived": true }));
        let page = call(&router, get("/utm/links", &money)).await;
        assert_eq!(page["links"].as_array().unwrap().len(), 1, "{page}");
        assert_eq!(page["links"][0]["link"]["id"], ids[1], "{page}");
        let old = &page["archived"][0];
        assert_eq!(page["archived"].as_array().unwrap().len(), 1, "{page}");
        assert_eq!(old["link"]["id"], ids[0], "{page}");
        assert!(old["link"]["archived_at"].is_string(), "{page}");
        assert_eq!(old["stats"]["registrations"], 1, "{page}");
        assert_eq!(old["stats"]["revenue"], 699, "{page}");
        assert_eq!(old["launch"]["revenue_all"], 699, "{page}");
        assert_eq!(old["link"]["budget"]["minor"], 100_000, "{page}");
        let stray: Vec<&str> = page["stray"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["source_key"].as_str().unwrap())
            .collect();
        assert_eq!(stray, ["forum"], "{page}");
        assert!(
            page["links"][0]["link"].get("archived_at").is_none(),
            "{page}"
        );
        let scoped = |sums: bool| sn_domain::access::AdminPrincipal {
            admin_id: admin,
            role: sn_domain::access::AdminRole::Custom,
            permissions: vec![Permission::Utm, Permission::ClientsRead],
            session_id: 1,
            api_key: None,
            utm_links: Some(vec![ids[0]]),
            utm_sums: sums,
            utm_sources: None,
            module_pages: Default::default(),
        };
        let page = call(&router, get("/utm/links", &scoped(false))).await;
        assert_eq!(page["links"], json!([]), "{page}");
        assert_eq!(page["stray"], json!([]), "{page}");
        let old = &page["archived"][0];
        assert_eq!(page["archived"].as_array().unwrap().len(), 1, "{page}");
        assert_eq!(old["link"]["id"], ids[0], "{page}");
        assert_eq!(old["stats"]["paid"], 1, "{page}");
        assert!(old["stats"].get("revenue").is_none(), "{page}");
        assert!(old.get("launch").is_none(), "{page}");
        assert!(old["link"].get("budget").is_none(), "{page}");
        let page = call(&router, get("/utm/links", &scoped(true))).await;
        assert_eq!(page["archived"][0]["stats"]["revenue"], 699, "{page}");
        assert_eq!(
            page["archived"][0]["link"]["budget"]["minor"], 100_000,
            "{page}"
        );
        assert_eq!(page["links"], json!([]), "{page}");
        for request in [
            write(
                "POST",
                &format!("{winter}/restore"),
                &scoped(true),
                json!({}),
            ),
            write("POST", &format!("{winter}/purge"), &scoped(true), json!({})),
            write(
                "POST",
                &format!("{spring}/archive"),
                &scoped(true),
                json!({}),
            ),
        ] {
            let path = request.uri().to_string();
            let (status, body) = send(&router, request).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
        }
        let (status, list) = send(
            &router,
            get(
                "/utm/list?step=arrived&source=tiktok&campaign=winter",
                &scoped(false),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{list}");
        assert_eq!(list["total"], 1, "{list}");
        let card = call(
            &router,
            get(&format!("/utm/clients/{}", clients[0].0), &scoped(false)),
        )
        .await;
        assert_eq!(
            card["link"],
            json!({ "id": ids[0], "title": "Зима", "archived": true })
        );
        let card = call(
            &router,
            get(&format!("/utm/clients/{}", clients[1].0), &money),
        )
        .await;
        assert_eq!(card["link"]["archived"], false, "{card}");
        let (status, twin) = send(
            &router,
            write(
                "POST",
                "/utm/links",
                &money,
                json!({ "title": "Зима снова", "source": "tiktok", "campaign": "winter" }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{twin}");
        let twin_id = twin["id"].as_i64().unwrap();
        let page = call(&router, get("/utm/links", &money)).await;
        let active = page["links"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["link"]["id"] == twin_id)
            .unwrap();
        assert_eq!(active["stats"]["registrations"], 1, "{page}");
        assert_eq!(page["archived"][0]["stats"]["registrations"], 0, "{page}");
        let (status, body) = send(
            &router,
            write("POST", &format!("{winter}/restore"), &money, json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(body["error"]["code"], "utm.exists", "{body}");
        assert!(
            body["error"]["message"]
                .as_str()
                .unwrap()
                .contains("Зима снова"),
            "{body}"
        );
        let twin_path = format!("/utm/links/{twin_id}");
        let (status, body) = send(
            &router,
            write("POST", &format!("{twin_path}/purge"), &money, json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(body["error"]["code"], "utm.active", "{body}");
        let (status, _) = send(&router, write("DELETE", &twin_path, &money, json!({}))).await;
        assert_eq!(status, StatusCode::OK);
        let (status, back) = send(
            &router,
            write("POST", &format!("{winter}/restore"), &money, json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{back}");
        assert_eq!(back, json!({ "restored": true }));
        let (_, again) = send(
            &router,
            write("POST", &format!("{winter}/restore"), &money, json!({})),
        )
        .await;
        assert_eq!(again, json!({ "restored": false }));
        let page = call(&router, get("/utm/links", &money)).await;
        let found = |key: &str, id: i64| {
            page[key]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["link"]["id"] == id)
                .cloned()
        };
        assert_eq!(found("links", ids[0]).unwrap()["stats"]["registrations"], 1);
        assert_eq!(
            found("archived", twin_id).unwrap()["stats"]["registrations"],
            0
        );
        let (status, gone) = send(
            &router,
            write("POST", &format!("{twin_path}/purge"), &money, json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{gone}");
        assert_eq!(gone, json!({ "deleted": true }));
        let (status, _) = send(
            &router,
            write("POST", &format!("{twin_path}/purge"), &money, json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _) = send(
            &router,
            write("POST", "/utm/links/987654321/restore", &money, json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        for step in ["archive", "purge"] {
            let (status, body) = send(
                &router,
                write("POST", &format!("{spring}/{step}"), &money, json!({})),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{step}: {body}");
        }
        let kept: Option<Vec<i64>> = {
            let mut conn = db.store.conn().await.unwrap();
            sqlx::query_scalar("SELECT utm_links FROM admins WHERE id = $1")
                .bind(admin.0)
                .fetch_one(conn.conn())
                .await
                .unwrap()
        };
        assert_eq!(kept, Some(vec![ids[0]]));
        let page = call(&router, get("/utm/links", &money)).await;
        assert_eq!(page["archived"], json!([]), "{page}");
        let vk = page["stray"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["source_key"] == "vk")
            .cloned()
            .unwrap();
        assert_eq!(vk["registrations"], 1, "{page}");
        db.cleanup().await;
    }
}
