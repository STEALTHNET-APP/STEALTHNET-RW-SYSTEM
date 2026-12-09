use crate::error::{ServiceError, ServiceResult};
use crate::services::Services;
use sn_domain::ids::AdminId;
use sn_store::{ClientView, Db, StoreError};

pub const VIEWS_MAX: i64 = 30;
pub const NAME_MAX: usize = 60;
pub const QUERY_MAX: usize = 2000;

pub struct ClientViews<'a> {
    services: &'a Services,
}

fn rejected(code: &'static str, message: &str) -> ServiceError {
    ServiceError::rejected(code, message)
}

pub fn clean_name(raw: &str) -> ServiceResult<String> {
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return Err(rejected("client_views.name", "Назовите набор"));
    }
    if name.chars().count() > NAME_MAX {
        return Err(rejected(
            "client_views.name",
            "Название набора — не длиннее 60 символов",
        ));
    }
    if name.chars().any(char::is_control) {
        return Err(rejected(
            "client_views.name",
            "В названии набора есть лишние символы",
        ));
    }
    Ok(name)
}

pub fn clean_query(raw: &str) -> ServiceResult<String> {
    let query = raw.trim().trim_start_matches('?');
    if query.len() > QUERY_MAX {
        return Err(rejected(
            "client_views.query",
            "Слишком много условий для одного набора",
        ));
    }
    Ok(query.to_string())
}

fn name_taken() -> ServiceError {
    rejected("client_views.name", "Набор с таким названием уже есть")
}

fn taken(err: StoreError) -> ServiceError {
    if err.constraint() == Some("admin_client_views_name_key") {
        name_taken()
    } else {
        err.into()
    }
}

fn same_name(views: &[ClientView], name: &str, skip: Option<i64>) -> bool {
    let name = name.to_lowercase();
    views
        .iter()
        .any(|view| Some(view.id) != skip && view.name.to_lowercase() == name)
}

impl<'a> ClientViews<'a> {
    pub fn new(services: &'a Services) -> Self {
        ClientViews { services }
    }

    pub async fn list(&self, admin: AdminId) -> ServiceResult<Vec<ClientView>> {
        let mut conn = self.services.store().conn().await?;
        Ok(conn.client_views().list(admin).await?)
    }

    pub async fn create(
        &self,
        admin: AdminId,
        name: &str,
        query: &str,
    ) -> ServiceResult<ClientView> {
        let name = clean_name(name)?;
        let query = clean_query(query)?;
        let mut conn = self.services.store().conn().await?;
        let views = conn.client_views().list(admin).await?;
        if i64::try_from(views.len()).unwrap_or(i64::MAX) >= VIEWS_MAX {
            return Err(rejected(
                "client_views.limit",
                "Наборов уже 30: удалите ненужный, чтобы сохранить новый",
            ));
        }
        if same_name(&views, &name, None) {
            return Err(name_taken());
        }
        conn.client_views()
            .create(admin, &name, &query)
            .await
            .map_err(taken)
    }

    pub async fn update(
        &self,
        admin: AdminId,
        id: i64,
        name: Option<&str>,
        query: Option<&str>,
    ) -> ServiceResult<ClientView> {
        let name = name.map(clean_name).transpose()?;
        let query = query.map(clean_query).transpose()?;
        let mut conn = self.services.store().conn().await?;
        if let Some(name) = name.as_deref() {
            let views = conn.client_views().list(admin).await?;
            if same_name(&views, name, Some(id)) {
                return Err(name_taken());
            }
        }
        conn.client_views()
            .update(admin, id, name.as_deref(), query.as_deref())
            .await
            .map_err(taken)?
            .ok_or(ServiceError::NotFound("набор"))
    }

    pub async fn delete(&self, admin: AdminId, id: i64) -> ServiceResult<()> {
        let mut conn = self.services.store().conn().await?;
        if conn.client_views().delete(admin, id).await? {
            Ok(())
        } else {
            Err(ServiceError::NotFound("набор"))
        }
    }
}
