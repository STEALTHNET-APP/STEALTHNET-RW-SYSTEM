import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { designOf } from './theme.ts';

const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8');
const tokens = read('../styles/tokens.css');

function names(selector) {
  const start = tokens.indexOf(`\n${selector}{`);
  assert.notEqual(start, -1, selector);
  const body = tokens.slice(start + selector.length + 2, tokens.indexOf('}', start));
  return body.split(';').map((line) => line.split(':')[0].trim());
}

test('у каждого дизайна своя буква, незнакомый открывается как «Акцент»', () => {
  assert.equal(designOf('accent'), 'a');
  assert.equal(designOf('mono'), 'b');
  assert.equal(designOf('amber'), 'c');
  assert.equal(designOf(undefined), 'a');
  assert.equal(designOf('ruby'), 'a');
});

test('«Янтарь» задаёт все цвета клиентских страниц в обеих темах', () => {
  for (const theme of ['dark', 'light']) {
    const amber = new Set([...names('[data-design="c"]'), ...names(`[data-design="c"][data-theme="${theme}"]`)]);
    for (const surface of ['cabinet', 'cabinet-phone', 'mini', 'landing']) {
      const missing = names(`[data-surface="${surface}"][data-theme="${theme}"]`).filter((name) => !amber.has(name));
      assert.deepEqual(missing, [], `${surface}, ${theme}`);
    }
  }
});

test('свой CSS оператора сильнее правил «Янтаря»', () => {
  for (const path of ['../cabinet/amber.css', '../mini/amber.css', '../site/amber.css', '../pay/pay.css', '../open/open.css', '../verify/verify.css', '../site/soon.css']) {
    const heavy = read(path)
      .split('\n')
      .filter((line) => line.replaceAll(":where([data-design='c'])", '').includes('data-design'));
    assert.deepEqual(heavy, [], path);
  }
});
