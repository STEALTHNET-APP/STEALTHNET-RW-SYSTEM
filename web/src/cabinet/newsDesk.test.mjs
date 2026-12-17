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

const { bellCount, cardFits, newsDesk, splitNews } = await import('./newsDesk.ts');

const card = (id) => ({ id, at: '2026-12-16T10:00:00Z', text: 'Новость', image: null, buttons: [], unread: true });

function desk() {
  const shown = [];
  return { shown, last: () => shown.at(-1), ...newsDesk((news) => shown.push(news)) };
}

function later() {
  let done;
  let fail;
  const answer = new Promise((resolve, reject) => {
    done = resolve;
    fail = reject;
  });
  return { answer, done, fail };
}

test('первая короткая строка становится заголовком', () => {
  assert.deepEqual(splitNews('<b>Новые серверы</b>\n\nПодключили <i>два</i> сервера.\nОбновите подписку.\n'), {
    title: '<b>Новые серверы</b>',
    body: 'Подключили <i>два</i> сервера.\nОбновите подписку.',
  });
  assert.deepEqual(splitNews('\n Скидка 20% \nДо воскресенья'), { title: 'Скидка 20%', body: 'До воскресенья' });
  assert.deepEqual(splitNews('<b>Новые серверы\nПодробности</b> в канале'), { title: '<b>Новые серверы</b>', body: '<b>Подробности</b> в канале' });
});

test('одна короткая строка целиком заголовок, а длинная остаётся текстом', () => {
  assert.deepEqual(splitNews('Новые серверы'), { title: 'Новые серверы', body: null });
  const sentence = 'Мы подключили новые серверы, обновите подписку в приложении и пользуйтесь';
  assert.deepEqual(splitNews(`${sentence} `), { title: null, body: sentence });
  const long = `${'Очень длинное предложение. '.repeat(6).trim()}\nИ ещё строка`;
  assert.deepEqual(splitNews(long), { title: null, body: long });
  assert.deepEqual(splitNews(' \n '), { title: null, body: null });
});

test('знаки разметки в тексте не теряются и не становятся тегами', () => {
  assert.deepEqual(splitNews('1 &lt; 2 &amp; 3\n<a href="https://example.com/?a=1&amp;b=2">Ссылка</a>'), {
    title: '1 &lt; 2 &amp; 3',
    body: '<a href="https://example.com/?a=1&amp;b=2">Ссылка</a>',
  });
});

test('карточки нет при оплате, в уведомлениях и в открытом обращении', () => {
  for (const path of ['/cabinet', '/cabinet/', '/cabinet/devices', '/cabinet/payments', '/cabinet/help', '/cabinet/help/faq', '/cabinet/security']) {
    assert.equal(cardFits(path), true, path);
  }
  for (const path of ['/cabinet/pay', '/cabinet/pay/', '/cabinet/topup', '/cabinet/addons', '/cabinet/news', '/cabinet/help/12']) {
    assert.equal(cardFits(path), false, path);
  }
});

test('число на колокольчике не длиннее двух знаков', () => {
  assert.deepEqual([0, -1, 1, 9, 10, 250].map(bellCount), [null, null, '1', '9', '9+', '9+']);
});

test('закрытая карточка не возвращается, даже если ответ был старый', async () => {
  const news = desk();
  news.put({ unread: 2, card: card(7) });
  const poll = later();
  const asked = news.ask(() => poll.answer);
  const closing = later();
  const dropped = news.drop(7, () => closing.answer);
  assert.deepEqual(news.last(), { unread: 1, card: null });
  poll.done({ unread: 2, card: card(7) });
  await asked;
  assert.deepEqual(news.last(), { unread: 1, card: null });

  await news.ask(async () => ({ unread: 2, card: card(7) }));
  assert.deepEqual(news.last(), { unread: 2, card: null });
  closing.done({ unread: 1 });
  await dropped;
  assert.equal(news.last().card, null);
  await news.ask(async () => ({ unread: 1, card: card(6) }));
  assert.equal(news.last().card.id, 6);
});

test('после ответа сервера число непрочитанных точное', async () => {
  const news = desk();
  news.put({ unread: 5, card: card(7) });
  await news.drop(7, async () => ({ unread: 3 }));
  assert.deepEqual(news.last(), { unread: 3, card: null });
  await news.drop(8, async () => {
    throw new Error('нет связи');
  });
  assert.deepEqual(news.last(), { unread: 3, card: null });
});

test('сбой опроса ничего не меняет, а выключенный показ убирает всё', async () => {
  const news = desk();
  news.put({ unread: 1, card: card(1) });
  await news.ask(async () => {
    throw new Error('нет связи');
  });
  assert.equal(news.last().card.id, 1);
  await news.ask(async () => null);
  assert.equal(news.last(), null);
});
