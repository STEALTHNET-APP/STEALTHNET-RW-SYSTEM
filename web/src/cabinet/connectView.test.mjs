import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const source = (path) => readFileSync(new URL(path, import.meta.url), 'utf8');

test('QR-код стоит рядом со «Скопировать» и на телефоне, и на компьютере', () => {
  for (const path of ['./ConnectSteps.tsx', './Subscription.tsx', '../mini/MiniSteps.tsx']) {
    const text = source(path);
    assert.ok(text.includes("t('QR-код')"), path);
    assert.doesNotMatch(text, /!phone \? \(\s*<button[^>]*aria-expanded=\{qr\}/, path);
    assert.doesNotMatch(text, /qrButton = phone \? null/, path);
  }
});

test('кнопки последнего шага показывают и кабинет, и мини-приложение', () => {
  assert.match(source('./ConnectSteps.tsx'), /step\.buttons\?\.length \?/);
  assert.match(source('../mini/MiniSteps.tsx'), /case 'connect':[\s\S]*step\.buttons/);
});

test('«Сохранить» и «Отменить» в настройках Remnawave неактивны, пока менять нечего', () => {
  const row = source('../admin/pages/SettingsRemna.tsx').split('className="save-row"').at(-1);
  assert.match(row, /disabled=\{busy \|\| !dirty\}>\s*Сохранить/);
  assert.match(row, /disabled=\{busy \|\| !touched\}/);
  assert.match(source('../admin/pages/SettingsRemna.tsx'), /const touched = tokenEdit \|\| guardEdit \|\| JSON\.stringify\(work\) !== JSON\.stringify\(base\);/);
});
