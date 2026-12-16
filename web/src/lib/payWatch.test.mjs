import { afterEach, beforeEach, mock, test } from 'node:test';
import assert from 'node:assert/strict';
import { firstStage, followPay, followPays, nextStage, payAccepted, payState, payTaken, PAY_PACE, PAY_PATIENCE, PAY_WATCH_LIFE, PAY_WATCHES, stageOf } from './payWatch.ts';

const pending = { status: 'pending', order_status: 'pending', subscription_id: null };
const paid = { status: 'paid', order_status: 'paid', subscription_id: null };
const ready = { status: 'paid', order_status: 'fulfilled', subscription_id: 7 };
const review = { status: 'paid', order_status: 'review', subscription_id: null };
const canceled = { status: 'canceled', order_status: 'canceled', subscription_id: null };

const turn = () => new Promise((resolve) => setImmediate(resolve));

const pass = async (ms) => {
  mock.timers.tick(ms);
  await turn();
};

function fakePage() {
  const listeners = new Set();
  return {
    visibilityState: 'visible',
    addEventListener: (_name, fn) => listeners.add(fn),
    removeEventListener: (_name, fn) => listeners.delete(fn),
    async become(state) {
      this.visibilityState = state;
      for (const fn of [...listeners]) fn();
      await turn();
    },
    listeners,
  };
}

function watching(isPaid, answers) {
  const page = fakePage();
  const log = [];
  const left = [...answers];
  const stop = followPay('p1', isPaid, {
    ask: async (id) => {
      log.push(`ask ${id}`);
      const answer = left.length > 1 ? left.shift() : left[0];
      if (answer instanceof Error) throw answer;
      return answer;
    },
    settle: async (id) => {
      log.push(`settle ${id}`);
    },
    tell: (stage) => log.push(stage),
    page,
  });
  return { page, log, stop, asked: () => log.filter((line) => line.startsWith('ask')).length };
}

beforeEach(() => mock.timers.enable({ apis: ['setTimeout', 'Date'] }));
afterEach(() => mock.timers.reset());

test('оплата с баланса ждёт выдачу, загружает подписку и только потом уводит на главную', async () => {
  const { log, page } = watching(true, [paid, paid, ready]);
  assert.equal(firstStage(true), 'paid');
  assert.deepEqual(log, []);
  await pass(PAY_PACE.paid);
  await pass(PAY_PACE.paid);
  assert.deepEqual(log, ['ask p1', 'ask p1']);
  await pass(PAY_PACE.paid);
  assert.deepEqual(log, ['ask p1', 'ask p1', 'ask p1', 'settle 7', 'ready']);
  await pass(60_000);
  await page.become('visible');
  assert.equal(log.length, 5);
});

test('оплата в другом окне замечается сама', async () => {
  const { log } = watching(false, [pending, pending, paid, ready]);
  assert.equal(firstStage(false), 'waiting');
  await pass(PAY_PACE.waiting - 1);
  assert.deepEqual(log, []);
  await pass(1);
  await pass(PAY_PACE.waiting);
  assert.deepEqual(log, ['ask p1', 'ask p1']);
  await pass(PAY_PACE.waiting);
  assert.deepEqual(log.slice(2), ['ask p1', 'paid']);
  await pass(PAY_PACE.paid);
  assert.deepEqual(log.slice(4), ['ask p1', 'settle 7', 'ready']);
});

test('пока приложение свёрнуто, платёж не опрашивается, а при возвращении проверяется сразу', async () => {
  const { log, page, asked } = watching(false, [pending, ready]);
  await pass(PAY_PACE.waiting);
  assert.equal(asked(), 1);
  await page.become('hidden');
  await pass(10 * PAY_PACE.waiting);
  assert.equal(asked(), 1);
  await page.become('visible');
  assert.deepEqual(log.slice(1), ['ask p1', 'paid', 'settle 7', 'ready']);
});

test('оплаченный заказ проверяется, даже если приложение сразу свернули', async () => {
  const { log, page } = watching(true, [paid, ready]);
  await page.become('hidden');
  await pass(PAY_PACE.paid);
  await pass(PAY_PACE.paid);
  assert.equal(log.at(-1), 'ready');
});

