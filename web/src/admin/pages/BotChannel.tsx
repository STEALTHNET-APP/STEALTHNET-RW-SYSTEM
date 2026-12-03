import { NBSP, dateLong, money, plural, timeHM, type Money } from '../../lib/format';
import type { Currency } from '../../lib/types';
import { fromRaw, toRaw } from '../tariffs/model';
import { BONUS_LIMIT_MINOR, bonusLimitText, unitOf } from './emailReminder';

export type ChannelMode = 'off' | 'suggest' | 'require';

export type ChannelProblem = { chat_id: number; reason: string; since: string };

export type ChannelView = {
  mode: ChannelMode;
  chat: string | null;
  title: string | null;
  link: string | null;
  url: string | null;
  remind_days: number;
  problem: ChannelProblem | null;
  member_hours: number;
  remind_min: number;
  remind_max: number;
  bonus: Money | null;
  currency: Currency;
  bonus_given: { clients: number; amount: Money };
};

export type ChannelForm = { mode: ChannelMode; chat: string; link: string; days: string; bonus: string };

export type ChannelBody = { mode: ChannelMode; chat: string; link: string; remind_days: number; bonus_minor: number | null };

const MODES: Array<[ChannelMode, string]> = [
  ['off', 'Выключена'],
  ['suggest', 'Советовать'],
  ['require', 'Требовать'],
];

const CHAT_RE = /^(?:-\d{5,20}|@?[A-Za-z][A-Za-z0-9_]{3,31}|(?:https?:\/\/)?(?:t|telegram)\.me\/[A-Za-z][A-Za-z0-9_]{3,31}\/?)$/;
const LINK_RE = /^(?:https?:\/\/)?(?:t|telegram)\.me\/[A-Za-z0-9+_\-/?=&]+$/;

export function channelForm(view: ChannelView): ChannelForm {
  const bonus = view.bonus && view.bonus.currency === view.currency ? toRaw(view.bonus.minor, view.currency) : '';
  return { mode: view.mode, chat: view.chat ?? '', link: view.link ?? '', days: String(view.remind_days), bonus };
}

export function channelChanged(form: ChannelForm, view: ChannelView): boolean {
  const saved = channelForm(view);
  return (
    form.mode !== saved.mode ||
    form.chat.trim() !== saved.chat ||
    form.link.trim() !== saved.link ||
    form.days !== saved.days ||
    bonusMinor(form, view.currency) !== bonusMinor(saved, view.currency)
  );
}

function bonusMinor(form: ChannelForm, currency: Currency): number | null | 'bad' {
  const minor = fromRaw(form.bonus, currency);
  if (minor === 'bad' || (minor !== null && minor > BONUS_LIMIT_MINOR)) {
    return 'bad';
  }
  return minor === 0 ? null : minor;
}

function chatProblem(form: ChannelForm): string | null {
  const chat = form.chat.trim();
  if (chat === '') {
    return form.mode === 'off' ? null : 'Укажите канал: его имя (@channel) или номер (-100…)';
  }
  if (/\/(?:\+|joinchat)/.test(chat)) {
    return 'Это пригласительная ссылка: вставьте её в поле ниже, а здесь укажите номер канала (-100…)';
  }
  return CHAT_RE.test(chat) ? null : 'Имя канала — латиница, цифры и _, например @channel. Номер начинается с -100';
}

function linkProblem(form: ChannelForm): string | null {
  const link = form.link.trim();
  return link === '' || (link.length <= 200 && LINK_RE.test(link)) ? null : 'Нужна ссылка на Telegram: https://t.me/+AbCdEf или https://t.me/channel';
}

function daysBad(form: ChannelForm, view: ChannelView): boolean {
  const value = Number(form.days);
  return form.days === '' || !Number.isInteger(value) || value < view.remind_min || value > view.remind_max;
}

export function channelInvalid(form: ChannelForm, view: ChannelView): boolean {
  return chatProblem(form) !== null || linkProblem(form) !== null || daysBad(form, view) || bonusMinor(form, view.currency) === 'bad';
}

