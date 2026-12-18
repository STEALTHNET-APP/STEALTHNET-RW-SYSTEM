use super::*;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const COMMIT: &str = "38ea03e426da7fd6ec823484a8ccb608a92afdbd";
const OLD: &str = "9636b626a1b72edef737125021a44ce286963c8a";

fn digest(n: u8) -> String {
    format!("sha256:{}", format!("{n:02x}").repeat(32))
}

fn config(server: &MockServer, arch: &str) -> UpdateConfig {
    config_at(server.uri(), arch)
}

fn config_at(registry: String, arch: &str) -> UpdateConfig {
    UpdateConfig {
        build: BuildInfo {
            version: "0.1.0".into(),
            label: Some("0.1.59".into()),
            commit: Some(OLD.into()),
            built_at: parse_time("2026-11-17T12:00:00Z"),
            arch: arch.into(),
        },
        dir: None,
        registry,
        repository: "stealthnet-app/stealthnet-rw-system".into(),
        tag: "main".into(),
        checks_allowed: true,
        helper_why: None,
        modules_host: None,
        releases: None,
    }
}

fn image_config(arch: &str, labels: Value) -> Value {
    serde_json::json!({
        "architecture": arch,
        "os": "linux",
        "created": "2026-11-17T13:20:00Z",
        "config": { "Labels": labels }
    })
}

async fn mount_image(server: &MockServer, manifest_path: &str, arch: &str, labels: Value) {
    let config_digest = digest(7);
    Mock::given(method("GET"))
        .and(path(manifest_path))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("docker-content-digest", digest(3).as_str())
                .set_body_json(serde_json::json!({
                    "schemaVersion": 2,
                    "mediaType": "application/vnd.oci.image.manifest.v1+json",
                    "config": { "digest": config_digest, "size": 100 },
                    "layers": []
                })),
        )
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!(
            "/v2/stealthnet-app/stealthnet-rw-system/blobs/{config_digest}"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(image_config(arch, labels)))
        .mount(server)
        .await;
}

fn http() -> reqwest::Client {
    reqwest::Client::new()
}

#[tokio::test]
async fn сборка_читается_из_меток_образа() {
    let server = MockServer::start().await;
    mount_image(
        &server,
        "/v2/stealthnet-app/stealthnet-rw-system/manifests/main",
        "amd64",
        serde_json::json!({
            "org.opencontainers.image.revision": COMMIT.to_uppercase(),
            "org.opencontainers.image.created": "2026-11-17T13:05:00Z",
            "org.opencontainers.image.version": "0.1.60"
        }),
    )
    .await;
    let build = fetch_latest(&http(), &config(&server, "amd64"))
        .await
        .unwrap();
    assert_eq!(build.label.as_deref(), Some("0.1.60"));
    assert_eq!(build.commit.as_deref(), Some(COMMIT));
    assert_eq!(build.built_at, parse_time("2026-11-17T13:05:00Z").unwrap());
    assert_eq!(build.digest, Some(digest(3)));
    assert!(is_newer(&config(&server, "amd64").build, &build));
}

#[tokio::test]
async fn без_меток_берётся_дата_образа_и_обновления_нет() {
    let server = MockServer::start().await;
    mount_image(
        &server,
        "/v2/stealthnet-app/stealthnet-rw-system/manifests/main",
        "amd64",
        serde_json::json!({}),
    )
    .await;
    let build = fetch_latest(&http(), &config(&server, "amd64"))
        .await
        .unwrap();
    assert_eq!(build.commit, None);
    assert_eq!(build.built_at, parse_time("2026-11-17T13:20:00Z").unwrap());
    assert!(!is_newer(&config(&server, "amd64").build, &build));
}

