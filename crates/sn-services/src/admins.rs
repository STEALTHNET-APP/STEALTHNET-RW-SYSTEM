use crate::Actor;
use crate::auth::hash_password_async;
use crate::error::{ServiceError, ServiceResult};
use crate::ext_modules::{StaffPage, proxy, staff_pages, store};
use crate::services::Services;
use chrono::{DateTime, Utc};
use rand::RngCore;
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use sn_domain::access::{AdminRole, ModulePages, Permission, holds, is_allowed, same_source};
use sn_domain::ids::AdminId;
use sn_modules::catalog::utm::sources as utm_sources;
use sn_store::{AdminLoginMethod, AdminRecord, Db, NewAdmin};
use std::collections::HashMap;

const PASSWORD_ALPHABET: &[u8] = b"abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const PASSWORD_LEN: usize = 16;
const MAX_EMAIL_LEN: usize = 254;
const UTM_LINKS_MAX: usize = 500;
const UTM_SOURCES_MAX: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AdminView {
    pub id: AdminId,
    pub email: String,
    pub role: AdminRole,
    pub two_factor: bool,
    pub disabled: bool,
    pub must_change_password: bool,
    pub created_at: DateTime<Utc>,
    pub last_login_at: Option<DateTime<Utc>>,
    pub last_login_method: Option<AdminLoginMethod>,
    pub remna_sync: bool,
    pub backups: bool,
    pub audit_log: bool,
    pub bot_management: bool,
    pub clients_export: bool,
    pub discounts: bool,
    pub balance: bool,
    pub withdrawals: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permissions: Option<Vec<Permission>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub utm_links: Option<Vec<i64>>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub utm_sums: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub utm_sources: Option<Vec<String>>,
    #[serde(skip_serializing_if = "ModulePages::is_empty")]
    pub module_pages: ModulePages,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IssuedPassword {
    pub admin: AdminView,
    pub password: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct NewAdminRequest {
    pub email: String,
    pub role: AdminRole,
    #[serde(default)]
    pub permissions: Vec<Permission>,
    #[serde(default)]
    pub utm_links: Option<Vec<i64>>,
    #[serde(default)]
    pub utm_sums: bool,
    #[serde(default)]
    pub utm_sources: Option<Vec<String>>,
    #[serde(default)]
    pub module_pages: Option<ModulePages>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AccessRequest {
    pub permissions: Vec<Permission>,
    #[serde(default)]
    pub utm_links: Option<Vec<i64>>,
    #[serde(default)]
    pub utm_sums: bool,
    #[serde(default)]
    pub utm_sources: Option<Vec<String>>,
    #[serde(default)]
    pub module_pages: Option<ModulePages>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ModulePagesRequest {
    pub module_pages: ModulePages,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, sqlx::FromRow)]
pub struct UtmLinkBrief {
    pub id: i64,
    pub title: String,
    pub source: String,
    pub medium: Option<String>,
    pub campaign: Option<String>,
    pub archived: bool,
}

pub fn temporary_password() -> String {
    let limit = 256 - 256 % PASSWORD_ALPHABET.len();
    let mut out = String::with_capacity(PASSWORD_LEN);
    let mut buf = [0u8; 64];
    while out.len() < PASSWORD_LEN {
        OsRng.fill_bytes(&mut buf);
        for byte in buf {
            let byte = byte as usize;
            if byte < limit && out.len() < PASSWORD_LEN {
                out.push(PASSWORD_ALPHABET[byte % PASSWORD_ALPHABET.len()] as char);
            }
        }
    }
    out
}

fn clean_email(raw: &str) -> ServiceResult<String> {
    let email = raw.trim();
    let valid = email.len() <= MAX_EMAIL_LEN
        && !email.chars().any(|c| c.is_whitespace() || c.is_control())
        && email.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty()
                && !domain.contains('@')
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
        });
    if valid {
        Ok(email.to_string())
    } else {
        Err(ServiceError::rejected(
            "admins.email",
            "Почта записана неверно",
        ))
    }
}

type LastLogins = HashMap<AdminId, (DateTime<Utc>, Option<AdminLoginMethod>)>;

fn view(admin: AdminRecord, logins: &LastLogins) -> AdminView {
    let last = logins.get(&admin.id);
    AdminView {
        id: admin.id,
        last_login_at: last.map(|(at, _)| *at),
        last_login_method: last.and_then(|(_, method)| *method),
        email: admin.email,
        role: admin.role,
        two_factor: admin.totp.is_some(),
        disabled: admin.disabled_at.is_some(),
        must_change_password: admin.must_change_password,
        created_at: admin.created_at,
        remna_sync: is_allowed(admin.role, &admin.permissions, Permission::RemnaSync),
        backups: is_allowed(admin.role, &admin.permissions, Permission::Backups),
        audit_log: is_allowed(admin.role, &admin.permissions, Permission::AuditLog),
        bot_management: is_allowed(admin.role, &admin.permissions, Permission::BotManagement),
        clients_export: is_allowed(admin.role, &admin.permissions, Permission::ClientsExport),
        discounts: is_allowed(admin.role, &admin.permissions, Permission::Discounts),
        balance: is_allowed(admin.role, &admin.permissions, Permission::Balance),
        withdrawals: is_allowed(admin.role, &admin.permissions, Permission::Withdrawals),
        permissions: (admin.role == AdminRole::Custom).then(|| admin.permissions.clone()),
        utm_links: admin.utm_links,
        utm_sums: admin.utm_sums,
        utm_sources: admin.utm_sources,
        module_pages: admin.module_pages,
    }
}

fn access_rejected(message: &str) -> ServiceError {
    ServiceError::rejected("admins.access", message)
}

fn nothing_marked() -> ServiceError {
    access_rejected("Отметьте хотя бы один раздел")
}

fn pages_already_open() -> ServiceError {
    access_rejected("Владельцу и администратору страницы модулей и так открыты: галочки не нужны")
}

fn known_pages(
    pages: &ModulePages,
    had: &ModulePages,
    installed: &[StaffPage],
) -> ServiceResult<()> {
    let known = |id: &String| had.contains_key(id) || installed.iter().any(|page| page.id == *id);
    if pages.keys().all(known) {
        Ok(())
    } else {
        Err(access_rejected("Такого модуля нет: обновите страницу"))
    }
}

fn page_lines(pages: &ModulePages, installed: &[StaffPage]) -> Vec<String> {
    pages
        .iter()
        .map(|(id, access)| {
            let title = installed
                .iter()
                .find(|page| page.id == *id)
                .map_or(id, |page| &page.title);
            format!("{title}: {}", access.title())
        })
        .collect()
}

fn refresh_pages(pages: &ModulePages) {
    for module in pages.keys() {
        proxy::forget(module);
    }
}

struct CleanAccess {
    permissions: Vec<Permission>,
    links: Option<Vec<i64>>,
    sums: bool,
    sources: Option<Vec<String>>,
}

async fn clean_sources(
    db: &mut impl Db,
    wanted: &[String],
    had: &[String],
) -> ServiceResult<Vec<String>> {
    let listed = utm_sources::known(db).await?;
    let mut sources: Vec<String> = Vec::new();
    for raw in wanted {
        let name = listed
            .iter()
            .map(|source| &source.name)
            .chain(had)
            .find(|name| same_source(name, raw))
            .ok_or_else(|| access_rejected("Такого источника нет: обновите страницу"))?;
        if !sources.contains(name) {
            sources.push(name.clone());
        }
    }
    if sources.is_empty() {
        return Err(access_rejected("Отметьте хотя бы один источник"));
    }
    if sources.len() > UTM_SOURCES_MAX {
        return Err(access_rejected("Слишком много источников"));
    }
    sources.sort();
    Ok(sources)
}

struct WantedAccess<'a> {
    permissions: &'a [Permission],
    utm_links: Option<&'a [i64]>,
    utm_sums: bool,
    utm_sources: Option<&'a [String]>,
    had: &'a [String],
    with_pages: bool,
}