test('выдача задержалась: платить ещё раз не предлагаем, а подписку всё равно ждём', async () => {
  const { log, asked } = watching(true, [paid]);
  for (let spent = 0; spent < PAY_PATIENCE; spent += PAY_PACE.paid) {
    await pass(PAY_PACE.paid);
  }
  assert.deepEqual(log.filter((line) => !line.startsWith('ask')), ['late']);
  const before = asked();
  await pass(PAY_PACE.late);
  assert.equal(asked(), before + 1);
  assert.equal(log.filter((line) => line === 'paid').length, 0);
  assert.equal(nextStage('late', paid), 'late');
  assert.equal(nextStage('late', ready), 'ready');
});

test('заказ на проверке ждёт решения, отменённый сообщает об отказе, а поздняя оплата всё равно засчитывается', async () => {
  const held = watching(false, [review, ready]);
  await pass(PAY_PACE.waiting);
  await pass(PAY_PACE.late);
  assert.deepEqual(held.log, ['ask p1', 'late', 'ask p1', 'settle 7', 'ready']);
  const refused = watching(false, [canceled, canceled, ready]);
  await pass(PAY_PACE.waiting);
  await pass(PAY_PACE.failed);
  await pass(PAY_PACE.failed);
  assert.deepEqual(refused.log, ['ask p1', 'failed', 'ask p1', 'ask p1', 'paid', 'settle 7', 'ready']);
  assert.equal(nextStage('waiting', { status: 'refunded', order_status: 'refunded' }), 'failed');
});

test('сбой сети слежение не останавливает', async () => {
  const { log } = watching(true, [new Error('нет связи'), ready]);
  await pass(PAY_PACE.paid);
  assert.deepEqual(log, ['ask p1']);
  await pass(PAY_PACE.paid);
  assert.deepEqual(log, ['ask p1', 'ask p1', 'settle 7', 'ready']);
});

test('подписка не загрузилась: пробуем ещё раз, на главную со старыми данными не уводим', async () => {
  const log = [];
  let broken = true;
  followPay('p1', true, {
    ask: async () => ready,
    settle: async () => {
      log.push('settle');
      if (broken) {
        broken = false;
        throw new Error('нет связи');
      }
    },
    tell: (stage) => log.push(stage),
    page: fakePage(),
  });
  await pass(PAY_PACE.paid);
  assert.deepEqual(log, ['settle']);
  await pass(PAY_PACE.paid);
  assert.deepEqual(log, ['settle', 'settle', 'ready']);
});

test('остановленное слежение молчит, даже если ответ уже в пути', async () => {
  const page = fakePage();
  const log = [];
  let answer = null;
  const stop = followPay('p1', true, {
    ask: () =>
      new Promise((resolve) => {
        log.push('ask');
        answer = resolve;
      }),
    settle: async () => {
      log.push('settle');
    },
    tell: (stage) => log.push(stage),
    page,
  });
  await pass(PAY_PACE.paid);
  stop();
  answer(ready);
  await turn();
  await pass(PAY_PATIENCE);
  await page.become('visible');
  assert.deepEqual(log, ['ask']);
  assert.equal(page.listeners.size, 0);
});

test('зависший запрос не мешает проверить платёж при возвращении', async () => {
  const page = fakePage();
  const log = [];
  let calls = 0;
  followPay('p1', false, {
    ask: () => {
      calls += 1;
      return calls === 1 ? new Promise(() => undefined) : Promise.resolve(ready);
    },
    settle: async () => undefined,
    tell: (stage) => log.push(stage),
    page,
  });
  await pass(PAY_PACE.waiting);
  await page.become('hidden');
  await page.become('visible');
  assert.deepEqual(log, ['paid', 'ready']);
});

test('брошенный счёт не опрашивается вечно', async () => {
  const { asked } = watching(false, [pending]);
  for (let spent = 0; spent <= PAY_WATCH_LIFE; spent += PAY_PACE.waiting) {
    await pass(PAY_PACE.waiting);
  }
  const total = asked();
  await pass(10 * PAY_PACE.waiting);
  assert.equal(asked(), total);
});