#[tokio::test]
async fn вход_в_реестр_по_анонимному_токену() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/token"))
        .and(query_param("service", "ghcr.io"))
        .and(query_param(
            "scope",
            "repository:stealthnet-app/stealthnet-rw-system:pull",
        ))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({ "token": "anon" })),
        )
        .mount(&server)
        .await;
    let challenge = format!(
        "Bearer realm=\"{}/token\",service=\"ghcr.io\",scope=\"repository:stealthnet-app/stealthnet-rw-system:pull\"",
        server.uri()
    );
    Mock::given(method("GET"))
        .and(path(
            "/v2/stealthnet-app/stealthnet-rw-system/manifests/main",
        ))
        .and(header("authorization", "Bearer anon"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "schemaVersion": 2,
            "mediaType": "application/vnd.oci.image.index.v1+json",
            "manifests": [
                { "digest": digest(9), "platform": { "architecture": "unknown", "os": "unknown" } },
                { "digest": digest(4), "platform": { "architecture": "arm64", "os": "linux" } },
                { "digest": digest(5), "platform": { "architecture": "amd64", "os": "linux" } }
            ]
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(
            "/v2/stealthnet-app/stealthnet-rw-system/manifests/main",
        ))
        .respond_with(
            ResponseTemplate::new(401).insert_header("www-authenticate", challenge.as_str()),
        )
        .mount(&server)
        .await;
    mount_image(
        &server,
        &format!(
            "/v2/stealthnet-app/stealthnet-rw-system/manifests/{}",
            digest(5)
        ),
        "amd64",
        serde_json::json!({ "org.opencontainers.image.revision": COMMIT }),
    )
    .await;
    let build = fetch_latest(&http(), &config(&server, "amd64"))
        .await
        .unwrap();
    assert_eq!(build.commit.as_deref(), Some(COMMIT));
    assert_eq!(build.digest, Some(digest(5)));
}

#[tokio::test]
async fn сборки_под_процессор_сервера_нет() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(
            "/v2/stealthnet-app/stealthnet-rw-system/manifests/main",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "schemaVersion": 2,
            "manifests": [
                { "digest": digest(5), "platform": { "architecture": "amd64", "os": "linux" } }
            ]
        })))
        .mount(&server)
        .await;
    assert_eq!(
        fetch_latest(&http(), &config(&server, "arm64")).await,
        Err(CheckFailure::NoBuild)
    );
    let single = MockServer::start().await;
    mount_image(
        &single,
        "/v2/stealthnet-app/stealthnet-rw-system/manifests/main",
        "amd64",
        serde_json::json!({ "org.opencontainers.image.revision": COMMIT }),
    )
    .await;
    assert_eq!(
        fetch_latest(&http(), &config(&single, "arm64")).await,
        Err(CheckFailure::NoBuild)
    );
}

#[tokio::test]
async fn реестр_недоступен_или_отвечает_мусором() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(
            "/v2/stealthnet-app/stealthnet-rw-system/manifests/main",
        ))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    assert!(matches!(
        fetch_latest(&http(), &config(&server, "amd64")).await,
        Err(CheckFailure::Unreachable(_))
    ));
    let junk = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(
            "/v2/stealthnet-app/stealthnet-rw-system/manifests/main",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_string("<html>"))
        .mount(&junk)
        .await;
    assert!(matches!(
        fetch_latest(&http(), &config(&junk, "amd64")).await,
        Err(CheckFailure::Invalid(_))
    ));
    let huge = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(
            "/v2/stealthnet-app/stealthnet-rw-system/manifests/main",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_string("x".repeat(MANIFEST_LIMIT + 1)))
        .mount(&huge)
        .await;
    assert!(matches!(
        fetch_latest(&http(), &config(&huge, "amd64")).await,
        Err(CheckFailure::Invalid(_))
    ));
}

#[test]
fn новизна_сборки_по_коммиту_и_дате() {
    let current = BuildInfo {
        version: "0.1.0".into(),
        label: None,
        commit: Some(OLD.into()),
        built_at: parse_time("2026-11-17T12:00:00Z"),
        arch: "amd64".into(),
    };
    let build = |commit: Option<&str>, at: &str| PublishedBuild {
        label: None,
        commit: commit.map(str::to_string),
        built_at: parse_time(at).unwrap(),
        arch: "amd64".into(),
        digest: None,
    };
    assert!(is_newer(
        &current,
        &build(Some(COMMIT), "2026-11-17T13:00:00Z")
    ));
    assert!(!is_newer(
        &current,
        &build(Some(COMMIT), "2026-11-17T11:00:00Z")
    ));
    assert!(!is_newer(
        &current,
        &build(Some(OLD), "2026-11-18T13:00:00Z")
    ));
    assert!(!is_newer(&current, &build(None, "2026-11-18T13:00:00Z")));
    let unknown = BuildInfo {
        built_at: None,
        ..current.clone()
    };
    assert!(!is_newer(
        &unknown,
        &build(Some(COMMIT), "2026-11-18T13:00:00Z")
    ));
}

#[test]
fn заголовок_входа_разбирается_с_кавычками_и_запятыми() {
    let params = parse_challenge(
        "Bearer realm=\"https://ghcr.io/token\",service=\"ghcr.io\",scope=\"repository:a/b:pull,push\"",
    );
    assert_eq!(
        params.get("realm").map(String::as_str),
        Some("https://ghcr.io/token")
    );
    assert_eq!(params.get("service").map(String::as_str), Some("ghcr.io"));
    assert_eq!(
        params.get("scope").map(String::as_str),
        Some("repository:a/b:pull,push")
    );
    assert!(parse_challenge("Basic realm=\"x\"").is_empty());
}

