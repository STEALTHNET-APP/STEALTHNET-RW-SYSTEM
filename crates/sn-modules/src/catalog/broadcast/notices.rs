use super::{BroadcastError, audit, invalid, site, store};
use crate::catalog::web::{Admin, WebError};
use crate::context::ModuleContext;
use axum::extract::State as Ctx;
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sn_domain::access::Permission;
use sn_domain::ids::{AdminId, ClientId};
use sn_domain::module::ModuleId;
use sn_store::{Db, StoreResult};
use std::collections::BTreeSet;

pub const SETTING: &str = "broadcast.site_notices";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    Referral,
    Traffic,
    Payments,
    Subscription,
    Support,
    Account,
    Bonuses,
}

impl Group {
    pub const ALL: [Group; 7] = [
        Group::Referral,
        Group::Traffic,
        Group::Payments,
        Group::Subscription,
        Group::Support,
        Group::Account,
        Group::Bonuses,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            Group::Referral => "Рефералы",
            Group::Traffic => "Трафик и ограничения",
            Group::Payments => "Оплата и баланс",
            Group::Subscription => "Подписка и продление",
            Group::Support => "Поддержка",
            Group::Account => "Вход и аккаунт",
            Group::Bonuses => "Подарки, конкурсы и бонусы",
        }
    }

    pub const fn icon(self) -> &'static str {
        match self {
            Group::Referral => "users",
            Group::Traffic => "zap",
            Group::Payments => "wallet",
            Group::Subscription => "refresh",
            Group::Support => "chat",
            Group::Account => "lock",
            Group::Bonuses => "gift",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kind {
    pub id: &'static str,
    pub group: Group,
    pub title: &'static str,
    pub caption: &'static str,
}

const fn kind(id: &'static str, group: Group, title: &'static str, caption: &'static str) -> Kind {
    Kind {
        id,
        group,
        title,
        caption,
    }
}

pub const REFERRAL_JOINED: &str = "referral_joined";
pub const REFERRAL_LEVEL1: &str = "referral_level1";
pub const REFERRAL_LEVEL2: &str = "referral_level2";
pub const REFERRAL_LEVEL3: &str = "referral_level3";
pub const TRAFFIC_RESTRICTED: &str = "traffic_restricted";
pub const GRACE_EXHAUSTED: &str = "grace_exhausted";

pub const KINDS: &[Kind] = &[
    kind(
        REFERRAL_JOINED,
        Group::Referral,
        "Новый реферал",
        "По ссылке клиента пришёл новый друг",
    ),
    kind(
        REFERRAL_LEVEL1,
        Group::Referral,
        "Бонус за друга первого уровня",
        "Друг оплатил, клиенту начислен бонус",
    ),
    kind(
        REFERRAL_LEVEL2,
        Group::Referral,
        "Бонус за друга второго уровня",
        "Оплатил друг друга, начислен бонус второго уровня",
    ),
    kind(
        REFERRAL_LEVEL3,
        Group::Referral,
        "Бонус за друга третьего уровня",
        "Оплатил реферал третьего уровня, начислен бонус",
    ),
    kind(
        "referral_admin_credit",
        Group::Referral,
        "Начисление от администратора",
        "Администратор добавил на реферальный баланс",
    ),
    kind(
        "referral_reward",
        Group::Referral,
        "Подарок за друга",
        "За оплату друга выдан подарок",
    ),
    kind(
        "referral_reward_waiting",
        Group::Referral,
        "Подарок за друга ждёт",
        "Подарок выдадут, когда появится подписка",
    ),
    kind(
        "referral_welcome",
        Group::Referral,
        "Бонус приглашённому на баланс",
        "Приглашённому начислен процент от его оплаты",
    ),
    kind(
        "referral_welcome_days",
        Group::Referral,
        "Бонус приглашённому: дни",
        "Приглашённому добавлены дни к подписке",
    ),
    kind(
        "referral_withdrawal_paid",
        Group::Referral,
        "Вывод выплачен",
        "Заявка на вывод реферальных денег выплачена",
    ),
    kind(
        "referral_withdrawal_rejected",
        Group::Referral,
        "Вывод отклонён",
        "Заявку на вывод отклонили",
    ),
    kind(
        "traffic_warning",
        Group::Traffic,
        "Трафик почти закончился",
        "Предупреждение перед лимитом за день или неделю",
    ),
    kind(
        TRAFFIC_RESTRICTED,
        Group::Traffic,
        "Ограничение по трафику",
        "Лимит исчерпан, подписка заблокирована до сброса",
    ),
    kind(
        "traffic_lifted",
        Group::Traffic,
        "Ограничение снято",
        "Доступ вернулся после сброса лимита",
    ),
    kind(
        GRACE_EXHAUSTED,
        Group::Traffic,
        "Трафик отсрочки закончился",
        "VPN отключён до продления",
    ),
    kind(
        "node_quota_warning",
        Group::Traffic,
        "Квота серверов почти закончилась",
        "Трафик на группе серверов на исходе",
    ),
    kind(
        "node_quota_cut",
        Group::Traffic,
        "Квота серверов закончилась",
        "Группа серверов отключена до сброса",
    ),
    kind(
        "node_quota_early",
        Group::Traffic,
        "Квота серверов закончится раньше",
        "Трафик на группе серверов кончится до конца срока",
    ),
    kind(
        "node_quota_back",
        Group::Traffic,
        "Серверы вернулись",
        "Квота сброшена или докуплена",
    ),
    kind(
        "torrent_warning",
        Group::Traffic,
        "Торренты: предупреждение",
        "Замечены торренты",
    ),
    kind(
        "torrent_restricted",
        Group::Traffic,
        "Торренты: доступ ограничен",
        "Доступ ограничен за торренты",
    ),
    kind(
        "torrent_lifted",
        Group::Traffic,
        "Торренты: ограничение снято",
        "Доступ вернулся",
    ),
    kind(
        "sharing_warning",
        Group::Traffic,
        "Общий доступ: предупреждение",
        "Подпиской пользуются слишком многие",
    ),
    kind(
        "sharing_suspended",
        Group::Traffic,
        "Общий доступ: подписка приостановлена",
        "Подписка остановлена за передачу",
    ),
    kind(
        "sharing_resumed",
        Group::Traffic,
        "Общий доступ: подписка снова работает",
        "Приостановка закончилась",
    ),
    kind(
        "payment_paid",
        Group::Payments,
        "Оплата прошла",
        "Платёж получен",
    ),
    kind(
        "topup_done",
        Group::Payments,
        "Баланс пополнен",
        "Пополнение зачислено",
    ),
    kind(
        "payment_credited",
        Group::Payments,
        "Платёж зачислен на баланс",
        "Повторный или поздний платёж ушёл на баланс",
    ),
    kind(
        "payment_review",
        Group::Payments,
        "Платёж на проверке",
        "Платёж проверяют вручную",
    ),
    kind(
        "payment_refunded_blocked",
        Group::Payments,
        "Деньги возвращены",
        "Платёж от заблокированного клиента вернули",
    ),
    kind(
        "stars_refunded",
        Group::Payments,
        "Звёзды возвращены",
        "Оплату звёздами вернули",
    ),
    kind(
        "balance_admin_credit",
        Group::Payments,
        "Начисление на баланс",
        "Администратор пополнил баланс",
    ),
    kind(
        "balance_admin_debit",
        Group::Payments,
        "Списание с баланса",
        "Администратор списал с баланса",
    ),
    kind(
        "autorenew_charged_after_off",
        Group::Payments,
        "Списание после отключения автопродления",
        "Платёж прошёл, когда автопродление уже выключили",
    ),
    kind(
        "subscription_ready",
        Group::Subscription,
        "Подписка готова",
        "Подписка оплачена и работает",
    ),
    kind(
        "subscription_renewed",
        Group::Subscription,
        "Подписка продлена",
        "Срок подписки продлён",
    ),
    kind(
        "subscription_expiring",
        Group::Subscription,
        "Подписка скоро закончится",
        "Напоминание перед концом срока",
    ),
    kind(
        "subscription_grace",
        Group::Subscription,
        "Отсрочка",
        "Подписка закончилась, идут дни отсрочки",
    ),
    kind(
        "subscription_grace_limited",
        Group::Subscription,
        "Отсрочка с ограничением",
        "Работают только Telegram и оплата",
    ),
    kind(
        "subscription_grace_ending",
        Group::Subscription,
        "Отсрочка заканчивается",
        "Скоро VPN отключится",
    ),
    kind(
        "autorenew_upcoming",
        Group::Subscription,
        "Скоро автосписание",
        "Дата и сумма автопродления",
    ),
    kind(
        "autorenew_failed",
        Group::Subscription,
        "Автопродление не прошло",
        "Не хватило денег или платёж не прошёл",
    ),
    kind(
        "autorenew_disabled",
        Group::Subscription,
        "Автопродление выключено",
        "Автопродление отключилось",
    ),
    kind(
        "renewal_cancelled",
        Group::Subscription,
        "Подписка с автоплатежом отменена",
        "Платёжный сервис отменил подписку",
    ),
    kind(
        "renewal_upcoming",
        Group::Subscription,
        "Скоро списание по автоплатежу",
        "Дата и сумма списания через платёжный сервис",
    ),
    kind(
        "renewal_past_due",
        Group::Subscription,
        "Автоплатёж просрочен",
        "Платёжный сервис не смог списать",
    ),
    kind(
        "subscription_link",
        Group::Subscription,
        "Ссылка подписки",
        "Ссылка подписки после переноса",
    ),
    kind(
        "carryover_approved",
        Group::Subscription,
        "Перенос подписки одобрен",
        "Заявку на перенос одобрили",
    ),
    kind(
        "carryover_rejected",
        Group::Subscription,
        "Перенос подписки отклонён",
        "Заявку на перенос отклонили",
    ),
    kind(
        "support_reply",
        Group::Support,
        "Ответ поддержки",
        "Поддержка ответила в обращении",
    ),
    kind(
        "email_set",
        Group::Account,
        "Почта привязана",
        "Администратор привязал почту",
    ),
    kind(
        "email_removed",
        Group::Account,
        "Почта отвязана",
        "Администратор отвязал почту",
    ),
    kind(
        "telegram_set",
        Group::Account,
        "Telegram привязан администратором",
        "Администратор привязал Telegram",
    ),
    kind(
        "oauth_linked",
        Group::Account,
        "Вход привязан",
        "Привязан вход через внешний сервис",
    ),
    kind(
        "oauth_unlinked",
        Group::Account,
        "Входы отвязаны",
        "Входы через внешние сервисы отвязаны",
    ),
    kind(
        "password_issued",
        Group::Account,
        "Выдан пароль",
        "Клиенту выдан пароль для входа",
    ),
    kind(
        "gift_ready",
        Group::Bonuses,
        "Подарок готов",
        "Купленный подарок можно передать",
    ),
    kind(
        "gift_redeemed",
        Group::Bonuses,
        "Подарок активирован",
        "Получатель активировал подарок",
    ),
    kind(
        "contest_won",
        Group::Bonuses,
        "Победа в конкурсе",
        "Клиент выиграл приз",
    ),
    kind(
        "contest_waiting",
        Group::Bonuses,
        "Приз ждёт",
        "Приз выдадут позже",
    ),
    kind(
        "personal_discount",
        Group::Bonuses,
        "Личная скидка",
        "Клиенту выдана скидка",
    ),
    kind(
        "email_bonus",
        Group::Bonuses,
        "Бонус за почту",
        "Бонус за подтверждённую почту",
    ),
    kind(
        "channel_bonus",
        Group::Bonuses,
        "Бонус за подписку на канал",
        "Бонус за подписку на канал",
    ),
];

pub fn find(id: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|kind| kind.id == id)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setting {
    #[serde(default)]
    pub on: BTreeSet<String>,
    #[serde(default)]
    pub pop: BTreeSet<String>,
}

impl Setting {
    fn known(self) -> Self {
        let on: BTreeSet<String> = self
            .on
            .into_iter()
            .filter(|id| find(id).is_some())
            .collect();
        let pop = self.pop.into_iter().filter(|id| on.contains(id)).collect();
        Setting { on, pop }
    }
}

pub async fn setting(db: &mut impl Db) -> StoreResult<Setting> {
    Ok(db
        .settings()
        .get(SETTING)
        .await?
        .and_then(|value| serde_json::from_value::<Setting>(value).ok())
        .unwrap_or_default()
        .known())
}

pub async fn save(
    ctx: &ModuleContext,
    next: Setting,
    admin: Option<AdminId>,
) -> Result<Setting, BroadcastError> {
    if let Some(bad) = next
        .on
        .iter()
        .chain(&next.pop)
        .find(|id| find(id).is_none())
    {
        return Err(invalid(format!("Неизвестное уведомление «{bad}»")));
    }
    let next = next.known();
    let mut tx = ctx.store.begin().await?;
    let before = setting(&mut tx).await?;
    if before == next {
        return Ok(next);
    }
    tx.settings().set_as(SETTING, &next, admin).await?;
    tx.audit()
        .record(&audit(
            "broadcast.site_notices",
            admin,
            None,
            serde_json::json!({ "on": next.on, "pop": next.pop }),
        ))
        .await?;
    tx.commit().await?;
    Ok(next)
}

pub async fn wanted(db: &mut impl Db, kind: &str) -> StoreResult<Option<bool>> {
    let chosen = setting(db).await?;
    if !chosen.on.contains(kind) || !site::on(db).await? {
        return Ok(None);
    }
    let modules = store::enabled_modules(db).await?;
    if !modules
        .iter()
        .any(|name| name == ModuleId::Broadcast.as_str())
    {
        return Ok(None);
    }
    Ok(Some(chosen.pop.contains(kind)))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copy {
    pub client: ClientId,
    pub kind: &'static str,
    pub origin: String,
    pub text: String,
    pub button: Option<(String, String)>,
    pub card: bool,
}

pub async fn record(db: &mut impl Db, copy: &Copy) -> StoreResult<bool> {
    let (button_text, button_path) = copy.button.clone().unzip();
    Ok(sqlx::query(
        "INSERT INTO client_site_notices (client_id, kind, origin, text, button_text, button_path, card) \
         VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT (client_id, origin) DO NOTHING",
    )
    .bind(copy.client.0)
    .bind(copy.kind)
    .bind(&copy.origin)
    .bind(&copy.text)
    .bind(button_text)
    .bind(button_path)
    .bind(copy.card)
    .execute(db.conn())
    .await?
    .rows_affected()
        == 1)
}

pub async fn prune(db: &mut impl Db) -> StoreResult<u64> {
    Ok(sqlx::query(&format!(
        "DELETE FROM client_site_notices WHERE created_at < now() - interval '{} days'",
        site::FEED_DAYS
    ))
    .execute(db.conn())
    .await?
    .rows_affected())
}

pub fn path_module(path: &str) -> Option<ModuleId> {
    match path {
        "/cabinet/friends" => Some(ModuleId::Referral),
        "/cabinet/addons" => Some(ModuleId::Options),
        "/cabinet/gifts" => Some(ModuleId::Gifts),
        _ => None,
    }
}

pub async fn seen_until(
    db: &mut impl Db,
    client: ClientId,
    now: DateTime<Utc>,
    until: DateTime<Utc>,
) -> StoreResult<()> {
    sqlx::query(
        "UPDATE client_site_notices SET seen_at = $2 \
         WHERE client_id = $1 AND seen_at IS NULL AND created_at <= $3",
    )
    .bind(client.0)
    .bind(now)
    .bind(until)
    .execute(db.conn())
    .await?;
    Ok(())
}

pub async fn mark(
    db: &mut impl Db,
    client: ClientId,
    id: i64,
    now: DateTime<Utc>,
    mark: site::Mark,
) -> StoreResult<()> {
    let column = match mark {
        site::Mark::Seen => "seen_at",
        site::Mark::Closed => "closed_at",
        site::Mark::Clicked => "clicked_at",
    };
    sqlx::query(&format!(
        "UPDATE client_site_notices SET seen_at = COALESCE(seen_at, $3), {column} = COALESCE({column}, $3) \
         WHERE id = $1 AND client_id = $2"
    ))
    .bind(id)
    .bind(client.0)
    .bind(now)
    .execute(db.conn())
    .await?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KindView {
    pub id: &'static str,
    pub title: &'static str,
    pub caption: &'static str,
    pub on: bool,
    pub pop: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GroupView {
    pub key: Group,
    pub title: &'static str,
    pub kinds: Vec<KindView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct View {
    pub groups: Vec<GroupView>,
    pub site: site::Setting,
}

pub async fn view(db: &mut impl Db) -> StoreResult<View> {
    let chosen = setting(db).await?;
    Ok(View {
        groups: Group::ALL
            .iter()
            .map(|group| GroupView {
                key: *group,
                title: group.title(),
                kinds: KINDS
                    .iter()
                    .filter(|kind| kind.group == *group)
                    .map(|kind| KindView {
                        id: kind.id,
                        title: kind.title,
                        caption: kind.caption,
                        on: chosen.on.contains(kind.id),
                        pop: chosen.pop.contains(kind.id),
                    })
                    .collect(),
            })
            .collect(),
        site: site::setting(db).await?,
    })
}

pub fn admin(ctx: ModuleContext) -> Router {
    Router::new()
        .route("/site/notices", get(admin_view).put(admin_save))
        .with_state(ctx)
}

async fn admin_view(Ctx(ctx): Ctx<ModuleContext>, admin: Admin) -> Result<Json<View>, WebError> {
    admin.require(Permission::Broadcast)?;
    let mut conn = ctx.store.conn().await?;
    Ok(Json(view(&mut conn).await?))
}

async fn admin_save(
    Ctx(ctx): Ctx<ModuleContext>,
    admin: Admin,
    Json(body): Json<Setting>,
) -> Result<Json<View>, WebError> {
    admin.require(Permission::Broadcast)?;
    save(&ctx, body, Some(admin.0.admin_id)).await?;
    let mut conn = ctx.store.conn().await?;
    Ok(Json(view(&mut conn).await?))
}
