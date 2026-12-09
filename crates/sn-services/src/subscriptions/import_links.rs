use super::{SubscriptionOps, staff_only};
use crate::Actor;
use crate::error::{ServiceError, ServiceResult};
use serde::Serialize;
use sn_domain::connect::URL_SLOT;
use sn_domain::ids::SubscriptionId;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImportLink {
    pub name: String,
    pub platforms: Vec<&'static str>,
    pub link: String,
}

impl SubscriptionOps<'_> {
    pub async fn import_links(
        &self,
        id: SubscriptionId,
        actor: Actor,
    ) -> ServiceResult<Vec<ImportLink>> {
        staff_only(actor)?;
        let url = self
            .view(id, actor, true)
            .await?
            .subscription_url
            .ok_or(ServiceError::NotFound("ссылка подписки"))?;
        let brand = self.services.settings().brand_name.clone();
        let apps = self.services.connect_apps();
        let mut found: Vec<(String, ImportLink)> = Vec::new();
        for (platform, list) in apps.current().shown().0 {
            for app in list {
                let Some(template) = app.add_link().filter(|link| link.contains(URL_SLOT)) else {
                    continue;
                };
                let known = found
                    .iter_mut()
                    .find(|(known, link)| known == template && link.name == app.name);
                match known {
                    Some((_, link)) => {
                        if !link.platforms.contains(&platform.title()) {
                            link.platforms.push(platform.title());
                        }
                    }
                    None => found.push((
                        template.to_string(),
                        ImportLink {
                            name: app.name.clone(),
                            platforms: vec![platform.title()],
                            link: apps.fill_link(template, &url, &brand),
                        },
                    )),
                }
            }
        }
        Ok(found.into_iter().map(|(_, link)| link).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{ADMIN, env};
    use super::*;
    use sn_remnawave::fake::sample_user;

    #[tokio::test]
    async fn ссылки_приложений_собраны_по_названию_и_ведут_на_подписку() {
        let Some(env) = env().await else { return };
        let client = env.client().await;
        let user = sample_user(1, "sn_links");
        let url = user.subscription_url.clone();
        let subscription = env.linked(client.id, user).await;
        let ops = env.services.subscriptions();
        let links = ops.import_links(subscription.id, ADMIN).await.unwrap();
        let names: Vec<(&str, Vec<&str>)> = links
            .iter()
            .map(|link| (link.name.as_str(), link.platforms.clone()))
            .collect();
        assert_eq!(
            names,
            vec![
                ("Happ", vec!["iPhone и iPad", "Android"]),
                ("Hiddify", vec!["Windows", "macOS", "Linux"]),
            ]
        );
        assert_eq!(links[1].link, format!("hiddify://import/{url}"));
        assert!(links[0].link.starts_with("happ://"));
        let err = ops
            .import_links(subscription.id, Actor::Client(client.id))
            .await
            .unwrap_err();
        assert_eq!(err.code(), "auth.forbidden");
        env.finish().await;
    }
}