#[test]
fn сведения_о_сборке_из_окружения() {
    let build = BuildInfo::new(
        Some(" 38EA03E426DA7FD6EC823484A8CCB608A92AFDBD "),
        Some("2026-11-17T13:05:00Z"),
    );
    assert_eq!(build.commit.as_deref(), Some(COMMIT));
    assert!(build.built_at.is_some());
    let bad = BuildInfo::new(Some("local"), Some("вчера"));
    assert_eq!(bad.commit, None);
    assert_eq!(bad.built_at, None);
    assert_eq!(
        build.with_label(Some(" 0.1.60 ")).label.as_deref(),
        Some("0.1.60")
    );
    for wrong in ["0.1", "0.1.x", "v0.1.60", "0.1.60.1", "0..60", "<b>"] {
        assert_eq!(clean_label(wrong), None, "{wrong}");
    }
}

#[test]
fn файл_хода_очищается_от_лишнего() {
    let run: RunFile = serde_json::from_value(serde_json::json!({
        "id": "0b6c5d0e-6a1f-4c1e-9d55-3f0c2a7b9e10",
        "origin": "panel",
        "state": "running",
        "from": OLD,
        "to": "не коммит",
        "error": "<script>",
        "steps": [
            { "key": "check", "state": "done", "seconds": 1 },
            { "key": "rm -rf", "state": "done" },
            { "key": "download", "state": "взлом" }
        ]
    }))
    .unwrap();
    let run = clean_run(run).unwrap();
    assert_eq!(run.from.as_deref(), Some(OLD));
    assert_eq!(run.to, None);
    assert_eq!(run.error, None);
    assert_eq!(run.steps.len(), 1);
    let broken: RunFile =
        serde_json::from_value(serde_json::json!({ "id": "a b", "state": "done" })).unwrap();
    assert!(clean_run(broken).is_none());
}

#[test]
fn после_смены_версии_проверка_идёт_через_минуты_а_дальше_раз_в_шесть_часов() {
    let now = parse_time("2026-11-18T20:00:00Z").unwrap();
    let jitter = Jitter {
        soon: Duration::seconds(90),
        spread: Duration::minutes(30),
        stale: Duration::minutes(20),
    };
    let hour_ago = now - Duration::hours(1);
    let checked = CheckState {
        last_checked_at: Some(hour_ago),
        last_ok_at: Some(hour_ago),
        checked_build: Some(OLD.into()),
        ..CheckState::default()
    };
    assert_eq!(
        check_due(&checked, COMMIT, now, jitter),
        now + Duration::seconds(90)
    );
    let before_field = CheckState {
        checked_build: None,
        ..checked.clone()
    };
    assert_eq!(
        check_due(&before_field, COMMIT, now, jitter),
        now + Duration::seconds(90)
    );
    let same = CheckState {
        checked_build: Some(COMMIT.into()),
        ..checked.clone()
    };
    assert_eq!(
        check_due(&same, COMMIT, now, jitter),
        hour_ago + Duration::hours(6) + Duration::minutes(30)
    );
    let failed = CheckState {
        failures: 4,
        ..same.clone()
    };
    assert_eq!(
        check_due(&failed, COMMIT, now, jitter),
        hour_ago + Duration::hours(6)
    );
    assert_eq!(
        check_due(&CheckState::default(), COMMIT, now, jitter),
        now + Duration::seconds(90)
    );
}

#[test]
fn сборка_узнаётся_по_коммиту_иначе_по_номеру() {
    let mut build = BuildInfo {
        version: "0.1.0".into(),
        label: Some("0.1.203".into()),
        commit: Some(COMMIT.into()),
        built_at: None,
        arch: "amd64".into(),
    };
    assert_eq!(build_key(&build), COMMIT);
    build.commit = None;
    assert_eq!(build_key(&build), "0.1.203");
    build.label = None;
    assert_eq!(build_key(&build), "0.1.0");
}

const MAIN: &str = "/v2/stealthnet-app/stealthnet-rw-system/manifests/main";

#[tokio::test]
async fn сбой_реестра_повторяется_и_проверка_проходит() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(MAIN))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(2)
        .expect(2)
        .mount(&server)
        .await;
    mount_image(
        &server,
        MAIN,
        "amd64",
        serde_json::json!({ "org.opencontainers.image.revision": COMMIT }),
    )
    .await;
    let build = fetch_latest(&http(), &config(&server, "amd64"))
        .await
        .unwrap();
    assert_eq!(build.commit.as_deref(), Some(COMMIT));
}