async fn clean_access(
    db: &mut impl Db,
    WantedAccess {
        permissions,
        utm_links,
        utm_sums,
        utm_sources,
        had,
        with_pages,
    }: WantedAccess<'_>,
) -> ServiceResult<CleanAccess> {
    let mut permissions = permissions.to_vec();
    if permissions.contains(&Permission::Marketing) {
        permissions.retain(|p| *p != Permission::Marketing);
        permissions.extend(Permission::MARKETING_PARTS);
    }
    permissions.sort();
    permissions.dedup();
    if permissions.is_empty() && !with_pages {
        return Err(nothing_marked());
    }
    if !permissions.contains(&Permission::ClientsRead)
        && permissions.iter().any(|p| {
            matches!(
                p,
                Permission::ClientsFinance | Permission::ClientsDisconnect
            )
        })
    {
        return Err(access_rejected("Для этих прав включите просмотр клиентов"));
    }
    if permissions.contains(&Permission::Admins) {
        return Err(access_rejected(
            "Управлять администраторами может только владелец",
        ));
    }
    if let Some(wanted) = utm_sources {
        if utm_links.is_some() {
            return Err(access_rejected(
                "Откройте либо ссылки, либо источники: вместе они не выбираются",
            ));
        }
        if !holds(&permissions, Permission::Utm) {
            return Err(access_rejected(
                "Источники выбираются вместе с правом «UTM-метки»",
            ));
        }
        let sources = clean_sources(db, wanted, had).await?;
        return Ok(CleanAccess {
            permissions,
            links: Some(Vec::new()),
            sums: utm_sums,
            sources: Some(sources),
        });
    }
    let Some(links) = utm_links else {
        if utm_sums {
            return Err(access_rejected(
                "Суммы открываются только вместе с выбранными ссылками или источниками",
            ));
        }
        return Ok(CleanAccess {
            permissions,
            links: None,
            sums: false,
            sources: None,
        });
    };
    if !holds(&permissions, Permission::Utm) {
        return Err(access_rejected(
            "Ссылки выбираются вместе с правом «UTM-метки»",
        ));
    }
    let mut links = links.to_vec();
    links.sort_unstable();
    links.dedup();
    if links.is_empty() {
        return Err(access_rejected("Отметьте хотя бы одну ссылку"));
    }
    if links.len() > UTM_LINKS_MAX {
        return Err(access_rejected("Слишком много ссылок"));
    }
    let known: i64 = sqlx::query_scalar("SELECT count(*) FROM utm_links WHERE id = ANY ($1)")
        .bind(&links)
        .fetch_one(db.conn())
        .await?;
    if usize::try_from(known).ok() != Some(links.len()) {
        return Err(access_rejected("Такой ссылки нет: обновите страницу"));
    }
    Ok(CleanAccess {
        permissions,
        links: Some(links),
        sums: utm_sums,
        sources: None,
    })
}

