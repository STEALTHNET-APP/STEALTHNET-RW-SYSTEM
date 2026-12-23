use super::*;
use crate::test_support::{PAYMENT, config, invoice, rub, usd};
use wiremock::matchers::{body_partial_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const WALLET: &str = "nano_15goxwrqoqyasbq5kyfiuot9ttcp8khjgn7u9am5xcexcdpzwqrpfbr3ud6c";
const SENDER: &str = "nano_1361zo3993wpka5t4kouctj7wxehmzyaq3kpkshiohz6tx5ng4ks3r9carxb";
const SEND_A: &str = "A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1A1";
const SEND_B: &str = "B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2B2";

fn settings(extra: &[(&str, Value)]) -> ProviderConfig {
    let mut pairs = vec![("wallet", json!(WALLET))];
    pairs.extend(extra.iter().cloned());
    config(&pairs)
}

fn sample(raw: u128, created: i64) -> NanoInvoice {
    NanoInvoice {
        raw,
        address: WALLET.into(),
        created,
        amount: usd(699),
    }
}

async fn node(server: &MockServer, action: &str, body: Value) {
    Mock::given(method("POST"))
        .and(path("/"))
        .and(body_partial_json(json!({"action": action})))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

fn send_info(hash: &str, to: &str, raw: u128, time: i64, confirmed: bool) -> Value {
    json!({"blocks": {hash: {
        "block_account": SENDER,
        "amount": raw.to_string(),
        "local_timestamp": time.to_string(),
        "confirmed": confirmed.to_string(),
        "subtype": "send",
        "contents": {"type": "state", "account": SENDER, "link_as_account": to}
    }}})
}

#[test]
fn адрес_nano_проверяется_по_контрольной_сумме() {
    let key = public_key(WALLET).unwrap();
    assert_eq!(
        hex::encode_upper(key),
        "0DD5EF317ADFC8CA6E3979B0DD747D6956349F1750BB3A263EA99D52EDFE5F16"
    );
    assert!(valid_address(SENDER));
    assert!(valid_address(
        "nano_1111111111111111111111111111111111111111111111111111hifc8npp"
    ));
    let legacy = WALLET.replacen("nano_", "xrb_", 1);
    assert_eq!(public_key(&legacy), Some(key));
    assert_eq!(canonical(&legacy).as_deref(), Some(WALLET));
    let typo = WALLET.replacen("ud6c", "ud64", 1);
    for bad in [
        typo.as_str(),
        "nano_15goxwrqoqyasbq5kyfiuot9ttcp8khjgn7u9am5xcexcdpzwqrpfbr3ud6",
        "NANO_15goxwrqoqyasbq5kyfiuot9ttcp8khjgn7u9am5xcexcdpzwqrpfbr3ud6c",
        "ban_15goxwrqoqyasbq5kyfiuot9ttcp8khjgn7u9am5xcexcdpzwqrpfbr3ud6c",
        "UQCD39VS5jcptHL8vMjEXrzGaRcCVYto7HUn4bpAOg8xqEBI",
        "",
    ] {
        assert!(!valid_address(bad), "{bad}");
    }
}

#[test]
fn сумма_округляется_вверх_и_несёт_метку_счёта() {
    assert_eq!(to_raw(699, 250_000, 41), Some(27_960_041 * RAW_PER_MICRO));
    assert_eq!(to_raw(100, 300_000, 0), Some(3_334_000 * RAW_PER_MICRO));
    assert_eq!(to_raw(0, 300_000, 0), None);
    assert_eq!(to_raw(100, 0, 0), None);
    assert_eq!(to_raw(100, 300_000, 1_000), None);
    assert_eq!(tag(sn_domain::ids::PaymentId(123_456)), 456);
    assert_eq!(tag(sn_domain::ids::PaymentId(-1)), 999);
    assert_eq!(format_xno(27_960_041 * RAW_PER_MICRO), "27.960041");
    assert_eq!(format_xno(RAW_PER_XNO), "1");
    assert_eq!(format_xno(1), "0.000000000000000000000000000001");
    let invoice = sample(27_960_041 * RAW_PER_MICRO, 1_797_000_000);
    assert_eq!(
        invoice.link(),
        format!("nano:{WALLET}?amount=27960041000000000000000000000000")
    );
    assert_eq!(
        NanoInvoice::parse(&invoice.external_id()),
        Some(invoice.clone())
    );
    assert_eq!(NanoInvoice::parse("SN-ABCDEFGH|1|x|1|1|USD"), None);
}

#[tokio::test]
async fn счёт_по_курсу_coingecko_и_ручной_курс() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v3/simple/price"))
        .and(query_param("ids", "nano"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"nano": {"usd": 0.25, "rub": 20.0}})),
        )
        .mount(&server)
        .await;
    let provider = Nano::with_endpoints(server.uri(), server.uri());
    let created = provider
        .create_invoice(&settings(&[]), &invoice(usd(699), None))
        .await
        .unwrap();
    assert_eq!(
        created.pay_url,
        format!("https://panel.example.com/pay/{PAYMENT}")
    );
    let parsed = NanoInvoice::parse(created.external_id.as_deref().unwrap()).unwrap();
    assert_eq!(parsed.raw, 27_960_041 * RAW_PER_MICRO);
    assert_eq!(parsed.address, WALLET);
    assert_eq!(created.payload["xno"], "27.960041");
    let rubles = provider
        .create_invoice(&settings(&[]), &invoice(rub(49_900), None))
        .await
        .unwrap();
    let parsed = NanoInvoice::parse(rubles.external_id.as_deref().unwrap()).unwrap();
    assert_eq!(parsed.raw, 24_950_041 * RAW_PER_MICRO);
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
    let manual = provider
        .create_invoice(
            &settings(&[("rate", json!("0,5"))]),
            &invoice(usd(500), None),
        )
        .await
        .unwrap();
    assert_eq!(
        NanoInvoice::parse(manual.external_id.as_deref().unwrap())
            .unwrap()
            .raw,
        10_000_041 * RAW_PER_MICRO
    );
    let mut offline = invoice(usd(500), None);
    offline.webhook_url = String::new();
    assert!(matches!(
        provider
            .create_invoice(&settings(&[("rate", json!("1"))]), &offline)
            .await,
        Err(PaymentError::NotConfigured(_))
    ));
    assert!(
        provider
            .create_invoice(
                &settings(&[("rate", json!(5))]),
                &invoice(Amount::new(10, PayCurrency::Xtr), None)
            )
            .await
            .is_err()
    );
}

