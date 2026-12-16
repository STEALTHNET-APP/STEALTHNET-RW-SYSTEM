import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  codeFor,
  discountText,
  firstSum,
  hasCode,
  lastDay,
  placeProblem,
  promoBody,
  readSum,
  strayPlace,
  subjectSample,
  sumInput,
  sumText,
  swapLine,
  textSample,
  withLine,
  withoutLine,
} from './promo.ts';

const promo = { percent: 20, days: 7, repeat_days: 90 };
const rub = (units) => ({ minor: units * 100, currency: 'RUB' });
const usd = (cents) => ({ minor: cents, currency: 'USD' });
const now = new Date(2026, 11, 10, 15, 30);
const RU = 'Ваш промокод: {promo} — скидка {discount}, действует {until}.';
const EN = 'Your promo code: {promo} — {discount} off, valid {until}.';

test('код встаёт на место подстановки и копируется нажатием', () => {
  assert.equal(textSample('Скидка {discount}: {promo}, {until}', promo, 'ru', now), 'Скидка 20%: <code>SALE-ПРИМЕР</code>, до 17 декабря');
  assert.equal(textSample('<b>{promo}</b> valid {until}', promo, 'en', now), '<b><code>SALE-EXAMPLE</code></b> valid until December 17');
  assert.equal(subjectSample('Скидка {discount} {until}', promo, 'ru', now), 'Скидка 20% до 17 декабря');
});

test('без подстановки строка с кодом добавляется в конец', () => {
  assert.equal(
    textSample('Возвращайтесь ', promo, 'ru', now),
    'Возвращайтесь\n\nВаш промокод: <code>SALE-ПРИМЕР</code> — скидка 20%, действует до 17 декабря.',
  );
  assert.equal(textSample('Come back', promo, 'en', now), 'Come back\n\nYour promo code: <code>SALE-EXAMPLE</code> — 20% off, valid until December 17.');
  assert.equal(textSample('  ', promo, 'ru', now), '  ');
});

test('внутри моноширинного текста и адреса ссылки код без своей разметки', () => {
  assert.equal(textSample('<code>{promo}</code>', promo, 'ru', now), '<code>SALE-ПРИМЕР</code>');
  assert.equal(textSample('<pre>{promo}</pre> {promo}', promo, 'ru', now), '<pre>SALE-ПРИМЕР</pre> <code>SALE-ПРИМЕР</code>');
  assert.match(textSample('<a href="https://example.com/?p={promo}">тут</a>', promo, 'ru', now), /^<a href="https:\/\/example\.com\/\?p=SALE-ПРИМЕР">тут<\/a>\n\nВаш промокод/);
  assert.equal(textSample('{promo} {имя} {code}', promo, 'ru', now), '<code>SALE-ПРИМЕР</code> {имя} {code}');
});

test('скидка суммой в примере на языке сообщения', () => {
  const sum = { ...promo, amount: rub(1500) };
  assert.equal(textSample('Скидка {discount}: {promo}', sum, 'ru', now), 'Скидка 1 500 ₽: <code>SALE-ПРИМЕР</code>');
  assert.equal(subjectSample('{discount} off', sum, 'en', now), '₽1,500 off');
  assert.equal(
    textSample('Возвращайтесь', { ...promo, amount: rub(100) }, 'ru', now),
    'Возвращайтесь\n\nВаш промокод: <code>SALE-ПРИМЕР</code> — скидка 100 ₽, действует до 17 декабря.',
  );
  assert.equal(
    textSample('Come back', { ...promo, amount: usd(150) }, 'en', now),
    'Come back\n\nYour promo code: <code>SALE-EXAMPLE</code> — $1.50 off, valid until December 17.',
  );
  assert.equal(discountText({ ...promo, amount: null }), '20%');
  assert.equal(discountText({ ...promo, amount: usd(500) }), '$5');
});