fn access_of(
    role: AdminRole,
    permissions: &[Permission],
    utm_links: Option<&[i64]>,
    utm_sums: Option<bool>,
    utm_sources: Option<&[String]>,
) -> serde_json::Value {
    let mut access = serde_json::json!({
        "role": role.as_str(),
        "permissions": permissions.iter().map(|p| p.as_str()).collect::<Vec<_>>(),
        "utm_links": utm_links,
    });
    if let Some(sums) = utm_sums {
        access["utm_sums"] = serde_json::Value::Bool(sums);
    }
    if let Some(sources) = utm_sources {
        access["utm_links"] = serde_json::Value::Null;
        access["utm_sources"] = serde_json::json!(sources);
    }
    access
}

fn with_pages(mut access: serde_json::Value, pages: &[String]) -> serde_json::Value {
    if !pages.is_empty() {
        access["module_pages"] = serde_json::json!(pages);
    }
    access
}

fn not_self(actor: AdminId, id: AdminId, message: &str) -> ServiceResult<()> {
    if actor == id {
        Err(ServiceError::rejected("admins.self", message))
    } else {
        Ok(())
    }
}

fn last_owner() -> ServiceError {
    ServiceError::rejected(
        "admins.last_owner",
        "Это единственный владелец: сначала назначьте владельцем кого-то ещё",
    )
}

