import { registerHooks } from 'node:module';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import assert from 'node:assert/strict';

registerHooks({
  resolve(specifier, context, next) {
    if (!specifier.startsWith('.') || specifier.includes('?')) {
      return next(specifier, context);
    }
    const file = /\.[a-z]+$/.test(specifier) ? specifier : `${specifier}.ts`;
    return next(file + (/\?jump=\d+$/.exec(context.parentURL ?? '')?.[0] ?? ''), context);
  },
});

const DATA = 'query_id=AA&user=%7B%22id%22%3A7%7D&hash=ff';
const LAUNCH = { tgWebAppData: DATA, tgWebAppVersion: '8.0', tgWebAppPlatform: 'ios' };
const TOKEN = 'ab'.repeat(32);
const HAPP = 'happ://add/https://sub.example.com/s3cret';
const SPOT = { platform: 'ios', app: 'happ', step: 1 };

function sdk(opened, platform) {
  return {
    initData: DATA,
    platform,
    ready() {},
    openTelegramLink: (url) => opened.push(['t.me', url]),
    openLink(url) {
      const { protocol, href } = new URL(url, 'https://panel.example/app');
      if (protocol !== 'http:' && protocol !== 'https:') {
        throw Error('WebAppTgUrlInvalid');
      }
      opened.push(['browser', href]);
    },
  };
}

let round = 0;

async function start({ telegram = 'sdk', platform = 'ios', answer = { status: 200, body: { token: TOKEN, expires_at: '2026-11-25T10:00:00Z' } } } = {}) {
  const opened = [];
  const sent = [];
  const asked = [];
  const timers = [];
  const ticks = new Map();
  const page = {
    location: { hash: telegram === 'none' ? '' : `#tgWebAppData=${encodeURIComponent(DATA)}&tgWebAppVersion=8.0&tgWebAppPlatform=ios`, origin: 'https://panel.example', href: 'https://panel.example/app/connect' },
    sessionStorage: { getItem: () => (telegram === 'none' ? null : JSON.stringify(LAUNCH)), setItem: () => {} },
    setTimeout: (run, ms) => timers.push({ run, ms }),
    clearTimeout: () => timers.splice(0),
    setInterval: (run, ms) => {
      ticks.set(ticks.size + 1, { run, ms });
      return ticks.size;
    },
    clearInterval: (id) => ticks.delete(id),
    ...(telegram === 'bridge' ? { TelegramWebviewProxy: { postEvent: (type, data) => sent.push([type, JSON.parse(data)]) } } : {}),
    ...(telegram === 'sdk' ? { Telegram: { WebApp: sdk(opened, platform) } } : {}),
  };
  globalThis.window = page;
  globalThis.document = { createElement: () => ({}), head: { appendChild: (node) => node.onerror() } };
  globalThis.fetch = async (path, options) => {
    asked.push([path, options.method, JSON.parse(options.body)]);
    if (answer === 'offline') {
      throw new TypeError('Failed to fetch');
    }
    if (answer === 'slow') {
      return new Promise((resolve, reject) => {
        options.signal.addEventListener('abort', () => reject(new DOMException('aborted', 'AbortError')));
        for (const { run } of timers.splice(0)) {
          run();
        }
      });
    }
    return { ok: answer.status < 400, status: answer.status, text: async () => JSON.stringify(answer.body) };
  };
  round += 1;
  const tg = await import(`./telegram.ts?jump=${round}`);
  const jumps = await import(`./jump.ts?jump=${round}`);
  if (telegram === 'bridge') {
    await tg.loadTelegram();
    sent.length = 0;
  }
  return { tg, ...jumps, page, opened, sent, asked, ticks };
}

test('в Telegram ссылка приложения открывается через страницу панели в браузере', async () => {
  const { jump, needsJump, opened, asked, tg } = await start();
  assert.throws(() => tg.openExternal(HAPP), /WebAppTgUrlInvalid/);
  assert.equal(needsJump(HAPP), true);
  await jump(42, SPOT);
  assert.deepEqual(asked, [['/api/client/subscriptions/42/app-link', 'POST', SPOT]]);
  assert.deepEqual(opened, [['browser', `https://panel.example/open-app#${TOKEN}`]]);
  assert.ok(!JSON.stringify([asked, opened]).includes('s3cret'));
});

test('кнопка дополнительного шага передаёт свой номер', async () => {
  const { jump, asked } = await start();
  await jump(42, { platform: 'android', app: 'v2raytun', step: 3, button: 1 });
  assert.deepEqual(asked[0][2], { platform: 'android', app: 'v2raytun', step: 3, button: 1 });
});

