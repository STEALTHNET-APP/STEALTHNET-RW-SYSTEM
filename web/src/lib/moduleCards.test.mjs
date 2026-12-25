import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import test from 'node:test';

registerHooks({
  resolve(specifier, context, next) {
    try {
      return next(specifier, context);
    } catch (err) {
      if (specifier.startsWith('.')) {
        return next(`${specifier}.ts`, context);
      }
      throw err;
    }
  },
});

const { ModuleCards, statusText } = await import('./moduleCards.ts');

const PLAIN = { visible: true, label: null, status: null, progress: null };
const card = (over) => ({ ...PLAIN, ...over });
const bonus = { module: 'bonus', button: 'Бонусы', icon: 'star', asks: true };
const game = { module: 'game', button: 'Игра', icon: 'trophy' };
const ALL = ['bonus', 'game'];

function stand(answer, { saved = null, client = 1 } = {}) {
  const box = { asked: [], saved, clock: 0, timers: [], answer };
  const make = () =>
    new ModuleCards(client, {
      ask: (module) => {
        box.asked.push(module);
        return box.answer();
      },
      read: () => box.saved,
      write: (value) => {
        box.saved = value;
      },
      now: () => box.clock,
      later: (run) => box.timers.push(run),
    });
  return { box, make, cards: make() };
}

const settle = () => new Promise((resolve) => setImmediate(resolve));
const names = (list) => list.map((item) => item.button);

test('модуль без статуса показан сразу и ни о чём не спрашивает', async () => {
  const { box, cards } = stand(async () => PLAIN);
  cards.refresh([game], ALL, 'ru');
  await settle();
  assert.deepEqual(cards.merge([game], ALL, 'ru'), [game]);
  assert.deepEqual(box.asked, []);
});

test('пока ответа нет, место занято, но кнопка не видна', async () => {
  const { box, cards } = stand(async () => card({ label: 'Задания', progress: { value: 3, max: 5 } }));
  assert.equal(cards.merge([bonus, game], ALL, 'ru')[0].pending, true);
  cards.refresh([bonus, game], ALL, 'ru');
  cards.refresh([bonus, game], ALL, 'ru');
  assert.deepEqual(box.asked, ['bonus'], 'второй раз, пока ждём, не спрашиваем');
  await settle();
  const [shown] = cards.merge([bonus, game], ALL, 'ru');
  assert.equal(shown.pending, undefined);
  assert.equal(shown.button, 'Задания');
  assert.equal(shown.named, true);
  assert.equal(shown.value, '3 из 5');
});

test('скрытая кнопка не появляется ни сейчас, ни при следующем открытии', async () => {
  const { box, make, cards } = stand(async () => card({ visible: false }));
  cards.refresh([bonus], ALL, 'ru');
  await settle();
  assert.deepEqual(cards.merge([bonus], ALL, 'ru'), []);
  assert.deepEqual(make().merge([bonus], ALL, 'ru'), []);
  box.saved = box.saved.replace('"client":1', '"client":2');
  assert.equal(make().merge([bonus], ALL, 'ru')[0].pending, true, 'чужая память не подходит');
});

test('показанная кнопка не пропадает до следующего открытия, а подписи обновляются', async () => {
  const { box, make, cards } = stand(async () => card({ status: '3 из 5' }));
  cards.refresh([bonus], ALL, 'ru');
  await settle();
  box.answer = async () => card({ visible: false, label: 'Готово' });
  cards.refresh([bonus], ALL, 'ru');
  assert.equal(box.asked.length, 1, 'минуту не спрашиваем');
  box.clock = 60_000;
  cards.refresh([bonus], ALL, 'ru');
  await settle();
  assert.equal(box.asked.length, 2);
  assert.deepEqual(names(cards.merge([bonus], ALL, 'ru')), ['Готово']);
  assert.deepEqual(make().merge([bonus], ALL, 'ru'), []);
});

test('ответ, который уже есть у панели, показан сразу, даже если раньше кнопку скрывали', () => {
  const { box, cards } = stand(async () => PLAIN, { saved: JSON.stringify({ client: 1, modules: [['bonus', { visible: false }]] }) });
  const hot = { ...bonus, card: card({ status: 'Есть приз' }) };
  const [shown] = cards.merge([hot], ALL, 'ru');
  assert.equal(shown.value, 'Есть приз');
  cards.refresh([hot], ALL, 'ru');
  assert.deepEqual(box.asked, []);
});

test('сбой и тишина дают обычную кнопку, но память не портят', async () => {
  const saved = JSON.stringify({ client: 1, modules: [['bonus', { visible: false }]] });
  const failed = stand(async () => Promise.reject(new Error('сеть')));
  failed.cards.refresh([bonus], ALL, 'ru');
  await settle();
  const [shown] = failed.cards.merge([bonus], ALL, 'ru');
  assert.equal(shown.button, 'Бонусы');
  assert.equal(shown.pending, undefined);
  assert.equal(failed.box.saved, null);

  const silent = stand(() => new Promise(() => undefined));
  silent.cards.refresh([bonus], ALL, 'ru');
  silent.box.timers.forEach((run) => run());
  assert.equal(silent.cards.merge([bonus], ALL, 'ru')[0].pending, undefined);

  const again = stand(async () => Promise.reject(new Error('сеть')), { saved });
  again.cards.refresh([bonus], ALL, 'ru');
  await settle();
  assert.equal(again.box.saved, saved);
});

test('название на другом языке не подставляется', async () => {
  const { make, cards } = stand(async () => card({ label: 'Задания' }));
  cards.refresh([bonus], ALL, 'ru');
  await settle();
  assert.deepEqual(names(cards.merge([bonus], ALL, 'en')), ['Бонусы']);
  assert.deepEqual(names(make().merge([bonus], ALL, 'ru')), ['Задания']);
  assert.deepEqual(names(make().merge([bonus], ALL, 'en')), ['Бонусы']);
});

test('модуль, который нигде не стоит, не спрашиваем', () => {
  const { box, cards } = stand(async () => PLAIN);
  cards.refresh([bonus], ['game'], 'ru');
  assert.deepEqual(box.asked, []);
  assert.deepEqual(cards.merge([bonus], ['game'], 'ru'), [bonus]);
});

test('на странице самого модуля спрашиваем, только если о кнопке ничего не известно', async () => {
  const { box, cards } = stand(async () => card({ status: '3 из 5' }));
  cards.refresh([bonus], ALL, 'ru', true);
  await settle();
  assert.equal(cards.merge([bonus], ALL, 'ru')[0].pending, undefined);
  box.clock = 60_000;
  cards.refresh([bonus], ALL, 'ru', true);
  assert.deepEqual(box.asked, ['bonus']);
});

test('испорченная память не мешает', () => {
  for (const saved of ['{', '[]', '{"client":1,"modules":[1,["bonus",null],["bonus",{"visible":"да"}]]}']) {
    assert.equal(stand(async () => PLAIN, { saved }).cards.merge([bonus], ALL, 'ru')[0].pending, true);
  }
});

test('свой текст модуля главнее счёта', () => {
  const progress = { value: 3, max: 5 };
  assert.equal(statusText(card({ status: 'Есть приз', progress })), 'Есть приз');
  assert.equal(statusText(card({ progress })), '3 из 5');
  assert.equal(statusText(PLAIN), undefined);
});