fn owners_only() -> ServiceError {
    ServiceError::rejected(
        "admins.owner_only",
        "Владельцами распоряжается только владелец",
    )
}

pub struct AdminsOps<'a> {
    services: &'a Services,
}

impl<'a> AdminsOps<'a> {
    pub fn new(services: &'a Services) -> Self {
        AdminsOps { services }
    }

    pub async fn utm_links(&self) -> ServiceResult<Vec<UtmLinkBrief>> {
        let mut conn = self.services.store().conn().await?;
        Ok(sqlx::query_as(
            "SELECT id, title, source, medium, campaign, archived_at IS NOT NULL AS archived \
             FROM utm_links ORDER BY archived_at DESC NULLS FIRST, id DESC",
        )
        .fetch_all(conn.conn())
        .await?)
    }

    pub async fn utm_sources(&self) -> ServiceResult<Vec<utm_sources::KnownSource>> {
        let mut conn = self.services.store().conn().await?;
        Ok(utm_sources::known(&mut conn).await?)
    }

    pub async fn list(&self) -> ServiceResult<Vec<AdminView>> {
        let mut conn = self.services.store().conn().await?;
        let admins = conn.admins().list().await?;
        let logins = conn.admins().last_logins().await?;
        Ok(admins.into_iter().map(|a| view(a, &logins)).collect())
    }

    async fn find(&self, id: AdminId) -> ServiceResult<AdminView> {
        let mut conn = self.services.store().conn().await?;
        let admin = conn.admins().get(id).await?;
        let logins = conn.admins().last_logins().await?;
        Ok(view(admin, &logins))
    }

    async fn actor_role(db: &mut impl Db, actor: AdminId) -> ServiceResult<AdminRole> {
        Ok(db.admins().get(actor).await?.role)
    }

    pub async fn create(
        &self,
        actor: AdminId,
        request: &NewAdminRequest,
    ) -> ServiceResult<IssuedPassword> {
        let email = clean_email(&request.email)?;
        if request.role != AdminRole::Custom
            && (!request.permissions.is_empty()
                || request.utm_links.is_some()
                || request.utm_sums
                || request.utm_sources.is_some())
        {
            return Err(access_rejected(
                "Разделы отмечаются только для роли «Выборочный доступ»",
            ));
        }
        let pages = request.module_pages.clone().unwrap_or_default();
        if !pages.is_empty() && !request.role.takes_module_pages() {
            return Err(pages_already_open());
        }
        let password = temporary_password();
        let hash = hash_password_async(&password).await?;
        let mut tx = self.services.store().begin().await?;
        if (request.role == AdminRole::Owner || !pages.is_empty())
            && Self::actor_role(&mut tx, actor).await? != AdminRole::Owner
        {
            return Err(owners_only());
        }
        let installed = if pages.is_empty() {
            Vec::new()
        } else {
            staff_pages(store::list_shared(&mut tx).await?)
        };
        known_pages(&pages, &ModulePages::new(), &installed)?;
        let access = if request.role == AdminRole::Custom {
            if Self::actor_role(&mut tx, actor).await? != AdminRole::Owner {
                return Err(owners_only());
            }
            Some(
                clean_access(
                    &mut tx,
                    WantedAccess {
                        permissions: &request.permissions,
                        utm_links: request.utm_links.as_deref(),
                        utm_sums: request.utm_sums,
                        utm_sources: request.utm_sources.as_deref(),
                        had: &[],
                        with_pages: !pages.is_empty(),
                    },
                )
                .await?,
            )
        } else {
            None
        };
        if tx.admins().by_email(&email).await?.is_some() {
            return Err(ServiceError::rejected(
                "admins.exists",
                "Администратор с такой почтой уже есть",
            ));
        }
        let mut admin = tx
            .admins()
            .create(&NewAdmin {
                email,
                password_hash: hash,
                role: request.role,
                must_change_password: true,
            })
            .await?;
        let details = match &access {
            Some(access) => {
                tx.admins()
                    .set_access(
                        admin.id,
                        AdminRole::Custom,
                        &access.permissions,
                        access.links.as_deref(),
                        access.sums,
                        access.sources.as_deref(),
                    )
                    .await?;
                admin = tx.admins().get(admin.id).await?;
                access_of(
                    AdminRole::Custom,
                    &access.permissions,
                    access.links.as_deref(),
                    access.sums.then_some(true),
                    access.sources.as_deref(),
                )
            }
            None => serde_json::json!({ "role": admin.role.as_str() }),
        };
        let details = with_pages(details, &page_lines(&pages, &installed));
        if !pages.is_empty() {
            tx.admins().set_module_pages(admin.id, &pages).await?;
            admin.module_pages = pages;
        }
        tx.audit()
            .record(&Actor::Admin(actor).audit("admin.created", "admin", Some(admin.id.0), details))
            .await?;
        tx.commit().await?;
        Ok(IssuedPassword {
            admin: view(admin, &HashMap::new()),
            password,
        })
    }

