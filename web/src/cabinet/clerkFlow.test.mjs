import { test } from 'node:test';
import assert from 'node:assert/strict';
import { clerkLook, clerkReturn, clerkScripts } from './clerkFlow.ts';

test('скрипты Clerk грузятся только с адреса Frontend API из ключа', () => {
  assert.deepEqual(clerkScripts('clerk.example.com'), {
    ui: 'https://clerk.example.com/npm/@clerk/ui@1/dist/ui.browser.js',
    js: 'https://clerk.example.com/npm/@clerk/clerk-js@6/dist/clerk.browser.js',
  });
  assert.equal(clerkScripts(' Fond-Cat-12.clerk.accounts.dev ')?.js, 'https://fond-cat-12.clerk.accounts.dev/npm/@clerk/clerk-js@6/dist/clerk.browser.js');
  for (const bad of ['', 'localhost', 'clerk.example.com/path', 'clerk.example.com:443', 'https://clerk.example.com', 'evil.com#.clerk.dev', '-a.example.com', 'a..example.com', 'clerk.example.com.', `${'a'.repeat(64)}.example.com`]) {
    assert.equal(clerkScripts(bad), null, bad);
  }
});

test('форма открывается сама только после возврата из шага Clerk', () => {
  assert.equal(clerkReturn('#/sso-callback'), true);
  assert.equal(clerkReturn('#/factor-one'), true);
  for (const hash of ['', '#', '#logins', '#email', '/#/sso-callback']) {
    assert.equal(clerkReturn(hash), false, hash);
  }
});

test('оформление формы берёт цвета кабинета и не вылезает за его рамки', () => {
  const look = clerkLook({ primary: 'rgb(255, 77, 121)', primaryInk: 'rgb(16, 17, 20)', danger: 'rgb(192, 38, 45)', ink: 'rgb(14, 17, 22)', muted: 'rgb(95, 103, 115)', surface: 'rgb(255, 255, 255)', line: 'rgb(227, 230, 235)' }, '15px');
  assert.equal(look.variables.colorPrimary, 'rgb(255, 77, 121)');
  assert.equal(look.variables.colorPrimaryForeground, 'rgb(16, 17, 20)');
  assert.equal(look.variables.colorBackground, 'rgb(255, 255, 255)');
  assert.equal(look.variables.fontSize, '15px');
  assert.equal(look.options.elevation, 'flush');
  assert.equal(look.options.logoPlacement, 'none');
  assert.equal(look.elements.cardBox.width, '100%');
  assert.equal(look.elements.cardBox.maxWidth, '100%');
});
