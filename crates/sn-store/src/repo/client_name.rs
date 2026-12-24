#[macro_export]
macro_rules! open_login_email {
    ($identity:literal) => {
        concat!(
            "CASE WHEN ",
            $identity,
            ".meta ->> 'private_email' IS DISTINCT FROM 'true' AND lower(",
            $identity,
            ".meta ->> 'email') NOT LIKE '%@privaterelay.appleid.com' THEN btrim(",
            $identity,
            ".meta ->> 'email') END"
        )
    };
}

#[macro_export]
macro_rules! login_name_join {
    ($client:literal) => {
        concat!(
            "LEFT JOIN LATERAL (SELECT p.name FROM (SELECT v.rank, i.id, v.name FROM client_identities i \
                 CROSS JOIN LATERAL (VALUES \
                 (1, CASE WHEN i.kind <> 'yandex' THEN btrim(i.meta ->> 'name') END), \
                 (2, split_part(",
            $crate::open_login_email!("i"),
            ", '@', 1)), (3, btrim(i.meta ->> 'login'))) v(rank, name) \
             WHERE tg.meta IS NULL AND em.value IS NULL AND i.client_id = ",
            $client,
            " AND i.kind IN ('google', 'apple', 'yandex', 'clerk') AND v.name <> '' \
             UNION ALL SELECT 4, g.id, split_part(g.email, '@', 1) FROM guest_purchases g \
             WHERE tg.meta IS NULL AND em.value IS NULL AND g.client_id = ",
            $client,
            " AND g.paid_at IS NOT NULL AND g.email <> '') p \
             ORDER BY p.rank, p.id LIMIT 1) login ON true"
        )
    };
}

#[macro_export]
macro_rules! client_name_joins {
    ($client:literal) => {
        concat!(
            "LEFT JOIN LATERAL (SELECT i.value, i.meta FROM client_identities i WHERE i.client_id = ",
            $client,
            " AND i.kind = 'telegram' ORDER BY i.id LIMIT 1) tg ON true \
             LEFT JOIN LATERAL (SELECT i.value FROM client_identities i WHERE i.client_id = ",
            $client,
            " AND i.kind = 'email' ORDER BY i.id LIMIT 1) em ON true ",
            $crate::login_name_join!($client)
        )
    };
}

#[macro_export]
macro_rules! login_search_text {
    ($identity:literal) => {
        concat!(
            "CASE WHEN ",
            $identity,
            ".kind IN ('google', 'apple', 'yandex', 'clerk') THEN replace(lower(concat_ws(' ', ",
            $identity,
            ".search_text, ",
            $crate::open_login_email!($identity),
            ", ",
            $identity,
            ".meta ->> 'login', ",
            $identity,
            ".meta ->> 'name')), 'ё', 'е') ELSE ",
            $identity,
            ".search_text END"
        )
    };
}

pub(super) const NAME_COLUMNS: &str = "tg.value AS telegram_id, tg.meta ->> 'username' AS telegram_username, \
     tg.meta ->> 'first_name' AS first_name, tg.meta ->> 'last_name' AS last_name, \
     em.value AS email, login.name AS login_name";

#[derive(sqlx::FromRow)]
pub(super) struct NameRow {
    pub(super) telegram_id: Option<String>,
    pub(super) telegram_username: Option<String>,
    first_name: Option<String>,
    last_name: Option<String>,
    pub(super) email: Option<String>,
    login_name: Option<String>,
}

impl NameRow {
    pub(super) fn name(&self) -> Option<String> {
        let full = [&self.first_name, &self.last_name]
            .into_iter()
            .flatten()
            .map(|part| part.trim())
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        (!full.is_empty())
            .then_some(full)
            .or_else(|| self.login_name.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(first: Option<&str>, last: Option<&str>, login: Option<&str>) -> NameRow {
        NameRow {
            telegram_id: None,
            telegram_username: None,
            first_name: first.map(str::to_string),
            last_name: last.map(str::to_string),
            email: None,
            login_name: login.map(str::to_string),
        }
    }

    #[test]
    fn имя_из_telegram_важнее_имени_из_сервиса_входа() {
        assert_eq!(
            row(Some("Алексей"), Some(" Морозов "), Some("a.morozov")).name(),
            Some("Алексей Морозов".into())
        );
        assert_eq!(
            row(Some("  "), None, Some("a.morozov")).name(),
            Some("a.morozov".into())
        );
        assert_eq!(row(Some("  "), None, None).name(), None);
    }
}
