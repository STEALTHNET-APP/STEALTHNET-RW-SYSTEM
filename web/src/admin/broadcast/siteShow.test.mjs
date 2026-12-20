import { registerHooks } from 'node:module';
import assert from 'node:assert/strict';
import { test } from 'node:test';

registerHooks({
  resolve(specifier, context, next) {
    if (specifier.startsWith('.') && !/\.[a-z]+$/.test(specifier)) {
      return next(`${specifier}.ts`, context);
    }
    return next(specifier, context);
  },
});

const { channelLabel, hasBot, hasEmail, isBotOnlySection, reachTotal, statusLine, videoProblem } = await import('./model.ts');
const {
  cardDays,
  ruleSiteBody,
  ruleSiteFrom,
  ruleSiteOk,
  siteBody,
  siteCount,
  siteFact,
  siteFrom,
  siteReach,
  siteShown,
  siteState,
  siteTail,
  untilProblem,
} = await import('./siteShow.ts');

const now = new Date('2026-12-17T12:00:00Z');
const plain = (text) => text.replaceAll(' ', ' ');
const draft = (more) => ({ shown: true, card: false, limited: false, until: '2026-12-24T23:59', ...more });

test('новая рассылка показывается на сайте без карточки и срока', () => {
  const start = siteFrom(null, now);
  assert.deepEqual({ ...start, until: '' }, { shown: true, card: false, limited: false, until: '' });
  assert.match(start.until, /^2026-12-2[45]T23:59$/);
  assert.deepEqual(siteBody(start, 'bot'), { shown: true, card: false, until: null });
});

test('выключенный показ убирает карточку и срок', () => {
  const off = draft({ shown: false, card: true, limited: true });
  assert.deepEqual(siteBody(off, 'both'), { shown: false, card: false, until: null });
  assert.equal(siteShown(off, 'bot'), false);
});

test('«Только на сайте» показывается всегда', () => {
  const only = draft({ shown: false, card: true });
  assert.equal(siteShown(only, 'site'), true);
  assert.deepEqual(siteBody(only, 'site'), { shown: true, card: true, until: null });
});

test('срок возвращается с сервера тем же временем', () => {
  const body = siteBody(draft({ limited: true }), 'bot');
  const saved = { ...body, until: body.until.replace('.000Z', 'Z') };
  assert.deepEqual(siteBody(siteFrom(saved, now), 'bot'), body);
});

test('пустая дата не отправляется', () => {
  assert.equal(siteBody(draft({ limited: true, until: '' }), 'bot').until, null);
  assert.equal(untilProblem(draft({ limited: true, until: '' }), now, 365), 'Выберите дату и время');
});

test('срок позже начала показа и не дальше года', () => {
  assert.equal(untilProblem(draft(), now, 365), null);
  assert.equal(untilProblem(draft({ limited: true }), now, 365), null);
  assert.equal(untilProblem(draft({ limited: true, until: '2026-12-01T10:00' }), now, 365), 'Выберите время позже, чем начнётся показ');
  assert.equal(untilProblem(draft({ limited: true }), new Date('2026-12-30T10:00:00Z'), 365), 'Выберите время позже, чем начнётся показ');
  assert.equal(untilProblem(draft({ limited: true, until: '2028-01-01T10:00' }), now, 365), 'Не дальше чем на 365 дней вперёд');
});

test('сколько клиентов увидят на сайте', () => {
  const reach = { recipients: 4, stopped: 1, emails: 2, unsubscribed: 0, site: 9 };
  assert.equal(siteReach(reach, true), 9);
  assert.equal(siteReach(reach, false), 0);
  assert.equal(siteReach(null, true), 0);
  assert.equal(siteReach({ ...reach, site: null }, true), 0);
  assert.equal(reachTotal(reach, 'site'), 9);
  assert.equal(reachTotal({ ...reach, site: null }, 'site'), 0);
  assert.equal(reachTotal(reach, 'bot'), 4);
  assert.equal(reachTotal(reach, 'both'), 6);
  assert.equal(plain(siteTail(9)), ' На сайте покажем 9 клиентам.');
  assert.equal(siteTail(0), '');
});

test('сайт — не бот и не почта', () => {
  assert.deepEqual(['bot', 'email', 'both', 'site'].map(hasBot), [true, false, true, false]);
  assert.deepEqual(['bot', 'email', 'both', 'site'].map(hasEmail), [false, true, true, false]);
  assert.equal(channelLabel('site'), 'только на сайте');
  assert.equal(channelLabel('both'), 'в бот и на почту');
});