    pub async fn set_role(
        &self,
        actor: AdminId,
        id: AdminId,
        role: AdminRole,
    ) -> ServiceResult<AdminView> {
        not_self(actor, id, "Свою роль поменять нельзя")?;
        let mut tx = self.services.store().begin().await?;
        let owners = tx.admins().lock_owners().await?;
        let admin = tx.admins().get(id).await?;
        if admin.role != role {
            if role == AdminRole::Custom {
                return Err(access_rejected("Для выборочного доступа отметьте разделы"));
            }
            let by_owner = Self::actor_role(&mut tx, actor).await? == AdminRole::Owner;
            if !by_owner && (admin.role == AdminRole::Owner || role == AdminRole::Owner) {
                return Err(owners_only());
            }
            if admin.role == AdminRole::Owner && admin.disabled_at.is_none() && owners <= 1 {
                return Err(last_owner());
            }
            tx.admins()
                .set_access(id, role, &[], None, false, None)
                .await?;
            let mut details =
                serde_json::json!({ "from": admin.role.as_str(), "to": role.as_str() });
            if !admin.permissions.is_empty() {
                details["permissions_before"] = admin
                    .permissions
                    .iter()
                    .map(|p| p.as_str())
                    .collect::<serde_json::Value>();
                details["permissions"] = serde_json::json!([]);
            }
            if !role.takes_module_pages() && !admin.module_pages.is_empty() {
                let installed = staff_pages(store::list(&mut tx).await?);
                details["module_pages_before"] =
                    serde_json::json!(page_lines(&admin.module_pages, &installed));
                details["module_pages"] = serde_json::json!([]);
            }
            tx.audit()
                .record(&Actor::Admin(actor).audit(
                    "admin.role_changed",
                    "admin",
                    Some(id.0),
                    details,
                ))
                .await?;
        }
        tx.commit().await?;
        refresh_pages(&admin.module_pages);
        self.find(id).await
    }

