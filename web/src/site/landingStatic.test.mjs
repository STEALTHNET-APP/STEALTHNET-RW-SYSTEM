import { registerHooks } from 'node:module';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

registerHooks({
  resolve(specifier, context, next) {
    if (specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier)) {
      return next(`${specifier}.ts`, context);
    }
    return next(specifier, context);
  },
});

const texts = JSON.parse(readFileSync(new URL('../../../crates/sn-server/src/landing_texts.json', import.meta.url), 'utf8'));
const markup = JSON.parse(readFileSync(new URL('../../../crates/sn-domain/src/landing_markup.json', import.meta.url), 'utf8'));
const { inLang, loadEnglish, t } = await import('../lib/i18n.ts');
const { groupDigits, money, NBSP } = await import('../lib/format.ts');
const { countriesIn, countryName, joinAnd } = await import('../lib/geo.ts');
const model = await import('./landingModel.ts');
const { tgToHtml } = await import('../lib/tgMarkup.ts');
await loadEnglish();

const LANGS = ['ru', 'en'];

function fill(template, vars = {}) {
  return template.replace(/\{([a-z0-9_]+)\}/gi, (whole, name) => (name in vars ? String(vars[name]) : whole));
}

function word(lang, key, vars) {
  const pair = texts.words[key];
  assert.ok(pair, `нет текста ${key}`);
  return fill(pair[lang === 'ru' ? 0 : 1], vars);
}

function plural(lang, key, n) {
  const [ru, en] = texts.plurals[key];
  if (lang === 'en') {
    return n === 1 ? en[0] : en[1];
  }
  const mod10 = n % 10;
  const mod100 = n % 100;
  if (mod10 === 1 && mod100 !== 11) {
    return ru[0];
  }
  if (mod10 >= 2 && mod10 <= 4 && (mod100 < 12 || mod100 > 14)) {
    return ru[1];
  }
  return ru[2];
}

function counted(lang, key, n) {
  return `${groupDigits(n)}${NBSP}${plural(lang, key, n)}`;
}

function where(lang, codes) {
  if (!codes.length) {
    return null;
  }
  const known = codes.map((code) => texts.countries[code]);
  if (lang === 'ru') {
    return known.every((country) => country.in)
      ? word(lang, 'servers.in', { where: joinAnd(known.map((country) => country.in)) })
      : word(lang, 'servers.list', { list: joinAnd(known.map((country) => country.ru)) });
  }
  return word(lang, 'servers.in', { where: joinAnd(known.map((country) => (country.the ? `the ${country.en}` : country.en))) });
}

const offer = (devices, traffic, countries, extra = null) => ({
  category: { id: 1, name: 'Тарифы', sort: 0 },
  tariff: { id: 1, name: 'Стандарт', description: null, devices: { included: devices, extra }, traffic, countries },
  periods: [],
  countries,
});

const context = (currency, picked) =>
  model.landingContext({ phone: false, currency, trial: 0, bot: null, support: null, brand: 'STEALTHNET', offer: picked, offers: picked ? [picked] : [] });

test('стандартные тексты лендинга на сервере совпадают с сайтом', () => {
  for (const lang of LANGS) {
    inLang(lang, () => {
      assert.equal(t(model.HERO_TITLE), word(lang, 'hero.title'));
      assert.equal(model.heroLead(false), word(lang, 'hero.lead'));
      for (const days of [1, 2, 3, 5, 7, 11, 14, 21, 22, 30, 101]) {
        assert.equal(model.trialWord(days), counted(lang, 'day', days));
        assert.equal(model.heroNote(days), word(lang, 'hero.note', { days: counted(lang, 'day', days) }));
        assert.equal(model.ctaTitle(days, null), word(lang, 'cta.trial', { days: counted(lang, 'day', days) }));
      }
      for (const from of [{ minor: 19900, currency: 'RUB' }, { minor: 499, currency: 'USD' }]) {
        assert.equal(model.ctaTitle(0, from), word(lang, 'cta.from', { price: money(from) }));
      }
      assert.equal(model.ctaTitle(0, null), word(lang, 'cta.plain'));
      assert.equal(model.ctaText(3), word(lang, 'cta.text.trial'));
      assert.equal(model.ctaText(0), word(lang, 'cta.text.plain'));
      assert.equal(model.serversNote(false), word(lang, 'servers.note'));
      assert.equal(model.appsNote(false), word(lang, 'apps.note'));
      assert.equal(model.payText('RUB'), word(lang, 'steps.pay.rub'));
      assert.equal(model.payText('USD'), word(lang, 'steps.pay.other'));
      assert.equal(joinAnd(['A', 'B', 'C']), `A, B ${word(lang, 'and')} C`);
      const titles = {
        'features.title': model.DEFAULT_TEXT.featuresTitle,
        'steps.title': model.DEFAULT_TEXT.stepsTitle,
        'plans.title': model.DEFAULT_TEXT.plansTitle,
        'servers.title': model.DEFAULT_TEXT.serversTitle,
        'apps.title': model.DEFAULT_TEXT.appsTitle,
        'faq.title': model.DEFAULT_TEXT.faqTitle,
      };
      for (const [key, value] of Object.entries(titles)) {
        assert.equal(t(value), word(lang, key), key);
      }
      const links = [
        [model.HERO_BUTTONS, ['link.start_cabinet', 'cabinet'], ['link.start_bot', 'bot']],
        [model.CTA_BUTTONS, ['link.cabinet', 'cabinet'], ['link.bot', 'bot']],
        [model.FOOTER_LINKS, ['link.support', 'support'], ['link.bot', 'bot'], ['link.cabinet', 'cabinet']],
      ];
      for (const [list, ...expected] of links) {
        assert.deepEqual(
          list.map((link) => [t(link.label), link.to]),
          expected.map(([key, to]) => [word(lang, key), to]),
        );
      }
    });
  }
});