export function channelBody(form: ChannelForm, currency: Currency): ChannelBody {
  const bonus = bonusMinor(form, currency);
  return { mode: form.mode, chat: form.chat.trim(), link: form.link.trim(), remind_days: Number(form.days), bonus_minor: bonus === 'bad' ? null : bonus };
}

function modeText(mode: ChannelMode): string {
  switch (mode) {
    case 'off':
      return 'Бот не проверяет подписку и не напоминает о канале';
    case 'suggest':
      return 'Бот никого не закрывает: после главного меню на /start он предлагает подписаться тем, кто ещё не подписан';
    case 'require':
      return 'Неподписанным бот и мини-приложение показывают просьбу подписаться. Кто хоть раз платил или получил подписку не пробным периодом и не по промокоду, пользуется ботом как обычно и видит только напоминание. Поддержка, оплата счетов и звёздами работают всегда';
  }
}

function since(iso: string): string {
  const date = new Date(iso);
  const today = new Date();
  const same = date.getFullYear() === today.getFullYear() && date.getMonth() === today.getMonth() && date.getDate() === today.getDate();
  return same ? timeHM(iso) : `${dateLong(iso)}, ${timeHM(iso)}`;
}

function sentence(text: string): string {
  const trimmed = text.trim().replace(/\.$/, '');
  return trimmed ? `${trimmed.charAt(0).toUpperCase()}${trimmed.slice(1)}.` : '';
}

type Props = {
  view: ChannelView;
  form: ChannelForm;
  busy: boolean;
  checking: boolean;
  checkError: string | null;
  onChange: (patch: Partial<ChannelForm>) => void;
  onCheck: () => void;
};

function givenText(given: { clients: number; amount: Money }): string {
  return `Получили ${given.clients}${NBSP}${plural(given.clients, 'клиент', 'клиента', 'клиентов')} на ${money(given.amount)}`;
}

function BonusRow({ view, form, busy, onChange }: Pick<Props, 'view' | 'form' | 'busy' | 'onChange'>) {
  const bad = bonusMinor(form, view.currency) === 'bad';
  return (
    <div className="row">
      <label htmlFor="channel-bonus" className="rl">
        Бонус за подписку
      </label>
      <div className="rc">
        <span className="gen-line">
          <input
            id="channel-bonus"
            className="fld num"
            style={{ width: 110 }}
            inputMode="decimal"
            placeholder="0"
            value={form.bonus}
            aria-invalid={bad}
            aria-describedby="channel-bonus-hint"
            onChange={(e) => onChange({ bonus: e.target.value })}
            disabled={busy}
          />
          <span className="muted">{unitOf(view.currency)}</span>
        </span>
        <span id="channel-bonus-hint" className={bad ? 'err' : 'cap'}>
          {bad
            ? `Сумма от 0 до ${bonusLimitText(view.currency)}`
            : 'Пусто — без бонуса. Начисляется на баланс, когда бот видит подписку: один раз на клиента и на Telegram-аккаунт. При отписке не снимается, заблокированным не начисляется'}
        </span>
        {view.bonus_given.clients > 0 ? <span className="cap">{givenText(view.bonus_given)}</span> : null}
      </div>
    </div>
  );
}