#[tokio::test]
async fn реестр_спрашивается_трижды_только_при_временных_сбоях() {
    let busy = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(MAIN))
        .respond_with(ResponseTemplate::new(502))
        .expect(3)
        .mount(&busy)
        .await;
    assert_eq!(
        fetch_latest(&http(), &config(&busy, "amd64")).await,
        Err(CheckFailure::Unreachable("ответ 502".into()))
    );
    let limited = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(MAIN))
        .respond_with(ResponseTemplate::new(429))
        .up_to_n_times(1)
        .expect(1)
        .mount(&limited)
        .await;
    mount_image(
        &limited,
        MAIN,
        "amd64",
        serde_json::json!({ "org.opencontainers.image.revision": COMMIT }),
    )
    .await;
    assert!(
        fetch_latest(&http(), &config(&limited, "amd64"))
            .await
            .is_ok()
    );
    let refused = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(MAIN))
        .respond_with(ResponseTemplate::new(403))
        .expect(1)
        .mount(&refused)
        .await;
    assert_eq!(
        fetch_latest(&http(), &config(&refused, "amd64")).await,
        Err(CheckFailure::Unreachable("ответ 403".into()))
    );
}

#[tokio::test]
async fn долгий_ответ_обрывается_по_времени_и_запрос_повторяется() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(MAIN))
        .respond_with(ResponseTemplate::new(200).set_delay(std::time::Duration::from_secs(5)))
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    mount_image(
        &server,
        MAIN,
        "amd64",
        serde_json::json!({ "org.opencontainers.image.revision": COMMIT }),
    )
    .await;
    let quick = reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(300))
        .build()
        .unwrap();
    let build = fetch_latest(&quick, &config(&server, "amd64"))
        .await
        .unwrap();
    assert_eq!(build.commit.as_deref(), Some(COMMIT));
}

#[tokio::test]
async fn причина_сбоя_соединения_видна_целиком_без_адреса() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let config = config_at(format!("http://127.0.0.1:{port}"), "amd64");
    let Err(CheckFailure::Unreachable(why)) = fetch_latest(&http(), &config).await else {
        panic!("ожидался отказ соединения");
    };
    assert!(why.starts_with("не удалось соединиться ("), "{why}");
    assert!(why.to_lowercase().contains("connection refused"), "{why}");
    assert!(why.matches(": ").count() >= 2, "{why}");
    assert!(!why.contains("127.0.0.1"), "{why}");
    assert!(!why.contains(&port.to_string()), "{why}");
}

#[test]
fn сведения_свежие_минуту_а_кнопка_проверки_ждёт_остаток() {
    let now = parse_time("2026-12-01T10:00:00Z").unwrap();
    let ago = |seconds: i64| Some(now - Duration::seconds(seconds));
    let ok = CheckState {
        state: CheckOutcome::Ok,
        last_checked_at: ago(20),
        last_ok_at: ago(20),
        ..CheckState::default()
    };
    assert!(fresh(&ok, now));
    assert_eq!(ready_in(&ok, now), 40);
    let old = CheckState {
        last_checked_at: ago(61),
        last_ok_at: ago(61),
        ..ok.clone()
    };
    assert!(!fresh(&old, now));
    assert_eq!(ready_in(&old, now), 0);
    let failed = CheckState {
        state: CheckOutcome::Unreachable,
        last_checked_at: ago(5),
        last_ok_at: ago(3600),
        ..ok.clone()
    };
    assert!(!fresh(&failed, now));
    assert_eq!(ready_in(&failed, now), 55);
    let almost = CheckState {
        last_checked_at: Some(now - Duration::milliseconds(59_500)),
        ..ok.clone()
    };
    assert_eq!(ready_in(&almost, now), 1);
    let ahead = CheckState {
        last_checked_at: Some(now + Duration::seconds(30)),
        ..ok.clone()
    };
    assert_eq!(ready_in(&ahead, now), 60);
    assert_eq!(ready_in(&CheckState::default(), now), 0);
    assert!(!fresh(&CheckState::default(), now));
}

fn failed_view(error: &str, finished_at: DateTime<Utc>) -> UpdateView {
    UpdateView {
        id: "0b6c5d0e-6a1f-4c1e-9d55-3f0c2a7b9e10".into(),
        origin: "panel".into(),
        state: "failed".into(),
        from: Some(OLD.into()),
        to: Some(COMMIT.into()),
        from_label: None,
        to_label: None,
        steps: Vec::new(),
        requested_at: None,
        started_at: Some(finished_at - Duration::seconds(3)),
        finished_at: Some(finished_at),
        error: Some(error.into()),
        downtime: None,
        backup: None,
        by: None,
    }
}