test('без скрипта Telegram страница открывается через родной мост', async () => {
  const { jump, needsJump, sent } = await start({ telegram: 'bridge' });
  assert.equal(needsJump(HAPP), true);
  await jump(42, SPOT);
  assert.deepEqual(sent, [['web_app_open_link', { url: `https://panel.example/open-app#${TOKEN}` }]]);
});

test('вне Telegram приложение открывается схемой, как раньше, без запроса к серверу', async () => {
  const { needsJump, tg, page, asked } = await start({ telegram: 'none' });
  for (const link of [HAPP, 'hiddify://import/https://sub.example.com/s3cret']) {
    assert.equal(needsJump(link), false);
    tg.openExternal(link);
    assert.equal(page.location.href, link);
  }
  assert.deepEqual(asked, []);
});

test('обычные ссылки в Telegram открываются сразу, запрещённые схемы на страницу не уходят', async () => {
  const { needsJump, tg, opened, asked } = await start();
  for (const link of ['https://open.example/add?sub=https://sub.example.com/s3cret', 'https://t.me/demo_bot', 'http://open.example']) {
    assert.equal(needsJump(link), false, link);
  }
  tg.openExternal('https://open.example/add');
  tg.openExternal('https://t.me/demo_bot');
  assert.deepEqual(opened, [
    ['browser', 'https://open.example/add'],
    ['t.me', 'https://t.me/demo_bot'],
  ]);
  for (const link of ['javascript:alert(1)', 'data:text/html,x', 'file:///etc/passwd', 'mailto:a@example.com', '/cabinet', '']) {
    assert.equal(needsJump(link), false, link);
  }
  assert.deepEqual(asked, []);
});

test('отказ сервера виден клиенту, браузер не открывается', async () => {
  for (const [status, code, message] of [
    [422, 'app_link.no_app', 'Эту кнопку убрали. Вернитесь в Telegram и откройте «Подключение» заново'],
    [429, 'auth.rate_limited', 'Слишком много попыток. Попробуйте снова через 5 мин.'],
    [404, 'not_found', 'не найдено: подписка'],
  ]) {
    const { jump, opened } = await start({ answer: { status, body: { error: { code, message } } } });
    await assert.rejects(jump(42, SPOT), (err) => err.status === status && err.code === code && err.message === message);
    assert.deepEqual(opened, []);
  }
});

test('без интернета и при долгом ответе клиент видит понятный текст', async () => {
  const offline = await start({ answer: 'offline' });
  await assert.rejects(offline.jump(42, SPOT), /Нет связи с сервером/);
  assert.deepEqual(offline.opened, []);
  const slow = await start({ answer: 'slow' });
  assert.ok(slow.JUMP_WAIT_MS < 10_000);
  await assert.rejects(slow.jump(42, SPOT), /Сервер долго не отвечает/);
  assert.deepEqual(slow.opened, []);
});

test('если Telegram не открыл браузер, ошибка не остаётся в консоли', async () => {
  const { jump, page } = await start();
  page.Telegram.WebApp.openLink = () => {
    throw Error('WebAppMethodUnsupported');
  };
  await assert.rejects(jump(42, SPOT), /Telegram не открыл браузер/);
});

test('ссылка tg:// открывает Telegram, а не падает в мосте', async () => {
  for (const telegram of ['sdk', 'bridge']) {
    const { page, sent, tg } = await start({ telegram });
    const opened = [];
    if (telegram === 'sdk') {
      page.Telegram.WebApp.openTelegramLink = (url) => opened.push(url);
    }
    tg.openExternal('tg://resolve?domain=help_bot&start=vpn');
    if (telegram === 'sdk') {
      assert.deepEqual(opened, ['https://t.me/help_bot?start=vpn']);
    } else {
      assert.deepEqual(sent, [['web_app_open_tg_link', { path_full: '/help_bot?start=vpn' }]]);
    }
    tg.openExternal('tg://user?id=42');
    assert.equal(page.location.href, 'tg://user?id=42');
  }
});

