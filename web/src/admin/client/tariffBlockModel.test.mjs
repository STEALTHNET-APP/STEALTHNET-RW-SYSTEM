import { registerHooks } from 'node:module';
import assert from 'node:assert/strict';
import { test } from 'node:test';

process.env.TZ = 'UTC';

registerHooks({
  resolve(specifier, context, next) {
    if (specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier)) {
      return next(`${specifier}.ts`, context);
    }
    return next(specifier, context);
  },
});

const { blockedText, blockNotes, contractText, freeTariffs, madeText, reasonProblem } = await import('./tariffBlockModel.ts');

const plain = (text) => text.replaceAll(' ', ' ');
const block = (extra = {}) => ({ tariff_id: 1, tariff: 'Стандарт', reason: null, admin: 'support@example.com', created_at: '2026-01-05T10:00:00Z', subscriptions: [], invoices: 0, ...extra });

test('в окне остаются только незапрещённые тарифы', () => {
  const view = { blocks: [block()], tariffs: [{ id: 1, name: 'Стандарт', on_sale: true }, { id: 2, name: 'Премиум', on_sale: false }] };
  assert.deepEqual(freeTariffs(view).map((t) => t.id), [2]);
});

test('причину со знаками разметки не отправляем', () => {
  assert.equal(reasonProblem('Только для новых клиентов'), null);
  assert.match(reasonProblem('<b>нет</b>'), /знаки/);
});

test('о подписках и счетах сказано по отдельности', () => {
  assert.deepEqual(blockNotes(block()), []);
  const notes = blockNotes(
    block({
      subscriptions: [
        { id: 1, expire_at: '2026-02-01T10:00:00Z', autorenew: true, contract: null },
        { id: 2, expire_at: null, autorenew: false, contract: null },
        { id: 3, expire_at: null, autorenew: false, contract: 'Пример' },
      ],
      invoices: 2,
    }),
  ).map(plain);
  assert.equal(notes.length, 3);
  assert.match(notes[0], /^Подписка на этом тарифе работает до .+, автопродление деньги не спишет\.$/);
  assert.equal(notes[1], 'Подписка на этом тарифе работает, продлить её клиент не сможет.');
  assert.match(notes[2], /^2 неоплаченных счёта/);
});

test('договор платёжной системы предлагаем отменить', () => {
  assert.equal(contractText({ id: 1, expire_at: null, autorenew: false, contract: null }), null);
  assert.match(contractText({ id: 1, expire_at: null, autorenew: false, contract: 'Пример' }), /Пример: запрет списания не остановит/);
});

test('подписи', () => {
  assert.equal(blockedText(['Стандарт']), 'Тариф «Стандарт» запрещён клиенту');
  assert.equal(plain(blockedText(['Стандарт', 'Премиум'])), 'Запрещено клиенту: 2 тарифа');
  assert.match(madeText(block()), /^support@example\.com, /);
  assert.doesNotMatch(madeText(block({ admin: null })), /^,/);
});