    pub async fn set_access(
        &self,
        actor: AdminId,
        id: AdminId,
        request: &AccessRequest,
    ) -> ServiceResult<AdminView> {
        not_self(actor, id, "Свои права поменять нельзя")?;
        let mut tx = self.services.store().begin().await?;
        let installed = match request.module_pages {
            Some(_) => staff_pages(store::list_shared(&mut tx).await?),
            None => Vec::new(),
        };
        let owners = tx.admins().lock_owners().await?;
        if Self::actor_role(&mut tx, actor).await? != AdminRole::Owner {
            return Err(owners_only());
        }
        let admin = tx.admins().get(id).await?;
        if admin.role == AdminRole::Owner && admin.disabled_at.is_none() && owners <= 1 {
            return Err(last_owner());
        }
        let pages = request.module_pages.as_ref().unwrap_or(&admin.module_pages);
        known_pages(pages, &admin.module_pages, &installed)?;
        let access = clean_access(
            &mut tx,
            WantedAccess {
                permissions: &request.permissions,
                utm_links: request.utm_links.as_deref(),
                utm_sums: request.utm_sums,
                utm_sources: request.utm_sources.as_deref(),
                had: admin.utm_sources.as_deref().unwrap_or_default(),
                with_pages: !pages.is_empty(),
            },
        )
        .await?;
        let mut before = admin.permissions.clone();
        before.sort();
        before.dedup();
        let unchanged = admin.role == AdminRole::Custom
            && before == access.permissions
            && admin.utm_links == access.links
            && admin.utm_sums == access.sums
            && admin.utm_sources == access.sources
            && admin.module_pages == *pages;
        if !unchanged {
            let with_sums = admin.utm_sums || access.sums;
            let repaged = admin.module_pages != *pages;
            let lines = |pages: &ModulePages| {
                if repaged {
                    page_lines(pages, &installed)
                } else {
                    Vec::new()
                }
            };
            tx.admins()
                .set_access(
                    id,
                    AdminRole::Custom,
                    &access.permissions,
                    access.links.as_deref(),
                    access.sums,
                    access.sources.as_deref(),
                )
                .await?;
            if repaged {
                tx.admins().set_module_pages(id, pages).await?;
            }
            tx.audit()
                .record(&Actor::Admin(actor).audit(
                    "admin.access_changed",
                    "admin",
                    Some(id.0),
                    serde_json::json!({
                        "from": with_pages(
                            access_of(
                                admin.role,
                                &admin.permissions,
                                admin.utm_links.as_deref(),
                                with_sums.then_some(admin.utm_sums),
                                admin.utm_sources.as_deref(),
                            ),
                            &lines(&admin.module_pages),
                        ),
                        "to": with_pages(
                            access_of(
                                AdminRole::Custom,
                                &access.permissions,
                                access.links.as_deref(),
                                with_sums.then_some(access.sums),
                                access.sources.as_deref(),
                            ),
                            &lines(pages),
                        ),
                    }),
                ))
                .await?;
        }
        tx.commit().await?;
        refresh_pages(&admin.module_pages);
        refresh_pages(pages);
        self.find(id).await
    }

    pub async fn set_module_pages(
        &self,
        actor: AdminId,
        id: AdminId,
        request: &ModulePagesRequest,
    ) -> ServiceResult<AdminView> {
        not_self(actor, id, "Свои права поменять нельзя")?;
        let pages = &request.module_pages;
        let mut tx = self.services.store().begin().await?;
        let installed = staff_pages(store::list_shared(&mut tx).await?);
        tx.admins().lock_owners().await?;
        if Self::actor_role(&mut tx, actor).await? != AdminRole::Owner {
            return Err(owners_only());
        }
        let admin = tx.admins().get(id).await?;
        if !admin.role.takes_module_pages() {
            return Err(pages_already_open());
        }
        known_pages(pages, &admin.module_pages, &installed)?;
        if admin.role == AdminRole::Custom && admin.permissions.is_empty() && pages.is_empty() {
            return Err(nothing_marked());
        }
        if admin.module_pages != *pages {
            tx.admins().set_module_pages(id, pages).await?;
            let access = |pages: &ModulePages| {
                with_pages(
                    access_of(
                        admin.role,
                        &admin.permissions,
                        admin.utm_links.as_deref(),
                        None,
                        admin.utm_sources.as_deref(),
                    ),
                    &page_lines(pages, &installed),
                )
            };
            tx.audit()
                .record(&Actor::Admin(actor).audit(
                    "admin.access_changed",
                    "admin",
                    Some(id.0),
                    serde_json::json!({
                        "from": access(&admin.module_pages),
                        "to": access(pages),
                    }),
                ))
                .await?;
        }
        tx.commit().await?;
        refresh_pages(&admin.module_pages);
        refresh_pages(pages);
        self.find(id).await
    }

