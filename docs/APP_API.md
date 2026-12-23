# API для своего приложения

Описание для разработчика мобильного приложения: вход без регистрации и по ключу подписки, пробный период, бесплатный доступ, тарифы, оплата, личный кабинет и устройства. Как включить модуль и что увидит администратор — в [руководстве оператора](guide/app-api.md).

Базовый адрес — `https://ваш-домен/api/client/app`, где `ваш-домен` — домен панели. Пока модуль «API для своего приложения» выключен, все адреса отвечают `404 not_found`.

| Метод | Что делает | Токен |
|---|---|---|
| `POST /guest/login` | Вход без регистрации по номеру устройства и пробный период | — |
| `POST /key/login` | Вход по ссылке подписки из бота или кабинета | — |
| `POST /key/plans` | Тарифы для [своей страницы подписки](#своя-страница-подписки) | — |
| `POST /key/payments` | Новый платёж со своей страницы подписки | — |
| `POST /key/payments/status` | Статус этого платежа | — |
| `GET /key/payment-return` | Куда браузер вернётся после оплаты на странице подписки | — |
| `GET /status`, `GET /subscription/status` | Подписка, срок, остаток бесплатного трафика и ссылка для VPN | да |
| `GET /plans` | Тарифы, сроки, цены и способы оплаты | да |
| `POST /payments`, `POST /payments/create` | Новый платёж, в ответе ссылка на оплату | да |
| `GET /payments/{id}` | Статус платежа | да |
| `GET /payment-return` | Страница после оплаты, её открывает браузер | — |
| `POST /account/register` | Гость указывает почту, на неё уходит код | да |
| `POST /account/confirm` | Код из письма: гость получает личный кабинет | да |
| `POST /account/login` | Вход в личный кабинет по почте | — |
| `POST /account/2fa` | Код из приложения-аутентификатора, если он включён | — |
| `POST /account/password/reset` | Письмо с кодом для нового пароля | — |
| `POST /account/password/confirm` | Новый пароль по коду и сразу вход | — |
| `GET /account/devices` | Устройства подписки | да |
| `POST /account/devices` | Добавить устройство | да |
| `DELETE /account/devices/{hwid}` | Отвязать устройство | да |
| `POST /token/refresh` | Новый токен вместо старого | да |

## Общие правила

- Тела запросов и ответов — JSON в UTF-8, поля в `snake_case`. В запросах понимаются и имена в `camelCase` (`deviceId`), числа в строковых полях тоже. Незнакомые поля в ответах пропускайте: со временем их станет больше.
- Время — ISO 8601 в UTC. Оставшийся срок считайте как `expires_at − server_time` из одного ответа: часы телефона бывают неверными.
- Токен передаётся заголовком `Authorization: Bearer <auth_token>` и живёт 30 дней, срок — в `token_expires_at`. Это строка без содержимого, разбирать её не нужно. Обновляйте токен через `POST /token/refresh`, когда до конца срока осталась неделя. На `401` гость входит заново с тем же `device_id`, владелец кабинета — по почте, вошедший по ключу — со ссылкой подписки.
- `X-Device-Id: <device_id>` — необязательный заголовок в `GET /status` и `GET /account/devices`: по нему ответ отмечает текущее устройство (`device_bound`, `is_current`).
- `X-Sn-Lang: ru` или `en` — язык текстов в `message`. Без заголовка — русский. Английский действует, если включён в «Настройки → Языки».

Успешный ответ содержит `"success": true`, ошибка выглядит так:

```json
{ "success": false, "error": "account_required", "message": "Тарифы на несколько устройств доступны после создания личного кабинета по почте." }
```

`error` — код для логики приложения, `message` — готовый текст для пользователя. Все коды — [в конце](#коды-ошибок). На частые запросы приходит `429` с полем `retry_after` (секунды) и таким же заголовком `Retry-After`.

## Номер устройства и подключение VPN

`device_id` — постоянный номер устройства. На Android это `Settings.Secure.ANDROID_ID`: он переживает переустановку приложения с той же подписью и меняется после сброса телефона или в другом профиле. Не создавайте случайный номер при каждой установке: после переустановки получится новый гость без пробного периода.

Формат — от 10 до 64 знаков: латинские буквы, цифры, `=` и `-`. Такие же номера принимает Remnawave. Сервер хранит только отпечаток номера и не пишет его в журналы.

`fingerprint` — необязательный второй признак устройства, от 8 до 256 знаков. Он не даёт получить пробный период ещё раз, сменив `device_id`. На Android подойдёт SHA-256 от `MediaDrm(WIDEVINE_UUID).getPropertyByteArray(PROPERTY_DEVICE_UNIQUE_ID)`. Если получить его не удалось, поле не передавайте.

`vpn_profile.config` — ссылка подписки. У [бесплатного доступа](#бесплатный-доступ) она своя, поэтому берите её из каждого ответа. Если она стала другой, скачайте конфигурацию заново и переподключите VPN. Конфигурацию скачивают по ссылке с заголовками:

| Заголовок | Значение |
|---|---|
| `x-hwid` | тот же `device_id`, что при входе |
| `x-device-os` | `Android` |
| `x-ver-os` | версия системы, `Build.VERSION.RELEASE` |
| `x-device-model` | модель, `Build.MODEL` |
| `User-Agent` | название и версия приложения |

По `x-hwid` Remnawave закрепляет подписку за устройством. У гостя место одно, и при входе оно уже занято его `device_id`: с другим `x-hwid` конфигурация не скачается.

Токен храните в защищённом хранилище системы. Ключей и адреса Remnawave у приложения нет: с ней работает только сервер.

## Гостевой вход

`POST /guest/login`. Запрос можно смело повторять: на тот же `device_id` вернётся та же запись, второй пробный период не выдаётся.

| Поле | Обязательно | Описание |
|---|---|---|
| `device_id` | да | Номер устройства |
| `fingerprint` | нет | Второй признак устройства |
| `platform`, `os_version`, `device_model`, `app_version` | нет | До 100 знаков. Модель и систему видит администратор |
| `lang` | нет | `ru` или `en` — язык нового гостя |

```json
{ "device_id": "a1b2c3d4e5f6a7b8", "os_version": "14", "device_model": "Pixel 8", "app_version": "1.0.0" }
```

Ответ `201` для нового гостя или `200`, если запись уже была:

```json
{
  "success": true,
  "user_type": "guest",
  "user_id": "5b2f6c1e-3d0a-4c55-9a77-1f0e8d2c4b61",
  "email": null,
  "pending_email": null,
  "device_bound": true,
  "subscription": {
    "status": "trial",
    "expires_at": "2026-12-13T12:00:00.000Z",
    "trial_duration_hours": 72,
    "trial_started_at": "2026-12-10T12:00:00.000Z",
    "trial_ends_at": "2026-12-13T12:00:00.000Z",
    "trial_available": false,
    "trial_denied_reason": null,
    "device_limit": 1,
    "tariff": null,
    "traffic_used_bytes": 0,
    "traffic_limit_bytes": 0
  },
  "vpn_profile": {
    "status": "active",
    "config": "https://sub.example.com/AbCdEf1234567890",
    "subscription_url": "https://sub.example.com/AbCdEf1234567890",
    "device_limit": 1
  },
  "server_time": "2026-12-10T12:00:01.000Z",
  "is_new": true,
  "auth_token": "…",
  "token_type": "Bearer",
  "token_expires_at": "2027-01-09T12:00:01.000Z"
}
```

- Пробный период выдаётся один раз на устройство и только новому гостю. Если он не положен, гость всё равно создаётся: `status` — `expired`, `vpn_profile.status` — `none` (с включённым бесплатным доступом — сразу `free` и `active`), а в `trial_denied_reason` причина: `device` (на этом устройстве пробный период уже был), `ip_limit` (слишком много за сутки с одного адреса) или `disabled` (пробный период выключен). Такой гость может сразу оплатить тариф.
- На `503 vpn_unavailable` повторите запрос через минуту: вход продолжится с того же места.
- Каждый повторный вход даёт новый токен, а прежний токен гостя действует ещё час.

| Код | `error` | Когда |
|---|---|---|
| 400 | `invalid_device_id` | Номера нет или он не подходит по формату |
| 403 | `blocked` | Администратор заблокировал клиента |
| 409 | `account_required` | К устройству привязан личный кабинет, нужен вход по почте. В `email_hint` подсказка вида `a***@example.com` |
| 429 | `rate_limited` | Больше 30 входов в минуту с одного адреса |
| 503 | `vpn_unavailable` | Remnawave не ответила |
| 503 | `guest_disabled` | Вход без регистрации выключен |

## Статус

`GET /status` возвращает то же, что гостевой вход, без токена и `is_new`.

| Поле | Значения |
|---|---|
| `user_type` | `guest` — гость, `account` — клиент с личным кабинетом, `key` — вход [по ключу подписки](#вход-по-ключу-подписки) |
| `email` | Почта кабинета или `null`. При входе по ключу всегда `null` |
| `pending_email` | Почта, для которой ждём код из письма |
| `device_bound` | У гостя всегда `true`. У кабинета — занимает ли место устройство из `X-Device-Id`; без заголовка `null` |
| `subscription.status` | `trial` — пробный период, `active` — оплачена, `free` — бесплатный доступ, `expired` — закончилась или её ещё нет |
| `subscription.expires_at` | Конец пробного периода или подписки. У бесплатного доступа `null`: он не заканчивается |
| `subscription.trial_ends_at` | Когда закончился или закончится пробный период гостя, `null` — его не было |
| `subscription.free` | Остаток бесплатного трафика и дата обновления, [подробнее](#бесплатный-доступ). Поле есть только при `status: "free"` |
| `subscription.device_limit` | Сколько устройств разрешено, `null` — без ограничения |
| `subscription.tariff` | `{ id, name, device_limit }` или `null` |
| `subscription.traffic_limit_bytes` | `0` — без ограничения |
| `subscription.trial_available` | Клиент с кабинетом ещё может получить пробный период на сайте или в боте. У гостя всегда `false` |
| `subscription.trial_variants` | Какие варианты пробного периода клиент ещё может взять: `[{ id, name, days }]`. Поле есть, только если оператор включил «Каждый вариант отдельно» и `trial_available` — `true` |
| `vpn_profile.status` | `active`, `expired`, `limited` — закончился трафик, VPN не работает, `disabled` — отключён администратором, `none` — подписки ещё не было |
| `vpn_profile.config` | Ссылка подписки или `null` |

Если подписок несколько, показывается главная: действующая, оплаченная, с самым поздним сроком.

## Бесплатный доступ

Если администратор его включил, после пробного периода и после любой подписки клиент сам переходит на бесплатный доступ: другие серверы и ограниченный трафик на период. Переключает сервер, отдельного запроса для этого нет.

| В приложении | `subscription.status` | Что показывать |
|---|---|---|
| Подарочный Premium | `trial` | Срок до `trial_ends_at` |
| Free | `free` | Остаток `free.traffic_left_bytes` из `free.traffic_limit_bytes` и дату `free.refresh_at` |
| Premium | `active` | Тариф и срок до `expires_at` |
| Доступа нет | `expired` | Тарифы. С включённым бесплатным доступом почти не встречается |

```json
"subscription": {
  "status": "free",
  "expires_at": null,
  "trial_duration_hours": 120,
  "trial_started_at": "2026-12-10T12:00:00.000Z",
  "trial_ends_at": "2026-12-15T12:00:00.000Z",
  "trial_available": false,
  "trial_denied_reason": null,
  "device_limit": 1,
  "tariff": null,
  "traffic_used_bytes": 5368709120,
  "traffic_limit_bytes": 21474836480,
  "free": {
    "traffic_limit_bytes": 21474836480,
    "traffic_used_bytes": 5368709120,
    "traffic_left_bytes": 16106127360,
    "period_started_at": "2026-12-15T12:00:00.000Z",
    "refresh_at": "2027-01-14T12:00:00.000Z",
    "period_hours": 720
  }
}
```

- **Трафик закончился** — `vpn_profile.status` становится `limited`, а VPN стоит до `free.refresh_at`. Покажите дату и тарифы.
- **Обновление** — в `free.refresh_at`: при запросе статуса сразу, без него — за несколько минут. Трафик снова полный, остаток прежнего периода не переносится, дата сдвигается на длину периода. Ссылка подписки при этом та же. Дата личная, хранится на сервере и не меняется от переустановки.
- **Оплата** снимает ограничения сразу: приходит `active` и ссылка подписки. Бесплатная ссылка работает ещё не меньше 10 минут, чтобы успеть переключиться.
- **После оплаченной подписки** начинается новый период с полным трафиком, отсчёт — от её конца. Второй пробный период не выдаётся.
- **Серверы** бесплатного доступа приложение получает по `vpn_profile.config`: в этой подписке есть только они. Отдельного списка серверов в ответах нет.

Запрашивайте `GET /status`:

1. при запуске приложения, при возвращении из фона и перед подключением VPN;
2. в момент, когда заканчивается срок: в `expires_at` при `trial` и `active`, в `free.refresh_at` при `free`. Момент считайте от `server_time`, а не от часов телефона;
3. когда VPN перестал отвечать: мог закончиться трафик.

В конце пробного периода и подписки прежняя ссылка перестаёт работать. Если VPN в это время включён, возьмите из ответа новую и переподключитесь.

## Тарифы

`GET /plans`

```json
{
  "success": true,
  "user_type": "guest",
  "plans": [
    {
      "id": "12",
      "name": "1 устройство",
      "description": null,
      "category": "Стандарт",
      "device_limit": 1,
      "traffic_limit_bytes": null,
      "currency": "RUB",
      "requires_account": false,
      "available": true,
      "replaces_subscription": false,
      "options": [
        { "id": "31", "duration_days": 30, "price": 249, "price_per_month": null },
        { "id": "32", "duration_days": 90, "price": 599, "price_per_month": 200 }
      ]
    }
  ],
  "payment_methods": [
    { "id": "yookassa:sbp", "name": "СБП", "provider": "yookassa", "needs_email": false, "min_amount": null }
  ]
}
```

- Тарифы, цены и способы оплаты меняет администратор: берите их из ответа.
- `available: false` и `requires_account: true` — тариф не на одно устройство, а пользователь гость. Предложите создать личный кабинет.
- `replaces_subscription: true` — покупка заменит действующую подписку, оставшиеся дни не перенесутся. Предупредите об этом перед оплатой.
- `price_per_month` есть у сроков от 60 дней.
- `needs_email: true` — для этого способа нужна почта клиента, её передают в платёж. `min_amount` — способ работает с этой суммы, `null` — с любой.
- Способы, которым нужен номер телефона клиента (SberPay в PayHot), в список не попадают, а платёж с таким `method` получит `payment_method_unavailable`.

**Докупленные устройства.** Если клиент докупал устройства на сайте или в боте, у тарифа его подписки есть ещё одно поле — `with_extra_devices`. Это продление вместе с ними:

```json
{
  "id": "12",
  "name": "1 устройство",
  "device_limit": 1,
  "options": [
    { "id": "31", "duration_days": 30, "price": 249, "price_per_month": null }
  ],
  "with_extra_devices": {
    "extra_devices": 2,
    "device_limit": 3,
    "options": [
      { "id": "31", "duration_days": 30, "price": 347, "price_per_month": null }
    ]
  }
}
```

- `extra_devices` — сколько устройств докуплено, `device_limit` — сколько их всего вместе с тарифом. В `options` те же сроки с теми же `id`, а `price` — цена вместе с докупленными.
- Чтобы продлить с ними, передайте в платёж `"keep_extra_devices": true`. Без этого поля клиент заплатит обычную цену, но докупленные устройства сохранятся только до конца уже оплаченного срока. Предупредите его или сразу предлагайте цену из `with_extra_devices`.
- Нет `with_extra_devices` — сохранять нечего. Так у остальных тарифов, у пробной подписки и у клиентов, которые ничего не докупали.
- Цена может совпасть с обычной: если администратор больше не продаёт доп. устройства, они остаются у клиента без доплаты.
- Докупить новые устройства через эти методы нельзя.

## Оплата

`POST /payments`

| Поле | Обязательно | Описание |
|---|---|---|
| `tariff_id` | да | `plans[].id` |
| `price_option_id` | да | `plans[].options[].id` |
| `method` | да | `payment_methods[].id` |
| `email` | если `needs_email` | Почта для чека |
| `keep_extra_devices` | нет | `true` — продлить вместе с [докупленными устройствами](#тарифы) по цене из `with_extra_devices`. Если сохранять нечего, поле ничего не меняет |

```json
{ "tariff_id": "12", "price_option_id": "31", "method": "yookassa:sbp" }
```

Ответ `201`:

```json
{
  "success": true,
  "payment_id": "0f6c2a8e-4c1d-4b8e-9a51-2d3f8b7c6e10",
  "order_id": "7d1c9a52-61b0-4f3e-8f0e-5a0b7f1c2d34",
  "status": "pending",
  "amount": 249,
  "currency": "RUB",
  "payment_url": "https://vpn.example.com/api/pay/0f6c2a8e-4c1d-4b8e-9a51-2d3f8b7c6e10",
  "tariff_id": "12",
  "price_option_id": "31",
  "duration_days": 30,
  "device_limit": 1
}
```

1. Откройте `payment_url` в браузере или Custom Tab. Если платить не нужно, `payment_url` — `null`, а `status` сразу `paid`.
2. После оплаты браузер покажет страницу `/payment-return`. Если администратор указал ссылку возврата, на ней есть кнопка «Вернуться в приложение»: она откроет `ваша-ссылка?status=success&order_id=…`. `status` бывает `success`, `pending` и `failed`. Это только подсказка для приложения, доступ выдаёт сервер.
3. Опрашивайте `GET /payments/{payment_id}` раз в 3–5 секунд, до двух минут, пока не придёт `"delivered": true`.

Срок начисляет сервер, когда оплату подтвердит платёжная система, и только один раз на платёж. Оплата во время пробного периода гостя прибавляется к его концу, продление — к концу подписки, а если она уже закончилась или у клиента бесплатный доступ — к моменту оплаты.

| Код | `error` | Когда |
|---|---|---|
| 400 | `invalid_request` | Не хватает полей, каких — в `fields` |
| 400 | `plan_option_not_found` | У тарифа нет такого срока |
| 400 | `payment_method_unavailable` | Способ оплаты недоступен |
| 400 | `tariff_blocked` | Администратор закрыл этот тариф клиенту. Причина — в `message` |
| 400 | `subscription_disabled` | Администратор отключил подписку, оплата закрыта |
| 400 | `email_required`, `email_invalid` | Для этого способа нужна почта |
| 400 | `renewal_devices` | Передан `keep_extra_devices`, а у подписки включено автопродление в платёжной системе. Сначала его нужно отключить на сайте или в боте, текст для клиента — в `message` |
| 403 | `account_required` | Гость выбрал тариф не на одно устройство или продлевает вместе с докупленными |
| 404 | `plan_not_found` | Тариф не найден или снят с продажи |
| 409 | `plan_not_for_subscription` | Эту подписку нельзя продлить по этому тарифу: так решил владелец. Загрузите `GET /plans` ещё раз, там только подходящие тарифы |
| 502 | `payment_provider_error` | Платёжная система не создала счёт |
| 503 | `payments_unavailable` | Оплата не настроена |

`GET /payments/{id}` принимает и `payment_id`, и `order_id`. Чужой платёж — `404`.

```json
{
  "success": true,
  "payment_id": "0f6c2a8e-4c1d-4b8e-9a51-2d3f8b7c6e10",
  "order_id": "7d1c9a52-61b0-4f3e-8f0e-5a0b7f1c2d34",
  "status": "paid",
  "delivered": true,
  "amount": 249,
  "currency": "RUB",
  "tariff_id": "12",
  "price_option_id": "31",
  "created_at": "2026-12-10T12:05:00.000Z",
  "paid_at": "2026-12-10T12:06:12.000Z",
  "subscription": { "status": "active", "expires_at": "2027-01-12T12:00:00.000Z" },
  "vpn_profile": { "status": "active", "config": "https://sub.example.com/AbCdEf1234567890" }
}
```

Поля `subscription` и `vpn_profile` в примере показаны не все. `status`: `pending` — ждём подтверждения, `paid` — оплачено, `failed` — не прошло, `canceled` — отменено, `refunded` — деньги возвращены. `delivered: true` — подписка уже выдана. `subscription` и `vpn_profile` (те же поля, что в статусе) приходят с `paid`.

## Личный кабинет

Гость может создать личный кабинет по почте. Запись остаётся той же: подписка, срок, ссылка и оплаты сохраняются, устройство остаётся закреплённым, токен действует дальше.

**`POST /account/register`** с токеном гостя:

```json
{ "email": "user@example.com", "password": "не короче 10 знаков" }
```

На почту уходит код из 6 цифр, он действует 15 минут. Ответ `202`:

```json
{
  "success": true,
  "status": "confirmation_sent",
  "email": "user@example.com",
  "expires_at": "2026-12-10T12:25:00.000Z",
  "message": "Мы отправили письмо с кодом. Введите его, чтобы создать личный кабинет."
}
```

**`POST /account/confirm`** с тем же токеном: `{ "code": "123456" }`. Ответ `200` — состояние, как в `GET /status`, с `user_type: "account"`. После этого гостевой вход с этого устройства отвечает `409 account_required`.

Пароль — от 10 до 256 знаков. Если на сайте вход по коду из письма, пароль необязателен.

| Код | `error` | Когда |
|---|---|---|
| 400 | `email_invalid`, `password_invalid` | Почта или пароль не подходят |
| 400 | `email_rejected` | Почтовый сервер не принял адрес |
| 400 | `code_invalid` | Код неверный или устарел |
| 400 | `code_attempts` | Пять неверных попыток, запросите новый код |
| 409 | `email_taken` | Почта занята другим кабинетом, нужен вход по ней |
| 409 | `already_account` | Кабинет уже создан |
| 502, 503 | `mail_failed`, `mail_unavailable` | Письмо не отправилось |

## Вход в кабинет

**`POST /account/login`**

```json
{ "email": "user@example.com", "password": "…", "device_id": "9f8e7d6c5b4a3210", "device_model": "Galaxy S24" }
```

`device_id` необязателен: с ним сервер сразу займёт этим устройством место в подписке. Поля устройства — как в гостевом входе. Ответ `200` — состояние, токен и результат:

```json
{
  "success": true,
  "user_type": "account",
  "device_bound": true,
  "device_registration": { "status": "registered" },
  "auth_token": "…",
  "token_type": "Bearer",
  "token_expires_at": "2027-01-09T12:00:01.000Z"
}
```

`device_registration.status`: `registered` и `already_registered` — место занято этим устройством; `limit_reached` — свободных мест нет (рядом `limit` и `used`), предложите отвязать одно из устройств; `no_subscription` — подписки нет; `failed` — не вышло, повторите через `POST /account/devices`. Без `device_id` поле равно `null`.

**Вход по коду из письма.** Если на сайте включён он, пароль не нужен: первый запрос с почтой отвечает `202` со `"status": "code_sent"`, второй — с той же почтой и полем `code` — входит.

**Двухэтапная проверка.** `403 two_factor_required` с `temp_token` и `expires_at`. Пришлите код из приложения-аутентификатора в `POST /account/2fa`: `{ "temp_token": "…", "code": "123456", "device_id": "…" }`. Ответ — как у входа.

**Забытый пароль.** `POST /account/password/reset` с `{ "email": "…" }` отвечает `202` со `"status": "code_sent"`, даже если такого кабинета нет. Затем `POST /account/password/confirm` с `{ "email": "…", "code": "123456", "password": "…", "device_id": "…" }` ставит новый пароль и сразу входит.

| Код | `error` | Когда |
|---|---|---|
| 400 | `code_invalid`, `code_attempts` | Код не подошёл |
| 400 | `code_login_only` | Пароль не меняют: вход только по коду из письма |
| 401 | `invalid_credentials` | Неверная почта или пароль |
| 401 | `login_expired` | Второй шаг входа просрочен, начните сначала |
| 403 | `two_factor_required` | Нужен код из приложения-аутентификатора |
| 403 | `email_unconfirmed` | Почта не подтверждена |
| 403 | `password_change_required` | Пароль одноразовый, нужен новый |
| 403 | `login_disabled` | Вход по почте выключен |

## Вход по ключу подписки

Для тех, кто уже купил VPN в боте или на сайте: клиент вставляет в приложение ссылку подписки, почта и пароль не нужны. Администратор включает этот вход отдельно.

**`POST /key/login`**

| Поле | Обязательно | Описание |
|---|---|---|
| `key` | да | Ссылка подписки целиком или её последняя часть. Подойдёт и ссылка кнопки «Подключить», в которой есть адрес подписки. Поле можно назвать и `token`, `url`, `subscription_key` или `subscription_url` |
| `device_id` | нет | Сервер сразу займёт этим устройством место в подписке |
| `platform`, `os_version`, `device_model`, `app_version` | нет | Как в гостевом входе |

```json
{ "key": "https://sub.example.com/AbCdEf1234567890", "device_id": "9f8e7d6c5b4a3210", "device_model": "Galaxy S24" }
```

Ответ `200` — как у [входа в кабинет](#вход-в-кабинет): состояние с `user_type: "key"`, токен и `device_registration`.

- По ключу открыты `GET /status`, `GET /plans`, оплата и `POST /token/refresh`. Почта, создание кабинета и устройства закрыты, на них приходит `403 full_login_required`: ссылку мог получить не только владелец.
- Видна только та подписка, чью ссылку вставили, и оплата продлевает её: `replaces_subscription` и `with_extra_devices` в `GET /plans` тоже про неё. Если она уже закрыта, оплата откроет новую, и этот же вход перейдёт на неё.
- Когда ссылку подписки меняют, вход по старой заканчивается: придёт `401 unauthorized`. Попросите вставить новую ссылку.
- Способы, для которых нужна почта, в `GET /plans` не приходят.
- Ссылка бесплатного доступа ключом не служит.

| Код | `error` | Когда |
|---|---|---|
| 400 | `invalid_request` | Поля `key` нет |
| 400 | `key_unsupported` | Вставили ключ одного сервера, например `vless://…` |
| 403 | `key_login_disabled` | Вход по ключу выключен |
| 403 | `blocked` | Администратор заблокировал клиента |
| 404 | `key_not_found` | Такой подписки нет |
| 409 | `key_outdated` | Подписка закрыта, у клиента есть новая: нужна её ссылка |
| 429 | `rate_limited` | Больше 20 входов в минуту с одного адреса |

## Своя страница подписки

Если страница, которая открывается по ссылке подписки, у вас своя, на ней можно показать тарифы и принять оплату без входа и токена: ключом служит сама ссылка. Администратор включает это отдельно, вход по ключу для приложения при этом не нужен.

Запросы отправляйте через свой сервер, на котором лежит страница: напрямую к домену панели браузер их не пропустит (CORS). Открывайте наружу только адреса `/key/`. Для Caddy:

```
handle_path /panel-api/* {
	rewrite * /api/client/app/key{uri}
	reverse_proxy https://vpn.example.com {
		header_up Host {upstream_hostport}
	}
}
```

С таким правилом страница обращается к `/panel-api/plans`, `/panel-api/payments` и `/panel-api/payments/status`.

**`POST /key/plans`**

```json
{ "key": "https://sub.example.com/AbCdEf1234567890" }
```

`key` — как в [`POST /key/login`](#вход-по-ключу-подписки): ссылка подписки целиком или её последняя часть. Ответ `200`:

```json
{
  "success": true,
  "subscription": {
    "status": "active",
    "expires_at": "2027-01-21T12:00:00.000Z",
    "tariff": { "id": "12", "name": "Три устройства", "device_limit": 5 },
    "device_limit": 5
  },
  "plans": [
    {
      "id": "12",
      "name": "Три устройства",
      "description": null,
      "category": "Основные",
      "device_limit": 5,
      "extra_devices": 2,
      "current": true,
      "traffic_limit_bytes": null,
      "currency": "RUB",
      "requires_account": true,
      "available": true,
      "replaces_subscription": false,
      "options": [
        { "id": "31", "duration_days": 30, "price": 497, "price_per_month": null }
      ]
    }
  ],
  "payment_methods": [
    { "id": "platega:sbp", "name": "СБП", "provider": "platega", "needs_email": false, "min_amount": null }
  ]
}
```

- `subscription.status`: `active`, `trial`, `expired` или `disabled` — подписку отключил администратор, оплата закрыта.
- Тарифы и способы оплаты — как в `GET /plans`. `current: true` — тариф этой подписки.
- `extra_devices` — сколько докупленных устройств клиент сохранит при продлении. Они уже вошли в `price` и `device_limit`.
- `available: false` — этот клиент без личного кабинета, такой тариф ему не продать. Не показывайте его.

**`POST /key/payments`**

| Поле | Обязательно | Описание |
|---|---|---|
| `key` | да | Ссылка подписки |
| `tariff_id`, `price_option_id` | да | `id` тарифа и срока из `POST /key/plans` |
| `method` | да | `id` способа оплаты оттуда же |

Ответ `201` и отказы — как у `POST /payments`. Откройте `payment_url` и сохраните у себя `payment_id`, например в `localStorage`.

После оплаты браузер вернётся на `/key/payment-return`, а оттуда — на адрес из настройки «Страница после оплаты» с `?status=success&order_id=…`. `status` бывает `success`, `pending` и `failed`. Ссылки подписки в этом адресе нет: платёжной системе её знать незачем. Страница на том же домене достанет её из своего `localStorage` и вернёт клиента к подписке. Если адрес не указан, панель покажет свою страницу со статусом платежа.

**`POST /key/payments/status`** с `{ "key": "…", "payment_id": "…" }` — статус платежа. Опрашивайте раз в 3–5 секунд, до двух минут, пока не придёт `"delivered": true`. Поля — как у `GET /payments/{id}`, а `subscription` — как в `POST /key/plans`, уже с новым сроком. Платёж за другую подписку — `404`.

- Оплата продлевает ту подписку, чью ссылку передали. Сама ссылка остаётся прежней, даже если пользователя подписки удалили из Remnawave: после оплаты панель создаст его заново. Исключение — код ссылки уже занят другим пользователем Remnawave.
- Почту, Telegram, устройства и другие подписки клиента эти методы не отдают: ссылку мог получить не только владелец. Способы, для которых нужна почта, а панель её не знает, не приходят.
- Карта для автопродления не сохраняется: по ссылке мог заплатить и не владелец подписки.
- Сессия не создаётся, место для устройства не занимается, бесплатный доступ приложения не начинается.

| Код | `error` | Когда |
|---|---|---|
| 400 | `invalid_request` | Не хватает полей, каких — в `fields` |
| 400 | `key_unsupported` | Передали ключ одного сервера, например `vless://…` |
| 400 | `subscription_disabled` | Подписку отключил администратор, оплата закрыта |
| 403 | `key_page_disabled` | Оплата на странице подписки выключена |
| 403 | `blocked` | Администратор заблокировал клиента |
| 404 | `key_not_found` | Такой подписки нет |
| 409 | `subscription_closed` | Подписка закрыта, продлить её нельзя |
| 409 | `key_outdated` | Подписка закрыта, у клиента есть новая: нужна её ссылка |
| 429 | `rate_limited` | Больше 60 запросов в минуту по одной подписке или больше 3000 с одного адреса. Через прокси все клиенты приходят с адреса вашего сервера |

## Устройства

`GET /account/devices`

```json
{
  "success": true,
  "manageable": true,
  "limit": 3,
  "used": 1,
  "devices": [
    { "hwid": "a1b2c3d4e5f6a7b8", "platform": "Android", "os_version": "14", "device_model": "Pixel 8", "created_at": "2026-12-10T12:00:00.000Z", "updated_at": "2026-12-10T12:00:00.000Z", "is_current": true }
  ]
}
```

`manageable: false` — список можно показывать, менять нельзя: так у гостя и когда администратор запретил клиентам отвязывать устройства. `limit: null` — без ограничения. У бесплатного доступа список свой: при переходе в него попадают последние устройства подписки, а мест столько же, сколько было в ней.

- `POST /account/devices` с `{ "device_id": "9f8e7d6c5b4a3210", "device_model": "Galaxy S24" }` — `201` со `"status": "registered"` или `200` со `"already_registered"`. Отказы: `409 device_limit_reached` (с `limit`, `used` и `devices`), `409 no_subscription`, `403 account_required` у гостя, `502 device_not_added`.
- `DELETE /account/devices/{hwid}` — `200` со `"status": "removed"`. Отказы: `404 not_found`, `403 account_required` у гостя, `403 devices_locked`, `502 device_not_removed`. Номер в адресе кодируйте (`encodeURIComponent`).

## Токен

`POST /token/refresh` отвечает `auth_token`, `token_type` и `token_expires_at`. Старый токен действует ещё час, чтобы успели закончиться начатые запросы.

Выход из приложения — это удаление токена на устройстве. Гость вернётся в ту же запись по своему `device_id`, вошедший по ключу — по той же ссылке.

## Коды ошибок

| `error` | Код | Что делать |
|---|---|---|
| `invalid_device_id`, `invalid_request` | 400 | Ошибка в приложении |
| `unauthorized`, `token_expired` | 401 | Войти заново |
| `invalid_credentials`, `login_expired` | 401 | Показать `message` на экране входа |
| `blocked` | 403 | Показать `message` и поддержку |
| `account_required` | 403, 409 | Предложить кабинет или вход по почте |
| `two_factor_required` | 403 | Спросить код и отправить в `/account/2fa` |
| `full_login_required` | 403 | Предложить вход по почте или без регистрации |
| `key_login_disabled` | 403 | Показать `message` и другие способы входа |
| `key_unsupported`, `key_not_found`, `key_outdated` | 400, 404, 409 | Показать `message` у поля с ключом |
| `key_page_disabled`, `subscription_closed` | 403, 409 | На странице подписки: показать `message`, оплату скрыть |
| `email_unconfirmed`, `password_change_required`, `login_disabled`, `devices_locked` | 403 | Показать `message` |
| `plan_not_found`, `not_found` | 404 | Обновить данные |
| `plan_not_for_subscription` | 409 | Обновить тарифы и предложить выбрать снова |
| `method_not_allowed` | 405 | Ошибка в приложении |
| `plan_option_not_found`, `payment_method_unavailable` | 400 | Обновить тарифы |
| `tariff_blocked` | 400 | Показать `message` и остальные тарифы |
| `subscription_disabled` | 400 | Показать `message` и поддержку |
| `renewal_devices` | 400 | Показать `message` |
| `email_required`, `email_invalid`, `email_rejected`, `password_invalid` | 400 | Показать `message` у поля |
| `code_invalid`, `code_attempts`, `code_login_only` | 400 | Показать `message` у поля с кодом |
| `email_taken`, `already_account` | 409 | Открыть вход по почте |
| `device_limit_reached`, `no_subscription` | 409 | Показать устройства или тарифы |
| `rate_limited` | 429 | Повторить через `retry_after` |
| `payment_provider_error`, `mail_failed`, `device_not_added`, `device_not_removed` | 502 | Предложить повторить |
| `vpn_unavailable`, `payments_unavailable`, `mail_unavailable`, `guest_disabled`, `maintenance` | 503 | «Сервис временно недоступен», показать `message` |
| `server_error` | 500 | Предложить повторить |

Незнакомый код обрабатывайте по HTTP-статусу и показывайте `message`.
