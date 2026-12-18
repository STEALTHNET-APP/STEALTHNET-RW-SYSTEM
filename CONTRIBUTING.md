[English](#contributing) · [Русский](#как-участвовать)

# Contributing

Bug reports, ideas and pull requests are welcome. Issues can be written in English or Russian.

- Bugs and feature requests go to [issues](https://github.com/STEALTHNET-APP/STEALTHNET-RW-SYSTEM/issues/new/choose), through the forms.
- Vulnerabilities are not reported in public issues, see [SECURITY.md](SECURITY.md).
- Everyone in the project follows the [Code of Conduct](CODE_OF_CONDUCT.md).

The repository is public. Client data, keys, tokens, subscription links and server addresses must not get into issues, pull requests, screenshots or test data.

## Build and check

You need Rust 1.94 (pinned in `rust-toolchain.toml`), Node.js 22 and PostgreSQL 16.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
SN_TEST_DATABASE_URL=postgresql://postgres@127.0.0.1:5432/sn_test cargo test --workspace
cd web && npm test && npm run build
```

- Database tests run only when `SN_TEST_DATABASE_URL` is set, and the database name must start with `sn_test`. Each test creates its own schema, applies the migrations and drops the schema afterwards. Use a separate test database, not the one of a working panel.
- `npm run build` also checks translations: a string in `t()` without an English translation fails the build.
- Changes to `install.sh` are checked by the scenarios in `tests/install`: `sh tests/install/scenarios.sh sh`, `bash tests/install/scenarios.sh bash` and `python3 tests/install/dialog.py sh bash`.
- CI (`.github/workflows/ci.yml`) runs these checks for every pull request. Actions in the workflows are pinned to a full commit hash, `sh tests/ci/pinned_actions.sh` checks it.

How the code is organized: [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). Running the panel without Docker: [README](README.md#запуск-без-docker).

## Commits

Commit messages are in English and start with a type, as in the history: `feat:`, `fix:`, `docs:`, `chore:`, also `perf:`, `test:` and `ci:`. If the change comes from an issue or a pull request, its number goes at the end:

```text
fix: hide countries without working hosts from clients (issue 66)
```

## Release notes

Every change that operators will notice comes with a note in [`docs/changes`](docs/changes/README.md), in the same commit. The file is named `YYYY-MM-DD-short-name.md`. The first line is `# Title`, then 2–5 points: what appeared or was fixed and where to find it, without code details. Notes are written in Russian, like the existing ones. CI builds releases from them. A note may have 1–3 pictures of how the change looks, stored in `docs/changes/media` (JPEG, up to 1600 px wide and 200 KB, only a test stand with made-up data); see [the rules](docs/changes/README.md#картинки).

## Database migrations

- Migrations live in `crates/sn-store/migrations` and are named `<number>_<name>.sql`, for example `0890_channel_follows.sql`. `sqlx` applies them on start and checks their checksums.
- The number has four digits and is larger than the latest one in `main`; numbers are usually multiples of 10. It may change when the pull request is merged.
- A released migration is never edited. To change the schema, add a new migration.

## Interface texts

Clients see the bot, the cabinet, the mini app, the landing page, the payment page and emails in Russian or English, so every new text for clients is needed in both languages. The admin panel is in Russian only.

- Bot: Russian texts are in `crates/sn-domain/src/bot_content.rs`, English ones in `bot_content_en.rs`. A test checks that every key has a translation with the same placeholders.
- Web: strings are written in Russian inside `t('…')` from `web/src/lib/i18n.ts`, English goes to the dictionaries `web/src/lib/i18n/en-*.ts` with the Russian string as the key. Dates, money and traffic are formatted only through `web/src/lib/format.ts`.
- Service errors shown to clients: English texts by error code are in `crates/sn-domain/src/errors_en.rs`.

## Pull requests

- One topic per pull request. Describe what changes and why, link the issue and add screenshots for interface changes. The [template](.github/pull_request_template.md) has these points.
- If the change affects what the [operator guide](docs/guide/README.md) or the [architecture notes](docs/ARCHITECTURE.md) describe, update them in the same pull request.
- A pull request can be merged as is, or its changes can be moved into a separate commit with you as a co-author (`Co-authored-by`). Then the pull request is closed with a comment.

## License

The project is licensed under [GNU AGPL-3.0-or-later](LICENSE). Contributions are accepted under the same license: by opening a pull request you agree that your changes are published under it.

---

# Как участвовать

Сообщайте об ошибках, предлагайте идеи, присылайте pull request. Issues можно писать по-русски или по-английски.

- Ошибки и предложения — в [issues](https://github.com/STEALTHNET-APP/STEALTHNET-RW-SYSTEM/issues/new/choose), через формы.
- Об уязвимостях не пишут в открытых issues, см. [SECURITY.md](SECURITY.md).
- Все участники проекта следуют [кодексу поведения](CODE_OF_CONDUCT.md).

Репозиторий открытый. Данные клиентов, ключи, токены, ссылки подписок и адреса серверов не должны попадать в issues, pull request, скриншоты и тестовые данные.

## Сборка и проверки

Нужны Rust 1.94 (версия закреплена в `rust-toolchain.toml`), Node.js 22 и PostgreSQL 16.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
SN_TEST_DATABASE_URL=postgresql://postgres@127.0.0.1:5432/sn_test cargo test --workspace
cd web && npm test && npm run build
```

- Тесты с базой запускаются, только если задана `SN_TEST_DATABASE_URL`, имя базы обязано начинаться с `sn_test`. Каждый тест создаёт свою схему, накатывает миграции и удаляет схему после себя. Берите отдельную тестовую базу, а не базу рабочей панели.
- `npm run build` проверяет и переводы: строка в `t()` без английского перевода — ошибка сборки.
- Изменения `install.sh` проверяют сценарии в `tests/install`: `sh tests/install/scenarios.sh sh`, `bash tests/install/scenarios.sh bash` и `python3 tests/install/dialog.py sh bash`.
- CI (`.github/workflows/ci.yml`) запускает эти проверки на каждый pull request. Действия в workflow закреплены полным хешем коммита, это проверяет `sh tests/ci/pinned_actions.sh`.

Как устроен код — [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). Запуск панели без Docker — [README](README.md#запуск-без-docker).

## Коммиты

Сообщения коммитов пишутся по-английски и начинаются с типа, как в истории: `feat:`, `fix:`, `docs:`, `chore:`, ещё `perf:`, `test:` и `ci:`. Если изменение пришло из issue или pull request, его номер ставится в конце:

```text
fix: hide countries without working hosts from clients (issue 66)
```

## Заметки к релизам

Каждое изменение, которое заметят операторы, сопровождается заметкой в [`docs/changes`](docs/changes/README.md) в том же коммите. Имя файла — `ГГГГ-ММ-ДД-коротко.md`. Первая строка — `# Заголовок`, дальше 2–5 пунктов: что появилось или исправлено и где это найти, без подробностей кода. Заметки пишутся по-русски, как остальные. Из них CI собирает релизы. К заметке можно приложить 1–3 картинки, как выглядит изменение: они лежат в `docs/changes/media` (JPEG, ширина до 1600 px, вес до 200 КБ, только стенд с выдуманными данными), подробнее — [в правилах](docs/changes/README.md#картинки).

## Миграции базы

- Миграции лежат в `crates/sn-store/migrations`, имя — `<номер>_<название>.sql`, например `0890_channel_follows.sql`. Их применяет `sqlx` при запуске и сверяет контрольные суммы.
- Номер четырёхзначный и больше последнего в `main`, обычно номера кратны 10. При слиянии pull request номер может измениться.
- Выпущенную миграцию не правят. Чтобы изменить схему, добавляют новую миграцию.

## Тексты интерфейса

Клиенты видят бот, кабинет, мини-приложение, лендинг, страницу оплаты и письма на русском или английском, поэтому новый текст для клиентов нужен на обоих языках. Админка — только на русском.

- Бот: русские тексты — в `crates/sn-domain/src/bot_content.rs`, английские — в `bot_content_en.rs`. Тест проверяет, что у каждого ключа есть перевод с теми же подстановками.
- Веб: строки пишутся по-русски внутри `t('…')` из `web/src/lib/i18n.ts`, английский — в словарях `web/src/lib/i18n/en-*.ts`, ключ — русская строка. Даты, деньги и трафик выводятся только через `web/src/lib/format.ts`.
- Ошибки сервисов для клиентов: английские тексты по коду ошибки — в `crates/sn-domain/src/errors_en.rs`.

## Pull request

- Одна тема — один pull request. Опишите, что меняется и зачем, укажите issue, к изменениям интерфейса приложите скриншоты. Эти пункты есть в [шаблоне](.github/pull_request_template.md).
- Если изменение затрагивает то, что описано в [руководстве оператора](docs/guide/README.md) или в [архитектуре](docs/ARCHITECTURE.md), поправьте их в том же pull request.
- Pull request могут слить как есть или перенести изменения отдельным коммитом, где вы указаны соавтором (`Co-authored-by`). Тогда pull request закрывают с комментарием.

## Лицензия

Проект распространяется под [GNU AGPL-3.0-or-later](LICENSE). Вклад принимается под той же лицензией: открывая pull request, вы соглашаетесь, что ваши изменения публикуются под ней.
