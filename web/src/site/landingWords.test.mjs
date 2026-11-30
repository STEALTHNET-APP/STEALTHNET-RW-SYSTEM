import { test } from 'node:test';
import assert from 'node:assert/strict';
import { englishGap, localizeBlocks, phraseOf, sameWords, untranslated, untranslatedIn, withWords, wordsIn } from './landingWords.ts';

const DICT = { 'Личный кабинет': 'Your account', Поддержка: 'Support' };
const known = (ru) => DICT[ru] ?? null;

test('старый текст строкой читается как русский', () => {
  assert.deepEqual(phraseOf('Свой заголовок'), { ru: 'Свой заголовок', en: null });
  assert.deepEqual(phraseOf({ ru: 'Привет', en: 'Hi' }), { ru: 'Привет', en: 'Hi' });
  assert.deepEqual(phraseOf({ en: 'Hi' }), { ru: null, en: 'Hi' });
  assert.deepEqual(phraseOf(null), { ru: null, en: null });
  assert.deepEqual(phraseOf(undefined), { ru: null, en: null });
  assert.deepEqual(phraseOf({ ru: 5, en: ['x'] }), { ru: null, en: null });
});

test('правка одного языка не трогает другой, без английского остаётся строка', () => {
  assert.deepEqual(withWords('Привет', 'en', 'Hi'), { ru: 'Привет', en: 'Hi' });
  assert.equal(withWords({ ru: 'Привет', en: 'Hi' }, 'en', null), 'Привет');
  assert.deepEqual(withWords({ ru: 'Привет', en: 'Hi' }, 'ru', 'Здравствуйте'), { ru: 'Здравствуйте', en: 'Hi' });
  assert.deepEqual(withWords(undefined, 'en', 'Hi'), { en: 'Hi' });
  assert.equal(withWords({ en: 'Hi' }, 'en', null), null);
  assert.equal(withWords('Привет', 'ru', null), null);
  assert.ok(sameWords('Привет', { ru: 'Привет' }));
  assert.ok(!sameWords('Привет', { ru: 'Привет', en: 'Hi' }));
});

test('пустой английский: стандартный текст, перевод, иначе русский', () => {
  assert.deepEqual(englishGap(null, true, known), { from: 'standard', text: null });
  assert.deepEqual(englishGap(null, false, known), { from: 'standard', text: null });
  assert.deepEqual(englishGap('', true, known), { from: 'hidden', text: '' });
  assert.deepEqual(englishGap('Личный кабинет', false, known), { from: 'translation', text: 'Your account' });
  assert.deepEqual(englishGap('Свой заголовок', true, known), { from: 'standard', text: null });
  assert.deepEqual(englishGap('Своя кнопка', false, known), { from: 'russian', text: 'Своя кнопка' });
  assert.equal(wordsIn({ ru: 'Свой', en: 'Own' }, 'en', true, known), 'Own');
  assert.equal(wordsIn({ ru: 'Свой', en: '' }, 'en', true, known), '');
  assert.equal(wordsIn({ ru: 'Свой', en: 'Own' }, 'ru', true, known), 'Свой');
  assert.equal(wordsIn({ en: 'Own' }, 'ru', true, known), null);
});

test('без своего английского считаются только русские тексты без перевода', () => {
  assert.ok(untranslated('Свой заголовок', known));
  assert.ok(!untranslated('Личный кабинет', known));
  assert.ok(!untranslated({ ru: 'Свой', en: 'Own' }, known));
  assert.ok(!untranslated('', known));
  assert.ok(!untranslated(null, known));
  assert.equal(
    untranslatedIn(
      {
        kind: 'features',
        title: 'Плюсы',
        menu: { ru: 'Плюсы', en: 'Pros' },
        items: [{ std: 'cabinet' }, { title: 'Канал', text: { ru: 'Новости', en: 'News' }, link: { label: 'Личный кабинет', to: 'cabinet' } }, { title: 'Своё' }],
      },
      known,
    ),
    3,
  );
  assert.equal(untranslatedIn({ kind: 'footer', text: '© {year}', links: [{ label: 'Поддержка', to: 'support' }, { label: 'Канал', to: 'https://t.me/x' }] }, known), 2);
});

test('лендинг собирается на нужном языке', () => {
  const blocks = [
    { kind: 'hero', title: { ru: 'Свой', en: 'Own' }, lead: 'Только русский', note: '', buttons: [{ label: 'Личный кабинет', to: 'cabinet' }, { label: 'Своя кнопка', to: 'bot' }] },
    { kind: 'steps', on: true, title: 'Шаги', menu: 'Шаги', items: [{ std: 'pay' }, { title: { ru: 'Скачайте', en: 'Download' }, text: 'Любое приложение' }] },
    { kind: 'plans', on: false, text: 'Цены за месяц' },
    { kind: 'servers', on: true, apps: ['Happ'], apps_note: { en: 'Any app' } },
    { kind: 'footer', text: { ru: '© {year} Бренд', en: '© {year} Brand' } },
  ];
  const ru = localizeBlocks(blocks, 'ru', known);
  assert.equal(ru[0].title, 'Свой');
  assert.equal(ru[0].lead, 'Только русский');
  assert.equal(ru[0].buttons[0].label, 'Личный кабинет');
  assert.equal(ru[3].apps_note, null);
  assert.deepEqual(ru[3].apps, ['Happ']);
  const en = localizeBlocks(blocks, 'en', known);
  assert.equal(en[0].title, 'Own');
  assert.equal(en[0].lead, null);
  assert.equal(en[0].note, '');
  assert.deepEqual(
    en[0].buttons.map((link) => link.label),
    ['Your account', 'Своя кнопка'],
  );
  assert.equal(en[1].title, null);
  assert.equal(en[1].menu, 'Шаги');
  assert.deepEqual(en[1].items, [{ std: 'pay' }, { title: 'Download', text: 'Любое приложение' }]);
  assert.equal(en[2].text, 'Цены за месяц');
  assert.equal(en[2].on, false);
  assert.equal(en[3].apps_note, 'Any app');
  assert.equal(en[4].text, '© {year} Brand');
  assert.ok(!('title' in en[2]));
  assert.equal(blocks[0].title.en, 'Own');
  const [footer] = localizeBlocks([{ kind: 'footer', text: '© {year} Бренд' }], 'en', known);
  assert.equal(footer.text, '© {year} Бренд');
  const [menu] = localizeBlocks([{ kind: 'faq', on: true, menu: 'Частые вопросы', title: '' }], 'en', known);
  assert.equal(menu.menu, null);
  assert.equal(menu.title, '');
});
