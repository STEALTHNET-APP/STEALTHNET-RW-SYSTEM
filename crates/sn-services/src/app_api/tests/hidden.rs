use super::page::{IP, link, several};
use super::*;
use sn_domain::settings::RenewalScope;

fn names(plans: &[AppPlan]) -> Vec<&str> {
    plans.iter().map(|p| p.name.as_str()).collect()
}

#[tokio::test]
async fn тариф_только_для_продления_доступен_в_приложении_и_по_ключу_своей_подписке() {
    for multi in [false, true] {
        let Some(kit) = app_kit().await else { return };
        let old = plan_for(&kit, "Старт", 1).await;
        let new = plan_for(&kit, "Базовый", 3).await;
        configure(&kit, serde_json::json!({ "key_page": true })).await;
        if multi {
            several(&kit, RenewalScope::Any).await;
        }
        let owner = client(&kit.services, 8_811).await;
        let held = provision(&kit, owner, &old, 30).await;
        let stranger = client(&kit.services, 8_812).await;
        let other = provision(&kit, stranger, &new, 30).await;
        kit.services
            .tariffs()
            .set_on_sale(old.id, false, Some(true), admin(&kit).await)
            .await
            .unwrap();
        let app = kit.services.app_api();

        let mine = app.plans(owner).await.unwrap();
        assert_eq!(names(&mine.plans), ["Старт", "Базовый"], "{multi}");
        app.pay(owner, &buy(&old, 30), None).await.unwrap();
        let theirs = app.plans(stranger).await.unwrap();
        assert_eq!(names(&theirs.plans), ["Базовый"], "{multi}");
        let refused = code(app.pay(stranger, &buy(&old, 30), None).await);
        assert_eq!(refused, "plan_not_found");

        let page = app.page_plans(&link(&held), &meta(IP)).await.unwrap();
        let shown: Vec<_> = page
            .plans
            .iter()
            .map(|p| (p.plan.name.as_str(), p.current))
            .collect();
        assert_eq!(shown, [("Старт", true), ("Базовый", false)]);
        Box::pin(app.page_pay(&link(&held), &buy(&old, 30), &meta(IP)))
            .await
            .unwrap();
        let page = app.page_plans(&link(&other), &meta(IP)).await.unwrap();
        assert_eq!(page.plans.len(), 1);
        let refused = Box::pin(app.page_pay(&link(&other), &buy(&old, 30), &meta(IP))).await;
        assert_eq!(code(refused), "plan_not_found");

        if multi {
            let second = provision(&kit, owner, &new, 90).await;
            let page = app.page_plans(&link(&second), &meta(IP)).await.unwrap();
            assert_eq!(page.plans.len(), 1);
            let refused = Box::pin(app.page_pay(&link(&second), &buy(&old, 30), &meta(IP))).await;
            assert_eq!(code(refused), "plan_not_found");
        }
        kit.db.cleanup().await;
    }
}
