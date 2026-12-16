import { test } from 'node:test';
import assert from 'node:assert/strict';
import { botName, holder, lacking, lackingLine, reachable, readKept, stateLine } from './remote.ts';

const shop = { id: 1, username: 'shop_bot', name: null, primary: true };
const spare = { id: 2, username: 'spare_bot', name: 'Запасной', primary: false };
const fresh = { id: 3, username: null, name: 'Новый', primary: false };

test('бот называется по имени в Telegram, а без него по названию из панели', () => {
  assert.equal(botName(shop), '@shop_bot');
  assert.equal(botName(fresh), '«Новый»');
  assert.equal(botName({ ...fresh, name: null }), 'основной бот');
  assert.deepEqual(reachable([shop, spare, fresh]), [shop, spare]);
});

test('видно, у каких ботов нет видео из Telegram', () => {
  const image = { telegram: true, bots: [2] };
  assert.deepEqual(lacking(image, [shop, spare]), [shop]);
  assert.equal(holder(image, [shop, spare]), spare);
  assert.deepEqual(lacking({ telegram: true, bots: [1, 2] }, [shop, spare]), []);
  assert.deepEqual(lacking({ telegram: false, bots: [] }, [shop, spare]), []);
  assert.deepEqual(lacking(null, [shop]), []);
  assert.equal(holder(null, [shop]), null);
});

test('нехватка видео объясняется по-разному для рассылки и для правила', () => {
  assert.equal(lackingLine([spare], false), 'Доступ к файлам у каждого бота свой. Пока видео нет у @spare_bot, рассылка не начнётся.');
  assert.equal(lackingLine([spare], true), 'Доступ к файлам у каждого бота свой. Пока видео нет у @spare_bot, через него уйдёт только текст с кнопками.');
  assert.match(lackingLine([shop, spare, fresh], true), /нет у @shop_bot, @spare_bot и «Новый», через них уйдёт/);
  assert.match(lackingLine([{ ...shop, username: null }], false), /нет у основного бота, рассылка/);
});

test('строка ожидания объясняет, что сделать дальше', () => {
  assert.equal(stateLine('waiting', null).tone, 'plain');
  assert.match(stateLine('opened', null).text, /^Бот ждёт ролик/);
  assert.match(stateLine('opened', 'file').text, /как видео$/);
  assert.match(stateLine('opened', 'gif').text, /«Загрузить файл»/);
  assert.match(stateLine('opened', 'other').text, /то же видео$/);
  assert.equal(stateLine('expired', 'file').tone, 'bad');
  assert.match(stateLine('expired', null).text, /^Ссылка устарела/);
});

test('незаконченный запрос переживает перезагрузку страницы, чужое и старое отбрасывается', () => {
  const asked = { id: 'a1', bot: shop, link: 'https://t.me/shop_bot?start=bvideo_1', expires_at: '2026-12-16T12:00:00Z' };
  const now = Date.parse('2026-12-16T11:00:00Z');
  assert.deepEqual(readKept(JSON.stringify({ asked, image: null }), now), { asked, image: null });
  assert.deepEqual(readKept(JSON.stringify({ asked, image: 7 }), now), { asked, image: 7 });
  assert.deepEqual(readKept(JSON.stringify({ asked, image: 7 }), Date.parse('2026-12-16T20:00:00Z')), { asked, image: 7 });
  assert.equal(readKept(JSON.stringify({ asked, image: 7 }), Date.parse('2026-12-17T01:00:00Z')), null);
  assert.equal(readKept(JSON.stringify({ asked: { ...asked, link: 'javascript:alert(1)' }, image: null }), now), null);
  assert.equal(readKept(JSON.stringify({ asked: { ...asked, bot: null }, image: null }), now), null);
  assert.equal(readKept('{', now), null);
  assert.equal(readKept(null, now), null);
});
