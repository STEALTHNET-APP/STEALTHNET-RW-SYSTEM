import assert from 'node:assert/strict';
import { test } from 'node:test';
import { fieldProblem, groupsOf, linkChoice, linkProblem, lostNames, normalizeLink, originalPicture, pagePath, sameValues, sentFields, summaryOf, unsavedValues, withValue } from './fields.ts';

const title = { id: 'text:hero.title', kind: 'text', key: 'hero.title', name: 'Заголовок', original: 'Было' };
const button = { id: 'text:hero.button', kind: 'text', key: 'hero.button', name: 'Кнопка', original: 'Войти' };
const link = { id: 'link:hero.button', kind: 'link', key: 'hero.button', name: 'Кнопка', original: '/cabinet' };
const image = { id: 'image:hero.image', kind: 'image', key: 'hero.image', name: 'Картинка', original: 'images/a.svg' };
const block = { key: 'hero', name: 'Первый экран', page: 'index.html', group: 0, tariffs: [], fields: [title, button, link, image] };
const limits = { text: 10, link: 30, image_bytes: 100 };

test('текст кнопки и её ссылка стоят вместе', () => {
  assert.deepEqual(groupsOf(block).map((group) => [group.key, !!group.text, !!group.link, !!group.image]), [
    ['hero.title', true, false, false],
    ['hero.button', true, true, false],
    ['hero.image', false, false, true],
  ]);
});

test('значение из архива не хранится как правка', () => {
  const draft = withValue({}, title, 'Стало');
  assert.deepEqual(draft, { 'text:hero.title': 'Стало' });
  assert.deepEqual(withValue(draft, title, 'Было'), {});
  assert.deepEqual(withValue(draft, title, null), {});
  assert.equal(sameValues({ a: '1' }, { a: '1' }), true);
  assert.equal(sameValues({ a: '1' }, { b: '1' }), false);
  assert.deepEqual(unsavedValues({ a: '1', b: '2' }, { a: '1', b: '3' }), { b: '2' });
});

test('ссылки как на сервере', () => {
  for (const good of ['/cabinet/pay', '/buy', '#faq', 'https://example.com/a', 'tg://resolve?domain=x', 'mailto:help@example.com']) {
    assert.equal(linkProblem(good, 500), null, good);
  }
  for (const bad of ['', 'http://example.com', '//example.com', 'javascript:alert(1)', 'https://', 'https://a b', '/\\example.com']) {
    assert.ok(linkProblem(bad, 500), bad);
  }
  assert.equal(normalizeLink(' t.me/example '), 'https://t.me/example');
  assert.equal(linkChoice('/cabinet/pay'), '/cabinet/pay');
  assert.equal(linkChoice('/buy'), 'own');
});

test('длина и пустая ссылка видны до сохранения', () => {
  assert.equal(fieldProblem(title, {}, limits), null);
  assert.match(fieldProblem(title, { [title.id]: 'а'.repeat(11) }, limits), /10/);
  assert.match(fieldProblem(link, { [link.id]: '' }, limits), /Укажите/);
});

test('в превью уходят только тронутые поля', () => {
  const touched = new Set([title.id, image.id]);
  assert.deepEqual(sentFields(block.fields, touched, { [title.id]: 'Стало', [image.id]: 'aa.png' }, '/i/'), [
    { kind: 'text', key: 'hero.title', value: 'Стало' },
    { kind: 'image', key: 'hero.image', value: '/i/aa.png' },
  ]);
  assert.equal(sentFields(block.fields, touched, {}, '/i/')[1].value, 'images/a.svg');
});

test('картинка из архива и адрес страницы', () => {
  assert.equal(originalPicture('/p/v/', 'blog/index.html', 'a.png'), '/p/v/blog/a.png');
  assert.equal(originalPicture('/p/v/', 'index.html', '/img/a.png'), '/p/v/img/a.png');
  assert.equal(originalPicture('/p/v/', 'index.html', ''), null);
  assert.equal(pagePath('index.html'), '');
  assert.equal(pagePath('blog/о нас.html'), `blog/${encodeURIComponent('о нас.html')}`);
});

test('подпись блока и пропавшие поля', () => {
  assert.equal(summaryOf(block, { [title.id]: 'Новый\nзаголовок' }), 'Новый заголовок');
  assert.equal(summaryOf({ ...block, name: 'Было' }, {}), 'Войти');
  assert.equal(lostNames([{ id: 'text:hero.old', value: 'x' }, { id: 'link:a', value: 'y' }]), 'hero.old, a');
});
