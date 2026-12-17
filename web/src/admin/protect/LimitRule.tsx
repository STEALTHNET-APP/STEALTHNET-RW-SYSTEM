import { useEffect, useRef, useState } from 'react';
import { rowsOf } from '../pages/mailText';
import { TelegramText } from '../pages/telegram';
import { personName } from '../home/model';
import { useSession } from '../session';
import { ClientSearch, type Picked } from './ClientSearch';
import type { LimitsData } from './Limits';
import { HOLD_HOURS_DEFAULT, HOLD_HOURS_MAX, holdNotes, hoursOf, hoursText, type SkippedClient } from './limitClients';
import {
  commonOf,
  draftProblem,
  followCommon,
  messageLength,
  messageProblem,
  sampleText,
  startOwn,
  type CommonText,
  type Lang,
  type MessageDraft,
  type MessageLook,
  type MessageRules,
  type MessageVar,
} from './limitMessage';
import { tariffGroups, type RuleTariff } from './limitTariffs';
import { AUDIENCES, emptyRule, failText, HOLDS, PERIODS, RESTRICTIONS, ruleInput, SCOPES, type Audience, type RuleAudience, type Restriction, type Rule, type RuleInput } from './model';

export type Target = Audience | 'tariffs';

type RuleTarget = RuleAudience | 'tariffs';

export const TARGETS: Array<[Target, string]> = [...AUDIENCES, ['tariffs', 'Выбранные тарифы']];

const RULE_TARGETS: Array<[RuleTarget, string]> = [...TARGETS, ['clients', 'Выбранные клиенты']];

const SOURCES: Array<['common' | 'own', string]> = [
  ['common', 'Общий текст'],
  ['own', 'Свой текст'],
];

const LANGS: Array<[Lang, string]> = [
  ['ru', 'Русский'],
  ['en', 'English'],
];

export function Segs<T extends string>({ label, options, value, onChange, disabled }: { label: string; options: Array<[T, string]>; value: T; onChange: (v: T) => void; disabled: boolean }) {
  return (
    <div role="group" aria-label={label} className="segs pt-segs">
      {options.map(([key, text]) => (
        <button key={key} type="button" aria-pressed={value === key} onClick={() => onChange(key)} disabled={disabled}>
          {text}
        </button>
      ))}
    </div>
  );
}

export function TariffPick({ data, kept, picked, onChange, disabled }: { data: Pick<LimitsData, 'options' | 'optionsError'>; kept: RuleTariff[]; picked: number[]; onChange: (ids: number[]) => void; disabled: boolean }) {
  const { options, optionsError } = data;
  const groups = tariffGroups(options?.tariffs ?? null, kept);
  return (
    <div className="lm-tariffs" role="group" aria-label="Тарифы правила">
      {groups.map((group, index) => (
        <div key={`${index}-${group.title ?? ''}`} className="lm-tgroup">
          {group.title ? <span className="cap">{group.title}</span> : null}
          <div className="pf-chips">
            {group.items.map((t) => (
              <label key={t.id} className="pf-chip">
                <input type="checkbox" checked={picked.includes(t.id)} onChange={(e) => onChange(e.target.checked ? [...picked, t.id] : picked.filter((id) => id !== t.id))} disabled={disabled} />
                <span>
                  {t.name}
                  {t.note ? <span className="cap"> · {t.note}</span> : null}
                </span>
              </label>
            ))}
          </div>
        </div>
      ))}
      {options === null ? (
        <span className={optionsError ? 'err' : 'cap'}>{optionsError ?? 'Загружаем тарифы…'}</span>
      ) : (
        <span className="cap">{options.tariffs.length ? 'Пробный период и подписки без тарифа в правило не входят' : 'Тарифов пока нет: добавьте их в разделе «Тарифы»'}</span>
      )}
    </div>
  );
}

