import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  blank,
  checkedText,
  draftProblem,
  foundText,
  fromChannel,
  groupId,
  groups,
  hour,
  kindsLine,
  needsGroup,
  PERIODS,
  periodDates,
  periodName,
  quietLine,
  quietNote,
  recipients,
  recipientsText,
  requestBody,
  sameSchedule,
  scheduleOf,
  stateLine,
  switchType,
  targetLine,
  topicsLine,
  TYPES,
} from './model.ts';

const when = (iso) => iso.slice(11, 16);

const kinds = [
  { kind: 'sales', title: 'Новые оплаты', topic: 'Оплаты', group: 'Деньги', critical: false },
  { kind: 'support', title: 'Обращения в поддержку', topic: 'Поддержка', group: 'Клиенты', critical: false },
  { kind: 'nodes', title: 'Ноды', topic: 'Ноды', group: 'Инфраструктура', critical: true },
  { kind: 'security', title: 'Безопасность: вход и журнал действий', topic: 'Безопасность', group: 'Безопасность', critical: true },
];

const base = {
  id: 1,
  type: 'discord',
  name: 'Дежурные',
  target: 'discord.com/api/webhooks/…9f3k',
  email: null,
  endpoint_id: null,
  telegram: null,
  kinds: ['nodes', 'security'],
  quiet: { from: 23, to: 8 },
  active: true,
  failures: 0,
  last_ok_at: null,
  last_error: null,
  last_error_at: null,
  pending: 0,
  held: 0,
  problem: null,
};

test('виды группируются в порядке прихода, критичные выбраны для нового канала', () => {
  assert.deepEqual(
    groups(kinds).map((g) => [g.title, g.items.length]),
    [
      ['Деньги', 1],
      ['Клиенты', 1],
      ['Инфраструктура', 1],
      ['Безопасность', 1],
    ],
  );
  const draft = blank(kinds, 'discord');
  assert.equal(draft.type, 'discord');
  assert.deepEqual(draft.kinds, ['nodes', 'security']);
  assert.equal(draft.quiet, null);
  assert.equal(blank(kinds, 'email').type, 'email');
});

test('строка видов и тихих часов', () => {
  assert.equal(kindsLine(['security', 'nodes'], kinds), 'Ноды, Безопасность');
  assert.equal(kindsLine(['sales', 'support', 'nodes', 'security'], kinds), 'Все уведомления');
  assert.equal(quietLine({ from: 23, to: 8 }), 'Тихие часы 23:00–08:00');
  assert.equal(quietLine(null), 'Без тихих часов');
  assert.equal(hour(0), '00:00');
  assert.match(quietNote({ from: 23, to: 8 }, '+03:00'), /одним сообщением в 08:00\. Время — по часам панели, UTC\+03:00\.$/);
});

test('состояние канала', () => {
  assert.deepEqual(stateLine(base, when), { text: 'Включён · сообщений ещё не было', tone: 'muted' });
  assert.deepEqual(stateLine({ ...base, last_ok_at: '2026-12-09T14:02:00Z', held: 2, pending: 2 }, when), {
    text: 'Работает · последнее сообщение 14:02 · до конца тихих часов ждут 2',
    tone: 'muted',
  });
  assert.equal(stateLine({ ...base, type: 'email', last_ok_at: '2026-12-09T13:40:00Z' }, when).text, 'Работает · письмо ушло 13:40');
  assert.deepEqual(stateLine({ ...base, failures: 2, last_error: 'Slack ответил кодом 404', pending: 3, held: 1 }, when), {
    text: 'Не доставляется: Slack ответил кодом 404. Ждут повтора: 2 · до конца тихих часов ждёт 1',
    tone: 'bad',
  });
  assert.deepEqual(stateLine({ ...base, problem: 'письма не уйдут: модуль «Почта» выключен' }, when), {
    text: 'Письма не уйдут: модуль «Почта» выключен',
    tone: 'bad',
  });
  assert.equal(stateLine({ ...base, active: false, problem: 'что-то' }, when).tone, 'muted');
  assert.equal(checkedText({ ok: true, error: null }), 'Пробное сообщение отправлено — проверьте канал');
  assert.equal(checkedText({ ok: false, error: 'Discord ответил кодом 404' }), 'Проверка не прошла: Discord ответил кодом 404');
});