#[test]
fn устаревшая_заявка_уходит_с_экрана_после_удачной_проверки() {
    let failed_at = parse_time("2026-12-01T10:00:05Z").unwrap();
    let checked = |ok: DateTime<Utc>, state: CheckOutcome| CheckState {
        state,
        last_checked_at: Some(ok),
        last_ok_at: Some(ok),
        ..CheckState::default()
    };
    let stale = failed_view("stale_request", failed_at);
    let after = checked(failed_at + Duration::seconds(40), CheckOutcome::Ok);
    assert!(superseded(&stale, &after));
    assert!(superseded(&failed_view("expired", failed_at), &after));
    let own_check = checked(failed_at - Duration::seconds(4), CheckOutcome::Ok);
    assert!(!superseded(&stale, &own_check));
    let later_down = CheckState {
        state: CheckOutcome::Unreachable,
        last_checked_at: Some(failed_at + Duration::hours(6)),
        ..after.clone()
    };
    assert!(superseded(&stale, &later_down));
    assert!(!superseded(&stale, &CheckState::default()));
    assert!(!superseded(
        &failed_view("download_failed", failed_at),
        &after
    ));
    let rolled_back = UpdateView {
        state: "rolled_back".into(),
        ..stale.clone()
    };
    assert!(!superseded(&rolled_back, &after));
}

#[test]
fn в_ходе_по_заявке_видна_запрошенная_версия() {
    let marker = RequestMarker {
        id: Uuid::parse_str("0b6c5d0e-6a1f-4c1e-9d55-3f0c2a7b9e10").unwrap(),
        target: COMMIT.into(),
        from: Some(OLD.into()),
        admin_id: 1,
        requested_at: parse_time("2026-12-01T10:00:00Z").unwrap(),
        state: MarkerState::Requested,
        from_label: Some("0.1.59".into()),
        to_label: Some("0.1.60".into()),
    };
    let found = "0000000000000000000000000000000000000001";
    let old_helper = RunFile {
        id: marker.id.to_string(),
        state: "failed".into(),
        to: Some(found.into()),
        to_version: Some("0.1.61".into()),
        error: Some("stale_request".into()),
        ..RunFile::default()
    };
    let run = requested(old_helper.clone(), Some(&marker));
    assert_eq!(run.to.as_deref(), Some(COMMIT));
    assert_eq!(run.to_version.as_deref(), Some("0.1.60"));
    let new_helper = RunFile {
        to: Some(COMMIT.into()),
        to_version: None,
        ..old_helper.clone()
    };
    let run = requested(new_helper, Some(&marker));
    assert_eq!(run.to.as_deref(), Some(COMMIT));
    assert_eq!(run.to_version.as_deref(), Some("0.1.60"));
    let done = RunFile {
        state: "done".into(),
        to: Some(COMMIT.into()),
        to_version: Some("0.1.60".into()),
        error: None,
        ..old_helper.clone()
    };
    assert_eq!(
        requested(done.clone(), Some(&marker)).to_version.as_deref(),
        Some("0.1.60")
    );
    let other = RunFile {
        id: "earlier".into(),
        ..old_helper.clone()
    };
    let run = requested(other, Some(&marker));
    assert_eq!(run.to.as_deref(), Some(found));
    assert_eq!(run.to_version.as_deref(), Some("0.1.61"));
    assert_eq!(requested(done, None).to.as_deref(), Some(COMMIT));
}

const RELEASES: &str = "/repos/stealthnet-app/stealthnet-rw-system";

async fn mount_release(server: &MockServer, tag: &str, reply: ResponseTemplate, times: u64) {
    Mock::given(method("GET"))
        .and(path(format!("{RELEASES}/releases/tags/{tag}")))
        .and(header("accept", "application/vnd.github+json"))
        .respond_with(reply)
        .expect(times)
        .mount(server)
        .await;
}

fn release_json(target: &str, draft: bool) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(serde_json::json!({
        "tag_name": "v0.1.60",
        "target_commitish": target,
        "draft": draft,
        "body": "заметки"
    }))
}

