import { test } from 'node:test';
import assert from 'node:assert/strict';
import { CAPTION_VARS, fillCaption, unknownCaptionVar } from './backupCaption.ts';

test('подпись к копии заполняется примерами, значения экранируются, чужие скобки остаются', () => {
  const samples = { brand: 'A&B <VPN>', size: '1,5 МБ', sha256: 'ab12' };
  assert.equal(fillCaption('<b>{brand}</b> · {size}\n<code>{sha256}</code>', samples), '<b>A&amp;B &lt;VPN&gt;</b> · 1,5 МБ\n<code>ab12</code>');
  assert.equal(fillCaption('{name} {Brand} { brand } {', samples), '{name} {Brand} { brand } {');
});

test('в подписи можно только известные подстановки', () => {
  assert.equal(unknownCaptionVar('<b>{brand}</b> {date} {disk} {sha256}'), null);
  assert.equal(unknownCaptionVar('{disk_used} из {disk_total} ({disk_percent})'), null);
  assert.equal(unknownCaptionVar('{brand} {name} {other}'), 'Подстановки {name} нет');
  assert.equal(unknownCaptionVar('{Brand} {}'), null);
  assert.deepEqual(
    CAPTION_VARS.map(([name]) => name),
    ['brand', 'date', 'kind', 'size', 'counts', 'clients', 'subscriptions', 'payments', 'panel_version', 'remnawave_version', 'postgres', 'disk', 'disk_used', 'disk_total', 'disk_percent', 'sha256', 'encryption'],
  );
});
