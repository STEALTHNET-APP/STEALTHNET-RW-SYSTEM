import { test } from 'node:test';
import assert from 'node:assert/strict';
import { pickApp } from './pick.ts';

const app = (id, name = id, link = `${id}://add/x`) => ({ id, name, icon: null, link, opens: true, install: [] });
const APPS = {
  ios: [app('happ', 'Happ'), app('my-app', 'Моё приложение')],
  android: [app('happ', 'Happ', 'happ://android')],
  windows: [app('hiddify', 'Hiddify')],
};

test('приложение ищется по коду и названию без учёта регистра', () => {
  for (const wanted of ['happ', 'HAPP', ' Happ ']) {
    const picked = pickApp(APPS, wanted, null, 'ios');
    assert.equal(picked.app.id, 'happ', wanted);
    assert.equal(picked.here, true);
  }
  assert.equal(pickApp(APPS, 'моё ПРИЛОЖЕНИЕ', null, 'ios').app.id, 'my-app');
});

test('сначала берётся устройство клиента, потом подсказка кнопки', () => {
  assert.equal(pickApp(APPS, 'happ', 'ios', 'android').app.link, 'happ://android');
  const away = pickApp(APPS, 'happ', 'android', 'windows');
  assert.equal(away.app.link, 'happ://android');
  assert.equal(away.here, false);
  assert.deepEqual(away.list.map((item) => item.id), ['hiddify']);
  assert.equal(pickApp(APPS, 'happ', 'нет такой', 'windows').app.link, 'happ://add/x');
});

test('незнакомое приложение открывает список для устройства', () => {
  for (const wanted of ['unknown', '', null, 'javascript:alert(1)']) {
    const picked = pickApp(APPS, wanted, 'ios', 'ios');
    assert.equal(picked.app, null);
    assert.deepEqual(picked.list.map((item) => item.id), ['happ', 'my-app']);
    assert.equal(picked.platform, 'ios');
  }
});

test('для устройства без приложений показываются все, без повторов', () => {
  const picked = pickApp({ ...APPS, macos: [app('hiddify', 'Hiddify')] }, 'unknown', null, 'linux');
  assert.equal(picked.platform, null);
  assert.deepEqual(picked.list.map((item) => item.link), ['happ://add/x', 'my-app://add/x', 'happ://android', 'hiddify://add/x']);
  assert.deepEqual(pickApp({}, 'happ', null, 'ios'), { app: null, here: false, list: [], platform: null });
});