function ClientsPick({ picked, skipped, max, onChange, disabled }: { picked: Picked[]; skipped: SkippedClient[]; max: number; onChange: (next: Picked[]) => void; disabled: boolean }) {
  const ids = picked.map((c) => c.id);
  const untouched = picked.filter((c) => skipped.some((s) => s.id === c.id));
  return (
    <div className="lm-clients" role="group" aria-label="Клиенты правила">
      {picked.length ? (
        <ul className="lm-picked">
          {picked.map((c) => (
            <li key={c.id}>
              <span>{c.name}</span>
              <button type="button" className="lm-drop hov" aria-label={`Убрать: ${c.name}`} onClick={() => onChange(picked.filter((x) => x.id !== c.id))} disabled={disabled}>
                Убрать
              </button>
            </li>
          ))}
        </ul>
      ) : null}
      <ClientSearch id="lm-client-q" label="Найти клиента" taken={ids} takenText="уже выбран" focus={false} onPick={(client) => onChange([...picked, client])} disabled={disabled || picked.length >= max} />
      <span className="cap">Правило действует на все подписки выбранных клиентов, с любым тарифом. Другие правила для них тоже работают.</span>
      {untouched.length ? (
        <span className="err" role="status">
          В списке «Не трогать», правило не сработает: {untouched.map((c) => c.name).join(', ')}
        </span>
      ) : null}
    </div>
  );
}

type MessageProps = {
  draft: MessageDraft;
  common: CommonText | null;
  rules: MessageRules | null;
  english: boolean;
  sample: (template: string, vars: MessageVar[], lang: Lang) => string;
  lang: Lang;
  onLang: (lang: Lang) => void;
  onChange: (draft: MessageDraft) => void;
  disabled: boolean;
  legend?: string;
  id?: string;
};

export function MessageField({ draft, common, rules, english, sample, lang, onLang, onChange, disabled, legend = 'Сообщение клиенту', id = 'lm-msg' }: MessageProps) {
  const { can } = useSession();
  const area = useRef<HTMLTextAreaElement>(null);
  const languages = english || draft.en.trim() !== '';
  const shownLang = draft.own && languages ? lang : 'ru';
  const value = shownLang === 'en' ? draft.en : draft.ru;
  const problem = rules ? messageProblem(value, rules) : null;
  const template = draft.own ? (shownLang === 'en' && draft.en.trim() ? draft.en : draft.ru) : (common?.ru ?? '');
  const filled = sample(template, common?.vars ?? [], shownLang);

  const set = (text: string) => onChange(shownLang === 'en' ? { ...draft, en: text } : { ...draft, ru: text });

  const insert = (name: string) => {
    const token = `{${name}}`;
    const start = area.current?.selectionStart ?? value.length;
    const end = area.current?.selectionEnd ?? value.length;
    set(value.slice(0, start) + token + value.slice(end));
    window.requestAnimationFrame(() => {
      area.current?.focus();
      area.current?.setSelectionRange(start + token.length, start + token.length);
    });
  };

  return (
    <fieldset className="pt-modes">
      <legend className="pf-label">{legend}</legend>
      <Segs
        label="Какой текст отправить"
        options={SOURCES}
        value={draft.own ? 'own' : 'common'}
        onChange={(source) => onChange(source === 'own' ? startOwn(draft, common) : { ...draft, own: false })}
        disabled={disabled}
      />
      <div className={draft.own ? 'lm-msg lm-msg-own' : 'lm-msg'}>
        {draft.own ? (
          <div className="lm-msg-edit">
            {languages ? <Segs label="Язык сообщения" options={LANGS} value={shownLang} onChange={onLang} disabled={disabled} /> : null}
            <textarea
              key={shownLang}
              ref={area}
              className="field bt-text"
              rows={rowsOf(value, 6)}
              value={value}
              onChange={(e) => set(e.target.value)}
              placeholder={shownLang === 'en' ? 'Пусто — клиенты с английским получат русский текст' : 'Что увидит клиент'}
              aria-label={shownLang === 'en' ? `${legend} на английском` : legend}
              aria-invalid={problem !== null}
              aria-describedby={`${id}-cap`}
              lang={shownLang}
              spellCheck
              disabled={disabled}
            />
            {rules ? (
              <span className="bt-vars" aria-label="Подстановки">
                {rules.vars.map((v) => (
                  <button key={v.name} type="button" className="bt-chip hov" title={v.hint} onClick={() => insert(v.name)} disabled={disabled}>
                    {`{${v.name}}`}
                    <span className="bt-chip-hint">{v.hint}</span>
                  </button>
                ))}
              </span>
            ) : null}
            <span className="bt-meta">
              <span id={`${id}-cap`} className={problem ? 'err' : 'cap'}>
                {problem ?? 'Этот же текст уйдёт письмом, если у клиента есть почта'}
              </span>
              {rules ? (
                <span className="cap num">
                  {messageLength(value)} / {rules.max}
                </span>
              ) : null}
            </span>
          </div>
        ) : null}
        <div className="lm-msg-show">
          {filled.trim() ? (
            <div className="bt-preview" aria-label="Как увидит клиент">
              <div className="bt-bubble">
                <TelegramText html={filled} />
              </div>
            </div>
          ) : null}
          {draft.own ? null : (
            <span className="cap">
              Этот текст один для всех правил.{' '}
              {common && can('settings') ? (
                <a href={`/admin/settings/bot/texts?section=notify&q=${encodeURIComponent(common.title)}`} target="_blank" rel="noopener" className="pr-inline-link">
                  Изменить общий текст
                </a>
              ) : null}
            </span>
          )}
        </div>
      </div>
    </fieldset>
  );
}

