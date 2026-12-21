use crate::DomainError;
use crate::ids::{AdminId, ClientId};
use crate::module::ModuleId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdminRole {
    Owner,
    Admin,
    Support,
    ReadOnly,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    ClientsRead,
    ClientsWrite,
    Money,
    Refunds,
    Tariffs,
    Infrastructure,
    Support,
    Marketing,
    Modules,
    Settings,
    Admins,
    ClientsLogin,
    RemnaSync,
    Backups,
    AuditLog,
    BotManagement,
    Broadcast,
    Promo,
    Promolinks,
    Gifts,
    Contests,
    Roulette,
    Utm,
    ClientsExport,
    ClientsDelete,
    Discounts,
    Balance,
    ClientsFinance,
    ClientsDisconnect,
    Withdrawals,
}

impl Permission {
    pub const ALL: [Permission; 30] = [
        Permission::ClientsRead,
        Permission::ClientsWrite,
        Permission::Money,
        Permission::Refunds,
        Permission::Tariffs,
        Permission::Infrastructure,
        Permission::Support,
        Permission::Marketing,
        Permission::Modules,
        Permission::Settings,
        Permission::Admins,
        Permission::ClientsLogin,
        Permission::RemnaSync,
        Permission::Backups,
        Permission::AuditLog,
        Permission::BotManagement,
        Permission::Broadcast,
        Permission::Promo,
        Permission::Promolinks,
        Permission::Gifts,
        Permission::Contests,
        Permission::Roulette,
        Permission::Utm,
        Permission::ClientsExport,
        Permission::ClientsDelete,
        Permission::Discounts,
        Permission::Balance,
        Permission::ClientsFinance,
        Permission::ClientsDisconnect,
        Permission::Withdrawals,
    ];

    pub const MARKETING_PARTS: [Permission; 7] = [
        Permission::Broadcast,
        Permission::Promo,
        Permission::Promolinks,
        Permission::Gifts,
        Permission::Contests,
        Permission::Roulette,
        Permission::Utm,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Permission::ClientsRead => "clients_read",
            Permission::ClientsWrite => "clients_write",
            Permission::Money => "money",
            Permission::Refunds => "refunds",
            Permission::Tariffs => "tariffs",
            Permission::Infrastructure => "infrastructure",
            Permission::Support => "support",
            Permission::Marketing => "marketing",
            Permission::Modules => "modules",
            Permission::Settings => "settings",
            Permission::Admins => "admins",
            Permission::ClientsLogin => "clients_login",
            Permission::RemnaSync => "remna_sync",
            Permission::Backups => "backups",
            Permission::AuditLog => "audit_log",
            Permission::BotManagement => "bot_management",
            Permission::Broadcast => "broadcast",
            Permission::Promo => "promo",
            Permission::Promolinks => "promolinks",
            Permission::Gifts => "gifts",
            Permission::Contests => "contests",
            Permission::Roulette => "roulette",
            Permission::Utm => "utm",
            Permission::ClientsExport => "clients_export",
            Permission::ClientsDelete => "clients_delete",
            Permission::Discounts => "discounts",
            Permission::Balance => "balance",
            Permission::ClientsFinance => "clients_finance",
            Permission::ClientsDisconnect => "clients_disconnect",
            Permission::Withdrawals => "withdrawals",
        }
    }

    pub const fn implied_by(self) -> Option<Permission> {
        match self {
            Permission::Broadcast
            | Permission::Promo
            | Permission::Promolinks
            | Permission::Gifts
            | Permission::Contests
            | Permission::Roulette
            | Permission::Utm => Some(Permission::Marketing),
            Permission::Discounts | Permission::Balance | Permission::Withdrawals => {
                Some(Permission::Money)
            }
            _ => None,
        }
    }

    pub fn parse(value: &str) -> Result<Self, DomainError> {
        Permission::ALL
            .into_iter()
            .find(|p| p.as_str() == value)
            .ok_or_else(|| DomainError::unknown("permission", value))
    }
}

