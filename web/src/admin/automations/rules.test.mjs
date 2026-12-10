import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  blankInput,
  canCancel,
  fieldAllowed,
  hasMeasures,
  lastResult,
  liftText,
  measuresText,
  needsArming,
  onlyRenamed,
  personLabel,
  quietText,
  releaseText,
  ruleState,
  runText,
  sameInput,
  triggerOf,
  waitingText,
  withValue,
} from './rules.ts';

const rule = (over = {}) => ({
  ...blankInput(),
  id: 1,
  enabled: true,
  template: null,
  armed_at: null,
  paused_at: null,
  paused_reason: null,
  created_at: '2026-12-09T10:00:00Z',
  updated_at: '2026-12-09T10:00:00Z',
  trigger_text: '',
  conditions_text: '',
  steps_text: '',
  chain_text: null,
  measures_in_steps: false,
  counts: { fires: 0, last_fired_at: null, waiting: 0, measures: 0 },
  ...over,
});

test('смена события сохраняет подходящее значение', () => {
  assert.deepEqual(triggerOf('idle', { kind: 'expiring', days: 5 }), { kind: 'idle', days: 5 });
  assert.deepEqual(triggerOf('traffic', { kind: 'expiring', days: 5 }), { kind: 'traffic', percent: 90 });
  assert.deepEqual(triggerOf('expiring', { kind: 'idle', days: 120 }), { kind: 'expiring', days: 3 });
  assert.deepEqual(triggerOf('status_changed'), { kind: 'status_changed', status: 'disabled' });
  assert.deepEqual(triggerOf('payment_paid', { kind: 'idle', days: 7 }), { kind: 'payment_paid' });
  assert.deepEqual(withValue({ kind: 'traffic', percent: 90 }, 80), { kind: 'traffic', percent: 80 });
  assert.deepEqual(triggerOf('torrents', { kind: 'expiring', days: 5 }), { kind: 'torrents', reports: 3 });
  assert.deepEqual(triggerOf('torrents', { kind: 'torrents', reports: 12 }), { kind: 'torrents', reports: 12 });
  assert.deepEqual(triggerOf('idle', { kind: 'torrents', reports: 12 }), { kind: 'idle', days: 7 });
  assert.deepEqual(withValue({ kind: 'torrents', reports: 3 }, 9), { kind: 'torrents', reports: 9 });
  assert.deepEqual(triggerOf('sharing', { kind: 'torrents', reports: 12 }), { kind: 'sharing', score: 80 });
  assert.deepEqual(triggerOf('sharing', { kind: 'sharing', score: 65 }), { kind: 'sharing', score: 65 });
  assert.deepEqual(triggerOf('traffic', { kind: 'sharing', score: 65 }), { kind: 'traffic', percent: 90 });
  assert.deepEqual(withValue({ kind: 'sharing', score: 80 }, 70), { kind: 'sharing', score: 70 });
});

test('поля условий зависят от события', () => {
  const amount = { key: 'amount', title: 'Сумма', shape: 'money', choices: [], subscription: false };
  const provider = { key: 'provider', title: 'Способ оплаты', shape: 'choice', choices: [], subscription: false };
  const tariff = { key: 'tariff', title: 'Тариф', shape: 'tariff', choices: [], subscription: true };
  assert.equal(fieldAllowed(amount, { kind: 'payment_refunded' }), true);
  assert.equal(fieldAllowed(provider, { kind: 'payment_refunded' }), false);
  assert.equal(fieldAllowed(amount, { kind: 'expiring', days: 3 }), false);
  assert.equal(fieldAllowed(tariff, { kind: 'client_registered' }), false);
  assert.equal(fieldAllowed(tariff, { kind: 'ticket_opened' }), true);
});

test('сравнение черновика не замечает пустую заметку и порядок полей', () => {
  const a = blankInput();
  const b = { ...blankInput(), steps: [{ action: { note: '  ', type: 'notify' }, delay_hours: 0 }] };
  assert.equal(sameInput(a, b), true);
  assert.equal(sameInput(a, { ...a, run_limit: 30 }), false);
  assert.equal(onlyRenamed(a, { ...a, name: 'Новое' }), true);
  assert.equal(onlyRenamed(a, { ...a, name: 'Новое', cooldown_hours: 1 }), false);
});

test('повторное подтверждение нужно только для включённого правила с мерами', () => {
  const measures = { ...blankInput(), steps: [{ delay_hours: 0, action: { type: 'disable' } }] };
  assert.equal(hasMeasures(measures.steps), true);
  const on = rule(measures);
  assert.equal(needsArming(on, { ...measures, run_limit: 5 }), true);
  assert.equal(needsArming(on, { ...measures, name: 'Другое имя' }), false);
  assert.equal(needsArming(rule({ ...measures, enabled: false }), { ...measures, run_limit: 5 }), false);
  assert.equal(needsArming(on, { ...measures, steps: [{ delay_hours: 0, action: { type: 'notify' } }] }), false);
});