export function RuleForm({ rule, data, skipped, onDone, phone }: { rule: Rule | null; data: LimitsData; skipped: SkippedClient[]; onDone: (text: string | null) => void; phone?: boolean }) {
  const [form, setForm] = useState<RuleInput>(() => (rule ? ruleInput(rule) : emptyRule()));
  const [target, setTarget] = useState<RuleTarget>(() => (rule?.tariff_ids.length ? 'tariffs' : (rule?.audience ?? emptyRule().audience)));
  const [message, setMessage] = useState<MessageDraft>(() => ({ own: Boolean(rule?.message), ru: rule?.message ?? '', en: rule?.message_en ?? '' }));
  const [lang, setLang] = useState<Lang>('ru');
  const [gb, setGb] = useState(() => String(rule ? ruleInput(rule).limit_gb : emptyRule().limit_gb).replace('.', ','));
  const [clients, setClients] = useState<Picked[]>(() => (rule?.clients ?? []).map((c) => ({ id: c.id, name: personName(c.client, c.id) })));
  const [timed, setTimed] = useState(() => Boolean(rule?.hold_hours));
  const [hours, setHours] = useState(() => String(rule?.hold_hours ?? HOLD_HOURS_DEFAULT));
  const [devices, setDevices] = useState(() => (rule?.devices_min ? String(rule.devices_min) : ''));
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const set = <K extends keyof RuleInput>(key: K, value: RuleInput[K]) => setForm((f) => ({ ...f, [key]: value }));
  const { loadSquads, loadOptions, options } = data;
  const limit = Number(gb.trim().replace(',', '.'));
  const common = options ? commonOf(options.texts, form.restriction) : null;
  const rules = options && common ? { vars: common.vars, max: options.message_max } : null;
  const look: MessageLook = { period: form.period, gb: limit, offset: data.summary?.offset_minutes ?? 0, now: new Date(), hold: timed ? hoursOf(hours) : null };
  const hold = timed ? hoursOf(hours) : null;
  const notes = holdNotes(form.restriction, form.period, hold);

  useEffect(() => {
    void loadOptions();
  }, [loadOptions]);

  useEffect(() => {
    setError(null);
  }, [form, target, message, gb, devices, clients, timed, hours]);

  useEffect(() => {
    if (form.restriction === 'squad') {
      void loadSquads();
    }
  }, [form.restriction, loadSquads]);

  const restrict = (next: Restriction) => {
    if (options) {
      setMessage((draft) => followCommon(draft, commonOf(options.texts, form.restriction), commonOf(options.texts, next)));
    }
    set('restriction', next);
  };

  const save = async () => {
    if (target === 'tariffs' && form.tariff_ids.length === 0) {
      setError('Отметьте хотя бы один тариф');
      return;
    }
    if (target === 'clients' && clients.length === 0) {
      setError('Выберите хотя бы одного клиента');
      return;
    }
    if (form.restriction !== 'none' && timed && hold === null) {
      setError(`Срок меры — целое число часов от 1 до ${HOLD_HOURS_MAX}`);
      return;
    }
    if (!Number.isFinite(limit) || limit <= 0) {
      setError('Порог — число гигабайт больше нуля');
      return;
    }
    const min = devices.trim() ? Number(devices.trim()) : null;
    if (min !== null && (!Number.isInteger(min) || min < 1)) {
      setError('Устройств — целое число от 1 или пусто');
      return;
    }
    if (form.restriction === 'squad' && !form.squad) {
      setError('Выберите сквад, куда переводить');
      return;
    }
    if (!form.warn && !form.alert && form.restriction === 'none') {
      setError('Выберите хотя бы одно действие');
      return;
    }
    const problem = draftProblem(message, rules);
    if (problem && form.warn) {
      setLang(problem.lang);
      setError(problem.text);
      return;
    }
    const own = message.own && !problem;
    setBusy(true);
    setError(null);
    try {
      await data.save(rule?.id ?? null, {
        ...form,
        audience: target === 'tariffs' ? 'all' : target,
        traffic: target === 'tariffs' || target === 'clients' ? 'any' : form.traffic,
        tariff_ids: target === 'tariffs' ? form.tariff_ids : [],
        client_ids: target === 'clients' ? clients.map((c) => c.id) : [],
        hold_hours: form.restriction === 'none' ? null : hold,
        limit_gb: limit,
        devices_min: min,
        message: own ? message.ru.trim() : null,
        message_en: own ? message.en.trim() || null : null,
        note: form.note?.trim() || null,
      });
      onDone(rule ? 'Правило сохранено' : 'Правило добавлено, проверка начнётся в течение 10 минут');
    } catch (err) {
      setError(failText(err, 'Правило не сохранилось'));
    } finally {
      setBusy(false);
    }
  };

  return (
    <form
      className={phone ? 'hp-card pt-form' : 'card pt-form'}
      aria-labelledby="lm-form-h"
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      <h2 id="lm-form-h" className="section-title">
        {rule ? 'Правило' : 'Новое правило'}
      </h2>
      <div className="pt-grid">
        <div className="pf-field lm-wide">
          <span className="pf-label">Каким подпискам</span>
          <Segs label="Каким подпискам" options={RULE_TARGETS} value={target} onChange={setTarget} disabled={busy} />
          {target === 'tariffs' ? <TariffPick data={data} kept={rule?.tariffs ?? []} picked={form.tariff_ids} onChange={(ids) => set('tariff_ids', ids)} disabled={busy} /> : null}
          {target === 'clients' ? <ClientsPick picked={clients} skipped={skipped} max={options?.clients_max ?? 1000} onChange={setClients} disabled={busy} /> : null}
        </div>
        {target === 'tariffs' || target === 'clients' ? null : (
          <div className="pf-field">
            <span className="pf-label">Трафик по тарифу</span>
            <Segs label="Трафик по тарифу" options={SCOPES} value={form.traffic} onChange={(v) => set('traffic', v)} disabled={busy} />
          </div>
        )}
        <label className="pf-field">
          <span className="pf-label">Устройств в подписке, не меньше</span>
          <input className="field num" inputMode="numeric" value={devices} onChange={(e) => setDevices(e.target.value)} placeholder="Любое число" maxLength={4} disabled={busy} />
          <span className="cap">Например, отдельный порог для подписок от 5 устройств</span>
        </label>
        <div className="pf-field">
          <span className="pf-label">Окно</span>
          <Segs label="Окно" options={PERIODS} value={form.period} onChange={(v) => set('period', v)} disabled={busy} />
        </div>
        <label className="pf-field">
          <span className="pf-label">Порог, ГБ</span>
          <input className="field num" inputMode="decimal" value={gb} onChange={(e) => setGb(e.target.value)} maxLength={9} disabled={busy} />
        </label>
        <label className="pf-check pt-check">
          <input type="checkbox" checked={form.per_device} onChange={(e) => set('per_device', e.target.checked)} disabled={busy} />
          <span>
            На каждое устройство
            <span className="cap">Порог умножается на число устройств в подписке</span>
          </span>
        </label>
      </div>
      <fieldset className="pt-modes">
        <legend className="pf-label">Что сделать при превышении</legend>
        <label className="pf-check">
          <input type="checkbox" checked={form.warn} onChange={(e) => set('warn', e.target.checked)} disabled={busy} />
          <span>
            Предупредить клиента
            <span className="cap">Сообщение в боте и письмо на почту, если она есть</span>
          </span>
        </label>
        <label className="pf-check">
          <input type="checkbox" checked={form.alert} onChange={(e) => set('alert', e.target.checked)} disabled={busy} />
          <span>
            Сообщить админам
            <span className="cap">В группу уведомлений Telegram, тема «Трафик»</span>
          </span>
        </label>
        {RESTRICTIONS.map(([key, title, hint]) => (
          <label key={key} className="pt-mode">
            <input type="radio" name="lm-restriction" checked={form.restriction === key} onChange={() => restrict(key)} disabled={busy} />
            <span>
              <span className="pt-mode-title">{title}</span>
              <span className="cap">{hint}</span>
            </span>
          </label>
        ))}
        {form.restriction === 'squad' ? (
          <label className="pf-field pt-squad">
            <span className="pf-label">Сквад на время ограничения</span>
            <select className="field" value={form.squad ?? ''} onChange={(e) => set('squad', e.target.value || null)} disabled={busy || data.squads === null}>
              <option value="">{data.squads === null ? 'Загружаем сквады…' : 'Выберите сквад'}</option>
              {(data.squads ?? []).map((s) => (
                <option key={s.uuid} value={s.uuid}>
                  {s.name}
                </option>
              ))}
            </select>
            {data.squads !== null && data.squads.length === 0 ? <span className="cap">Сквады не загрузились: нужно право «Тарифы» и подключённый Remnawave</span> : null}
          </label>
        ) : null}
      </fieldset>
      {form.restriction === 'none' ? null : (
        <div className="pf-field">
          <span className="pf-label">Срок меры</span>
          <Segs label="Срок меры" options={HOLDS} value={timed ? 'hours' : 'period'} onChange={(v) => setTimed(v === 'hours')} disabled={busy} />
          {timed ? (
            <span className="lm-hours">
              <input className="field num" inputMode="numeric" value={hours} onChange={(e) => setHours(e.target.value)} maxLength={3} aria-label="Срок меры в часах" aria-describedby="lm-hold-cap" aria-invalid={hold === null} disabled={busy} />
              <span id="lm-hold-cap" className={hold === null ? 'err' : 'muted'}>
                {hold === null ? `часов, от 1 до ${HOLD_HOURS_MAX}` : hold % 24 === 0 ? `ч — это ${hoursText(hold)}` : 'ч'}
              </span>
            </span>
          ) : (
            <span className="cap">{form.period === 'week' ? 'До понедельника, 00:00 по часам Remnawave' : 'До полуночи по часам Remnawave'}</span>
          )}
          {notes.map((text) => (
            <span key={text} className="cap lm-hold-note">
              {text}
            </span>
          ))}
        </div>
      )}
      {form.warn ? (
        <MessageField
          draft={message}
          common={common}
          rules={rules}
          english={options?.english ?? false}
          sample={(template, vars, shown) => sampleText(template, vars, look, shown)}
          lang={lang}
          onLang={setLang}
          onChange={setMessage}
          disabled={busy}
        />
      ) : null}
      <label className="pf-field">
        <span className="pf-label">Заметка</span>
        <input className="field" value={form.note ?? ''} onChange={(e) => set('note', e.target.value)} maxLength={200} placeholder="Видят только администраторы" disabled={busy} />
      </label>
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="pf-actions">
        <button type="submit" className="btn-main btn" disabled={busy}>
          {busy ? 'Сохраняем…' : 'Сохранить'}
        </button>
        <button type="button" className="btn-line hov" onClick={() => onDone(null)} disabled={busy}>
          Отменить
        </button>
      </div>
    </form>
  );
}