#[tokio::test]
async fn релиз_сборки_ищется_по_номеру_и_коммиту() {
    let server = MockServer::start().await;
    let base = format!("{}{RELEASES}", server.uri());
    mount_release(
        &server,
        "v0.1.60",
        release_json(&COMMIT.to_uppercase(), false),
        1,
    )
    .await;
    mount_release(&server, "v0.1.61", ResponseTemplate::new(404), 1).await;
    mount_release(&server, "v0.1.62", release_json(COMMIT, true), 1).await;
    mount_release(&server, "v0.1.63", ResponseTemplate::new(403), 1).await;
    mount_release(
        &server,
        "v0.1.64",
        ResponseTemplate::new(200).set_body_string("<html>"),
        1,
    )
    .await;
    assert_eq!(
        fetch_release(&http(), &base, "0.1.60")
            .await
            .unwrap()
            .as_deref(),
        Some(COMMIT)
    );
    assert_eq!(fetch_release(&http(), &base, "0.1.61").await.unwrap(), None);
    assert_eq!(fetch_release(&http(), &base, "0.1.62").await.unwrap(), None);
    assert!(fetch_release(&http(), &base, "0.1.63").await.is_err());
    assert!(fetch_release(&http(), &base, "0.1.64").await.is_err());
}

#[tokio::test]
async fn известные_релизы_не_спрашиваются_повторно_а_чужие_не_засчитываются() {
    let server = MockServer::start().await;
    let mut config = config(&server, "amd64");
    config.releases = Some(format!("{}{RELEASES}", server.uri()));
    mount_release(&server, "v0.1.59", release_json(COMMIT, false), 1).await;
    mount_release(&server, "v0.1.60", release_json(COMMIT, false), 0).await;
    let latest = PublishedBuild {
        label: Some("0.1.60".into()),
        commit: Some(COMMIT.into()),
        built_at: parse_time("2026-11-17T13:05:00Z").unwrap(),
        arch: "amd64".into(),
        digest: None,
    };
    let mut state = CheckState {
        latest: Some(latest),
        releases: vec![
            Release {
                label: "0.1.60".into(),
                commit: COMMIT.into(),
            },
            Release {
                label: "0.1.58".into(),
                commit: OLD.into(),
            },
        ],
        ..CheckState::default()
    };
    let mut notes = stored_notes("0.1.60", COMMIT);
    find_releases(
        &http(),
        config.releases.as_deref().unwrap(),
        &config,
        &mut state,
        &mut notes,
    )
    .await;
    assert_eq!(
        state.releases,
        vec![Release {
            label: "0.1.60".into(),
            commit: COMMIT.into(),
        }]
    );
    assert_eq!(notes, stored_notes("0.1.60", COMMIT));
}

#[test]
fn ссылка_ведёт_на_релиз_только_если_он_этой_сборки() {
    let releases = [Release {
        label: "0.1.60".into(),
        commit: COMMIT.into(),
    }];
    assert_eq!(
        source_url(COMMIT, Some("0.1.60"), &releases),
        format!("{SOURCE_URL}/releases/tag/v0.1.60")
    );
    assert_eq!(
        source_url(OLD, Some("0.1.60"), &releases),
        format!("{SOURCE_URL}/tree/{OLD}")
    );
    assert_eq!(
        source_url(COMMIT, Some("0.1.61"), &releases),
        format!("{SOURCE_URL}/tree/{COMMIT}")
    );
    assert_eq!(
        source_url(COMMIT, None, &releases),
        format!("{SOURCE_URL}/tree/{COMMIT}")
    );
}

const MIDDLE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const ELDER: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn stored_notes(latest: &str, commit: &str) -> ReleaseNotes {
    ReleaseNotes {
        latest: Some(Release {
            label: latest.into(),
            commit: commit.into(),
        }),
        since: Some("0.1.59".into()),
        complete: true,
        ..ReleaseNotes::default()
    }
}

fn published(label: &str, commit: &str) -> PublishedBuild {
    PublishedBuild {
        label: Some(label.into()),
        commit: Some(commit.into()),
        built_at: parse_time("2026-11-17T13:05:00Z").unwrap(),
        arch: "amd64".into(),
        digest: None,
    }
}

fn listed(label: &str, commit: &str, body: &str) -> Value {
    serde_json::json!({
        "tag_name": format!("v{label}"),
        "target_commitish": commit,
        "draft": false,
        "published_at": "2026-12-07T10:00:00Z",
        "body": body
    })
}

async fn mount_list(server: &MockServer, per_page: u64, items: Vec<Value>, times: u64) {
    Mock::given(method("GET"))
        .and(path(format!("{RELEASES}/releases")))
        .and(query_param("per_page", per_page.to_string()))
        .and(header("accept", "application/vnd.github+json"))
        .respond_with(ResponseTemplate::new(200).set_body_json(Value::Array(items)))
        .up_to_n_times(times)
        .expect(times)
        .mount(server)
        .await;
}