export function BotChannel({ view, form, busy, checking, checkError, onChange, onCheck }: Props) {
  const chatError = chatProblem(form);
  const linkError = linkProblem(form);
  const daysError = daysBad(form, view);
  const name = view.title ?? view.chat ?? '';
  const watched = view.mode !== 'off' && view.chat !== null;
  return (
    <section className="sec" aria-labelledby="bot-channel-h">
      <div className="sec-head">
        <h2 id="bot-channel-h" className="section-title">
          Подписка на канал
        </h2>
        <span className="muted">Бот проверяет, подписан ли клиент на ваш Telegram-канал</span>
      </div>
      <div className="row">
        <span className="rl">Режим</span>
        <div className="rc">
          <span role="group" aria-label="Подписка на канал" className="segs">
            {MODES.map(([key, label]) => (
              <button key={key} type="button" aria-pressed={form.mode === key} onClick={() => onChange({ mode: key })} disabled={busy}>
                {label}
              </button>
            ))}
          </span>
          <span className="cap">{modeText(form.mode)}</span>
        </div>
      </div>
      <div className="row">
        <label htmlFor="channel-chat" className="rl">
          Канал
        </label>
        <div className="rc">
          <input
            id="channel-chat"
            className="field"
            value={form.chat}
            placeholder="@channel"
            maxLength={64}
            spellCheck={false}
            aria-invalid={chatError !== null}
            aria-describedby="channel-chat-hint"
            onChange={(e) => onChange({ chat: e.target.value })}
            disabled={busy}
            style={{ maxWidth: 320 }}
          />
          <span id="channel-chat-hint" className={chatError ? 'err' : 'cap'}>
            {chatError ?? 'Имя канала (@channel) или его номер (-100…). Бот должен быть администратором канала'}
          </span>
        </div>
      </div>
      <div className="row">
        <label htmlFor="channel-link" className="rl">
          Ссылка для кнопки
        </label>
        <div className="rc">
          <input
            id="channel-link"
            className="field"
            value={form.link}
            placeholder="https://t.me/+AbCdEf"
            maxLength={200}
            spellCheck={false}
            aria-invalid={linkError !== null}
            aria-describedby="channel-link-hint"
            onChange={(e) => onChange({ link: e.target.value })}
            disabled={busy}
            style={{ maxWidth: 420 }}
          />
          <span id="channel-link-hint" className={linkError ? 'err' : 'cap'}>
            {linkError ?? 'Для закрытого канала вставьте пригласительную ссылку вида https://t.me/+AbCdEf. Открытому каналу она не нужна: кнопка поведёт на его имя'}
          </span>
        </div>
      </div>
      <div className="row">
        <label htmlFor="channel-days" className="rl">
          Напоминание
        </label>
        <div className="rc">
          <span className="gen-line">
            <span className="muted">не чаще раза в</span>
            <input
              id="channel-days"
              className="fld num"
              inputMode="numeric"
              value={form.days}
              aria-invalid={daysError}
              onChange={(e) => onChange({ days: e.target.value.replace(/\D/g, '').slice(0, 2) })}
              disabled={busy}
            />
            <span className="muted">{plural(Number(form.days) || 0, 'день', 'дня', 'дней')}</span>
          </span>
          <span className={daysError ? 'err' : 'cap'}>
            {daysError ? `От ${view.remind_min} до ${view.remind_max} дней` : 'Отдельное сообщение после главного меню на /start. Новый клиент видит его сразу'}
          </span>
        </div>
      </div>
      {form.mode !== 'off' ? <BonusRow view={view} form={form} busy={busy} onChange={onChange} /> : null}
      {watched ? (
        <div className="row">
          <span className="rl">Проверка</span>
          <div className="rc">
            {view.problem ? (
              <>
                <span className="bot-state">
                  <strong className="bot-warn" aria-live="polite">
                    Не работает с {since(view.problem.since)}
                  </strong>
                  <button type="button" className="b34 hov" onClick={onCheck} disabled={busy || checking}>
                    {checking ? 'Проверяем…' : 'Проверить сейчас'}
                  </button>
                </span>
                <span className="cap">
                  {sentence(view.problem.reason)} Пока это так, бот никого не закрывает и не напоминает
                </span>
              </>
            ) : (
              <>
                <span className="bot-state">
                  <strong className="bot-ok" aria-live="polite">
                    Работает
                  </strong>
                  {name ? <span className="muted">бот — администратор канала «{name}»</span> : null}
                </span>
                <span className="cap">
                  Подписку бот запоминает на {view.member_hours}
                  {NBSP}
                  {plural(view.member_hours, 'час', 'часа', 'часов')}
                  {view.mode === 'require' ? ', кнопка «Проверить подписку» проверяет заново' : ''}
                </span>
              </>
            )}
            {checkError ? (
              <span className="err" role="alert">
                {checkError}
              </span>
            ) : null}
          </div>
        </div>
      ) : null}
    </section>
  );
}