test('стандартные пункты лендинга на сервере совпадают с сайтом', () => {
  const plain = {
    'features:cabinet': ['features.cabinet.title', 'features.cabinet.text', ['link.open_cabinet', 'cabinet']],
    'features:bot': ['features.bot.title', 'features.bot.text', ['link.open_bot', 'bot']],
    'steps:pick': ['steps.pick.title', 'steps.pick.text'],
    'steps:connect': ['steps.connect.title', 'steps.connect.text'],
    'faq:channels': ['faq.channels.title', 'faq.channels.text'],
    'faq:refund': ['faq.refund.title', 'faq.refund.text'],
    'faq:privacy': ['faq.privacy.title', 'faq.privacy.text'],
  };
  const unlimited = { limit_bytes: null, reset: 'no_reset' };
  for (const lang of LANGS) {
    inLang(lang, () => {
      for (const currency of ['RUB', 'USD']) {
        const ctx = context(currency, null);
        for (const [at, [title, text, link]] of Object.entries(plain)) {
          const [kind, key] = at.split(':');
          const item = model.stdItem(kind, key, ctx);
          assert.equal(item.title, word(lang, title), at);
          assert.equal(item.text, word(lang, text), at);
          assert.deepEqual(item.link ? [item.link.label, item.link.to] : null, link ? [word(lang, link[0]), link[1]] : null, at);
        }
        const rub = currency === 'RUB';
        assert.equal(model.stdItem('steps', 'pay', ctx).title, word(lang, 'steps.pay.title'));
        assert.equal(model.stdItem('steps', 'pay', ctx).text, word(lang, rub ? 'steps.pay.rub' : 'steps.pay.other'));
        assert.equal(model.stdItem('faq', 'renewal', ctx).title, word(lang, 'faq.renewal.title'));
        assert.equal(model.stdItem('faq', 'renewal', ctx).text, word(lang, rub ? 'faq.renewal.rub' : 'faq.renewal.other'));
        assert.equal(model.stdItem('faq', 'devices', ctx).title, word(lang, 'faq.devices.title'));
        assert.equal(model.stdItem('faq', 'devices', ctx).text, word(lang, 'faq.devices.unknown'));
        for (const devices of [1, 3, 5]) {
          const included = context(currency, offer(devices, unlimited, []));
          assert.equal(model.stdItem('faq', 'devices', included).text, word(lang, 'faq.devices.included', { devices: counted(lang, 'device', devices) }));
          const extra = context(currency, offer(devices, unlimited, [], { max: 2, monthly: { rub: 9900, usd: 199 }, monthly_stars: null }));
          assert.equal(
            model.stdItem('faq', 'devices', extra).text,
            word(lang, 'faq.devices.extra', { devices: counted(lang, 'device', devices), extra: 2, price: money(extra.extra) }),
          );
        }
      }
    });
  }
});

