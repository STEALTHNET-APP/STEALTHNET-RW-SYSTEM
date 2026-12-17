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

test('после входа возвращаемся только на адрес с ответом «Продлить или новая»', () => {
  assert.equal(askedWay('/cabinet/pay', '?ask=renew&sub=41'), '/cabinet/pay?ask=renew&sub=41');
  assert.equal(askedWay('/cabinet/pay', '?tariff=2&period=21&ask=new'), '/cabinet/pay?tariff=2&period=21&ask=new');
  for (const [path, search] of [
    ['/cabinet', ''],
    ['/cabinet/pay', ''],
    ['/cabinet/pay', '?tariff=2&period=21'],
    ['/cabinet/pay', '?sub=41'],
    ['/cabinet/help/7', ''],
    ['/cabinet/login', '?oauth=google'],
  ]) {
    assert.equal(askedWay(path, search), null, `${path}${search}`);
  }
});

test('служебные метки Clerk в адрес после входа не попадают', () => {
  assert.equal(askedWay('/cabinet/pay', '?ask=renew&sub=41&__clerk_db_jwt=demo&__clerk_status=verified'), '/cabinet/pay?ask=renew&sub=41');
  assert.equal(askedWay('/cabinet/pay', '?__clerk_db_jwt=demo'), null);
});

test('адрес лежит в хранилище вкладки, пока его не сотрут', () => {
  const data = tab();
  assert.equal(keptWay(), null);
  keepWay('/cabinet/pay?ask=renew&sub=41');
  assert.equal(keptWay(), '/cabinet/pay?ask=renew&sub=41');
  keepWay(null);
  assert.equal(keptWay(), null);
  assert.equal(data.has(KEY), false);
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