    pub async fn set_remna_sync(
        &self,
        actor: AdminId,
        id: AdminId,
        on: bool,
    ) -> ServiceResult<AdminView> {
        self.grant(actor, id, Permission::RemnaSync, on).await
    }

    pub async fn set_backups(
        &self,
        actor: AdminId,
        id: AdminId,
        on: bool,
    ) -> ServiceResult<AdminView> {
        self.grant(actor, id, Permission::Backups, on).await
    }

    pub async fn set_audit_log(
        &self,
        actor: AdminId,
        id: AdminId,
        on: bool,
    ) -> ServiceResult<AdminView> {
        self.grant(actor, id, Permission::AuditLog, on).await
    }

    pub async fn set_bot_management(
        &self,
        actor: AdminId,
        id: AdminId,
        on: bool,
    ) -> ServiceResult<AdminView> {
        self.grant(actor, id, Permission::BotManagement, on).await
    }

    pub async fn set_clients_export(
        &self,
        actor: AdminId,
        id: AdminId,
        on: bool,
    ) -> ServiceResult<AdminView> {
        self.grant(actor, id, Permission::ClientsExport, on).await
    }

    pub async fn set_discounts(
        &self,
        actor: AdminId,
        id: AdminId,
        on: bool,
    ) -> ServiceResult<AdminView> {
        self.grant(actor, id, Permission::Discounts, on).await
    }

    pub async fn set_withdrawals(
        &self,
        actor: AdminId,
        id: AdminId,
        on: bool,
    ) -> ServiceResult<AdminView> {
        self.grant(actor, id, Permission::Withdrawals, on).await
    }

    pub async fn set_balance(
        &self,
        actor: AdminId,
        id: AdminId,
        on: bool,
    ) -> ServiceResult<AdminView> {
        self.grant(actor, id, Permission::Balance, on).await
    }

    async fn grant(
        &self,
        actor: AdminId,
        id: AdminId,
        right: Permission,
        on: bool,
    ) -> ServiceResult<AdminView> {
        not_self(actor, id, "Свои права поменять нельзя")?;
        let mut tx = self.services.store().begin().await?;
        if Self::actor_role(&mut tx, actor).await? != AdminRole::Owner {
            return Err(owners_only());
        }
        let admin = tx.admins().get(id).await?;
        if admin.role == AdminRole::Owner {
            return Err(ServiceError::rejected(
                "admins.owner_has_all",
                "У владельца это право есть всегда",
            ));
        }
        let had = admin.permissions.contains(&right);
        if had != on {
            let mut permissions: Vec<Permission> = admin
                .permissions
                .iter()
                .copied()
                .filter(|p| *p != right)
                .collect();
            if on {
                permissions.push(right);
            }
            tx.admins().set_role(id, admin.role, &permissions).await?;
            tx.audit()
                .record(&Actor::Admin(actor).audit(
                    "admin.permission_changed",
                    "admin",
                    Some(id.0),
                    serde_json::json!({ "permission": right.as_str(), "on": on }),
                ))
                .await?;
        }
        tx.commit().await?;
        self.find(id).await
    }

    pub async fn disable(&self, actor: AdminId, id: AdminId) -> ServiceResult<AdminView> {
        not_self(actor, id, "Свой доступ отключить нельзя")?;
        let mut tx = self.services.store().begin().await?;
        let owners = tx.admins().lock_owners().await?;
        let admin = tx.admins().get(id).await?;
        if admin.disabled_at.is_none() {
            if admin.role == AdminRole::Owner {
                if Self::actor_role(&mut tx, actor).await? != AdminRole::Owner {
                    return Err(owners_only());
                }
                if owners <= 1 {
                    return Err(last_owner());
                }
            }
            tx.admins().disable(id).await?;
            tx.sessions().revoke_all_admin(id).await?;
            crate::admin_bot::forget(&mut tx, id, actor).await?;
            tx.audit()
                .record(&Actor::Admin(actor).audit(
                    "admin.disabled",
                    "admin",
                    Some(id.0),
                    serde_json::json!({}),
                ))
                .await?;
        }
        tx.commit().await?;
        self.find(id).await
    }

