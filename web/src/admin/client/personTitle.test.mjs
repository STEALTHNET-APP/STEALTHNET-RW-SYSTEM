import assert from 'node:assert/strict';
import { test } from 'node:test';
import { personTitle } from './personTitle.ts';

const login = (kind, value, meta = null) => ({ id: 1, client_id: 47, kind, value, verified: true, meta });
const card = (identities, login_name) => ({ client: { id: 47 }, identities, login_name });

const yandex = login('yandex', 'id:1001', { email: 'ivan.petrov@example.com', login: 'ivan-login' });

test('клиент, вошедший через Яндекс, назван именем от сервера, а не номером', () => {
  assert.equal(personTitle(card([yandex], 'ivan.petrov'), null), 'ivan.petrov');
  assert.equal(personTitle(card([yandex], 'ivan.petrov'), 'user_47'), 'ivan.petrov');
});

test('без почты и логина остаются имя из Remnawave и номер', () => {
  const bare = login('yandex', 'id:1002', { namespace: 'id' });
  assert.equal(personTitle(card([bare]), 'user_47'), 'user_47');
  assert.equal(personTitle(card([bare], null), null), 'Клиент 47');
});

test('Telegram, имя из Google и привязанная почта по-прежнему важнее', () => {
  const telegram = login('telegram', '5001', { first_name: 'Анна', last_name: ' Котова ' });
  const google = login('google', 'g-1', { name: 'Анна К.', email: 'anna.k@example.com' });
  const email = login('email', 'anna@example.com');
  assert.equal(personTitle(card([yandex, telegram]), null), 'Анна Котова');
  assert.equal(personTitle(card([yandex, login('telegram', '5001', {})]), null), 'id 5001');
  assert.equal(personTitle(card([email, google]), null), 'Анна К.');
  assert.equal(personTitle(card([yandex, email]), null), 'anna');
});
