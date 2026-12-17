import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import test from 'node:test';

registerHooks({
  resolve(specifier, context, next) {
    if (specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier)) {
      return next(`${specifier}.ts`, context);
    }
    return next(specifier, context);
  },
});

const { clientNames, holdNotes, hoursOf, hoursText, skipText } = await import('./limitClients.ts');

const plain = (text) => text.replace(/ /g, ' ');
const person = (id) => ({ id, client: null });

test('срок меры принимает целые часы от 1 до 720', () => {
  assert.equal(hoursOf('72'), 72);
  assert.equal(hoursOf(' 1 '), 1);
  assert.equal(hoursOf('720'), 720);
  for (const bad of ['', ' ', '0', '721', '-5', '1.5', 'сутки']) {
    assert.equal(hoursOf(bad), null, bad);
  }
});

test('целые сутки называются сутками', () => {
  assert.equal(plain(hoursText(72)), '3 суток');
  assert.equal(plain(hoursText(24)), '1 сутки');
  assert.equal(plain(hoursText(5)), '5 часов');
});

test('о недельном правиле и неоплате предупреждают только там, где это случится', () => {
  const week = holdNotes('disable', 'week', 72);
  assert.equal(week.length, 2);
  assert.match(week[0], /до конца недели/);
  assert.match(week[1], /не может её оплатить/);
  assert.equal(holdNotes('disable', 'week', 168).length, 1);
  assert.match(holdNotes('squad', 'day', 5)[0], /до конца суток/);
  assert.match(holdNotes('squad', 'day', 72)[0], /срок начнётся заново/);
  assert.deepEqual(holdNotes('squad', 'week', null), []);
  assert.deepEqual(holdNotes('none', 'week', 72), []);
});

test('список хранится номерами без повторов, пустой стирается', () => {
  assert.equal(skipText([12, 7, 12]), '7, 12');
  assert.equal(skipText([]), null);
});

test('длинный список клиентов сокращается', () => {
  const text = clientNames([1, 2, 3, 4, 5].map(person));
  assert.match(text, /и ещё 2$/);
  assert.doesNotMatch(clientNames([1, 2].map(person)), /и ещё/);
});