test('MP4 с компьютера доступен для показа только на сайте, видео из Telegram требует бота', () => {
  const mp4 = { kind: 'video', telegram: false };
  const remote = { ...mp4, telegram: true };
  const disk = { ...mp4, disk: true };
  assert.equal(videoProblem('site', mp4), null);
  assert.equal(videoProblem('site', disk), null);
  assert.match(videoProblem('site', remote), /MP4/);
  assert.match(videoProblem('site', { ...disk, missing: true }), /заново/);
  for (const channel of ['bot', 'both']) {
    assert.equal(videoProblem(channel, mp4), null);
    assert.equal(videoProblem(channel, remote), null);
    assert.match(videoProblem(channel, disk), /только на сайте/);
  }
  for (const video of [mp4, remote, disk]) {
    assert.match(videoProblem('email', video), /почту/);
  }
  for (const channel of ['site', 'email', 'bot', 'both']) {
    assert.equal(videoProblem(channel, null), null);
    assert.equal(videoProblem(channel, { kind: 'photo' }), null);
  }
});

const empty = { total: 0, sent: 0, failed: 0, blocked: 0, skipped: 0, pending: 0 };
const row = (more) => ({ status: 'done', send_at: null, started_at: now.toISOString(), finished_at: now.toISOString(), progress: empty, notice: null, mail_notice: null, site: null, ...more });

test('строка состояния рассылки без получателей в боте', () => {
  assert.equal(statusLine(row()).text, 'Получателей не нашлось');
  assert.equal(statusLine(row({ site: 0 })).text, 'Получателей не нашлось');
  assert.match(statusLine(row({ site: 12 })).text, /^Опубликована /);
  assert.equal(statusLine(row({ site: 12 })).tone, 'ok');
  assert.match(statusLine(row({ site: { shown: true, card: false, until: null, total: 3, seen: 0, closed: 0, clicked: 0 } })).text, /^Опубликована /);
  assert.match(statusLine(row({ site: 12, progress: { ...empty, total: 5, sent: 5 } })).text, /^Отправлена /);
});

test('число на сайте в списке', () => {
  assert.equal(plain(siteCount(1300)), 'на сайте 1 300');
  assert.equal(siteCount(0), null);
  assert.equal(siteCount(null), null);
});

test('подробности запланированной рассылки', () => {
  assert.equal(siteFact({ shown: false, card: false, until: null }), 'Не показывать');
  assert.equal(siteFact({ shown: true, card: false, until: null }), 'Только в уведомлениях');
  assert.match(siteFact({ shown: true, card: true, until: '2026-12-24T20:59:00Z' }), /^Всплывающей карточкой и в уведомлениях, до /);
});

test('идёт ли показ на сайте', () => {
  const view = (until) => ({ shown: true, card: false, until, total: 3, seen: 0, closed: 0, clicked: 0 });
  const started = '2026-12-10T12:00:00Z';
  const old = '2026-08-01T12:00:00Z';
  assert.deepEqual(siteState(view(null), started, 90, now), { text: 'Показывается', live: true, over: false });
  assert.equal(siteState(view('2026-12-20T12:00:00Z'), started, 90, now).live, true);
  assert.deepEqual([siteState(view('2026-12-16T12:00:00Z'), started, 90, now)].map(({ live, over }) => ({ live, over })), [{ live: false, over: false }]);
  assert.deepEqual(siteState(view(null), old, 90, now), { text: 'Показ закончен: прошло больше 90 дней', live: false, over: true });
  assert.equal(siteState(view('2026-12-20T12:00:00Z'), old, 90, now).live, true);
  assert.equal(siteState(view('2026-12-16T12:00:00Z'), old, 90, now).over, true);
});

test('правило показывается на сайте без карточки', () => {
  const start = ruleSiteFrom(null);
  assert.deepEqual(start, { shown: true, card: false, days: '3' });
  assert.deepEqual(ruleSiteBody(start, 90), { shown: true, card: false, days: 3 });
  const saved = { shown: true, card: true, days: 14 };
  assert.deepEqual(ruleSiteBody(ruleSiteFrom(saved), 90), saved);
});

test('правило без показа на сайте не всплывает карточкой', () => {
  const off = { shown: false, card: true, days: '5' };
  assert.deepEqual(ruleSiteBody(off, 90), { shown: false, card: false, days: 5 });
  assert.equal(ruleSiteOk({ ...off, days: '' }, 90), true);
});

test('карточка правила всплывает от одного дня до предела', () => {
  const card = (days) => ({ shown: true, card: true, days });
  assert.equal(cardDays(card('1'), 90), 1);
  assert.equal(cardDays(card('90'), 90), 90);
  for (const wrong of ['', '0', '91', '1.5', 'два']) {
    assert.equal(cardDays(card(wrong), 90), null, wrong);
    assert.equal(ruleSiteOk(card(wrong), 90), false, wrong);
    assert.equal(ruleSiteOk({ ...card(wrong), card: false }, 90), true, wrong);
  }
  assert.equal(ruleSiteBody(card(''), 90).days, 3);
});

test('внешние модули показываются только в Telegram, обычные разделы и ссылки остаются на сайте', () => {
  const buttons = [{ section: 'xm:game' }, { section: 'buy' }, { section: 'xm:wheel' }, { url: 'https://example.org' }, { section: 'scr:go:42:s3' }];
  assert.deepEqual(buttons.filter((button) => !isBotOnlySection(button.section)), [buttons[1], buttons[3]]);
});