test('кнопки подключения не отдают схему приложения Telegram напрямую', () => {
  const steps = readFileSync(new URL('./MiniSteps.tsx', import.meta.url), 'utf8');
  assert.ok(!/openExternal\(fillLink/.test(steps));
  assert.match(steps, /openApp\(fillLink\(link, url, brand, happ\), spot\)/);
  assert.match(steps, /openApp\(link, \{ \.\.\.spot, button \}\)/);
  assert.ok(!/openExternal\(button\.url/.test(steps));
});

async function settled() {
  for (let i = 0; i < 5; i += 1) {
    await Promise.resolve();
  }
}

function frozen(at) {
  const real = Date.now;
  const clock = { at, restore: () => (Date.now = real) };
  Date.now = () => clock.at;
  return clock;
}

test('ссылку заранее готовят только в Telegram на iPhone', async () => {
  for (const [options, expected] of [
    [{}, true],
    [{ platform: 'android' }, false],
    [{ platform: 'tdesktop' }, false],
    [{ platform: 'macos' }, false],
    [{ telegram: 'bridge' }, true],
    [{ telegram: 'none' }, false],
  ]) {
    const { readyAhead } = await start(options);
    assert.equal(readyAhead(), expected, JSON.stringify(options));
  }
});

test('заранее полученная ссылка открывается в момент нажатия и только один раз', async () => {
  const { prepare, jumpNow, opened, asked } = await start();
  assert.equal(jumpNow(42, SPOT), false, 'без подготовки — обычный путь');
  await prepare(42, SPOT);
  await prepare(42, SPOT);
  assert.deepEqual(asked, [['/api/client/subscriptions/42/app-link', 'POST', SPOT]], 'свежую ссылку повторно не просят');
  assert.equal(jumpNow(42, { ...SPOT, app: 'incy' }), false, 'ссылка привязана к кнопке');
  assert.equal(jumpNow(42, { ...SPOT, button: 0 }), false);
  assert.equal(jumpNow(7, SPOT), false, 'и к подписке');
  assert.equal(jumpNow(42, SPOT), true);
  assert.deepEqual(opened, [['browser', `https://panel.example/open-app#${TOKEN}`]]);
  assert.equal(jumpNow(42, SPOT), false, 'ссылка одноразовая');
  assert.equal(opened.length, 1);
  await prepare(42, SPOT);
  assert.equal(asked.length, 2, 'после нажатия готовится новая');
});

test('пока одновременно готовится ссылка, второй запрос не уходит', async () => {
  const { prepare, asked } = await start();
  await Promise.all([prepare(42, SPOT), prepare(42, SPOT), prepare(42, SPOT)]);
  assert.equal(asked.length, 1);
});

test('ссылку меняют заранее, почти истёкшую не открывают', async () => {
  const clock = frozen(1_000_000);
  try {
    const { prepare, jumpNow, opened, asked, LINK_LIFE_MS, RENEW_BEFORE_MS, TAP_MARGIN_MS } = await start();
    await prepare(42, SPOT);
    clock.at += LINK_LIFE_MS - RENEW_BEFORE_MS - 1000;
    await prepare(42, SPOT);
    assert.equal(asked.length, 1, 'до замены ещё есть время');
    clock.at += 2000;
    await prepare(42, SPOT);
    assert.equal(asked.length, 2, 'за несколько минут до конца берётся новая');
    clock.at += LINK_LIFE_MS - TAP_MARGIN_MS + 1000;
    assert.equal(jumpNow(42, SPOT), false, 'истекает — нажатие идёт обычным путём');
    assert.deepEqual(opened, []);
  } finally {
    clock.restore();
  }
});

test('пока шаг на экране, ссылка обновляется по таймеру, после ухода таймер снят', async () => {
  const clock = frozen(5_000_000);
  try {
    const { keepReady, ticks, asked, RENEW_EVERY_MS, LINK_LIFE_MS } = await start();
    const stop = keepReady(42, SPOT);
    await settled();
    assert.equal(asked.length, 1, 'ссылку берут сразу');
    assert.deepEqual([...ticks.values()].map(({ ms }) => ms), [RENEW_EVERY_MS]);
    const [{ run }] = [...ticks.values()];
    run();
    await settled();
    assert.equal(asked.length, 1, 'таймер не просит свежую ссылку повторно');
    clock.at += LINK_LIFE_MS;
    run();
    await settled();
    assert.equal(asked.length, 2, 'устаревшую меняет');
    stop();
    assert.equal(ticks.size, 0);
  } finally {
    clock.restore();
  }
});

test('если подготовить ссылку не удалось, нажатие идёт обычным путём', async () => {
  for (const answer of ['offline', { status: 429, body: { error: { code: 'auth.rate_limited', message: 'Слишком много попыток' } } }]) {
    const { prepare, jumpNow, opened } = await start({ answer });
    await prepare(42, SPOT);
    assert.equal(jumpNow(42, SPOT), false, JSON.stringify(answer));
    assert.deepEqual(opened, []);
  }
});

test('если Telegram не открыл заранее полученную ссылку, клиент видит ошибку', async () => {
  const { prepare, jumpNow, page } = await start();
  await prepare(42, SPOT);
  page.Telegram.WebApp.openLink = () => {
    throw Error('WebAppMethodUnsupported');
  };
  assert.throws(() => jumpNow(42, SPOT), /Telegram не открыл браузер/);
});