test('главная сообщает о принятой оплате, только пока подписка не обновилась', () => {
  const shown = (stage) => payAccepted({ id: 'p1', stage });
  assert.deepEqual(['waiting', 'paid', 'late', 'failed', 'ready'].filter(shown), ['paid', 'late']);
});

function several(answers) {
  const page = fakePage();
  const asked = [];
  let shown = [];
  const pays = followPays(
    {
      ask: async (id) => {
        asked.push(id);
        return answers[id] ?? pending;
      },
      settle: async () => undefined,
      page,
    },
    (watches) => {
      shown = watches;
    },
  );
  return { page, asked, pays, shown: () => shown };
}

test('счёт выставлен дважды, а оплачен первый: экран всё равно уходит на главную', async () => {
  const answers = {};
  const { pays, shown } = several(answers);
  pays.follow('p1', false);
  pays.follow('p2', false);
  await pass(PAY_PACE.waiting);
  assert.equal(stageOf(shown(), ['p1', 'p2']), 'waiting');
  answers.p1 = paid;
  await pass(PAY_PACE.waiting);
  assert.equal(stageOf(shown(), ['p1', 'p2']), 'paid');
  answers.p1 = ready;
  await pass(PAY_PACE.paid);
  assert.deepEqual(shown(), [
    { id: 'p1', stage: 'ready' },
    { id: 'p2', stage: 'waiting' },
  ]);
  assert.equal(stageOf(shown(), ['p1', 'p2']), 'ready');
});

test('экран оплаты смотрит только на свои счета, оплаченный важнее отменённого', () => {
  const watches = [
    { id: 'old', stage: 'ready' },
    { id: 'p1', stage: 'late' },
    { id: 'p2', stage: 'failed' },
  ];
  assert.equal(stageOf(watches, []), null);
  assert.equal(stageOf(watches, ['p1', 'p2']), 'late');
  assert.equal(stageOf(watches, ['p2']), 'failed');
  assert.equal(stageOf([...watches, { id: 'p3', stage: 'waiting' }], ['p2', 'p3']), 'waiting');
});

test('опрашиваются только последние счета, а после закрытия приложения никакие', async () => {
  const { pays, asked, page } = several({});
  const ids = Array.from({ length: PAY_WATCHES + 2 }, (_, n) => `p${n}`);
  for (const id of ids) pays.follow(id, false);
  await pass(PAY_PACE.waiting);
  assert.deepEqual(asked, ids.slice(-PAY_WATCHES));
  pays.close();
  await pass(10 * PAY_PACE.waiting);
  assert.equal(asked.length, PAY_WATCHES);
  assert.equal(page.listeners.size, 0);
});

test('отменённый счёт больше не опрашивается, остальные продолжают', async () => {
  const { pays, asked, shown } = several({});
  pays.follow('p1', false);
  pays.follow('p2', false);
  await pass(PAY_PACE.waiting);
  assert.deepEqual(asked, ['p1', 'p2']);
  pays.drop('p1');
  assert.deepEqual(shown(), [{ id: 'p2', stage: 'waiting' }]);
  await pass(PAY_PACE.waiting);
  assert.deepEqual(asked, ['p1', 'p2', 'p2']);
});

test('второй раз платить нельзя, пока оплаченный заказ не выдан', () => {
  assert.deepEqual(['waiting', 'paid', 'late', 'failed', 'ready', null].filter(payTaken), ['paid', 'late', 'ready']);
});

test('кабинет не пишет «Ждём оплату», когда деньги уже пришли', () => {
  assert.equal(payState(pending, null), 'waiting');
  assert.equal(payState(pending, 'waiting'), 'waiting');
  assert.equal(payState(paid, null), 'paid');
  assert.equal(payState({ status: 'paid', order_status: 'pending' }, null), 'paid');
  assert.equal(payState(paid, 'late'), 'late');
  assert.equal(payState(paid, 'ready'), 'ready');
  assert.equal(payState(review, null), 'review');
  assert.equal(payState(canceled, null), 'failed');
  assert.equal(payState(ready, null), 'ready');
  assert.equal(payState(pending, 'failed'), 'failed');
});