test('сумма показывается так же, как на сервере', () => {
  assert.equal(sumText(rub(100)), '100 ₽');
  assert.equal(sumText(rub(1_000_000), 'ru'), '1 000 000 ₽');
  assert.equal(sumText(rub(1_000_000), 'en'), '₽1,000,000');
  assert.equal(sumText(usd(500)), '$5');
  assert.equal(sumText(usd(5)), '$0.05');
  assert.equal(sumText(usd(123_450), 'ru'), '$1 234.50');
  assert.equal(sumText(usd(123_450), 'en'), '$1,234.50');
});

test('сумма читается из поля в валюте сервиса', () => {
  assert.deepEqual(readSum('100', 'RUB', 1_000_000), rub(100));
  assert.deepEqual(readSum(' 1 500 ', 'RUB', 1_000_000), rub(1500));
  assert.deepEqual(readSum('1,5', 'USD', 1_000_000), usd(150));
  assert.deepEqual(readSum('0.05', 'USD', 1_000_000), usd(5));
  assert.deepEqual(readSum('1000000', 'RUB', 1_000_000), rub(1_000_000));
  for (const raw of ['', '0', '-5', '100,50', '100.5', '1000001', 'сто', '1e3']) {
    assert.equal(readSum(raw, 'RUB', 1_000_000), null, raw);
  }
  for (const raw of ['', '0', '0.00', '-5', '1.234', '1.', '1000000.01', '1,2,3', 'five']) {
    assert.equal(readSum(raw, 'USD', 1_000_000), null, raw);
  }
});

test('в поле стоит сохранённая сумма, а чужая валюта просит новую', () => {
  assert.equal(firstSum(null, 'RUB'), '100');
  assert.equal(firstSum(undefined, 'USD'), '1');
  assert.equal(firstSum(rub(250), 'RUB'), '250');
  assert.equal(firstSum(usd(150), 'USD'), '1.50');
  assert.equal(firstSum(rub(250), 'USD'), '');
  assert.equal(sumInput(usd(500)), '5');
  for (const saved of [rub(250), usd(150), usd(5)]) {
    assert.deepEqual(readSum(firstSum(saved, saved.currency), saved.currency, 1_000_000), saved);
  }
});

test('настройки без суммы уходят в прежнем виде', () => {
  assert.equal(JSON.stringify(promoBody({ amount: null, ...promo })), '{"percent":20,"days":7,"repeat_days":90}');
  assert.equal(
    JSON.stringify(promoBody({ amount: { currency: 'RUB', minor: 10_000 }, ...promo })),
    '{"percent":20,"days":7,"repeat_days":90,"amount":{"minor":10000,"currency":"RUB"}}',
  );
  assert.equal(promoBody(null), null);
});

test('строка с промокодом встаёт в текст и убирается без следа', () => {
  assert.equal(withLine('Возвращайтесь', 'ru'), `Возвращайтесь\n\n${RU}`);
  assert.equal(withLine('Come back  \n', 'en'), `Come back\n\n${EN}`);
  assert.equal(withLine('', 'ru'), RU);
  for (const text of ['Возвращайтесь', 'Первый абзац\n\nВторой абзац', '<b>Скидка</b>', '']) {
    for (const lang of ['ru', 'en']) {
      const shown = withLine(text, lang);
      assert.ok(hasCode(shown));
      assert.equal(withLine(shown, lang), shown);
      assert.equal(withoutLine(shown, lang), text);
    }
  }
});

test('вставленная строка даёт клиенту то же, что строка в конце', () => {
  for (const lang of ['ru', 'en']) {
    for (const shown of [promo, { ...promo, amount: rub(100) }]) {
      assert.equal(textSample(withLine('Текст', lang), shown, lang, now), textSample('Текст', shown, lang, now));
    }
  }
});

test('переставленная строка убирается вместе со своим отступом', () => {
  assert.equal(withoutLine(`${RU}\n\nВозвращайтесь`, 'ru'), 'Возвращайтесь');
  assert.equal(withoutLine(`Первый\n\n${RU}\n\nВторой`, 'ru'), 'Первый\n\nВторой');
  assert.equal(withoutLine(`Первый\n${RU}\nВторой`, 'ru'), 'Первый\nВторой');
  assert.equal(withoutLine(`Привет! ${RU} Ждём`, 'ru'), 'Привет! Ждём');
  assert.equal(withoutLine(`${RU}\n\n${RU}`, 'ru'), '');
});

