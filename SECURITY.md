[English](#security-policy) · [Русский](#политика-безопасности)

# Security policy

## Supported versions

Security fixes come out in new releases only. Use the [latest release](https://github.com/STEALTHNET-APP/STEALTHNET-RW-SYSTEM/releases/latest): update in «Настройки → Обновления» (Settings → Updates) in the admin panel or with `sudo stealthnet update` on the server.

| Version | Supported |
|---|---|
| Latest release | Yes |
| Older releases | No |

## Reporting a vulnerability

Do not report vulnerabilities in public issues, pull requests or the Telegram group. The «Сообщить об ошибке» (Report a bug) item in the admin panel also leads to a public repository, so it is not for vulnerabilities either.

Report privately on GitHub: the [Security](https://github.com/STEALTHNET-APP/STEALTHNET-RW-SYSTEM/security) tab, **Report a vulnerability**, or [the form directly](https://github.com/STEALTHNET-APP/STEALTHNET-RW-SYSTEM/security/advisories/new). Only you and the repository maintainers see the report.

Please include:

- the panel version: «Настройки → Обновления», the «Версия» row;
- where the vulnerability is: bot, mini app, cabinet, admin panel, landing page, payment page, installer or API;
- steps to reproduce or a proof of concept;
- what an attacker gets: access to data, money, admin rights or the server;
- the conditions: whether an account, a role or a particular setting is needed.

Use test data. Do not send real client data, keys or tokens.

Please do not disclose the vulnerability publicly until a release with the fix is out.

## Scope

This policy covers the code in this repository: the server, the bot, the web interface and the installer. Vulnerabilities in Remnawave, Xray, Telegram or payment providers should be reported to their developers.

---

# Политика безопасности

## Поддерживаемые версии

Исправления уязвимостей выходят только в новых релизах. Ставьте [последний релиз](https://github.com/STEALTHNET-APP/STEALTHNET-RW-SYSTEM/releases/latest): «Настройки → Обновления» в админке или `sudo stealthnet update` на сервере.

| Версия | Поддерживается |
|---|---|
| Последний релиз | Да |
| Предыдущие релизы | Нет |

## Как сообщить об уязвимости

Не пишите об уязвимостях в открытых issues, pull request и в группе Telegram. Пункт «Сообщить об ошибке» в админке тоже ведёт в открытый репозиторий, для уязвимостей он не подходит.

Сообщите приватно на GitHub: вкладка [Security](https://github.com/STEALTHNET-APP/STEALTHNET-RW-SYSTEM/security), кнопка **Report a vulnerability**, или [сразу форма](https://github.com/STEALTHNET-APP/STEALTHNET-RW-SYSTEM/security/advisories/new). Сообщение видите только вы и сопровождающие репозитория.

Приложите:

- версию панели: «Настройки → Обновления», строка «Версия»;
- где уязвимость: бот, мини-приложение, кабинет, админка, лендинг, страница оплаты, установщик или API;
- шаги воспроизведения или пример атаки (proof of concept);
- что получает атакующий: доступ к данным, деньгам, правам администратора или к серверу;
- условия: нужен ли аккаунт, роль или особая настройка.

Используйте тестовые данные. Не присылайте настоящие данные клиентов, ключи и токены.

Пожалуйста, не раскрывайте уязвимость публично, пока не выйдет релиз с исправлением.

## Что входит в политику

Политика относится к коду этого репозитория: сервер, бот, веб-интерфейс и установщик. Об уязвимостях в Remnawave, Xray, Telegram и платёжных системах сообщайте их разработчикам.