test('тарифы на сервере описаны так же, как на сайте', () => {
  const gb = 1024 ** 3;
  const resets = { month: 'traffic.month', month_rolling: 'traffic.month', week: 'traffic.week', day: 'traffic.day', on_payment: 'traffic.on_payment', no_reset: 'traffic.no_reset' };
  for (const lang of LANGS) {
    inLang(lang, () => {
      for (const [months, days] of [[1, 30], [3, 90], [12, 365], [0, 7], [0, 1], [0, 14]]) {
        assert.equal(model.termName(months, days), days >= 28 ? counted(lang, 'month', months) : counted(lang, 'day', days));
      }
      assert.equal(model.trafficText(offer(3, { limit_bytes: null, reset: 'no_reset' }, [])), word(lang, 'traffic.unlimited'));
      for (const [reset, key] of Object.entries(resets)) {
        const traffic = `50${NBSP}${word(lang, 'traffic.gb')}`;
        assert.equal(model.trafficText(offer(3, { limit_bytes: 50 * gb, reset }, [])), word(lang, key, { traffic }), reset);
      }
      for (const codes of [[], ['NL'], ['NL', 'DE'], ['DE', 'PH', 'US'], ['PH']]) {
        const tariff = offer(2, { limit_bytes: null, reset: 'no_reset' }, codes);
        assert.equal(model.serversWhere(codes), where(lang, codes), codes.join());
        const list = [counted(lang, 'device', 2), word(lang, 'traffic.unlimited'), where(lang, codes)].filter(Boolean).join(', ');
        assert.equal(model.everywhere(tariff), word(lang, 'plans.everywhere', { list }), codes.join());
        assert.equal(model.inTariff(tariff), word(lang, 'plans.own', { list }), codes.join());
      }
      const period = { price: { minor: 49900, currency: 'RUB' }, per_month: { minor: 16633, currency: 'RUB' } };
      assert.equal(t('{price} в месяц', { price: money(period.per_month) }), word(lang, 'plans.per_month', { price: money(period.per_month) }));
      assert.equal(t('выгоднее на {n}%', { n: 16 }), word(lang, 'plans.savings', { n: 16 }));
    });
  }
});

test('строка подвала на сервере разбирается так же, как на сайте', () => {
  assert.ok(markup.length > 30);
  for (const { text, html, problem } of markup) {
    assert.equal(tgToHtml(model.footerNodes(text)), html, text);
    assert.equal(model.footerProblem(text), problem, text);
  }
});

test('выделенный срок на сервере совпадает с сайтом', () => {
  const periods = [
    { days: 7, months: 0 },
    { days: 30, months: 1 },
    { days: 365, months: 12 },
    { days: 366, months: 12 },
  ];
  assert.equal(model.featuredAt(periods, null), -1);
  assert.equal(model.featuredAt(periods, { months: 12 }), 2);
  assert.equal(model.featuredAt(periods, { days: 7 }), 0);
  assert.equal(model.featuredAt(periods, { months: 6 }), -1);
  assert.equal(model.featuredAt(periods, { days: 30 }), -1);
  assert.deepEqual(model.termOf({ days: 27, months: 1 }), { days: 27 });
  assert.deepEqual(model.termOf({ days: 28, months: 1 }), { months: 1 });
});

test('описание тарифа на сервере стоит там же, где на сайте', () => {
  const noted = (id, description) => {
    const base = offer(3, { limit_bytes: null, reset: 'no_reset' }, []);
    return { ...base, tariff: { ...base.tariff, id, description } };
  };
  const flat = [noted(1, null), noted(2, ' Скидка -5% '), noted(3, '<b>Скидка -20%</b>\n\nПлюс 2 недели'), noted(4, null)];
  assert.equal(model.plansNote(flat, flat[0]), '');
  assert.deepEqual(
    flat.map((o) => model.termNote(flat, o)),
    ['', 'Скидка -5%', '<b>Скидка -20%</b>\n\nПлюс 2 недели', ''],
  );
  const same = [noted(1, ' Одно описание на всех'), noted(2, 'Одно описание на всех\n')];
  assert.equal(model.plansNote(same, same[1]), 'Одно описание на всех');
  assert.deepEqual(same.map((o) => model.termNote(same, o)), ['', '']);
  const empty = [noted(1, null), noted(2, '  ')];
  assert.equal(model.plansNote(empty, empty[0]), '');
  assert.deepEqual(empty.map((o) => model.termNote(empty, o)), ['', '']);
  const single = noted(5, ' Тариф с несколькими сроками ');
  assert.equal(model.plansNote(null, single), 'Тариф с несколькими сроками');
  assert.equal(model.termNote(null, single), '');
});

test('страны и приложения на сервере совпадают с сайтом', () => {
  assert.deepEqual(texts.apps, model.DEFAULT_APPS);
  for (const [code, country] of Object.entries(texts.countries)) {
    assert.equal(inLang('ru', () => countryName(code)), country.ru, code);
    assert.equal(inLang('en', () => countryName(code)), country.en, code);
    assert.equal(inLang('ru', () => countriesIn([code])), country.in ?? null, code);
    assert.equal(inLang('en', () => countriesIn([code])), country.the ? `the ${country.en}` : country.en, code);
  }
  const letters = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ';
  for (const first of letters) {
    for (const second of letters) {
      const code = `${first}${second}`;
      if (inLang('ru', () => countriesIn([code]))) {
        assert.ok(texts.countries[code], `${code} нет в таблице стран сервера`);
      }
    }
  }
});