test('переписанная строка и чужой язык остаются', () => {
  for (const text of ['Держите {promo}: скидка {discount}', `<b>${RU}</b>`, `«${RU}»`, EN, `Код — ${RU.replace('Ваш', 'Твой')}`]) {
    assert.equal(withoutLine(text, 'ru'), text);
  }
  assert.equal(withoutLine(`<b>${RU}</b>\n\n${RU}`, 'ru'), `<b>${RU}</b>`);
  assert.equal(withLine('Держите {promo}', 'ru'), 'Держите {promo}');
});

test('код в адресе ссылки не считается местом в тексте', () => {
  const link = '<a href="https://example.com/?p={promo}">тут</a>';
  assert.equal(hasCode(link), false);
  assert.equal(withLine(link, 'ru'), `${link}\n\n${RU}`);
  assert.equal(hasCode('<code>{promo}</code>'), true);
  assert.equal(hasCode('Скидка {discount}'), false);
});

test('код по кнопке не слипается с соседними словами', () => {
  const put = (marked) => {
    const start = marked.indexOf('|');
    const end = marked.lastIndexOf('|');
    const text = marked.replaceAll('|', '');
    const stop = end > start ? end - 1 : start;
    return text.slice(0, start) + codeFor(text, start, stop) + text.slice(stop);
  };
  assert.equal(put('Ждём| вас'), 'Ждём {promo} вас');
  assert.equal(put('Ждём |вас'), 'Ждём {promo} вас');
  assert.equal(put('|Ждём'), '{promo} Ждём');
  assert.equal(put('Ждём|'), 'Ждём {promo}');
  assert.equal(put('|'), '{promo}');
  assert.equal(put('Код: |.'), 'Код: {promo}.');
  assert.equal(put('Код «|»'), 'Код «{promo}»');
  assert.equal(put('<b>|</b>'), '<b>{promo}</b>');
  assert.equal(put('<b>Код</b>|, ждём'), '<b>Код</b> {promo}, ждём');
  assert.equal(put('Первая\n|\nТретья'), 'Первая\n{promo}\nТретья');
  assert.equal(put('Вот |код| для вас'), 'Вот {promo} для вас');
});

test('подстановка без промокода находится в любом из текстов', () => {
  assert.equal(strayPlace('Привет', 'Скидка {discount}'), '{discount}');
  assert.equal(strayPlace('Привет', '{имя}'), null);
});

test('последний день считается через конец месяца', () => {
  assert.equal(lastDay(30, 'ru', now), '9 января');
  assert.equal(lastDay(1, 'en', now), 'December 11');
});

const own = (once, days) => ({ percent: 15, days, repeat_days: 90, personal: { once } });

test('личная скидка показана в просмотре без кода, строкой в конце или на своём месте', () => {
  assert.equal(
    textSample('Возвращайтесь', own(true, 7), 'ru', now),
    'Возвращайтесь\n\nУ вас личная скидка 15% на одну оплату подписки, действует до 17 декабря. Она применится сама.',
  );
  assert.equal(textSample('Возвращайтесь', own(false, 0), 'ru', now), 'Возвращайтесь\n\nУ вас личная скидка 15% на все оплаты подписки. Она применится сама.');
  assert.equal(
    textSample('Come back', own(false, 7), 'en', now),
    'Come back\n\nYou have a personal discount of 15% on every subscription payment, valid until December 17. It applies automatically.',
  );
  assert.equal(
    textSample('Come back', own(true, 0), 'en', now),
    'Come back\n\nYou have a personal discount of 15% on one subscription payment. It applies automatically.',
  );
  assert.equal(textSample('Скидка <b>{discount}</b> {until}', own(true, 7), 'ru', now), 'Скидка <b>15%</b> до 17 декабря');
  assert.equal(subjectSample('Скидка {discount}', own(true, 0), 'ru', now), 'Скидка 15%');
});