impl AdminRole {
    pub const ALL: [AdminRole; 5] = [
        AdminRole::Owner,
        AdminRole::Admin,
        AdminRole::Support,
        AdminRole::ReadOnly,
        AdminRole::Custom,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            AdminRole::Owner => "owner",
            AdminRole::Admin => "admin",
            AdminRole::Support => "support",
            AdminRole::ReadOnly => "readonly",
            AdminRole::Custom => "custom",
        }
    }

    pub fn parse(value: &str) -> Result<Self, DomainError> {
        AdminRole::ALL
            .into_iter()
            .find(|r| r.as_str() == value)
            .ok_or_else(|| DomainError::unknown("admin_role", value))
    }

    pub const fn allows(self, permission: Permission) -> bool {
        match self {
            AdminRole::Owner => true,
            AdminRole::Admin => !matches!(
                permission,
                Permission::Admins
                    | Permission::RemnaSync
                    | Permission::Backups
                    | Permission::AuditLog
                    | Permission::BotManagement
                    | Permission::ClientsExport
            ),
            AdminRole::Support => matches!(
                permission,
                Permission::ClientsRead | Permission::ClientsWrite | Permission::Support
            ),
            AdminRole::ReadOnly => matches!(permission, Permission::ClientsRead),
            AdminRole::Custom => false,
        }
    }

    pub const fn takes_module_pages(self) -> bool {
        match self {
            AdminRole::Owner | AdminRole::Admin => false,
            AdminRole::Support | AdminRole::ReadOnly | AdminRole::Custom => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleAccess {
    View,
    Full,
}

impl ModuleAccess {
    pub const ALL: [ModuleAccess; 2] = [ModuleAccess::View, ModuleAccess::Full];

    pub const fn as_str(self) -> &'static str {
        match self {
            ModuleAccess::View => "view",
            ModuleAccess::Full => "full",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            ModuleAccess::View => "просмотр",
            ModuleAccess::Full => "просмотр и изменения",
        }
    }

    pub fn parse(value: &str) -> Result<Self, DomainError> {
        ModuleAccess::ALL
            .into_iter()
            .find(|access| access.as_str() == value)
            .ok_or_else(|| DomainError::unknown("module_access", value))
    }
}

pub type ModulePages = BTreeMap<String, ModuleAccess>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminPrincipal {
    pub admin_id: AdminId,
    pub role: AdminRole,
    pub permissions: Vec<Permission>,
    pub session_id: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub utm_links: Option<Vec<i64>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub utm_sums: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub utm_sources: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "ModulePages::is_empty")]
    pub module_pages: ModulePages,
}

impl AdminPrincipal {
    pub fn can(&self, permission: Permission) -> bool {
        if self.api_key.is_some() {
            return holds(&self.permissions, permission);
        }
        is_allowed(self.role, &self.permissions, permission)
    }

    pub fn module_access(&self, module: &str) -> Option<ModuleAccess> {
        if self.api_key.is_some() || !self.role.takes_module_pages() {
            return None;
        }
        self.module_pages.get(module).copied()
    }

    pub fn own_utm_only(&self) -> bool {
        self.utm_links.is_some() || self.utm_sources.is_some()
    }

    pub fn module_closed(&self, module: ModuleId) -> bool {
        match module {
            ModuleId::StatsBot => self.own_utm_only(),
            ModuleId::Analytics => self.own_sources_only(),
            _ => false,
        }
    }

    pub fn own_sources_only(&self) -> bool {
        self.utm_sources.is_some()
    }

    pub fn sees_utm_sums(&self) -> bool {
        self.can(Permission::Money) || (self.utm_sums && self.own_utm_only())
    }

    pub fn sees_client_balance(&self) -> bool {
        self.can(Permission::Balance) || self.can(Permission::Support)
    }
}

pub fn utm_sums_apply(role: AdminRole, utm_links: Option<&[i64]>, utm_sums: bool) -> bool {
    utm_sums && role == AdminRole::Custom && utm_links.is_some()
}

