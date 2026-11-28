import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';
import { JSDOM } from 'jsdom';
import { createServer } from 'vite';
import { createElement, act } from 'react';
import { createRoot } from 'react-dom/client';
import { MemoryRouter } from 'react-router';

let server, history, apiModule, dom;
before(async () => {
  dom = new JSDOM('<!doctype html><html lang="ru"><body></body></html>', { url: 'http://localhost/cabinet/payments' });
  globalThis.window = dom.window;
  globalThis.document = dom.window.document;
  globalThis.localStorage = dom.window.localStorage;
  globalThis.IS_REACT_ACT_ENVIRONMENT = true;
  server = await createServer({
    configFile: false,
    server: { middlewareMode: true, ws: false },
    plugins: [{
      name: 'cabinet-context-fixture',
      enforce: 'pre',
      resolveId(source, importer) {
        if (source === './CabinetApp' && importer?.includes('/cabinet/')) return '\0cabinet-context';
      },
      load(id) {
        if (id === '\0cabinet-context') return `import { createElement } from 'react';
          export const useCabinet = () => ({ me: { balance_enabled: false }, reload: async () => { globalThis.cabinetReloadCount++; } });
          export const Card = ({children, label}) => createElement('section', {'aria-label': label}, children);`;
      },
    }],
  });
  history = await server.ssrLoadModule('/src/cabinet/PaymentHistory.tsx');
  apiModule = await server.ssrLoadModule('/src/lib/api.ts');
});
after(async () => { await server?.close(); dom?.window.close(); });

async function mount(answer) {
  globalThis.cabinetReloadCount = 0;
  apiModule.setAnswer((path, options) => path.startsWith('/api/client/payments?') ? Promise.resolve({ items: [], next: null }) : answer(path, options));
  const host = document.createElement('div');
  document.body.append(host);
  const root = createRoot(host);
  await act(async () => root.render(createElement(MemoryRouter, null, createElement(history.PaymentsHistory))));
  return { host, async close() { await act(async () => root.unmount()); host.remove(); } };
}

function button(host, text) { return [...host.querySelectorAll('button')].find((node) => node.textContent === text); }
async function click(node) { assert.ok(node, 'button exists'); await act(async () => node.click()); }

test('active YooKassa method is loaded from the real API contract without card digits', async () => {
  const calls = [];
  const view = await mount(async (path, options) => {
    calls.push([path, options.method]);
    return { items: [{ id: 41, provider: 'yookassa' }] };
  });
  try {
    assert.deepEqual(calls, [['/api/client/payment-methods', 'GET']]);
    assert.match(view.host.textContent, /YooKassa/);
    assert.ok(button(view.host, 'Отвязать'));
    assert.doesNotMatch(view.host.textContent, /1234|last4|token|Загружаем способы/);
  } finally { await view.close(); }
});

test('no active method gives an explicit empty state and no unlink button', async () => {
  const view = await mount(async () => ({ items: [] }));
  try {
    assert.match(view.host.textContent, /Сохранённых способов оплаты нет/);
    assert.doesNotMatch(view.host.textContent, /YooKassa|Отвязать/);
  } finally { await view.close(); }
});

test('unlink requires confirmation, prevents duplicate requests, and clears the displayed method', async () => {
  let finish;
  let confirms = 0;
  const calls = [];
  const view = await mount((path, options) => {
    calls.push([path, options.method]);
    if (options.method === 'GET') return Promise.resolve({ items: [{ id: 41, provider: 'yookassa' }] });
    return new Promise((resolve) => { finish = resolve; });
  });
  try {
    window.confirm = () => { confirms++; return false; };
    await click(button(view.host, 'Отвязать'));
    assert.equal(confirms, 1);
    assert.equal(calls.length, 1);
    window.confirm = () => { confirms++; return true; };
    const unlink = button(view.host, 'Отвязать');
    await act(async () => { unlink.click(); unlink.click(); });
    assert.equal(confirms, 2);
    assert.deepEqual(calls, [['/api/client/payment-methods', 'GET'], ['/api/client/payment-methods/41', 'DELETE']]);
    assert.equal(button(view.host, 'Отвязываем…').disabled, true);
    await act(async () => finish({ ok: true }));
    assert.equal(globalThis.cabinetReloadCount, 1, 'refresh cached card availability after real revoke');
    assert.match(view.host.textContent, /Сохранённых способов оплаты нет/);
    assert.doesNotMatch(view.host.textContent, /YooKassa|Отвязать/);
  } finally { await view.close(); }
});

test('load failure is not an empty state and can be retried without exposing server details', async () => {
  let attempts = 0;
  const view = await mount(async () => {
    if (++attempts === 1) throw new Error('secret-server-details');
    return { items: [] };
  });
  try {
    assert.match(view.host.querySelector('[role="alert"]')?.textContent ?? '', /Не удалось загрузить способы оплаты/);
    assert.doesNotMatch(view.host.textContent, /Сохранённых способов оплаты нет|secret-server-details|Загружаем способы/);
    await click(button(view.host, 'Повторить'));
    assert.equal(attempts, 2);
    assert.match(view.host.textContent, /Сохранённых способов оплаты нет/);
    assert.equal(view.host.querySelector('[role="alert"]'), null);
  } finally { await view.close(); }
});

test('failed unlink keeps the method, shows a safe error, and allows a confirmed retry', async () => {
  let attempts = 0;
  const view = await mount(async (_path, options) => {
    if (options.method === 'GET') return { items: [{ id: 41, provider: 'yookassa' }] };
    if (++attempts === 1) throw new Error('pm_secret-token');
    return { ok: true };
  });
  try {
    window.confirm = () => true;
    await click(button(view.host, 'Отвязать'));
    assert.match(view.host.querySelector('[role="alert"]')?.textContent ?? '', /Не удалось отвязать способ оплаты/);
    assert.match(view.host.textContent, /YooKassa/);
    assert.doesNotMatch(view.host.textContent, /pm_secret-token/);
    assert.equal(button(view.host, 'Отвязать').disabled, false);
    await click(button(view.host, 'Отвязать'));
    assert.equal(attempts, 2);
    assert.equal(view.host.querySelector('[role="alert"]'), null);
    assert.match(view.host.textContent, /Сохранённых способов оплаты нет/);
  } finally { await view.close(); }
});

test('already revoked method refreshes the list instead of pretending a replacement was unlinked', async () => {
  let loads = 0;
  const calls = [];
  const view = await mount(async (path, options) => {
    calls.push([path, options.method]);
    if (options.method === 'GET') return { items: [{ id: ++loads === 1 ? 41 : 42, provider: 'yookassa' }] };
    throw new apiModule.ApiError(404, 'not_found', 'not found');
  });
  try {
    window.confirm = () => true;
    await click(button(view.host, 'Отвязать'));
    assert.equal(loads, 2);
    assert.equal(view.host.querySelector('[role="alert"]'), null);
    assert.match(view.host.textContent, /YooKassa/);
    assert.deepEqual(calls, [['/api/client/payment-methods', 'GET'], ['/api/client/payment-methods/41', 'DELETE'], ['/api/client/payment-methods', 'GET']]);
  } finally { await view.close(); }
});

test('payment history shows loading without inventing a saved method', async () => {
  const view = await mount(() => new Promise(() => {}));
  try {
    assert.match(view.host.textContent, /Загружаем способы оплаты/);
    assert.doesNotMatch(view.host.textContent, /ЮKassa|ЮKасса|YooKassa|Отвязать|1234/);
  } finally { await view.close(); }
});