    pub async fn enable(&self, actor: AdminId, id: AdminId) -> ServiceResult<AdminView> {
        let mut tx = self.services.store().begin().await?;
        let admin = tx.admins().get(id).await?;
        if admin.disabled_at.is_some() {
            if admin.role == AdminRole::Owner
                && Self::actor_role(&mut tx, actor).await? != AdminRole::Owner
            {
                return Err(owners_only());
            }
            tx.admins().enable(id).await?;
            tx.audit()
                .record(&Actor::Admin(actor).audit(
                    "admin.enabled",
                    "admin",
                    Some(id.0),
                    serde_json::json!({}),
                ))
                .await?;
        }
        tx.commit().await?;
        self.find(id).await
    }

    pub async fn reset_password(
        &self,
        actor: AdminId,
        id: AdminId,
    ) -> ServiceResult<IssuedPassword> {
        not_self(actor, id, "Свой пароль меняется в разделе «Безопасность»")?;
        let password = temporary_password();
        let hash = hash_password_async(&password).await?;
        let mut tx = self.services.store().begin().await?;
        let admin = tx.admins().get(id).await?;
        if admin.disabled_at.is_some() {
            return Err(ServiceError::rejected(
                "admins.disabled",
                "Доступ отключён: сначала включите его",
            ));
        }
        if admin.role == AdminRole::Owner
            && Self::actor_role(&mut tx, actor).await? != AdminRole::Owner
        {
            return Err(owners_only());
        }
        tx.admins().set_password(id, &hash, true).await?;
        tx.sessions().revoke_all_admin(id).await?;
        let revoked_keys = tx.api_keys().revoke_personal(id).await?;
        crate::admin_bot::forget(&mut tx, id, actor).await?;
        tx.audit()
            .record(&Actor::Admin(actor).audit(
                "admin.password_reset",
                "admin",
                Some(id.0),
                serde_json::json!({ "revoked_keys": revoked_keys }),
            ))
            .await?;
        tx.commit().await?;
        Ok(IssuedPassword {
            admin: self.find(id).await?,
            password,
        })
    }

    pub async fn reset_two_factor(&self, actor: AdminId, id: AdminId) -> ServiceResult<AdminView> {
        not_self(
            actor,
            id,
            "Свой вход по коду выключается в разделе «Безопасность»",
        )?;
        let mut tx = self.services.store().begin().await?;
        let admin = tx.admins().get(id).await?;
        if admin.totp.is_some() {
            if admin.role == AdminRole::Owner
                && Self::actor_role(&mut tx, actor).await? != AdminRole::Owner
            {
                return Err(owners_only());
            }
            tx.admins().set_totp(id, None).await?;
            tx.sessions().revoke_all_admin(id).await?;
            let revoked_keys = tx.api_keys().revoke_personal(id).await?;
            crate::admin_bot::forget(&mut tx, id, actor).await?;
            tx.audit()
                .record(&Actor::Admin(actor).audit(
                    "admin.totp_reset",
                    "admin",
                    Some(id.0),
                    serde_json::json!({ "revoked_keys": revoked_keys }),
                ))
                .await?;
        }
        tx.commit().await?;
        self.find(id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn временный_пароль_длинный_и_без_похожих_символов() {
        let first = temporary_password();
        let second = temporary_password();
        assert_eq!(first.len(), PASSWORD_LEN);
        assert_ne!(first, second);
        assert!(first.bytes().all(|b| PASSWORD_ALPHABET.contains(&b)));
        assert!(!first.contains(['0', 'O', 'o', '1', 'l', 'I']));
    }

    #[test]
    fn почта_проверяется_до_записи() {
        assert_eq!(
            clean_email("  olga@example.com ").unwrap(),
            "olga@example.com"
        );
        for bad in [
            "",
            "olga",
            "olga@",
            "@example.com",
            "olga@example",
            "ol ga@example.com",
            "a@b@c.com",
            "olga@.com",
        ] {
            assert!(clean_email(bad).is_err(), "{bad}");
        }
    }
}
