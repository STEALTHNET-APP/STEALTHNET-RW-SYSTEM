import { registerHooks } from 'node:module';
import assert from 'node:assert/strict';
import { test } from 'node:test';

registerHooks({
  resolve(specifier, context, next) {
    if (specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier)) {
      return next(`${specifier}.ts`, context);
    }
    return next(specifier, context);
  },
});

const {
  addressText,
  certificateText,
  certificates,
  leftText,
  placesText,
  registrations,
  registrationText,
  roundText,
  summaryText,
  tone,
} = await import('./domains.ts');

const NOW = Date.parse('2026-12-09T09:00:00Z');
const at = (days) => new Date(NOW + days * 86_400_000).toISOString();
const NB = ' ';

function target(name, state, extra = {}) {
  return {
    name,
    shown: name,
    address: null,
    port: 443,
    manual: false,
    tls: true,
    domain: null,
    sources: [],
    checked_at: at(0),
    state,
    not_after: null,
    issuer: null,
    names: [],
    problem: null,
    ...extra,
  };
}

function status(targets, registrations = [], round = {}) {
  return {
    now: at(0),
    soon: 14,
    urgent: 3,
    round: { started_at: at(0), checked_at: at(0), requested_at: null, problem: null, running: false, waiting: false, ...round },
    targets,
    registrations,
    hidden: [],
  };
}

test('состояние сертификата и регистрации описано словами', () => {
  assert.equal(certificateText(target('a.example.com', 'ok'), NOW), 'В порядке');
  assert.equal(certificateText(target('a.example.com', 'soon', { not_after: at(9) }), NOW), `Закончится через 9${NB}дней`);
  assert.equal(certificateText(target('a.example.com', 'urgent', { not_after: at(0.5) }), NOW), 'Закончится меньше чем через сутки');
  assert.equal(certificateText(target('a.example.com', 'expired'), NOW), 'Истёк');
  assert.equal(certificateText(target('a.example.com', 'invalid'), NOW), 'Не проходит проверку');
  assert.equal(certificateText(target('a.example.com', 'failed'), NOW), 'Не удалось проверить');
  assert.equal(certificateText(target('a.example.com', 'new', { checked_at: null }), NOW), 'Ещё не проверялся');
  assert.equal(registrationText({ state: 'urgent', expires_at: at(2) }, NOW), `Закончится через 2${NB}дня`);
  assert.equal(registrationText({ state: 'expired', expires_at: at(-1) }, NOW), 'Регистрация истекла');
  assert.equal(registrationText({ state: 'unknown', expires_at: null }, NOW), 'Срок неизвестен');
  assert.equal(tone('urgent'), 'bad');
  assert.equal(tone('soon'), 'warn');
  assert.equal(tone('ok'), 'ok');
  assert.equal(tone('skipped'), 'quiet');
});

test('сроки и места использования', () => {
  assert.equal(leftText(at(21), NOW), `ещё 21${NB}день`);
  assert.equal(leftText(at(-3), NOW), `3${NB}дня назад`);
  assert.equal(leftText(null, NOW), '');
  assert.equal(leftText(at(2.2), NOW), `ещё 2${NB}дня`);
  assert.equal(leftText(at(0.4), NOW), 'меньше суток');
  assert.equal(leftText(at(-0.4), NOW), 'сегодня');
  assert.equal(certificateText(target('a.example.com', 'urgent', { not_after: at(2.9) }), NOW), `Закончится через 2${NB}дня`);
  assert.equal(addressText({ shown: 'vpn.example.com', port: 8443 }), 'vpn.example.com:8443');
  assert.equal(addressText({ shown: 'vpn.example.com', port: 443 }), 'vpn.example.com');
  assert.equal(
    placesText({
      manual: true,
      sources: [
        { origin: 'host', detail: 'DE-1' },
        { origin: 'host', detail: 'DE-1' },
        { origin: 'subscription', detail: 'подписка Remnawave' },
      ],
    }),
    'Хост «DE-1», Подписка Remnawave, Добавлен вручную',
  );
  assert.equal(
    placesText({
      manual: false,
      sources: [{ origin: 'panel' }, { origin: 'alias' }, { origin: 'remnawave' }, { origin: 'host' }],
    }),
    'Панель, сайт и кабинет, Дополнительный домен сайта, Панель Remnawave и ещё 1',
  );
});

test('сначала то, что требует внимания, домены без TLS только в регистрации', () => {
  const data = status(
    [
      target('ok.example.com', 'ok', { not_after: at(60), domain: 'example.com' }),
      target('soon.example.com', 'soon', { not_after: at(9), domain: 'example.com' }),
      target('broken.example.net', 'invalid', { not_after: at(40), domain: 'example.net' }),
      target('old.example.net', 'expired', { not_after: at(-3), domain: 'example.net' }),
      target('down.example.com', 'failed', { domain: 'example.com' }),
      target('plain.example.org', 'skipped', { tls: false, domain: 'example.org' }),
    ],
    [
      { domain: 'example.com', shown: 'example.com', checked_at: at(0), state: 'ok', expires_at: at(200), registrar: 'Reg', source: 'rdap', problem: null },
      { domain: 'example.org', shown: 'example.org', checked_at: at(0), state: 'urgent', expires_at: at(2), registrar: null, source: 'rdap', problem: null },
    ],
  );
  assert.deepEqual(
    certificates(data).map((t) => t.name),
    ['old.example.net', 'broken.example.net', 'soon.example.com', 'down.example.com', 'ok.example.com'],
  );
  assert.deepEqual(
    registrations(data).map((r) => r.domain),
    ['example.org', 'example.com'],
  );
  assert.equal(summaryText(data, null), `4 требуют внимания · всего 5${NB}сертификатов и 2${NB}домена`);
});

test('сводка и строка о проверке', () => {
  assert.equal(summaryText(null, 'нет связи'), 'нет связи');
  assert.equal(summaryText(status([]), null), 'Доменов пока нет');
  assert.equal(summaryText(status([target('a.example.com', 'new', { checked_at: null })], [], { checked_at: null }), null), 'Ещё не проверялось');
  assert.equal(summaryText(status([target('a.example.com', 'ok')]), null), `Всё в порядке: 1${NB}сертификат и 0${NB}доменов`);
  assert.equal(roundText({ running: true, waiting: false, checked_at: null }), 'Идёт проверка, обычно это меньше минуты');
  assert.equal(roundText({ running: false, waiting: true, checked_at: at(0) }), 'Проверка начнётся в течение минуты');
  assert.equal(roundText({ running: false, waiting: false, checked_at: null }), 'Первая проверка начнётся в течение минуты');
});