test('тело запроса зависит от вида канала, пустой адрес не меняет старый', () => {
  const draft = fromChannel(base);
  assert.equal(draft.url, '');
  assert.deepEqual(requestBody({ ...draft, name: '  Ночная смена ' }), {
    type: 'discord',
    name: 'Ночная смена',
    kinds: ['nodes', 'security'],
    quiet: { from: 23, to: 8 },
  });
  assert.equal(requestBody({ ...draft, url: ' https://discord.com/api/webhooks/1/x ' }).url, 'https://discord.com/api/webhooks/1/x');
  assert.deepEqual(requestBody({ ...blank(kinds, 'email'), email: ' ops@example.com ' }), {
    type: 'email',
    name: '',
    kinds: ['nodes', 'security'],
    quiet: null,
    email: 'ops@example.com',
  });
  assert.deepEqual(requestBody({ ...blank(kinds, 'webhook'), endpoint: 4 }).endpoint_id, 4);
});

const reports = { day: true, week: false, month: false, hour: 9, shown: 'day', analytics: true, group: false, topic: null };

test('получатели отчётов: группа и включённые каналы с видом «Отчёты»', () => {
  const data = {
    channels: [
      { ...base, name: 'Дежурные', kinds: ['nodes', 'reports'] },
      { ...base, id: 2, type: 'email', name: 'Финансы', kinds: ['reports'] },
      { ...base, id: 3, name: 'Выключенный', kinds: ['reports'], active: false },
      { ...base, id: 4, name: 'Без отчётов', kinds: ['nodes'] },
    ],
    group: { linked: true, title: 'Админы' },
    reports,
  };
  assert.deepEqual(recipients(data), ['«Дежурные» · Discord', '«Финансы» · Почта']);
  const grouped = { ...data, reports: { ...reports, group: true, topic: 'Отчёты' } };
  assert.deepEqual(recipients(grouped), ['группа «Админы» (тема «Отчёты»)', '«Дежурные» · Discord', '«Финансы» · Почта']);
  assert.equal(
    recipientsText(recipients(grouped)),
    'Приходит туда, где отмечен вид «Отчёты по расписанию»: сейчас это группа «Админы» (тема «Отчёты»), «Дежурные» · Discord и «Финансы» · Почта.',
  );
  assert.match(recipientsText(['«Финансы» · Почта']), /сейчас это «Финансы» · Почта\.$/);
  assert.match(recipientsText([]), /^Придёт туда, где отмечен вид/);
});

test('расписание отчётов: сравнение и подписи периодов', () => {
  const draft = scheduleOf(reports);
  assert.deepEqual(draft, { day: true, week: false, month: false, hour: 9 });
  assert.equal(sameSchedule(draft, reports), true);
  assert.equal(sameSchedule({ ...draft, hour: 10 }, reports), false);
  assert.equal(sameSchedule({ ...draft, month: true }, reports), false);
  assert.equal(periodName('week'), 'за неделю');
  assert.equal(periodDates('day'), 'за вчера');
  assert.deepEqual(
    PERIODS.map(([period]) => period),
    ['day', 'week', 'month'],
  );
});

const managerKinds = [
  ...kinds,
  { kind: 'support_replies', title: 'Ответы поддержки', topic: 'Ответы поддержки', group: 'Клиенты', critical: false },
  { kind: 'prizes', title: 'Призы, которые выдаёт администратор', topic: 'Призы', group: 'Клиенты', critical: false },
  { kind: 'withdrawals', title: 'Заявки на вывод', topic: 'Выводы', group: 'Деньги', critical: false },
];

const managers = {
  ...base,
  id: 7,
  type: 'telegram',
  name: 'Менеджеры',
  target: 'Менеджеры VPN',
  telegram: { bot: 'managers_bot', chat_id: -1001234567890, title: 'Менеджеры VPN', forum: true, by_topic: true, topics_problem: null },
};

const unlinked = { ...managers, telegram: { ...managers.telegram, chat_id: null, title: null, forum: false }, problem: 'осталось подключить группу' };