test('вставленная строка о личной скидке совпадает с той, что допишет сервер', () => {
  for (const lang of ['ru', 'en']) {
    for (const shape of [own(true, 7), own(true, 0), own(false, 7), own(false, 0)]) {
      const text = withLine('Текст', lang, shape);
      assert.equal(textSample(text, shape, lang, now), textSample('Текст', shape, lang, now));
      assert.equal(withoutLine(text, lang, shape), 'Текст');
    }
  }
});

test('смена вида скидки переписывает строку на том же месте', () => {
  const code = `Первый\n\n${RU}\n\nВторой`;
  const personal = swapLine(code, 'ru', promo, own(true, 7));
  assert.equal(personal, 'Первый\n\nУ вас личная скидка {discount} на одну оплату подписки, действует {until}. Она применится сама.\n\nВторой');
  assert.equal(swapLine(personal, 'ru', own(true, 7), promo), code);
  const endless = swapLine(personal, 'ru', own(true, 7), own(false, 0));
  assert.equal(endless, 'Первый\n\nУ вас личная скидка {discount} на все оплаты подписки. Она применится сама.\n\nВторой');
  assert.equal(swapLine(endless, 'ru', own(false, 0), null), 'Первый\n\nВторой');
  assert.equal(swapLine('Текст', 'ru', null, null), 'Текст');
  assert.equal(swapLine('Текст', 'ru', null, promo), `Текст\n\n${RU}`);
});

test('готовые правила с промокодом переходят на личную скидку без правки текста', () => {
  const lapsed = 'Давно не виделись! Дарим скидку {discount} на подписку.\n\nВаш промокод: {promo}\nВведите его при оплате, он действует {until}.';
  const idle = 'Напишите в поддержку.\n\nА на следующую оплату дарим скидку {discount}. Промокод {promo} действует {until}.';
  assert.equal(
    swapLine(lapsed, 'ru', promo, own(true, 7)),
    'Давно не виделись! Дарим скидку {discount} на подписку.\n\nСкидка применится сама при оплате, один раз. Действует {until}.',
  );
  assert.equal(swapLine(idle, 'ru', promo, own(false, 0)), 'Напишите в поддержку.\n\nА на следующую оплату дарим скидку {discount}. Скидка применяется сама при каждой оплате.');
  const en = "It's been a while! Here's {discount} off your subscription.\n\nYour promo code: {promo}\nEnter it at checkout, it's valid {until}.";
  const moved = swapLine(en, 'en', promo, own(true, 7));
  assert.equal(moved, "It's been a while! Here's {discount} off your subscription.\n\nThe discount applies automatically at checkout, one time. It's valid {until}.");
  for (const text of [swapLine(lapsed, 'ru', promo, own(true, 0)), swapLine(idle, 'ru', promo, own(true, 0))]) {
    assert.equal(placeProblem(own(true, 0), text), null);
  }
});

test('убранное из текста место не возвращается при смене условий скидки', () => {
  assert.equal(swapLine('Свой текст', 'ru', own(true, 7), own(false, 7)), 'Свой текст');
  assert.equal(swapLine('Свой {discount}', 'ru', promo, own(true, 7)), 'Свой {discount}');
});

test('лишняя подстановка объясняет, что исправить', () => {
  assert.match(placeProblem(null, 'Код {promo}'), /выберите промокод или личную скидку либо уберите \{promo\}/);
  assert.equal(placeProblem(promo, 'Код {promo} {until}'), null);
  assert.match(placeProblem(own(true, 7), 'Код {promo}'), /уберите \{promo\}/);
  assert.equal(placeProblem(own(true, 7), 'Скидка {discount} {until}'), null);
  assert.match(placeProblem(own(true, 0), 'Тема {until}', 'Текст'), /уберите \{until\}/);
});

test('личная скидка уходит на сервер без суммы', () => {
  assert.equal(
    JSON.stringify(promoBody({ ...own(false, 0), amount: rub(100) })),
    '{"percent":15,"days":0,"repeat_days":90,"personal":{"once":false}}',
  );
  assert.equal(JSON.stringify(promoBody({ ...promo, personal: null })), '{"percent":20,"days":7,"repeat_days":90}');
});

test('размер скидки по кнопке встаёт туда, где курсор', () => {
  assert.equal(codeFor('Ждём вас', 4, 4, '{discount}'), ' {discount}');
});
