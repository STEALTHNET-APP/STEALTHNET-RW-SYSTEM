import assert from 'node:assert/strict';
import { test } from 'node:test';
import { agentMark, appLinkName, passwordsDone, removedBy } from './subscriptionText.ts';

test('видно, кто отключил устройство', () => {
  assert.equal(removedBy({ by: 'client', admin: null }), 'отключено клиентом');
  assert.equal(removedBy({ by: 'admin', admin: 'owner@example.com' }), 'отключено администратором owner@example.com');
  assert.equal(removedBy({ by: 'admin', admin: null }), 'отключено администратором');
  assert.equal(removedBy({ by: 'panel' }), 'отключено панелью');
  assert.equal(removedBy({ by: 'remnawave' }), 'удалено в Remnawave');
});

test('обычный запрос без отметки, подозрительный с отметкой', () => {
  assert.equal(agentMark(null), null);
  assert.equal(agentMark(undefined), null);
  assert.equal(agentMark('script'), 'похоже на скрипт');
  assert.equal(agentMark('preview'), 'предпросмотр в мессенджере');
  assert.equal(agentMark('empty'), 'приложение не назвалось');
});

test('одинаковые приложения различаются системой', () => {
  const links = [
    { name: 'Happ', platforms: ['iPhone и iPad', 'Android'], link: 'happ://add/1' },
    { name: 'Hiddify', platforms: ['Windows'], link: 'hiddify://import/1' },
    { name: 'Happ', platforms: ['Windows'], link: 'happ://import/1' },
  ];
  assert.equal(appLinkName(links, 0), 'Happ · iPhone и iPad, Android');
  assert.equal(appLinkName(links, 1), 'Hiddify');
  assert.equal(appLinkName(links, 2), 'Happ · Windows');
  assert.equal(appLinkName(links, 3), '');
});

test('после смены паролей сказано, прервались ли подключения', () => {
  assert.match(passwordsDone({ connections_dropped: true }).tail, /получат новые/);
  assert.match(passwordsDone({ connections_dropped: false }).tail, /не прервала/);
});
