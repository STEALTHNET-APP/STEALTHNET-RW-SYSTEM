import assert from 'node:assert/strict';
import { test } from 'node:test';
import { sameTelegram, telegramIds, telegramProblem, telegramText } from './telegramIds.ts';

test('несколько Telegram ID через запятую, пробелы и дубли не мешают', () => {
  assert.deepEqual(telegramIds(''), { ids: [], bad: null });
  assert.deepEqual(telegramIds('   '), { ids: [], bad: null });
  assert.deepEqual(telegramIds('123456789'), { ids: [123456789], bad: null });
  assert.deepEqual(telegramIds('123456789, 987654321'), { ids: [123456789, 987654321], bad: null });
  assert.deepEqual(telegramIds(' 111 ,222,,333 , '), { ids: [111, 222, 333], bad: null });
  assert.deepEqual(telegramIds('111\n222; 333 444'), { ids: [111, 222, 333, 444], bad: null });
  assert.deepEqual(telegramIds('111, 222, 111, 0222'), { ids: [111, 222], bad: null });
  assert.equal(telegramIds('4503599627370495').bad, null);
});

test('неверный Telegram ID называется в ошибке', () => {
  assert.match(telegramIds('123, abc').bad ?? '', /^«abc» не подходит/);
  assert.match(telegramIds('-5').bad ?? '', /^«-5» не подходит/);
  assert.match(telegramIds('0').bad ?? '', /^«0» не подходит/);
  assert.match(telegramIds('@durov').bad ?? '', /«@durov»/);
  assert.match(telegramIds('4503599627370496').bad ?? '', /не подходит/);
  assert.match(telegramIds('12345678901234567').bad ?? '', /не подходит/);
  assert.match(telegramIds('1'.repeat(40)).bad ?? '', /^«1{20}…» не подходит/);
});

test('предел и сравнение списков', () => {
  const twenty = Array.from({ length: 20 }, (_, i) => String(1000 + i)).join(', ');
  assert.equal(telegramProblem(twenty, 20), null);
  assert.equal(telegramProblem(`${twenty}, 1000`, 20), null);
  assert.equal(telegramProblem(`${twenty}, 2000`, 20), 'Не больше 20 Telegram ID, сейчас 21');
  assert.match(telegramProblem('12, x', 20) ?? '', /«x»/);
  assert.equal(telegramText([1, 2, 3]), '1, 2, 3');
  assert.equal(telegramText([]), '');
  assert.ok(sameTelegram('111, 222', '111,222 '));
  assert.ok(sameTelegram('111, 222, 111', '111, 222'));
  assert.ok(!sameTelegram('111, 222', '222, 111'));
  assert.ok(!sameTelegram('111', '111, 222'));
  assert.ok(!sameTelegram('111, x', '111'));
});
