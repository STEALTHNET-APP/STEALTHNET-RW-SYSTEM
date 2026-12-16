use super::*;
use sn_domain::access::{AdminRole, Permission};
use sn_domain::ids::AdminId;

fn admin(role: AdminRole, extra: &[Permission]) -> AdminPrincipal {
    AdminPrincipal {
        admin_id: AdminId(1),
        role,
        permissions: extra.to_vec(),
        session_id: 1,
        api_key: None,
        utm_links: None,
        utm_sums: false,
        utm_sources: None,
        module_pages: Default::default(),
    }
}

fn kinds(list: &[&str]) -> Vec<String> {
    list.iter().map(|k| k.to_string()).collect()
}

#[test]
fn внутренние_адреса_запрещены_во_всех_видах() {
    for (raw, part) in [
        ("https://10.0.0.5/hook", "внутренней сети"),
        ("https://192.168.1.10/hook", "внутренней сети"),
        ("https://172.16.0.1/hook", "внутренней сети"),
        (
            "https://169.254.169.254/latest/meta-data",
            "внутренней сети",
        ),
        ("https://100.64.0.1/hook", "внутренней сети"),
        ("https://0x0a000001/hook", "внутренней сети"),
        ("https://[fd00::1]/hook", "внутренней сети"),
        ("https://[::ffff:10.0.0.1]/hook", "внутренней сети"),
        ("https://127.0.0.1/hook", "этом же сервере"),
        ("https://[::1]/hook", "этом же сервере"),
        ("https://localhost/hook", "этом же сервере"),
        ("https://n8n.localhost/hook", "этом же сервере"),
        ("http://127.0.0.1:5678/hook", "https://"),
        ("http://crm.example.com/hook", "https://"),
        ("https://user:pass@crm.example.com/hook", "логина"),
        ("crm.example.com/hook", "полный адрес"),
        ("ftp://crm.example.com/hook", "https://"),
    ] {
        let err = check_url(raw, false).unwrap_err();
        assert!(err.contains(part), "{raw}: {err}");
        assert!(!err.contains("модул"), "{raw}: {err}");
    }
    assert_eq!(
        check_url(" https://crm.example.com/hooks/stealthnet ", false)
            .unwrap()
            .as_str(),
        "https://crm.example.com/hooks/stealthnet"
    );
    assert!(check_url("https://8.8.8.8/hook", false).is_ok());
}

#[test]
fn свой_сервер_открывается_только_флагом_стенда() {
    assert!(check_url("http://127.0.0.1:19453/hook", true).is_ok());
    assert!(check_url("http://localhost:19453/hook", true).is_ok());
    let private = check_url("https://10.0.0.5/hook", true).unwrap_err();
    assert!(private.contains("внутренней сети"));
}

#[test]
fn события_только_в_пределах_прав_администратора() {
    let owner = admin(AdminRole::Owner, &[]);
    assert_eq!(
        chosen_events(&owner, &kinds(&["payment_paid", "client_registered"]), &[]).unwrap(),
        kinds(&["client_registered", "payment_paid"])
    );
    let support = admin(
        AdminRole::Custom,
        &[Permission::Settings, Permission::Support],
    );
    let err = chosen_events(&support, &kinds(&["payment_paid"]), &[]).unwrap_err();
    assert_eq!(err.code(), "auth.forbidden");
    assert!(err.to_string().contains("Деньги"));
    assert_eq!(
        chosen_events(
            &support,
            &kinds(&["ticket_opened"]),
            &kinds(&["payment_paid", "client_registered"])
        )
        .unwrap(),
        kinds(&["client_registered", "payment_paid", "ticket_opened"])
    );
    assert_eq!(
        chosen_events(&owner, &[], &[]).unwrap_err().code(),
        "validation.invalid_value"
    );
    assert!(
        chosen_events(&owner, &kinds(&["nothing_happened"]), &[])
            .unwrap_err()
            .to_string()
            .contains("nothing_happened")
    );
}

#[test]
fn у_каждого_события_есть_группа() {
    for event in EVENTS {
        assert_ne!(group_of(event.kind), OTHER_GROUP, "{}", event.kind);
    }
    assert_eq!(group_of("something_new"), OTHER_GROUP);
}

#[test]
fn ключ_подписи_хранится_отдельно_от_модулей() {
    assert_eq!(secret_key(7), "webhooks.7.signing");
    assert_eq!(key_hint("whsec_c2VjcmV0LWtleS0zZjlh"), "whsec_…Zjlh");
    assert_eq!(key_hint("whsec_c2VjcmV0LWtleS0zZg=="), "whsec_…0zZg");
}