pub fn utm_sources_apply(
    role: AdminRole,
    utm_links: Option<&[i64]>,
    utm_sources: Option<Vec<String>>,
) -> Option<Vec<String>> {
    utm_sources.filter(|sources| {
        role == AdminRole::Custom && utm_links.is_some_and(<[i64]>::is_empty) && !sources.is_empty()
    })
}

pub fn module_pages_apply(role: AdminRole, stored: &serde_json::Value) -> ModulePages {
    if !role.takes_module_pages() {
        return ModulePages::new();
    }
    stored
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(module, access)| {
            Some((module.clone(), ModuleAccess::parse(access.as_str()?).ok()?))
        })
        .collect()
}

pub fn same_source(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientChannel {
    Cabinet,
    Miniapp,
    Bot,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientPrincipal {
    pub client_id: ClientId,
    pub channel: ClientChannel,
    pub full_access: bool,
    pub session_id: Option<i64>,
}

pub fn holds(list: &[Permission], permission: Permission) -> bool {
    list.contains(&permission)
        || permission
            .implied_by()
            .is_some_and(|whole| list.contains(&whole))
        || (permission == Permission::Marketing
            && Permission::MARKETING_PARTS
                .iter()
                .all(|part| list.contains(part)))
}

pub fn is_allowed(role: AdminRole, extra: &[Permission], permission: Permission) -> bool {
    if role == AdminRole::Custom && permission == Permission::Admins {
        return false;
    }
    role.allows(permission)
        || permission
            .implied_by()
            .is_some_and(|whole| role.allows(whole))
        || holds(extra, permission)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn роли_и_права() {
        assert!(AdminRole::Owner.allows(Permission::Admins));
        assert!(!AdminRole::Admin.allows(Permission::Admins));
        assert!(AdminRole::Support.allows(Permission::Support));
        assert!(!AdminRole::Support.allows(Permission::Refunds));
        assert!(is_allowed(
            AdminRole::Support,
            &[Permission::Refunds],
            Permission::Refunds
        ));
        assert!(!AdminRole::ReadOnly.allows(Permission::ClientsWrite));
        assert!(AdminRole::Owner.allows(Permission::ClientsLogin));
        assert!(AdminRole::Admin.allows(Permission::ClientsLogin));
        assert!(!AdminRole::Support.allows(Permission::ClientsLogin));
        assert!(!AdminRole::ReadOnly.allows(Permission::ClientsLogin));
        assert_eq!(
            Permission::parse("clients_login").unwrap(),
            Permission::ClientsLogin
        );
        assert!(AdminRole::Owner.allows(Permission::RemnaSync));
        assert!(!AdminRole::Admin.allows(Permission::RemnaSync));
        assert!(is_allowed(
            AdminRole::Admin,
            &[Permission::RemnaSync],
            Permission::RemnaSync
        ));
        assert_eq!(
            Permission::parse("remna_sync").unwrap(),
            Permission::RemnaSync
        );
        assert!(AdminRole::Owner.allows(Permission::Backups));
        assert!(!AdminRole::Admin.allows(Permission::Backups));
        assert!(is_allowed(
            AdminRole::Admin,
            &[Permission::Backups],
            Permission::Backups
        ));
        assert!(AdminRole::Owner.allows(Permission::AuditLog));
        assert!(!AdminRole::Admin.allows(Permission::AuditLog));
        assert!(!AdminRole::Support.allows(Permission::AuditLog));
        assert!(!AdminRole::ReadOnly.allows(Permission::AuditLog));
        assert!(is_allowed(
            AdminRole::Admin,
            &[Permission::AuditLog],
            Permission::AuditLog
        ));
        assert_eq!(
            Permission::parse("audit_log").unwrap(),
            Permission::AuditLog
        );
        assert_eq!(
            Permission::parse("bot_management").unwrap(),
            Permission::BotManagement
        );
        assert!(!AdminRole::Admin.allows(Permission::BotManagement));
    }

    #[test]
    fn выгрузка_клиентов_сначала_только_у_владельца() {
        assert_eq!(
            Permission::parse("clients_export").unwrap(),
            Permission::ClientsExport
        );
        assert!(AdminRole::Owner.allows(Permission::ClientsExport));
        for role in [AdminRole::Admin, AdminRole::Support, AdminRole::ReadOnly] {
            assert!(!role.allows(Permission::ClientsExport), "{role:?}");
            assert!(
                !is_allowed(role, &[], Permission::ClientsExport),
                "{role:?}"
            );
            assert!(
                is_allowed(
                    role,
                    &[Permission::ClientsExport],
                    Permission::ClientsExport
                ),
                "{role:?}"
            );
        }
        let custom = principal(
            AdminRole::Custom,
            &[Permission::ClientsRead, Permission::ClientsExport],
            None,
        );
        assert!(custom.can(Permission::ClientsExport));
        assert!(
            !principal(AdminRole::Custom, &[Permission::ClientsRead], None)
                .can(Permission::ClientsExport)
        );
        let key = principal(AdminRole::Owner, &[Permission::ClientsRead], Some(4));
        assert!(!key.can(Permission::ClientsExport));
    }

    #[test]
    fn личные_скидки_входят_в_деньги_а_поддержке_включаются_отдельно() {
        assert_eq!(
            Permission::parse("discounts").unwrap(),
            Permission::Discounts
        );
        for role in [AdminRole::Owner, AdminRole::Admin] {
            assert!(is_allowed(role, &[], Permission::Discounts), "{role:?}");
        }
        for role in [AdminRole::Support, AdminRole::ReadOnly, AdminRole::Custom] {
            assert!(!is_allowed(role, &[], Permission::Discounts), "{role:?}");
            assert!(
                is_allowed(role, &[Permission::Discounts], Permission::Discounts),
                "{role:?}"
            );
            assert!(
                is_allowed(role, &[Permission::Money], Permission::Discounts),
                "{role:?}"
            );
            assert!(
                !is_allowed(role, &[Permission::Discounts], Permission::Money),
                "{role:?}"
            );
        }
        assert!(
            principal(AdminRole::Owner, &[Permission::Money], Some(4)).can(Permission::Discounts)
        );
        assert!(
            !principal(AdminRole::Owner, &[Permission::ClientsWrite], Some(4))
                .can(Permission::Discounts)
        );
    }

    #[test]
    fn заявки_на_вывод_входят_в_деньги_и_не_открывают_их() {
        assert_eq!(
            Permission::parse("withdrawals").unwrap(),
            Permission::Withdrawals
        );
        for role in [AdminRole::Owner, AdminRole::Admin] {
            assert!(is_allowed(role, &[], Permission::Withdrawals), "{role:?}");
        }
        for role in [AdminRole::Support, AdminRole::ReadOnly, AdminRole::Custom] {
            assert!(!is_allowed(role, &[], Permission::Withdrawals), "{role:?}");
            assert!(
                is_allowed(role, &[Permission::Money], Permission::Withdrawals),
                "{role:?}"
            );
            for closed in [
                Permission::Money,
                Permission::Refunds,
                Permission::Balance,
                Permission::Discounts,
            ] {
                assert!(
                    !is_allowed(role, &[Permission::Withdrawals], closed),
                    "{role:?} {closed:?}"
                );
            }
        }
    }

    #[test]
    fn изменение_баланса_входит_в_деньги_и_не_открывает_их() {
        assert_eq!(Permission::parse("balance").unwrap(), Permission::Balance);
        assert_eq!(Permission::Balance.as_str(), "balance");
        for role in [AdminRole::Owner, AdminRole::Admin] {
            assert!(is_allowed(role, &[], Permission::Balance), "{role:?}");
        }
        for role in [AdminRole::Support, AdminRole::ReadOnly, AdminRole::Custom] {
            assert!(!is_allowed(role, &[], Permission::Balance), "{role:?}");
            assert!(
                is_allowed(role, &[Permission::Balance], Permission::Balance),
                "{role:?}"
            );
            assert!(
                is_allowed(role, &[Permission::Money], Permission::Balance),
                "{role:?}"
            );
            for closed in [
                Permission::Money,
                Permission::Refunds,
                Permission::Discounts,
            ] {
                assert!(
                    !is_allowed(role, &[Permission::Balance], closed),
                    "{role:?} {closed:?}"
                );
            }
        }
        let staff = principal(
            AdminRole::Custom,
            &[Permission::ClientsRead, Permission::Balance],
            None,
        );
        assert!(staff.can(Permission::Balance));
        assert!(staff.sees_client_balance());
        assert!(!staff.can(Permission::Money));
        assert!(!staff.sees_utm_sums());
        assert!(
            principal(AdminRole::Owner, &[Permission::Money], Some(4)).can(Permission::Balance)
        );
        assert!(
            principal(AdminRole::Owner, &[Permission::Balance], Some(4)).can(Permission::Balance)
        );
        assert!(
            !principal(AdminRole::Owner, &[Permission::Balance], Some(4)).can(Permission::Money)
        );
        assert!(
            !principal(AdminRole::Owner, &[Permission::ClientsWrite], Some(4))
                .can(Permission::Balance)
        );
    }

    #[test]
    fn удалять_клиентов_сначала_могут_только_владелец_и_администратор() {
        assert_eq!(
            Permission::parse("clients_delete").unwrap(),
            Permission::ClientsDelete
        );
        for role in [AdminRole::Owner, AdminRole::Admin] {
            assert!(role.allows(Permission::ClientsDelete), "{role:?}");
        }
        let staff = [
            Permission::ClientsRead,
            Permission::ClientsWrite,
            Permission::Support,
            Permission::Money,
        ];
        for role in [AdminRole::Support, AdminRole::ReadOnly, AdminRole::Custom] {
            assert!(!role.allows(Permission::ClientsDelete), "{role:?}");
            assert!(
                !is_allowed(role, &staff, Permission::ClientsDelete),
                "{role:?}"
            );
        }
        assert!(is_allowed(
            AdminRole::Custom,
            &[Permission::ClientsWrite, Permission::ClientsDelete],
            Permission::ClientsDelete
        ));
        let key = principal(
            AdminRole::Owner,
            &[Permission::ClientsWrite, Permission::Money],
            Some(4),
        );
        assert!(!key.can(Permission::ClientsDelete));
    }

    const OLD: [Permission; 16] = [
        Permission::ClientsRead,
        Permission::ClientsWrite,
        Permission::Money,
        Permission::Refunds,
        Permission::Tariffs,
        Permission::Infrastructure,
        Permission::Support,
        Permission::Marketing,
        Permission::Modules,
        Permission::Settings,
        Permission::Admins,
        Permission::ClientsLogin,
        Permission::RemnaSync,
        Permission::Backups,
        Permission::AuditLog,
        Permission::BotManagement,
    ];

    fn before(role: AdminRole, extra: &[Permission], permission: Permission) -> bool {
        let by_role = match role {
            AdminRole::Owner => true,
            AdminRole::Admin => !matches!(
                permission,
                Permission::Admins
                    | Permission::RemnaSync
                    | Permission::Backups
                    | Permission::AuditLog
                    | Permission::BotManagement
            ),
            AdminRole::Support => matches!(
                permission,
                Permission::ClientsRead | Permission::ClientsWrite | Permission::Support
            ),
            AdminRole::ReadOnly => matches!(permission, Permission::ClientsRead),
            AdminRole::Custom => unreachable!(),
        };
        by_role || extra.contains(&permission)
    }

    fn principal(
        role: AdminRole,
        permissions: &[Permission],
        api_key: Option<i64>,
    ) -> AdminPrincipal {
        AdminPrincipal {
            admin_id: AdminId(1),
            role,
            permissions: permissions.to_vec(),
            session_id: 1,
            api_key,
            utm_links: None,
            utm_sums: false,
            utm_sources: None,
            module_pages: ModulePages::new(),
        }
    }

    #[test]
    fn прежние_роли_и_добавки_дают_ровно_прежние_права() {
        let extras: [&[Permission]; 6] = [
            &[],
            &[Permission::Marketing],
            &[Permission::RemnaSync, Permission::AuditLog],
            &[Permission::Backups, Permission::BotManagement],
            &[
                Permission::Money,
                Permission::Marketing,
                Permission::Refunds,
            ],
            &[Permission::ClientsWrite],
        ];
        for role in [
            AdminRole::Owner,
            AdminRole::Admin,
            AdminRole::Support,
            AdminRole::ReadOnly,
        ] {
            for extra in extras {
                for permission in OLD {
                    assert_eq!(
                        is_allowed(role, extra, permission),
                        before(role, extra, permission),
                        "{role:?} {extra:?} {permission:?}"
                    );
                }
                for part in Permission::MARKETING_PARTS {
                    assert_eq!(
                        is_allowed(role, extra, part),
                        before(role, extra, Permission::Marketing),
                        "{role:?} {extra:?} {part:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn ключ_с_маркетингом_открывает_все_его_разделы() {
        let key = principal(AdminRole::Admin, &[Permission::Marketing], Some(7));
        for part in Permission::MARKETING_PARTS {
            assert!(key.can(part), "{part:?}");
        }
        assert!(!key.can(Permission::Money));
        let narrow = principal(AdminRole::Admin, &[Permission::Utm], Some(7));
        assert!(narrow.can(Permission::Utm));
        assert!(!narrow.can(Permission::Marketing));
        assert!(!narrow.can(Permission::Promo));
    }

    #[test]
    fn суммы_utm_без_денег_только_с_галочкой_и_по_выбранным_ссылкам() {
        let mut ads = principal(AdminRole::Custom, &[Permission::Utm], None);
        assert!(!ads.sees_utm_sums());
        ads.utm_sums = true;
        assert!(!ads.sees_utm_sums());
        ads.utm_links = Some(vec![4]);
        assert!(ads.sees_utm_sums());
        assert!(!ads.can(Permission::Money));
        assert!(!ads.can(Permission::Refunds));
        ads.api_key = Some(9);
        assert!(ads.sees_utm_sums());
        ads.utm_sums = false;
        assert!(!ads.sees_utm_sums());
        assert!(principal(AdminRole::Owner, &[], None).sees_utm_sums());
        assert!(principal(AdminRole::Admin, &[], None).sees_utm_sums());
        assert!(principal(AdminRole::Support, &[Permission::Money], None).sees_utm_sums());
        assert!(!principal(AdminRole::Support, &[Permission::Marketing], None).sees_utm_sums());
        assert!(!principal(AdminRole::ReadOnly, &[], None).sees_utm_sums());
        assert!(utm_sums_apply(AdminRole::Custom, Some(&[4]), true));
        assert!(!utm_sums_apply(AdminRole::Custom, Some(&[4]), false));
        assert!(!utm_sums_apply(AdminRole::Custom, None, true));
        for role in [
            AdminRole::Owner,
            AdminRole::Admin,
            AdminRole::Support,
            AdminRole::ReadOnly,
        ] {
            assert!(!utm_sums_apply(role, Some(&[4]), true), "{role:?}");
        }
        let plain = serde_json::to_value(principal(AdminRole::Support, &[], None)).unwrap();
        assert!(plain.get("utm_sums").is_none(), "{plain}");
        let back: AdminPrincipal = serde_json::from_value(plain).unwrap();
        assert!(!back.utm_sums);
    }

    #[test]
    fn баланс_клиента_видят_деньги_и_поддержка() {
        for role in [AdminRole::Owner, AdminRole::Admin, AdminRole::Support] {
            let admin = principal(role, &[], None);
            assert!(admin.sees_client_balance(), "{role:?}");
        }
        let support = principal(AdminRole::Support, &[], None);
        assert!(!support.can(Permission::Money));
        assert!(!principal(AdminRole::ReadOnly, &[], None).sees_client_balance());
        assert!(principal(AdminRole::ReadOnly, &[Permission::Support], None).sees_client_balance());
        assert!(principal(AdminRole::ReadOnly, &[Permission::Money], None).sees_client_balance());
        let custom = |permissions: &[Permission]| principal(AdminRole::Custom, permissions, None);
        assert!(!custom(&[]).sees_client_balance());
        assert!(
            !custom(&[Permission::ClientsRead, Permission::ClientsWrite]).sees_client_balance()
        );
        assert!(!custom(&[Permission::ClientsRead, Permission::Refunds]).sees_client_balance());
        assert!(!custom(&[Permission::Marketing, Permission::Utm]).sees_client_balance());
        let mut ads = custom(&[Permission::Utm]);
        ads.utm_links = Some(vec![4]);
        ads.utm_sums = true;
        assert!(ads.sees_utm_sums());
        assert!(!ads.sees_client_balance());
        assert!(custom(&[Permission::ClientsRead, Permission::Support]).sees_client_balance());
        assert!(custom(&[Permission::ClientsRead, Permission::Money]).sees_client_balance());
        assert!(custom(&[Permission::ClientsRead, Permission::Balance]).sees_client_balance());
        assert!(!custom(&[Permission::ClientsRead, Permission::Discounts]).sees_client_balance());
        assert!(principal(AdminRole::Support, &[Permission::Balance], None).sees_client_balance());
        let key = |permissions: &[Permission]| principal(AdminRole::Owner, permissions, Some(5));
        assert!(key(&[Permission::ClientsRead, Permission::Support]).sees_client_balance());
        assert!(key(&[Permission::Money]).sees_client_balance());
        assert!(key(&[Permission::ClientsRead, Permission::Balance]).sees_client_balance());
        assert!(!key(&[Permission::ClientsRead, Permission::ClientsWrite]).sees_client_balance());
        assert!(
            !key(&[
                Permission::ClientsRead,
                Permission::Settings,
                Permission::Marketing
            ])
            .sees_client_balance()
        );
    }

    fn marked(role: AdminRole, permissions: &[Permission]) -> AdminPrincipal {
        AdminPrincipal {
            module_pages: ModulePages::from([
                ("bonus-game".to_string(), ModuleAccess::View),
                ("shop".to_string(), ModuleAccess::Full),
            ]),
            ..principal(role, permissions, None)
        }
    }

    #[test]
    fn страницы_модулей_отмечаются_только_сотрудникам_и_не_действуют_у_ключа() {
        for role in [AdminRole::Support, AdminRole::ReadOnly, AdminRole::Custom] {
            assert!(role.takes_module_pages(), "{role:?}");
            let staff = marked(role, &[]);
            assert_eq!(
                staff.module_access("bonus-game"),
                Some(ModuleAccess::View),
                "{role:?}"
            );
            assert_eq!(
                staff.module_access("shop"),
                Some(ModuleAccess::Full),
                "{role:?}"
            );
            assert_eq!(staff.module_access("other"), None, "{role:?}");
            let key = AdminPrincipal {
                api_key: Some(4),
                ..marked(role, &[])
            };
            assert_eq!(key.module_access("shop"), None, "{role:?}");
        }
        for role in [AdminRole::Owner, AdminRole::Admin] {
            assert!(!role.takes_module_pages(), "{role:?}");
            assert_eq!(marked(role, &[]).module_access("shop"), None, "{role:?}");
        }
    }

    #[test]
    fn страницы_модулей_не_добавляют_прав_в_самой_панели() {
        for role in AdminRole::ALL {
            for extra in [&[][..], &[Permission::Utm], &[Permission::Money]] {
                let plain = principal(role, extra, None);
                let with_pages = marked(role, extra);
                for permission in Permission::ALL {
                    assert_eq!(
                        with_pages.can(permission),
                        plain.can(permission),
                        "{role:?} {extra:?} {permission:?}"
                    );
                }
            }
        }
        assert!(!marked(AdminRole::Support, &[]).can(Permission::Modules));
    }

    #[test]
    fn страницы_модулей_читаются_из_базы_и_не_выводятся_пустыми() {
        let stored = serde_json::json!({
            "bonus-game": "view",
            "shop": "full",
            "later": "owner",
            "broken": 1
        });
        let expected = ModulePages::from([
            ("bonus-game".to_string(), ModuleAccess::View),
            ("shop".to_string(), ModuleAccess::Full),
        ]);
        for role in [AdminRole::Support, AdminRole::ReadOnly, AdminRole::Custom] {
            assert_eq!(module_pages_apply(role, &stored), expected, "{role:?}");
        }
        for role in [AdminRole::Owner, AdminRole::Admin] {
            assert!(module_pages_apply(role, &stored).is_empty(), "{role:?}");
        }
        assert!(module_pages_apply(AdminRole::Support, &serde_json::json!([])).is_empty());
        let plain = serde_json::to_value(principal(AdminRole::Support, &[], None)).unwrap();
        assert!(plain.get("module_pages").is_none(), "{plain}");
        let back: AdminPrincipal = serde_json::from_value(plain).unwrap();
        assert!(back.module_pages.is_empty());
        let staff = marked(AdminRole::Support, &[]);
        let json = serde_json::to_value(&staff).unwrap();
        assert_eq!(
            json["module_pages"],
            serde_json::json!({ "bonus-game": "view", "shop": "full" })
        );
        assert_eq!(
            serde_json::from_value::<AdminPrincipal>(json).unwrap(),
            staff
        );
        for access in ModuleAccess::ALL {
            assert_eq!(ModuleAccess::parse(access.as_str()).unwrap(), access);
            assert_eq!(
                serde_json::to_value(access).unwrap(),
                serde_json::json!(access.as_str())
            );
        }
        assert!(ModuleAccess::parse("owner").is_err());
    }

    #[test]
    fn выборочный_доступ_только_отмеченное_и_никогда_администраторы() {
        assert!(
            Permission::ALL
                .iter()
                .all(|p| !AdminRole::Custom.allows(*p))
        );
        let advertiser = principal(AdminRole::Custom, &[Permission::Utm], None);
        assert!(advertiser.can(Permission::Utm));
        for permission in Permission::ALL {
            if permission != Permission::Utm {
                assert!(!advertiser.can(permission), "{permission:?}");
            }
        }
        let greedy = principal(
            AdminRole::Custom,
            &[Permission::Admins, Permission::ClientsRead],
            None,
        );
        assert!(!greedy.can(Permission::Admins));
        assert!(greedy.can(Permission::ClientsRead));
        let marketer = principal(AdminRole::Custom, &[Permission::Marketing], None);
        assert!(Permission::MARKETING_PARTS.iter().all(|p| marketer.can(*p)));
        let parts = principal(AdminRole::Custom, &Permission::MARKETING_PARTS, None);
        assert!(parts.can(Permission::Marketing));
        let some = principal(AdminRole::Custom, &Permission::MARKETING_PARTS[1..], None);
        assert!(!some.can(Permission::Marketing));
        assert!(some.can(Permission::Utm));
        let key = principal(AdminRole::Custom, &Permission::MARKETING_PARTS, Some(3));
        assert!(key.can(Permission::Marketing));
        assert_eq!(AdminRole::parse("custom").unwrap(), AdminRole::Custom);
        for permission in Permission::ALL {
            assert_eq!(Permission::parse(permission.as_str()).unwrap(), permission);
        }
        assert_eq!(
            serde_json::to_value(AdminRole::Custom).unwrap(),
            serde_json::json!("custom")
        );
        for permission in Permission::ALL {
            assert_eq!(
                serde_json::to_value(permission).unwrap(),
                serde_json::json!(permission.as_str())
            );
        }
    }
}