#[test]
fn настройки_проверяют_адрес_узел_и_курс() {
    let nano = Nano::new();
    assert!(nano.validate_settings(&settings(&[])).is_ok());
    assert!(
        nano.validate_settings(&settings(&[("node_url", json!("http://127.0.0.1:7076"))]))
            .is_ok()
    );
    assert_eq!(
        nano.own_api_url(&settings(&[("node_url", json!("http://127.0.0.1:7076"))])),
        Some("http://127.0.0.1:7076".to_string())
    );
    assert_eq!(
        nano.own_api_url(&settings(&[("node_url", json!(NODE))])),
        None
    );
    for bad in [
        settings(&[("node_url", json!("ftp://node"))]),
        settings(&[("node_url", json!("http://node.example.com/rpc"))]),
        settings(&[("node_url", json!("http://8.8.8.8:7076"))]),
        settings(&[("node_url", json!("https://user:pass@node.example"))]),
        settings(&[("rate", json!("-1"))]),
        config(&[("wallet", json!("кошелёк"))]),
        config(&[]),
    ] {
        assert!(nano.validate_settings(&bad).is_err());
    }
}

#[tokio::test]
async fn оплата_находится_по_сумме_и_блоку_отправки() {
    let server = MockServer::start().await;
    let invoice = sample(27_960_041 * RAW_PER_MICRO, 1_797_000_000);
    let other = 27_960_042 * RAW_PER_MICRO;
    node(
        &server,
        "receivable",
        json!({"blocks": {
            SEND_B: {"amount": other.to_string(), "source": SENDER}
        }}),
    )
    .await;
    node(
        &server,
        "account_history",
        json!({"account": WALLET, "history": [
            {"type": "state", "subtype": "receive", "account": SENDER,
             "amount": invoice.raw.to_string(), "link": SEND_A,
             "local_timestamp": "1797000100", "confirmed": "true",
             "hash": "C3C3C3C3C3C3C3C3C3C3C3C3C3C3C3C3C3C3C3C3C3C3C3C3C3C3C3C3C3C3C3C3"},
            {"type": "state", "subtype": "send", "account": SENDER,
             "amount": invoice.raw.to_string(), "link": SEND_B, "confirmed": "true"}
        ]}),
    )
    .await;
    Mock::given(method("POST"))
        .and(body_partial_json(
            json!({"action": "blocks_info", "hashes": [SEND_A]}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(send_info(
            SEND_A,
            WALLET,
            invoice.raw,
            1_797_000_050,
            true,
        )))
        .expect(1)
        .mount(&server)
        .await;
    let provider = Nano::with_endpoints(server.uri(), server.uri());
    let paid = provider
        .fetch_status(&settings(&[]), &invoice.external_id())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(paid.status, ProviderStatus::Paid);
    assert_eq!(paid.amount, Some(usd(699)));
    assert_eq!(paid.event_key, format!("nano:{SEND_A}"));
    let again = provider
        .fetch_status(&settings(&[]), &invoice.external_id())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(again.event_key, format!("nano:{SEND_A}"));
    let waiting = provider
        .fetch_status(
            &settings(&[]),
            &sample(27_960_043 * RAW_PER_MICRO, 1_797_000_000).external_id(),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(waiting.status, ProviderStatus::Pending);
    assert_eq!(
        provider
            .fetch_status(&settings(&[]), "чужой")
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn старый_неподтверждённый_или_чужой_перевод_не_засчитывается() {
    let invoice = sample(27_960_041 * RAW_PER_MICRO, 1_797_000_000);
    for info in [
        send_info(SEND_A, WALLET, invoice.raw, 1_796_000_000, true),
        send_info(SEND_A, WALLET, invoice.raw, 1_797_000_050, false),
        send_info(SEND_A, SENDER, invoice.raw, 1_797_000_050, true),
        send_info(SEND_A, WALLET, invoice.raw + 1, 1_797_000_050, true),
        send_info(SEND_A, WALLET, invoice.raw, 0, true),
        json!({"blocks": {}, "blocks_not_found": [SEND_A]}),
    ] {
        let server = MockServer::start().await;
        node(
            &server,
            "receivable",
            json!({"blocks": {SEND_A: {"amount": invoice.raw.to_string(), "source": SENDER}}}),
        )
        .await;
        node(
            &server,
            "account_history",
            json!({"account": WALLET, "history": ""}),
        )
        .await;
        node(&server, "blocks_info", info.clone()).await;
        let outcome = Nano::with_endpoints(server.uri(), server.uri())
            .fetch_status(&settings(&[]), &invoice.external_id())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(outcome.status, ProviderStatus::Pending, "{info}");
    }
}

#[tokio::test]
async fn узел_недоступен_счёт_ждёт_а_ключ_уходит_в_заголовке() {
    let down = crate::test_support::failing_api(502).await;
    let invoice = sample(27_960_041 * RAW_PER_MICRO, 1_797_000_000);
    let provider = Nano::with_endpoints(down.uri(), down.uri());
    let waiting = provider
        .fetch_status(&settings(&[]), &invoice.external_id())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(waiting.status, ProviderStatus::Pending);
    assert!(provider.issue().unwrap().message.contains("узел Nano"));

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(header("Authorization", "node-secret"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"history": ""})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(401))
        .with_priority(10)
        .mount(&server)
        .await;
    let context = CheckContext::default();
    let provider = Nano::with_endpoints(server.uri(), server.uri());
    let keyed = provider
        .check_connection(&settings(&[("node_key", json!("node-secret"))]), &context)
        .await;
    assert_eq!(keyed.status, CheckStatus::Ok, "{}", keyed.summary);
    let rejected = provider.check_connection(&settings(&[]), &context).await;
    assert_eq!(rejected.status, CheckStatus::KeysRejected);
    let closed = crate::test_support::closed_api();
    let refused = Nano::with_endpoints(closed.clone(), closed)
        .check_connection(&settings(&[]), &context)
        .await;
    assert_eq!(refused.status, CheckStatus::Unreachable);
}

#[tokio::test]
async fn ответ_узла_живёт_в_кеше() {
    let server = MockServer::start().await;
    node(&server, "receivable", json!({"blocks": ""})).await;
    node(&server, "account_history", json!({"history": ""})).await;
    let provider =
        Nano::with_endpoints(server.uri(), server.uri()).with_chain_cache(Duration::from_secs(60));
    let invoice = sample(27_960_041 * RAW_PER_MICRO, 1_797_000_000);
    for _ in 0..3 {
        let outcome = provider
            .fetch_status(&settings(&[]), &invoice.external_id())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(outcome.status, ProviderStatus::Pending);
    }
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
    assert!(provider.issue().is_none());
}

fn hash_of(number: usize) -> String {
    format!("{number:064X}")
}

fn receive_row(send: &str, raw: u128, time: i64) -> Value {
    json!({"type": "state", "subtype": "receive", "account": SENDER,
           "amount": raw.to_string(), "link": send,
           "local_timestamp": time.to_string(), "confirmed": "true"})
}

async fn page(server: &MockServer, head: Option<&str>, rows: Vec<Value>, previous: Option<&str>) {
    let mut body = json!({"account": WALLET, "history": rows});
    if let Some(previous) = previous {
        body["previous"] = json!(previous);
    }
    let mut wanted = json!({"action": "account_history"});
    if let Some(head) = head {
        wanted["head"] = json!(head);
    }
    Mock::given(method("POST"))
        .and(body_partial_json(wanted))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .with_priority(if head.is_some() { 1 } else { 5 })
        .mount(server)
        .await;
}

#[test]
fn занятая_сумма_сдвигается_до_свободной() {
    let nano = Nano::new();
    let first = sample(27_960_998 * RAW_PER_MICRO, 1_797_000_000);
    let build = |invoice: &NanoInvoice| Invoice {
        pay_url: "https://panel.example.com/pay/1".into(),
        external_id: Some(invoice.external_id()),
        expires_at: None,
        payload: json!({"raw": invoice.raw.to_string()}),
    };
    let same = nano.with_free_amount(build(&first), &HashSet::new());
    assert_eq!(same.external_id, Some(first.external_id()));
    let taken: HashSet<String> = (998..=1_001)
        .map(|tag| sample((27_960_000 + tag) * RAW_PER_MICRO, 5).amount_key())
        .collect();
    let moved = nano.with_free_amount(build(&first), &taken);
    let parsed = NanoInvoice::parse(moved.external_id.as_deref().unwrap()).unwrap();
    assert_eq!(parsed.raw, 27_961_002 * RAW_PER_MICRO);
    assert_eq!(
        (parsed.created, parsed.amount),
        (first.created, first.amount)
    );
    assert_eq!(moved.payload["xno"], "27.961002");
    assert_eq!(moved.payload["raw"], parsed.raw.to_string());
    assert_eq!(moved.payload["amount_key"], parsed.amount_key());
    assert_eq!(
        nano.amount_key(moved.external_id.as_deref().unwrap()),
        Some(parsed.amount_key())
    );
}

#[tokio::test]
async fn засчитанный_перевод_пропускается_а_следующий_находится() {
    let server = MockServer::start().await;
    let invoice = sample(27_960_041 * RAW_PER_MICRO, 1_797_000_000);
    node(&server, "receivable", json!({"blocks": ""})).await;
    page(
        &server,
        None,
        vec![
            receive_row(SEND_A, invoice.raw, 1_797_000_100),
            receive_row(SEND_B, invoice.raw, 1_797_000_090),
        ],
        None,
    )
    .await;
    for hash in [SEND_A, SEND_B] {
        Mock::given(method("POST"))
            .and(body_partial_json(
                json!({"action": "blocks_info", "hashes": [hash]}),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(send_info(
                hash,
                WALLET,
                invoice.raw,
                1_797_000_050,
                true,
            )))
            .mount(&server)
            .await;
    }
    let provider = Nano::with_endpoints(server.uri(), server.uri());
    for (claimed, found) in [
        (vec![], Some(SEND_A)),
        (vec![SEND_A], Some(SEND_B)),
        (vec![SEND_A, SEND_B], None),
    ] {
        let claimed: HashSet<String> = claimed.into_iter().map(event_key).collect();
        let outcome = provider
            .fetch_transfer(&settings(&[]), &invoice.external_id(), &claimed)
            .await
            .unwrap()
            .unwrap();
        match found {
            Some(hash) => assert_eq!(outcome.event_key, event_key(hash)),
            None => assert_eq!(outcome.status, ProviderStatus::Pending),
        }
    }
}

#[tokio::test]
async fn недоплата_и_переплата_не_засчитываются() {
    let invoice = sample(27_960_041 * RAW_PER_MICRO, 1_797_000_000);
    for raw in [
        invoice.raw - RAW_PER_MICRO,
        invoice.raw - 1,
        invoice.raw + RAW_PER_MICRO,
        28 * RAW_PER_XNO,
    ] {
        let server = MockServer::start().await;
        node(
            &server,
            "receivable",
            json!({"blocks": {SEND_A: {"amount": raw.to_string(), "source": SENDER}}}),
        )
        .await;
        node(&server, "account_history", json!({"history": ""})).await;
        node(
            &server,
            "blocks_info",
            send_info(SEND_A, WALLET, raw, 1_797_000_050, true),
        )
        .await;
        let outcome = Nano::with_endpoints(server.uri(), server.uri())
            .fetch_status(&settings(&[]), &invoice.external_id())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(outcome.status, ProviderStatus::Pending, "{raw}");
    }
}

#[tokio::test]
async fn длинная_история_листается_до_начала_счёта() {
    let server = MockServer::start().await;
    let invoice = sample(27_960_041 * RAW_PER_MICRO, 1_797_000_000);
    let next = hash_of(9_001);
    let oldest = hash_of(9_002);
    let row = |number: usize, time: i64| receive_row(&hash_of(number), RAW_PER_XNO, time);
    node(&server, "receivable", json!({"blocks": ""})).await;
    page(
        &server,
        None,
        (0..HISTORY_COUNT).map(|n| row(n, 1_797_009_000)).collect(),
        Some(&next),
    )
    .await;
    let mut second = vec![receive_row(SEND_A, invoice.raw, 1_797_000_100)];
    second.push(row(8_000, 1_796_000_000));
    page(&server, Some(&next), second, Some(&oldest)).await;
    node(
        &server,
        "blocks_info",
        send_info(SEND_A, WALLET, invoice.raw, 1_797_000_050, true),
    )
    .await;
    let provider = Nano::with_endpoints(server.uri(), server.uri());
    let paid = provider
        .fetch_status(&settings(&[]), &invoice.external_id())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(paid.event_key, event_key(SEND_A));
    assert!(provider.issue().is_none());
    assert_eq!(server.received_requests().await.unwrap().len(), 4);
}

#[tokio::test]
async fn бесконечная_история_не_листается_вечно_и_видна_оператору() {
    let server = MockServer::start().await;
    let invoice = sample(27_960_041 * RAW_PER_MICRO, 1_797_000_000);
    let next = hash_of(9_001);
    node(&server, "receivable", json!({"blocks": ""})).await;
    page(
        &server,
        None,
        vec![receive_row(&hash_of(1), RAW_PER_XNO, 1_797_009_000)],
        Some(&next),
    )
    .await;
    let provider =
        Nano::with_endpoints(server.uri(), server.uri()).with_chain_cache(Duration::from_secs(60));
    for _ in 0..2 {
        let outcome = provider
            .fetch_status(&settings(&[]), &invoice.external_id())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(outcome.status, ProviderStatus::Pending);
    }
    assert_eq!(
        server.received_requests().await.unwrap().len(),
        HISTORY_PAGES + 1
    );
    let issue = provider.issue().unwrap();
    assert!(issue.message.contains("слишком много"), "{}", issue.message);
}

#[tokio::test]
async fn сбой_узла_ставит_проверку_на_паузу() {
    let invoice = sample(27_960_041 * RAW_PER_MICRO, 1_797_000_000);
    for status in [429, 503] {
        let down = crate::test_support::failing_api(status).await;
        let provider =
            Nano::with_endpoints(down.uri(), down.uri()).with_chain_cache(Duration::from_secs(60));
        for _ in 0..3 {
            let outcome = provider
                .fetch_status(&settings(&[]), &invoice.external_id())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(outcome.status, ProviderStatus::Pending);
        }
        assert_eq!(down.received_requests().await.unwrap().len(), 1);
        assert!(provider.issue().is_some());
    }
}

#[tokio::test]
async fn отказ_на_проверке_блока_оставляет_счёт_ждать() {
    let server = MockServer::start().await;
    let invoice = sample(27_960_041 * RAW_PER_MICRO, 1_797_000_000);
    node(
        &server,
        "receivable",
        json!({"blocks": {SEND_A: {"amount": invoice.raw.to_string(), "source": SENDER}}}),
    )
    .await;
    node(
        &server,
        "account_history",
        json!({"error": "Account not found"}),
    )
    .await;
    Mock::given(method("POST"))
        .and(body_partial_json(json!({"action": "blocks_info"})))
        .respond_with(ResponseTemplate::new(429))
        .mount(&server)
        .await;
    let provider = Nano::with_endpoints(server.uri(), server.uri());
    let outcome = provider
        .fetch_status(&settings(&[]), &invoice.external_id())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.status, ProviderStatus::Pending);
    assert!(provider.issue().unwrap().message.contains("429"));
}

#[tokio::test]
async fn без_курса_счёт_не_выставляется() {
    let down = crate::test_support::failing_api(503).await;
    let provider = Nano::with_endpoints(down.uri(), down.uri());
    assert!(matches!(
        provider
            .create_invoice(&settings(&[]), &invoice(usd(699), None))
            .await,
        Err(PaymentError::Transport(_))
    ));
    let garbage = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"nano": {"usd": 0.0, "rub": 20.0}})),
        )
        .mount(&garbage)
        .await;
    assert!(
        Nano::with_endpoints(garbage.uri(), garbage.uri())
            .create_invoice(&settings(&[]), &invoice(usd(699), None))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn проверка_подключения_видит_запрещённую_команду() {
    let server = MockServer::start().await;
    node(&server, "account_history", json!({"history": ""})).await;
    node(&server, "receivable", json!({"blocks": ""})).await;
    node(
        &server,
        "blocks_info",
        json!({"error": "RPC control is disabled"}),
    )
    .await;
    let check = Nano::with_endpoints(server.uri(), server.uri())
        .check_connection(&settings(&[]), &CheckContext::default())
        .await;
    assert_eq!(check.status, CheckStatus::SettingsRejected);
}