test('новый канал начинается с группы менеджеров и её видов', () => {
  assert.equal(TYPES[0], 'telegram');
  const draft = blank(managerKinds);
  assert.equal(draft.type, 'telegram');
  assert.equal(draft.byTopic, true);
  assert.deepEqual([...draft.kinds].sort(), ['prizes', 'support', 'support_replies', 'withdrawals']);
  const discord = switchType(draft, 'discord', managerKinds);
  assert.equal(discord.type, 'discord');
  assert.deepEqual(discord.kinds, ['nodes', 'security']);
  assert.deepEqual([...switchType(discord, 'telegram', managerKinds).kinds].sort(), ['prizes', 'support', 'support_replies', 'withdrawals']);
  assert.deepEqual(switchType({ ...draft, kinds: ['sales'] }, 'slack', managerKinds).kinds, ['sales']);
});

test('ID группы принимается с пробелами и длинным минусом, остальное отклоняется', () => {
  assert.equal(groupId(' -100 1234567890 '), -1001234567890);
  assert.equal(groupId('\u22121001234567890'), -1001234567890);
  assert.equal(groupId('\u20135'), -5);
  for (const bad of ['', '100', '@managers', '-12a', '--5', '-1234567890123456', 'https://t.me/c/1']) {
    assert.equal(groupId(bad), null, bad);
  }
  const draft = blank(managerKinds);
  assert.equal(draftProblem(draft), null);
  assert.equal(draftProblem({ ...draft, chat: '-1001' }), null);
  assert.match(draftProblem({ ...draft, chat: '1001' }), /число с минусом/);
  assert.equal(draftProblem({ ...draft, type: 'email', chat: '1001' }), null);
});

test('тело запроса группы: токен и ID только если вписаны', () => {
  assert.deepEqual(requestBody({ ...blank(managerKinds), name: ' Менеджеры ', token: ' 700:abc ', kinds: ['prizes'] }), {
    type: 'telegram',
    name: 'Менеджеры',
    kinds: ['prizes'],
    quiet: null,
    token: '700:abc',
    by_topic: true,
  });
  const draft = fromChannel(managers);
  assert.equal(draft.token, '');
  assert.equal(draft.chat, '-1001234567890');
  assert.deepEqual(requestBody({ ...draft, byTopic: false }), {
    type: 'telegram',
    name: 'Менеджеры',
    kinds: ['nodes', 'security'],
    quiet: { from: 23, to: 8 },
    chat_id: -1001234567890,
    by_topic: false,
  });
  assert.equal(fromChannel(unlinked).chat, '');
  assert.equal(fromChannel(base).byTopic, true);
});

test('строки канала группы', () => {
  assert.equal(needsGroup(base), false);
  assert.equal(needsGroup(managers), false);
  assert.equal(needsGroup(unlinked), true);
  assert.equal(targetLine(base), 'discord.com/api/webhooks/…9f3k');
  assert.equal(targetLine(managers), '«Менеджеры VPN» · бот @managers_bot');
  assert.equal(targetLine(unlinked), 'бот @managers_bot');
  assert.equal(targetLine({ ...managers, telegram: { ...managers.telegram, title: null } }), 'группа -1001234567890 · бот @managers_bot');
  assert.match(topicsLine(managers.telegram), /раскладываются по темам/);
  assert.match(topicsLine({ ...managers.telegram, by_topic: false }), /без раскладки/);
  assert.match(topicsLine({ ...managers.telegram, forum: false }), /^Темы выключены/);
  assert.equal(topicsLine({ ...managers.telegram, topics_problem: 'темы не создаются' }), 'Темы не создаются');
  assert.deepEqual(stateLine(unlinked, when), { text: 'Осталось подключить группу', tone: 'warn' });
  assert.equal(stateLine({ ...unlinked, active: false }, when).tone, 'muted');
  assert.equal(foundText({ found: true, problem: null, channel: managers }), 'Группа «Менеджеры VPN» подключена, пробное сообщение отправлено');
  assert.equal(
    foundText({ found: true, problem: 'боту запрещено писать в этой группе', channel: unlinked }),
    'Группа подключена, но пробное сообщение не дошло: боту запрещено писать в этой группе',
  );
});
