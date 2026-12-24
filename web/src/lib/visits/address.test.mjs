import { test } from 'node:test';
import assert from 'node:assert/strict';
import { cleanReferrer, cleanTags, createTracker, sectionOf, servedVisits } from './address.ts';

const ORIGIN = 'https://vpn.example.com';
const CONFIG = { landing: ['metrika', 'google'], cabinet: ['metrika'], ask: false, pages: ['/offer', '/docs/privacy'] };

function page(content) {
  return { querySelector: () => (content === null ? null : { getAttribute: () => content }) };
}

function trackedWith(config, entry = { tags: '', referrer: '' }) {
  const sent = [];
  const track = createTracker(ORIGIN, config, entry, (visit) => sent.push(visit));
  return { sent, go: (path) => track(sectionOf(path, config.pages)) };
}

test('без метки сервера счётчиков нет', () => {
  assert.equal(servedVisits(null), null);
  assert.equal(servedVisits(page(null)), null);
  assert.equal(servedVisits(page('')), null);
  assert.equal(servedVisits(page('{')), null);
  assert.equal(servedVisits(page('null')), null);
  assert.equal(servedVisits(page('{"landing":[],"cabinet":["чужой"]}')), null);
  assert.deepEqual(servedVisits(page('{"landing":["google","x"],"cabinet":[],"ask":true,"pages":["/offer",5]}')), {
    landing: ['google'],
    cabinet: [],
    ask: true,
    pages: ['/offer'],
  });
});

test('адреса сводятся к известным разделам без кодов и номеров', () => {
  const shown = (path) => sectionOf(path, CONFIG.pages)?.path ?? null;
  for (const [path, want] of [
    ['/', '/'],
    ['/index.html', '/'],
    ['/offer', '/offer'],
    ['/offer/', '/offer'],
    ['/docs/privacy', '/docs/privacy'],
    ['/buy', '/buy'],
    ['/buy/order/7f3a9c', '/buy/order'],
    ['/buy/resend', '/buy/resend'],
    ['/buy/enter', '/buy/enter'],
    ['/cabinet', '/cabinet'],
    ['/cabinet/', '/cabinet'],
    ['/cabinet/pay', '/cabinet/pay'],
    ['/cabinet/friends/list', '/cabinet/friends/list'],
    ['/cabinet/help/15', '/cabinet/help'],
    ['/cabinet/m/loyalty', '/cabinet/m'],
    ['/cabinet/user@example.com', '/cabinet'],
    ['/cabinet/gifts/SECRET-CODE', '/cabinet'],
  ]) {
    assert.equal(shown(path), want, path);
  }
  for (const path of ['/verify/abc', '/open-app', '/pay/42', '/app', '/app/plans', '/admin', '/admin/clients/5', '/admin/landing-preview', '/sub/Xy12', '/buy/constructor', '/user@example.com']) {
    assert.equal(shown(path), null, path);
  }
});

test('из параметров остаются только UTM и рекламные метки', () => {
  assert.equal(
    cleanTags('?utm_source=yandex&utm_medium=cpc&utm_campaign=Осень 2026&yclid=123456&ref=FRIEND42&code=GIFT-1&payment=15&sub=3&survey=9&email=a@example.com&oauth=google'),
    new URLSearchParams({ utm_source: 'yandex', utm_medium: 'cpc', utm_campaign: 'Осень 2026', yclid: '123456' }).toString(),
  );
  assert.equal(cleanTags('?gclid=EAIaIQob_ChMI-x&gbraid=0AAA&wbraid=Cj0'), 'gclid=EAIaIQob_ChMI-x&gbraid=0AAA&wbraid=Cj0');
  assert.equal(cleanTags('?__clerk_ticket=abc&token=abc'), '');
});

test('почта и телефон в метке отбрасываются', () => {
  for (const value of ['anna@example.com', 'anna%40example.com', 'anna%2540example.com', '%2B79991234567', '+79991234567', '89991234567', '8 (999) 123-45-67', '<script>', 'a'.repeat(101)]) {
    assert.equal(cleanTags(`?utm_content=${value}`), '', value);
  }
  assert.equal(cleanTags('?utm_content=17246810121'), 'utm_content=17246810121');
  assert.equal(cleanTags('?yclid=a@example.com&gclid=a b'), '');
});

test('метки со своего сайта берутся, когда в адресе их нет', () => {
  assert.equal(cleanTags('?ref=A', 'utm_source=vk&utm_term=x&other=1'), 'utm_source=vk&utm_term=x');
  assert.equal(cleanTags('?utm_source=tg', 'utm_source=vk&utm_term=x'), 'utm_source=tg');
});

test('источник — только домен, после оплаты и входа не передаётся', () => {
  const clean = (referrer, search = '', hash = '', pathname = '/cabinet') => cleanReferrer(referrer, { origin: ORIGIN, pathname, search, hash });
  assert.equal(clean('https://forum.example.org/user/anna?mail=a@example.com#x'), 'https://forum.example.org/');
  assert.equal(clean('https://anna:secret@forum.example.org/'), 'https://forum.example.org/');
  assert.equal(clean(`${ORIGIN}/verify/abc`), '');
  assert.equal(clean(''), '');
  assert.equal(clean('android-app://org.example/'), '');
  assert.equal(clean('не адрес'), '');
  for (const search of ['?payment=15', '?a=1&oauth=google', '?__clerk_status=ok', '?code=1&state=2']) {
    assert.equal(clean('https://pay.example.org/', search), '', search);
  }
  assert.equal(clean('https://pay.example.org/', '', '#/sso-callback'), '');
  for (const path of ['/buy/order/7f3a', '/buy/enter', '/pay/42', '/verify/abc', '/open-app']) {
    assert.equal(clean('https://pay.example.org/', '', '', path), '', path);
  }
  assert.equal(clean('https://pay.example.org/', '', '', '/buy'), 'https://pay.example.org/');
});

test('первый просмотр с метками, дальше чистый прежний раздел, без повторов', () => {
  const { sent, go } = trackedWith(CONFIG, { tags: 'utm_source=vk', referrer: 'https://vk.example/' });
  go('/');
  go('/');
  go('/cabinet');
  go('/cabinet/help');
  go('/cabinet/help/15');
  go('/cabinet/help/16');
  go('/verify/abc');
  go('/cabinet');
  assert.deepEqual(
    sent.map((one) => [one.to.join('+'), one.url.replace(ORIGIN, ''), one.referrer]),
    [
      ['metrika+google', '/?utm_source=vk', 'https://vk.example/'],
      ['metrika', '/cabinet', `${ORIGIN}/`],
      ['metrika', '/cabinet/help', `${ORIGIN}/cabinet`],
      ['metrika', '/cabinet', ''],
    ],
  );
});

test('источник первого захода доходит до кабинета, если считается только кабинет', () => {
  const { sent, go } = trackedWith({ ...CONFIG, landing: [], cabinet: ['google'] }, { tags: 'utm_source=vk', referrer: 'https://vk.example/' });
  go('/');
  assert.equal(sent.length, 0);
  go('/cabinet');
  go('/cabinet/pay');
  assert.deepEqual(
    sent.map((one) => [one.url.replace(ORIGIN, ''), one.referrer]),
    [
      ['/cabinet?utm_source=vk', 'https://vk.example/'],
      ['/cabinet/pay', `${ORIGIN}/cabinet`],
    ],
  );
});
