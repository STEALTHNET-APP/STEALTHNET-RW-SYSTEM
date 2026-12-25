use super::bot::{SCREEN_TIMEOUT, ScreenFailure, https, invalid};
use super::manifest::CABINET_ICONS;
use super::status::ModuleCard;
use super::{ExtModulesOps, store};
use crate::error::ServiceResult;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sn_domain::client::{IdentityKind, Locale};
use sn_domain::ids::ClientId;
use sn_store::Db;
use std::collections::BTreeSet;

pub const OPEN_KIND: &str = "cabinet_open";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CabinetButton {
    pub module: String,
    pub button: String,
    pub icon: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub asks: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card: Option<ModuleCard>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    Cabinet,
    Miniapp,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenedFrom {
    #[default]
    Home,
    Profile,
}

impl Place {
    pub const fn back(self, from: OpenedFrom) -> &'static str {
        match (self, from) {
            (Place::Cabinet, _) => "/cabinet",
            (Place::Miniapp, OpenedFrom::Home) => "/app",
            (Place::Miniapp, OpenedFrom::Profile) => "/app/profile",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModulePlace {
    pub module: String,
    pub button: String,
    pub icon: String,
    pub off: Option<&'static str>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub asks: bool,
}

#[derive(Deserialize)]
struct RawLink {
    url: String,
}

fn parse_link(body: &[u8]) -> Result<String, ScreenFailure> {
    let raw: RawLink = serde_json::from_slice(body)
        .map_err(|_| invalid("модуль ответил не тем: ждали JSON с полем url"))?;
    https(&raw.url).ok_or_else(|| invalid("кнопка в кабинете открывает только https://"))
}

impl ExtModulesOps<'_> {
    pub async fn cabinet_buttons(&self) -> ServiceResult<Vec<CabinetButton>> {
        let mut conn = self.services.store().conn().await?;
        let mut buttons: Vec<CabinetButton> = store::list(&mut conn)
            .await?
            .into_iter()
            .filter(|row| row.enabled && row.managed && row.manifest.run.is_some())
            .filter_map(|row| {
                let cabinet = row.manifest.cabinet?;
                Some(CabinetButton {
                    module: row.manifest.id,
                    button: cabinet.button,
                    icon: cabinet.icon,
                    asks: cabinet.status_path.is_some(),
                    card: None,
                })
            })
            .collect();
        buttons.sort_by(|a, b| {
            a.button
                .cmp(&b.button)
                .then_with(|| a.module.cmp(&b.module))
        });
        Ok(buttons)
    }

    pub async fn places(&self, placed: &BTreeSet<&str>) -> ServiceResult<Vec<ModulePlace>> {
        let mut conn = self.services.store().conn().await?;
        let mut places: Vec<ModulePlace> = store::list(&mut conn)
            .await?
            .into_iter()
            .filter_map(|row| {
                let ready = row.managed && row.manifest.run.is_some();
                match row.manifest.cabinet {
                    Some(cabinet) if ready => Some(ModulePlace {
                        module: row.manifest.id,
                        button: cabinet.button,
                        icon: cabinet.icon,
                        off: (!row.enabled).then_some("Модуль выключен"),
                        asks: cabinet.status_path.is_some(),
                    }),
                    _ if placed.contains(row.manifest.id.as_str()) => Some(ModulePlace {
                        module: row.manifest.id,
                        button: row.manifest.name,
                        icon: CABINET_ICONS[0].to_string(),
                        off: Some("У модуля больше нет кнопки для клиентов"),
                        asks: false,
                    }),
                    _ => None,
                }
            })
            .collect();
        places.sort_by(|a, b| {
            a.button
                .cmp(&b.button)
                .then_with(|| a.module.cmp(&b.module))
        });
        Ok(places)
    }

    pub async fn cabinet_open(
        &self,
        module: &str,
        client: ClientId,
        locale: Locale,
        place: Place,
        from: OpenedFrom,
    ) -> Result<String, ScreenFailure> {
        let unreachable =
            |err: crate::error::ServiceError| ScreenFailure::Unreachable(err.to_string());
        let identities = {
            let mut conn = self
                .services
                .store()
                .conn()
                .await
                .map_err(|e| unreachable(e.into()))?;
            conn.clients()
                .identities(client)
                .await
                .map_err(|e| unreachable(e.into()))?
        };
        let telegram_id = identities
            .iter()
            .find(|i| i.kind == IdentityKind::Telegram)
            .and_then(|i| i.value.parse::<i64>().ok());
        let data = json!({
            "client_id": client,
            "telegram_id": telegram_id,
            "locale": locale,
            "place": place,
            "back": place.back(from),
        });
        let body = self
            .ask_module(module, OPEN_KIND, "cab", data, SCREEN_TIMEOUT, |manifest| {
                manifest.cabinet.as_ref().map(|entry| entry.path.as_str())
            })
            .await?;
        let url = parse_link(&body)?;
        self.forget_status(client, module);
        Ok(url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn назад_ведёт_туда_откуда_клиент_открыл_модуль() {
        assert_eq!(Place::Miniapp.back(OpenedFrom::Home), "/app");
        assert_eq!(Place::Miniapp.back(OpenedFrom::Profile), "/app/profile");
        assert_eq!(Place::Cabinet.back(OpenedFrom::Home), "/cabinet");
        assert_eq!(Place::Cabinet.back(OpenedFrom::Profile), "/cabinet");
    }

    #[test]
    fn ссылка_модуля_для_кабинета_только_https() {
        assert_eq!(
            parse_link(br#"{"url":"https://shop.example/app/#launch=abc"}"#).unwrap(),
            "https://shop.example/app/#launch=abc"
        );
        for body in [
            &br#"{"url":"http://shop.example/"}"#[..],
            br#"{"url":"javascript:alert(1)"}"#,
            br#"{"url":"https://user:pass@shop.example/"}"#,
            br#"{"url":""}"#,
            br#"{"text":"x"}"#,
            b"not json",
        ] {
            assert!(matches!(parse_link(body), Err(ScreenFailure::Invalid(_))));
        }
    }
}
