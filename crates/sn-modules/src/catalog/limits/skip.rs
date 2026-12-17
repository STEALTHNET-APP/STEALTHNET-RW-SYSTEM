use crate::context::ModuleContext;
use crate::error::ModuleError;
use crate::module::ModuleConfig;
use sn_domain::module::ModuleId;
use sn_domain::settings::SettingField;
use sn_store::{Db, StoreResult};
use std::collections::BTreeSet;

pub const KEY: &str = "skip";
pub const MAX: usize = 1_000;

pub fn field() -> SettingField {
    SettingField::text(
        KEY,
        "Не трогать",
        "Номера клиентов через запятую или с новой строки. Правила и квоты на них не действуют. Искать клиентов по имени удобнее на странице «Лимиты трафика»",
    )
    .optional()
    .large()
}

pub fn parse(config: &ModuleConfig) -> Result<BTreeSet<i64>, ModuleError> {
    let mut out = BTreeSet::new();
    let text = config.text(KEY).unwrap_or_default();
    for part in text.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        let part = part.trim().trim_start_matches(['№', '#']);
        if part.is_empty() {
            continue;
        }
        match part.parse::<i64>() {
            Ok(id) if id > 0 => {
                out.insert(id);
            }
            _ => {
                return Err(ModuleError::Invalid(format!(
                    "«Не трогать»: «{part}» — не номер клиента"
                )));
            }
        }
    }
    if out.len() > MAX {
        return Err(ModuleError::Invalid(format!(
            "«Не трогать»: не больше {MAX} клиентов"
        )));
    }
    Ok(out)
}

fn lenient(config: &ModuleConfig) -> BTreeSet<i64> {
    parse(config).unwrap_or_else(|_| {
        config
            .text(KEY)
            .unwrap_or_default()
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|part| part.parse().ok())
            .collect()
    })
}

pub fn of(ctx: &ModuleContext) -> BTreeSet<i64> {
    lenient(&ctx.core.module_config(ModuleId::Limits))
}

pub async fn stored(db: &mut impl Db) -> StoreResult<BTreeSet<i64>> {
    let config: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT config FROM module_states WHERE module = $1")
            .bind(ModuleId::Limits.as_str())
            .fetch_optional(db.conn())
            .await?;
    Ok(config.map_or_else(BTreeSet::new, |config| {
        lenient(&ModuleConfig::from_value(&config))
    }))
}
