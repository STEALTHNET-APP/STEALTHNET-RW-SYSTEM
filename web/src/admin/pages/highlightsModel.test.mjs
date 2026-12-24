import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import { test } from 'node:test';

registerHooks({
  resolve(specifier, context, next) {
    return next(specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier) ? `${specifier}.ts` : specifier, context);
  },
});

const { bannerProblem, blankItem, canonical, cutOf, itemProblem, missing, pictureUrl, sameItems } = await import('./highlightsModel.ts');

const limits = { items: 10, banners: 10, title: 24, button: 30, url: 500, seconds_min: 3, seconds_max: 30, cover_bytes: 102400, banner_bytes: 512000 };
const image = { tag: '0123456789abcdef', kind: 'jpeg' };
const full = () => ({ ...blankItem(), on: true, title: { ru: 'Скидки' }, cover: image, banners: [{ image }] });

test('новая подборка выключена, показывается везде и ждёт заголовок', () => {
  const item = blankItem();
  assert.equal(item.on, false);
  assert.equal(item.miniapp && item.cabinet, true);
  assert.equal(item.seconds, 7);
  assert.equal(itemProblem(item, limits), null);
  assert.equal(missing(item), 'напишите заголовок');
});

test('включённой подборке нужны заголовок, обложка, баннер и место', () => {
  assert.equal(itemProblem(full(), limits), null);
  assert.match(itemProblem({ ...full(), title: { ru: ' ' } }, limits), /заголовок/);
  assert.match(itemProblem({ ...full(), cover: null }, limits), /обложку/);
  assert.match(itemProblem({ ...full(), banners: [] }, limits), /баннер/);
  assert.match(itemProblem({ ...full(), cabinet: false, miniapp: false }, limits), /где показывать/);
  assert.match(itemProblem({ ...full(), title: { ru: 'я'.repeat(25) } }, limits), /24/);
  for (const seconds of [0, 2, 31, 4.5, Number.NaN]) {
    assert.match(itemProblem({ ...full(), seconds }, limits), /от 3 до 30/);
  }
});

test('кнопка без текста убирается, а с текстом требует ссылку', () => {
  const banner = (ru, to, en) => ({ image, button: { label: { ru, en }, to } });
  assert.equal(bannerProblem(banner('', 'plans'), limits), null);
  assert.equal(bannerProblem(banner('Тарифы', 'plans'), limits), null);
  assert.match(bannerProblem(banner('Тарифы', ''), limits), /укажите/);
  assert.match(bannerProblem(banner('Тарифы', 'http://example.com'), limits), /https/);
  assert.match(bannerProblem(banner('', 'plans', 'Plans'), limits), /на русском/);
  assert.match(bannerProblem(banner('я'.repeat(31), 'plans'), limits), /30/);
  assert.deepEqual(canonical([{ ...full(), banners: [banner(' ', 'plans')] }]).items[0].banners, [{ image }]);
  assert.equal(canonical([{ ...full(), banners: [banner('Канал', 't.me/example')] }]).items[0].banners[0].button.to, 'https://t.me/example');
});

test('пробелы и пустой английский не считаются изменением', () => {
  assert.equal(sameItems([full()], [{ ...full(), title: { ru: 'Скидки ', en: '' } }]), true);
  assert.equal(sameItems([full()], [{ ...full(), seconds: 9 }]), false);
});

test('обложка обрезается до квадрата, баннер вписывается в 1080×2400', () => {
  assert.deepEqual(cutOf('cover', 1200, 800), { sx: 200, sy: 0, sw: 800, sh: 800, width: 256, height: 256 });
  assert.deepEqual(cutOf('cover', 100, 100), { sx: 0, sy: 0, sw: 100, sh: 100, width: 100, height: 100 });
  assert.equal(cutOf('cover', 50, 900), null);
  assert.deepEqual(cutOf('banner', 2160, 3840), { sx: 0, sy: 0, sw: 2160, sh: 3840, width: 1080, height: 1920 });
  assert.deepEqual(cutOf('banner', 1080, 2340), { sx: 0, sy: 0, sw: 1080, sh: 2340, width: 1080, height: 2340 });
  assert.equal(cutOf('banner', 1000, 4000).height, 2400);
  assert.equal(cutOf('banner', 6000, 600), null);
});

test('адрес картинки зависит от формата', () => {
  assert.equal(pictureUrl(image), '/api/public/highlights/0123456789abcdef.jpg');
  assert.equal(pictureUrl({ ...image, kind: 'webp' }), '/api/public/highlights/0123456789abcdef.webp');
  assert.equal(pictureUrl(null), null);
});

test('светлые картинки уходят в запрос, а убранные не остаются', () => {
  const light = { tag: 'fedcba9876543210', kind: 'png' };
  const item = { ...full(), cover_light: light, banners: [{ image, image_light: light }] };
  const [out] = canonical([item]).items;
  assert.deepEqual(out.cover_light, light);
  assert.deepEqual(out.banners, [{ image, image_light: light }]);
  assert.equal(sameItems([full()], [item]), false);
  const [cleared] = canonical([{ ...full(), cover_light: null, banners: [{ image, image_light: null }] }]).items;
  assert.equal('cover_light' in cleared, false);
  assert.deepEqual(cleared.banners, [{ image }]);
});