test('состояние правила в списке', () => {
  assert.deepEqual(ruleState(rule({ paused_at: '2026-12-09T10:00:00Z' })), { text: 'На паузе', tone: 'warn' });
  assert.deepEqual(ruleState(rule({ enabled: false, template: 'refund_disable' })), { text: 'Выключено · из шаблона', tone: 'muted' });
  assert.deepEqual(ruleState(rule({ counts: { fires: 3, last_fired_at: null, waiting: 0, measures: 0 } })), { text: 'Сработало 3 раза', tone: 'ink' });
  assert.equal(ruleState(rule()).text, 'Ещё не срабатывало');
});

test('подписи клиентов и итогов', () => {
  assert.equal(personLabel({ client_id: 5, name: 'Ира', telegram_username: 'ira', telegram_id: null, email: null }, 5), '@ira');
  assert.equal(personLabel(null, 7), 'Клиент №7');
  assert.equal(runText({ outcome: 'fired', found: 0, fired: 0 }), 'Сейчас под правило никто не подходит');
  assert.equal(runText({ outcome: 'fired', found: 5, fired: 2 }), 'Подходят: 5 клиентов, сработало для 2. Остальные — в следующий прогон');
  assert.equal(runText({ outcome: 'fired', found: 1, fired: 1 }), 'Правило сработало для 1 клиента');
  assert.match(runText({ outcome: 'paused', found: 40 }), /на паузу/);
  assert.equal(liftText({ outcome: 'changed', note: 'сквад удалён' }), 'Мера снята, но вернуть как было не вышло: сквад удалён');
  assert.equal(releaseText({ lifted: 2, failed: 0, left: 0, canceled: 1 }), 'Снято мер: 2, отменено ждущих шагов: 1');
  assert.equal(quietText([23, 8]), '23:00–08:00');
  assert.equal(quietText(null), null);
});

test('глагол согласован с числом', () => {
  assert.equal(measuresText(1), 'действует 1 мера');
  assert.equal(measuresText(3), 'действуют 3 меры');
  assert.equal(waitingText(21), 'ждёт 21 шаг');
  assert.equal(waitingText(5), 'ждут 5 шагов');
});

test('итог срабатывания в журнале и отмена шагов', () => {
  const item = {
    id: 1,
    rule_id: 1,
    rule_name: 'Возврат',
    client_id: 3,
    client: null,
    subscription_id: 4,
    source: 'event',
    fired_at: '2026-12-09T10:00:00Z',
    steps: [
      { position: 1, action: { type: 'notify' }, due_at: '', state: 'done', note: null, done_at: '' },
      { position: 2, action: { type: 'disable' }, due_at: '', state: 'waiting', note: null, done_at: null },
    ],
  };
  assert.deepEqual(lastResult(item), { text: 'Уведомить администраторов: сделано', tone: 'ink' });
  assert.equal(canCancel(item), true);
  const lifting = { ...item, steps: [{ position: 1, action: { type: 'enable' }, due_at: '', state: 'waiting', note: null, done_at: null }] };
  assert.equal(canCancel(lifting), false);
  assert.deepEqual(lastResult(lifting), { text: 'Включить подписку, выключенную правилом — ждёт', tone: 'muted' });
});

test('строка шагов цепочки', async () => {
  const { stepsLine, planText, measureVerbs, stepWarning, digits } = await import('./rules.ts');
  assert.equal(
    stepsLine([
      { delay_hours: 0, action: { type: 'notify' } },
      { delay_hours: 24, action: { type: 'squad', squad: 'x', squad_name: 'Резерв' } },
    ]),
    'Уведомить администраторов, затем через 24 ч — перевести в сквад «Резерв»',
  );
  assert.equal(stepsLine([{ delay_hours: 48, action: { type: 'disable' } }]), 'Через 48 ч — выключить подписку');
  assert.equal(planText('Выключить подписку', 'через 2 ч — уведомить администраторов'), 'Выключить подписку, затем через 2 ч — уведомить администраторов');
  assert.equal(
    measureVerbs([
      { delay_hours: 0, action: { type: 'disable' } },
      { delay_hours: 1, action: { type: 'squad', squad: 'x', squad_name: 'Резерв' } },
    ]),
    'выключать подписки и переводить подписки в сквад «Резерв»',
  );
  const steps = [
    { delay_hours: 24, action: { type: 'notify' } },
    { delay_hours: 2, action: { type: 'disable' } },
  ];
  assert.equal(stepWarning(steps, 0), null);
  assert.match(stepWarning(steps, 1), /меньше/);
  assert.equal(digits('12a3', 720), 123);
  assert.equal(digits('9999', 720), 720);
  assert.equal(digits('', 720), 0);
});

test('введённое число не считается правкой', () => {
  const saved = { ...blankInput(), conditions: { match: 'all', items: [{ field: 'paid_total', op: 'ge', value: 49.9 }, { field: 'tariff', op: 'in', value: [3, 5] }] } };
  const typed = { ...blankInput(), conditions: { match: 'all', items: [{ field: 'paid_total', op: 'ge', value: ' 49,9' }, { field: 'tariff', op: 'in', value: ['3', '5'] }] } };
  assert.equal(sameInput(saved, typed), true);
  assert.equal(sameInput(saved, { ...typed, conditions: { match: 'any', items: typed.conditions.items } }), false);
});