async fn mount_no_list(server: &MockServer) {
    Mock::given(method("GET"))
        .and(path(format!("{RELEASES}/releases")))
        .respond_with(ResponseTemplate::new(200).set_body_json(Value::Array(Vec::new())))
        .expect(0)
        .mount(server)
        .await;
}

fn release(label: &str, commit: &str) -> Release {
    Release {
        label: label.into(),
        commit: commit.into(),
    }
}

fn labels(notes: &ReleaseNotes) -> Vec<&str> {
    notes.releases.iter().map(|r| r.label.as_str()).collect()
}

#[tokio::test]
async fn описания_пропущенных_версий_приходят_одним_запросом_вместо_запросов_по_тегам() {
    let server = MockServer::start().await;
    let base = format!("{}{RELEASES}", server.uri());
    let config = config(&server, "amd64");
    mount_list(
        &server,
        4,
        vec![
            listed(
                "0.1.62",
                COMMIT,
                "## Новая\n\n- пункт\n\n### Что меняется у установленных панелей\n\n- Ничего, пока не включите.\n\n[Изменения в коде с v0.1.60](https://github.com/x/y/compare/v0.1.60...v0.1.62)\n",
            ),
            listed("0.1.60", MIDDLE, "## Средняя\n\n- пункт\n"),
            listed("0.1.59", OLD, "## Установленная\n"),
            listed("0.1.57", ELDER, "## Старая\n"),
        ],
        1,
    )
    .await;
    mount_release(&server, "v0.1.62", release_json(COMMIT, false), 0).await;
    mount_release(&server, "v0.1.59", release_json(OLD, false), 0).await;
    let mut state = CheckState {
        latest: Some(published("0.1.62", COMMIT)),
        ..CheckState::default()
    };
    let mut notes = ReleaseNotes::default();
    find_releases(&http(), &base, &config, &mut state, &mut notes).await;
    assert_eq!(
        state.releases,
        vec![release("0.1.59", OLD), release("0.1.62", COMMIT)]
    );
    assert_eq!(notes.latest, Some(release("0.1.62", COMMIT)));
    assert_eq!(notes.since.as_deref(), Some("0.1.59"));
    assert!(notes.complete);
    assert_eq!(notes.cut.as_deref(), Some("0.1.57"));
    assert_eq!(labels(&notes), ["0.1.62", "0.1.60"]);
    assert_eq!(
        notes.releases[0].published_at,
        parse_time("2026-12-07T10:00:00Z")
    );
    let newest = &notes.releases[0].sections;
    assert_eq!(newest.len(), 1);
    assert_eq!(newest[0].title[0].text, "Новая");
    assert_eq!(newest[0].installed.len(), 1);
    assert_eq!(newest[0].installed[0][0].text, "Ничего, пока не включите.");
    assert!(notes.releases[1].sections[0].installed.is_empty());
    let shown = notes::view(&notes, Some("0.1.59"), &release("0.1.62", COMMIT)).unwrap();
    assert_eq!(shown.releases.len(), 2);
    assert!(!shown.more);
    let before = notes.clone();
    find_releases(&http(), &base, &config, &mut state, &mut notes).await;
    assert_eq!(notes, before);
}

#[tokio::test]
async fn пока_релиза_новой_версии_нет_список_спрашивается_на_каждой_проверке() {
    let server = MockServer::start().await;
    let base = format!("{}{RELEASES}", server.uri());
    let config = config(&server, "amd64");
    mount_list(
        &server,
        4,
        vec![
            listed("0.1.60", MIDDLE, "## Средняя\n"),
            listed("0.1.59", OLD, "## Установленная\n"),
        ],
        2,
    )
    .await;
    mount_list(
        &server,
        4,
        vec![
            listed("0.1.62", COMMIT, "## Новая\n"),
            listed("0.1.60", MIDDLE, "## Средняя\n"),
            listed("0.1.59", OLD, "## Установленная\n"),
        ],
        1,
    )
    .await;
    mount_release(&server, "v0.1.62", release_json(COMMIT, false), 0).await;
    mount_release(&server, "v0.1.59", release_json(OLD, false), 0).await;
    let mut state = CheckState {
        latest: Some(published("0.1.62", COMMIT)),
        ..CheckState::default()
    };
    let mut notes = ReleaseNotes::default();
    for _ in 0..2 {
        find_releases(&http(), &base, &config, &mut state, &mut notes).await;
        assert!(!notes.complete);
        assert_eq!(notes.cut, None);
        assert_eq!(labels(&notes), ["0.1.60"]);
        assert_eq!(state.releases, vec![release("0.1.59", OLD)]);
    }
    for _ in 0..2 {
        find_releases(&http(), &base, &config, &mut state, &mut notes).await;
        assert!(notes.complete);
        assert_eq!(labels(&notes), ["0.1.62", "0.1.60"]);
        assert_eq!(
            state.releases,
            vec![release("0.1.59", OLD), release("0.1.62", COMMIT)]
        );
    }
}

