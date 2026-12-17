import { test } from 'node:test';
import assert from 'node:assert/strict';
import { askedWay, keepWay, keptWay } from './loginWay.ts';

const KEY = 'sn.cabinet.way';

function tab() {
  const data = new Map();
  globalThis.window = {
    sessionStorage: {
      getItem: (key) => data.get(key) ?? null,
      setItem: (key, value) => data.set(key, value),
      removeItem: (key) => data.delete(key),
    },
  };
  return data;
}

test('после входа возвращаемся на продление из письма', () => {
  assert.equal(askedWay('/cabinet/pay', '?ask=renew&sub=41'), '/cabinet/pay?ask=renew&sub=41');
  assert.equal(askedWay('/cabinet/pay', '?tariff=2&period=21&ask=new'), '/cabinet/pay?tariff=2&period=21&ask=new');
});

test('после входа возвращаемся на тариф и срок, выбранные на лендинге', () => {
  assert.equal(askedWay('/cabinet/pay', '?tariff=2&period=21'), '/cabinet/pay?tariff=2&period=21');
  assert.equal(askedWay('/cabinet/pay', '?tariff=2'), '/cabinet/pay?tariff=2');
  assert.equal(askedWay('/cabinet/pay', '?tariff=2&period=21&ref=DEMO2026&utm_source=demo'), '/cabinet/pay?tariff=2&period=21&ref=DEMO2026&utm_source=demo');
});

test('без выбранного тарифа адрес после входа прежний', () => {
  for (const [path, search] of [
    ['/cabinet', ''],
    ['/cabinet/pay', ''],
    ['/cabinet/pay', '?sub=41'],
    ['/cabinet/pay', '?period=21'],
    ['/cabinet/pay', '?ref=DEMO2026&utm_source=demo'],
    ['/cabinet/help/7', ''],
    ['/cabinet/login', '?oauth=google'],
  ]) {
    assert.equal(askedWay(path, search), null, `${path}${search}`);
  }
});

test('запоминается только адрес внутри кабинета', () => {
  for (const [path, search] of [
    ['/cabinet', '?tariff=2&period=21'],
    ['/cabinetx/pay', '?tariff=2'],
    ['/pay/7', '?tariff=2'],
    ['/admin/pay', '?ask=renew'],
    ['/cabinet//example.com', '?tariff=2'],
    ['/cabinet/pay//x', '?tariff=2'],
    ['/cabinet/\\example.com', '?tariff=2'],
    ['/cabinet/../admin', '?tariff=2'],
    ['/cabinet/./pay', '?tariff=2'],
    ['/cabinet/login', '?tariff=2&period=21'],
    ['/cabinet/security', '?oauth=google&tariff=2'],
  ]) {
    assert.equal(askedWay(path, search), null, `${path}${search}`);
  }
});

test('служебные метки Clerk в адрес после входа не попадают', () => {
  assert.equal(askedWay('/cabinet/pay', '?ask=renew&sub=41&__clerk_db_jwt=demo&__clerk_status=verified'), '/cabinet/pay?ask=renew&sub=41');
  assert.equal(askedWay('/cabinet/pay', '?__clerk_db_jwt=demo'), null);
  assert.equal(askedWay('/cabinet/pay', '?tariff=2&period=21&__clerk_db_jwt=demo'), '/cabinet/pay?tariff=2&period=21');
});

test('адрес лежит в хранилище вкладки, пока его не сотрут', () => {
  const data = tab();
  assert.equal(keptWay(), null);
  keepWay('/cabinet/pay?ask=renew&sub=41');
  assert.equal(keptWay(), '/cabinet/pay?ask=renew&sub=41');
  keepWay('/cabinet/pay?tariff=2&period=21');
  assert.equal(keptWay(), '/cabinet/pay?tariff=2&period=21');
  keepWay(null);
  assert.equal(keptWay(), null);
  assert.equal(data.has(KEY), false);
});

test('чужой адрес из хранилища вкладки не берётся', () => {
  const data = tab();
  for (const way of ['//example.com/cabinet/pay?tariff=2', 'https://example.com/cabinet/pay?tariff=2', '/admin?tariff=2', '/cabinet/pay', '/cabinet//example.com?tariff=2', '/cabinet/login?oauth=google', '?tariff=2']) {
    data.set(KEY, way);
    assert.equal(keptWay(), null, way);
  }
});

test('без хранилища браузера вход работает как раньше', () => {
  const closed = () => {
    throw new Error('закрыто');
  };
  globalThis.window = { sessionStorage: { getItem: closed, setItem: closed, removeItem: closed } };
  assert.doesNotThrow(() => keepWay('/cabinet/pay?ask=renew&sub=41'));
  assert.doesNotThrow(() => keepWay(null));
  assert.equal(keptWay(), null);
});
