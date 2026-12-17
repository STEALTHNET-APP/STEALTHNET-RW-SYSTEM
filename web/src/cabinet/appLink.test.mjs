import { test } from 'node:test';
import assert from 'node:assert/strict';
import { HAPP_ADD, fillLink, isWebLink, stepLink } from './appLink.ts';

const url = 'https://sub.example.com/s/9f3c4a7e21';
const sealed = 'happ://crypt4/QUJD+/0=';

test('кнопка Happ берёт зашифрованную ссылку от панели, если она пришла', () => {
  assert.equal(fillLink(HAPP_ADD, url, 'Сервис', sealed), sealed);
  assert.equal(fillLink(` ${HAPP_ADD} `, url, 'Сервис', sealed), sealed);
});

test('без зашифрованной ссылки кнопка Happ открывает обычную, как раньше', () => {
  assert.equal(fillLink(HAPP_ADD, url, 'Сервис'), `happ://add/${url}`);
  assert.equal(fillLink(HAPP_ADD, url, 'Сервис', null), `happ://add/${url}`);
  assert.equal(fillLink(HAPP_ADD, url, 'Сервис', ''), `happ://add/${url}`);
});

test('другие приложения и ссылки получают обычную ссылку подписки', () => {
  assert.equal(fillLink('hiddify://import/{url}#{name}', url, 'Мой VPN', sealed), `hiddify://import/${url}#${encodeURIComponent('Мой VPN')}`);
  assert.equal(fillLink('happ://add/{url}?x=1', url, 'b', sealed), `happ://add/${url}?x=1`);
  assert.equal(fillLink('incy://add/{url}', url, 'b', sealed), `incy://add/${url}`);
  assert.equal(isWebLink(fillLink('https://example.com/add?u={url}', url, 'b', sealed)), true);
  assert.equal(isWebLink(sealed), false);
});

test('кнопка шага получает ссылку подписки, а без неё неактивна', () => {
  assert.equal(stepLink('incy://import/{url}', url, 'Сервис'), `incy://import/${url}`);
  assert.equal(stepLink('https://example.com/open?u={url}', url, 'Сервис', sealed), `https://example.com/open?u=${url}`);
  assert.equal(stepLink('incy://import/{url}', null, 'Сервис'), null);
  assert.equal(stepLink('https://example.com/open?u={url}', null, 'Сервис'), null);
  assert.equal(stepLink('https://example.com/{name}', null, 'VPN'), 'https://example.com/VPN');
  assert.equal(stepLink('https://example.com/guide', null, 'VPN'), 'https://example.com/guide');
});