#[tokio::test]
async fn без_новой_версии_список_не_спрашивается_а_старые_описания_стираются() {
    let server = MockServer::start().await;
    let base = format!("{}{RELEASES}", server.uri());
    let config = config(&server, "amd64");
    mount_no_list(&server).await;
    mount_release(&server, "v0.1.59", release_json(OLD, false), 1).await;
    let mut state = CheckState {
        latest: Some(published("0.1.59", OLD)),
        ..CheckState::default()
    };
    let mut notes = stored_notes("0.1.60", COMMIT);
    find_releases(&http(), &base, &config, &mut state, &mut notes).await;
    assert_eq!(notes, ReleaseNotes::default());
    assert_eq!(state.releases, vec![release("0.1.59", OLD)]);
}

#[tokio::test]
async fn без_списка_релизов_по_тегам_тоже_не_спрашивается() {
    let server = MockServer::start().await;
    let base = format!("{}{RELEASES}", server.uri());
    let config = config(&server, "amd64");
    Mock::given(method("GET"))
        .and(path(format!("{RELEASES}/releases")))
        .respond_with(ResponseTemplate::new(403))
        .expect(1)
        .mount(&server)
        .await;
    mount_release(&server, "v0.1.62", release_json(COMMIT, false), 0).await;
    mount_release(&server, "v0.1.59", release_json(OLD, false), 0).await;
    let mut state = CheckState {
        latest: Some(published("0.1.62", COMMIT)),
        ..CheckState::default()
    };
    let mut notes = stored_notes("0.1.61", MIDDLE);
    find_releases(&http(), &base, &config, &mut state, &mut notes).await;
    assert_eq!(notes, stored_notes("0.1.61", MIDDLE));
    assert!(state.releases.is_empty());
}

#[tokio::test]
async fn далеко_отставшая_панель_получает_сто_последних_версий() {
    let server = MockServer::start().await;
    let base = format!("{}{RELEASES}", server.uri());
    let config = config(&server, "amd64");
    let items = (301..=400)
        .rev()
        .map(|n| {
            let commit = if n == 400 { COMMIT } else { MIDDLE };
            listed(&format!("0.1.{n}"), commit, &format!("## Версия {n}\n"))
        })
        .collect();
    mount_list(&server, notes::PAGE_MAX, items, 1).await;
    mount_release(&server, "v0.1.400", release_json(COMMIT, false), 0).await;
    mount_release(&server, "v0.1.59", release_json(OLD, false), 1).await;
    let mut state = CheckState {
        latest: Some(published("0.1.400", COMMIT)),
        ..CheckState::default()
    };
    let mut notes = ReleaseNotes::default();
    find_releases(&http(), &base, &config, &mut state, &mut notes).await;
    assert!(notes.complete);
    assert_eq!(notes.releases.len(), 100);
    assert_eq!(notes.cut.as_deref(), Some("0.1.301"));
    assert_eq!(
        state.releases,
        vec![release("0.1.59", OLD), release("0.1.400", COMMIT)]
    );
    let shown = notes::view(&notes, Some("0.1.59"), &release("0.1.400", COMMIT)).unwrap();
    assert!(shown.more);
    assert_eq!(shown.releases[0].label, "0.1.400");
}

#[test]
fn строки_картинки_в_описании_релиза_не_видны_текстом() {
    let body = "## С картинками\n\n- пункт\n\n![Экран](https://raw.githubusercontent.com/x/y/abc/docs/changes/media/a-1.jpg)\n\n### Что меняется у установленных панелей\n\n- Первый пункт.\n![Экран настройки](https://example.com/a-2.jpg) ![Телефон](https://example.com/a-3.jpg)\n- Второй пункт, а ![не картинка](https://example.com/x.jpg) внутри текста остаётся.\n  ![Отступ](media/a-4.jpg)\n\n[Изменения в коде с v0.1.1](https://github.com/x/y/compare/v0.1.1...v0.1.2)\n";
    let sections = notes::parse_body(body);
    assert_eq!(sections.len(), 1);
    let items: Vec<String> = sections[0]
        .installed
        .iter()
        .map(|item| item.iter().map(|span| span.text.as_str()).collect())
        .collect();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0], "Первый пункт.");
    assert!(items[1].starts_with("Второй пункт, а !"));
    assert!(items[1].ends_with("внутри текста остаётся."));
}
