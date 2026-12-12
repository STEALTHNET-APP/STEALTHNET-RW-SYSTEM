use super::*;
use sn_domain::settings::FieldKind;

const LIVE: &str = "pk_live_Y2xlcmsuZXhhbXBsZS5jb20k";
const DEV: &str = "pk_test_dmVyYi1ub3VuLTAwLmNsZXJrLmFjY291bnRzLmRldiQ";

fn config(value: serde_json::Value) -> ModuleConfig {
    ModuleConfig::from_value(&value)
}

#[test]
fn адрес_clerk_берётся_из_публичного_ключа() {
    assert_eq!(
        frontend_api(LIVE),
        Some(("clerk.example.com".to_string(), true))
    );
    assert_eq!(
        frontend_api(DEV),
        Some(("verb-noun-00.clerk.accounts.dev".to_string(), false))
    );
    assert_eq!(
        frontend_api(&format!("{DEV}=")),
        Some(("verb-noun-00.clerk.accounts.dev".to_string(), false))
    );
    let secret_shaped = LIVE.replacen("pk_", "sk_", 1);
    for bad in [
        "",
        "pk_live_",
        secret_shaped.as_str(),
        "pk_live_Y2xlcmsuZXhhbXBsZS5jb20",
        "pk_live_bm8tZG9sbGFy",
        "pk_live_ZXZpbC5jb20vcGF0aCQ",
        "pk_live_bG9jYWxob3N0JA",
        "pk_live_LmV4YW1wbGUuY29tJA",
        "pk_live_@@@",
    ] {
        assert_eq!(frontend_api(bad), None, "{bad}");
    }
}

#[test]
fn ключи_нужны_парой_и_из_одного_окружения() {
    assert_eq!(
        ClerkSettings::parse(&config(serde_json::json!({}))),
        Ok(None)
    );
    let settings = ClerkSettings::parse(&config(serde_json::json!({
        "publishable_key": LIVE,
        "secret_key": "sk_live_abc123XYZ",
    })))
    .unwrap()
    .unwrap();
    assert_eq!(settings.frontend_api, "clerk.example.com");
    assert!(settings.live);
    assert_eq!(settings.origin(), "https://clerk.example.com");
    assert_eq!(
        settings.jwks(),
        "https://clerk.example.com/.well-known/jwks.json"
    );
    let half = ClerkSettings::parse(&config(serde_json::json!({ "publishable_key": LIVE })));
    assert!(half.unwrap_err().contains("и Secret key"));
    let mixed = ClerkSettings::parse(&config(serde_json::json!({
        "publishable_key": LIVE,
        "secret_key": "sk_test_abc123",
    })));
    assert!(mixed.unwrap_err().contains("другого окружения"));
    let swapped = ClerkSettings::parse(&config(serde_json::json!({
        "publishable_key": "sk_live_abc123",
        "secret_key": LIVE,
    })));
    assert!(swapped.unwrap_err().contains("Publishable key"));
    let spaced = ClerkSettings::parse(&config(serde_json::json!({
        "publishable_key": DEV,
        "secret_key": "sk_test_abc 123",
    })));
    assert!(spaced.unwrap_err().contains("не целиком"));
}

#[test]
fn модуль_предупреждает_о_тестовых_ключах() {
    let module = ClerkModule;
    assert_eq!(module.id(), ModuleId::Clerk);
    assert_eq!(
        module.config_warning(&config(serde_json::json!({}))),
        Some(NOT_CONFIGURED)
    );
    assert_eq!(
        module.config_warning(&config(serde_json::json!({
            "publishable_key": DEV,
            "secret_key": "sk_test_abc123",
        }))),
        Some(TEST_KEYS)
    );
    assert_eq!(
        module.config_warning(&config(serde_json::json!({
            "publishable_key": LIVE,
            "secret_key": "sk_live_abc123",
        }))),
        None
    );
    assert!(
        module
            .validate_config(&config(
                serde_json::json!({ "secret_key": "sk_live_abc123" })
            ))
            .is_err()
    );
    let schema = module.settings_schema();
    assert_eq!(schema.len(), 2);
    assert_eq!(schema[1].key, "secret_key");
    assert_eq!(schema[1].kind, FieldKind::Secret);
}
