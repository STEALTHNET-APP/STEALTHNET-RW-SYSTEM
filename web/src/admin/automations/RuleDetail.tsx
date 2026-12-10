import { useCallback, useEffect, useRef, useState } from 'react';
import { Link, useNavigate, useParams } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { Icon } from '../../lib/icons';
import { usePhone } from '../../lib/media';
import { PhoneHeader } from '../phone';
import { useSession } from '../session';
import { ArmDialog } from './ArmDialog';
import { DryPanel } from './DryPanel';
import {
  ACTIONS,
  BASE,
  CONDITIONS_MAX,
  EVENTS,
  JOURNAL_ROOT,
  NAME_MAX,
  NOTE_MAX,
  ROOT,
  RULES_ROOT,
  SCANS,
  STATUSES,
  STEPS_MAX,
  actionAllowed,
  blankInput,
  digits,
  fieldAllowed,
  hasMeasures,
  inputOf,
  isScan,
  needsArming,
  firstOp,
  opsFor,
  plural,
  problemOf,
  ruleExtra,
  sameInput,
  stepWarning,
  times,
  triggerOf,
  triggerValue,
  withValue,
  type Action,
  type ActionType,
  type Choice,
  type Condition,
  type Confirm,
  type FieldInfo,
  type Op,
  type Options,
  type Rule,
  type RuleInput,
  type Status,
  type Step,
  type TriggerKind,
} from './rules';
import { FailureCard, at, failText, failure, isConfirmRequired, type Failure } from './shared';

type Squad = { uuid: string; name: string };

export function RuleDetail() {
  const { id = 'new' } = useParams();
  const navigate = useNavigate();
  const phone = usePhone();
  const [options, setOptions] = useState<Options | null>(null);
  const [squads, setSquads] = useState<Squad[] | null>(null);
  const [squadError, setSquadError] = useState<string | null>(null);
  const [rule, setRule] = useState<Rule | null>(null);
  const [version, setVersion] = useState(0);
  const [loading, setLoading] = useState(id !== 'new');
  const [error, setError] = useState<Failure | null>(null);
  const latest = useRef<Rule | null>(null);
  latest.current = rule;

  useEffect(() => {
    api<Options>(`${BASE}/options`)
      .then(setOptions)
      .catch((err) => setError(failure(err, 'Раздел не загрузился')));
    api<Squad[]>('/api/admin/tariffs/squads')
      .then(setSquads)
      .catch((err) =>
        setSquadError(
          err instanceof ApiError && err.status === 403 ? 'Список сквадов виден администраторам с доступом к тарифам или промо-ссылкам' : failText(err, 'Список сквадов не загрузился'),
        ),
      );
  }, []);

  const reload = useCallback(async () => {
    const list = await api<Rule[]>(`${BASE}/rules`);
    const found = list.find((item) => String(item.id) === id) ?? null;
    setRule(found);
    return found;
  }, [id]);

  useEffect(() => {
    if (id === 'new') {
      setRule(null);
      setVersion((v) => v + 1);
      setLoading(false);
      return;
    }
    if (latest.current && String(latest.current.id) === id) {
      setLoading(false);
      return;
    }
    let alive = true;
    setLoading(true);
    reload()
      .then((found) => {
        if (alive) {
          setVersion((v) => v + 1);
          setError(found ? null : { text: 'Правило не найдено: возможно, его удалили', disabled: false });
        }
      })
      .catch((err) => {
        if (alive) {
          setError(failure(err, 'Правило не загрузилось'));
        }
      })
      .finally(() => {
        if (alive) {
          setLoading(false);
        }
      });
    return () => {
      alive = false;
    };
  }, [id, reload]);

  const saved = useCallback(
    (next: Rule) => {
      setRule(next);
      if (String(next.id) !== id) {
        navigate(`${RULES_ROOT}/${next.id}`, { replace: true });
      }
    },
    [id, navigate],
  );

  const title = rule ? rule.name : id === 'new' ? 'Новое правило' : 'Правило';

  let body;
  if (error) {
    body = <FailureCard error={error} />;
  } else if (!options || loading) {
    body = <p className="muted">Загружаем…</p>;
  } else {
    body = (
      <Editor
        key={version}
        options={options}
        squads={squads}
        squadError={squadError}
        rule={rule}
        onSaved={saved}
        onReload={() => void reload().catch(() => undefined)}
        onDeleted={() => navigate(ROOT)}
      />
    );
  }

  if (phone) {
    return (
      <div className="hp bc-phone au-phone">
        <PhoneHeader title={title} back={{ to: ROOT, label: 'Все правила' }} />
        {body}
      </div>
    );
  }

  return (
    <>
      <Link to={ROOT} className="bc-back hov">
        <Icon name="chevron-left" size={18} />
        Все правила
      </Link>
      <h1 className="page-title tight">{title}</h1>
      {body}
    </>
  );
}

type Busy = 'save' | 'switch' | 'delete' | null;
type Note = { text: string; tone: 'ok' | 'bad' };
type Pending = { action: string; kind: Exclude<Busy, null>; op: (confirm?: Confirm) => Promise<void> };

type EditorProps = {
  options: Options;
  squads: Squad[] | null;
  squadError: string | null;
  rule: Rule | null;
  onSaved: (rule: Rule) => void;
  onReload: () => void;
  onDeleted: () => void;
};

function Editor({ options, squads, squadError, rule, onSaved, onReload, onDeleted }: EditorProps) {
  const { can } = useSession();
  const [draft, setDraft] = useState<RuleInput>(() => (rule ? inputOf(rule) : blankInput()));
  const [busy, setBusy] = useState<Busy>(null);
  const [note, setNote] = useState<Note | null>(null);
  const [asking, setAsking] = useState(false);
  const [pending, setPending] = useState<Pending | null>(null);
  const [armError, setArmError] = useState<string | null>(null);
  const created = useRef<number | null>(null);
  const id = rule?.id ?? null;
  const dirty = rule ? !sameInput(rule, draft) : true;
  const working = rule ? rule.enabled && !rule.paused_at : false;
  const measures = hasMeasures(draft.steps);
  const editable = can('modules');
  const phone = usePhone();
  const floating = phone && id !== null && dirty && editable && !asking;

  const accept = (next: Rule) => {
    setDraft(inputOf(next));
    onSaved(next);
  };

  const put = async (confirm?: Confirm): Promise<Rule> => {
    const next = await api<Rule>(`${BASE}/rules/${id}`, { method: 'PUT', body: { ...draft, confirm } });
    accept(next);
    return next;
  };

  const flip = async (ruleId: number, enabled: boolean, confirm?: Confirm): Promise<Rule> => {
    const next = await api<Rule>(`${BASE}/rules/${ruleId}/switch`, { method: 'POST', body: { enabled, confirm } });
    onSaved(next);
    return next;
  };

  const perform = async (task: Pending, armed: boolean, confirm?: Confirm) => {
    const sends = task.kind !== 'switch' || dirty;
    const problem = draft.name.trim() === '' ? 'Назовите правило' : problemOf(draft);
    if (problem && sends) {
      setNote({ text: problem, tone: 'bad' });
      return;
    }
    if (armed && !confirm) {
      setArmError(null);
      setPending(task);
      return;
    }
    setBusy(task.kind);
    setNote(null);
    try {
      await task.op(confirm);
      setPending(null);
    } catch (err) {
      if (isConfirmRequired(err) && !confirm) {
        setArmError(null);
        setPending(task);
      } else if (confirm) {
        setArmError(failText(err, 'Не сохранилось'));
      } else {
        setNote({ text: failText(err, 'Не сохранилось'), tone: 'bad' });
      }
    } finally {
      setBusy(null);
    }
  };

  const saveOff = () =>
    perform(
      {
        action: 'Сохранить',
        kind: 'save',
        op: async () => {
          const made = await api<Rule>(`${BASE}/rules`, { method: 'POST', body: draft });
          accept(made);
          created.current = made.id;
          setNote({ text: 'Правило сохранено выключенным', tone: 'ok' });
        },
      },
      false,
    );

  const saveOn = () =>
    perform(
      {
        action: 'Сохранить и включить',
        kind: 'save',
        op: async (confirm) => {
          let ruleId = created.current;
          if (ruleId === null) {
            const made = await api<Rule>(`${BASE}/rules`, { method: 'POST', body: draft });
            accept(made);
            created.current = made.id;
            ruleId = made.id;
          }
          await flip(ruleId, true, confirm);
          setNote({ text: 'Правило сохранено и включено', tone: 'ok' });
        },
      },
      measures,
    );

  const save = () =>
    perform(
      {
        action: 'Сохранить изменения',
        kind: 'save',
        op: async (confirm) => {
          await put(confirm);
          setNote({ text: 'Изменения сохранены', tone: 'ok' });
        },
      },
      rule !== null && needsArming(rule, draft),
    );

  const enable = () =>
    perform(
      {
        action: dirty ? 'Сохранить и включить' : rule?.enabled ? 'Включить снова' : 'Включить',
        kind: 'switch',
        op: async (confirm) => {
          if (id === null) {
            return;
          }
          if (dirty) {
            await put(confirm);
          }
          await flip(id, true, confirm);
          setNote({ text: 'Правило включено', tone: 'ok' });
        },
      },
      measures,
    );

  const disable = () =>
    perform(
      {
        action: 'Выключить',
        kind: 'switch',
        op: async () => {
          if (id === null) {
            return;
          }
          await flip(id, false);
          if (dirty) {
            await put();
          }
          setNote({ text: 'Правило выключено, ждущие шаги отменены', tone: 'ok' });
        },
      },
      false,
    );

  const remove = async () => {
    if (id === null) {
      return;
    }
    setBusy('delete');
    setNote(null);
    try {
      await api(`${BASE}/rules/${id}`, { method: 'DELETE' });
      onDeleted();
    } catch (err) {
      setNote({ text: failText(err, 'Правило не удалилось'), tone: 'bad' });
      setBusy(null);
      setAsking(false);
    }
  };

  const set = (patch: Partial<RuleInput>) => {
    setNote(null);
    setDraft((current) => ({ ...current, ...patch }));
  };

  return (
    <div className="bc-grid au-editor">
      <div className="bc-col">
        {rule ? <Work rule={rule} /> : null}
        {rule?.enabled && rule.paused_at ? (
          <div className="bc-presets au-paused" role="status">
            <p>
              <b>Правило на паузе.</b> {rule.paused_reason ?? 'Сработало больше предела.'} Ждущие шаги отменены. Проверьте условия и предел, потом включите снова.
            </p>
          </div>
        ) : null}
        <section className="sec" aria-labelledby="au-name-h">
          <div className="sec-head">
            <h2 id="au-name-h" className="section-title">
              Название
            </h2>
          </div>
          <div className="row">
            <div className="rc">
              <input
                className="field"
                aria-labelledby="au-name-h"
                value={draft.name}
                maxLength={NAME_MAX}
                placeholder="Например: Возврат платежа — выключить подписку"
                onChange={(event) => set({ name: event.target.value })}
              />
            </div>
          </div>
        </section>
        <When draft={draft} set={set} />
        <section className="sec" aria-labelledby="au-if-h">
          <div className="sec-head">
            <h2 id="au-if-h" className="section-title">
              При условиях
            </h2>
            <span className="muted">Условия проверяются в момент срабатывания и ещё раз перед каждым отложенным шагом</span>
          </div>
          <div className="row">
            <div className="rc">
              <ConditionsEditor options={options} draft={draft} set={set} />
            </div>
          </div>
        </section>
        <section className="sec" aria-labelledby="au-do-h">
          <div className="sec-head">
            <h2 id="au-do-h" className="section-title">
              Что сделать
            </h2>
            <span className="muted">До {STEPS_MAX} шагов. Время шага считается от срабатывания правила</span>
          </div>
          <div className="row">
            <StepsEditor draft={draft} set={set} squads={squads} squadError={squadError} />
          </div>
          <div className="row">
            <div className="rc">
              <label className="pf-check">
                <input type="checkbox" checked={draft.stop_if_paid} onChange={() => set({ stop_if_paid: !draft.stop_if_paid })} />
                <span>
                  Снять цепочку, если клиент оплатил
                  <span className="cap">Отложенные шаги отменятся после любой оплаты клиента</span>
                </span>
              </label>
              <label className="pf-check">
                <input type="checkbox" checked={draft.stop_if_support} onChange={() => set({ stop_if_support: !draft.stop_if_support })} />
                <span>
                  Снять цепочку, если клиент написал в поддержку
                  <span className="cap">Отложенные шаги отменятся после нового сообщения клиента в поддержку</span>
                </span>
              </label>
              <span className="cap">Шаги «Включить подписку» и «Вернуть прежние сквады» не снимаются: они только возвращают доступ</span>
            </div>
          </div>
        </section>
        <Guard draft={draft} set={set} measures={measures} />
        <section className="sec" aria-labelledby="au-save-h">
          <div className="sec-head">
            <h2 id="au-save-h" className="section-title">
              {id === null ? 'Сохранение' : 'Правило'}
            </h2>
            <span className="muted">
              {id === null
                ? 'Можно сохранить выключенным, посмотреть пробный прогон и включить позже.'
                : working
                  ? 'Включено: правило срабатывает само. Выключение отменяет ждущие шаги, кроме снятия мер.'
                  : 'Выключено: правило не срабатывает. Действующие меры остаются, снять их можно в журнале.'}
            </span>
          </div>
          {!editable ? (
            <p className="muted">Менять правила могут администраторы с доступом к модулям.</p>
          ) : asking ? (
            <div className="bc-ask" role="group" aria-label="Подтверждение удаления">
              <p>
                Удалить правило? <span className="muted">Ждущие шаги отменятся, кроме снятия мер. Действующие меры останутся — снять их можно в журнале.</span>
              </p>
              <div className="bc-ask-btns">
                <button type="button" className="btn-bad" onClick={() => void remove()} disabled={busy !== null}>
                  {busy === 'delete' ? 'Удаляем…' : 'Удалить'}
                </button>
                <button type="button" className="btn-line hov" onClick={() => setAsking(false)} disabled={busy !== null}>
                  Оставить
                </button>
              </div>
            </div>
          ) : (
            <div className="bc-actions">
              {id === null ? (
                <>
                  <button type="button" className="btn-main btn" onClick={() => void saveOff()} disabled={busy !== null}>
                    {busy === 'save' ? 'Сохраняем…' : 'Сохранить выключенным'}
                  </button>
                  <button type="button" className="btn-line hov" onClick={() => void saveOn()} disabled={busy !== null}>
                    Сохранить и включить
                  </button>
                </>
              ) : working ? (
                <>
                  {floating ? null : (
                    <button type="button" className="btn-main btn" onClick={() => void save()} disabled={busy !== null || !dirty}>
                      {busy === 'save' ? 'Сохраняем…' : 'Сохранить изменения'}
                    </button>
                  )}
                  <button type="button" className="btn-line hov" onClick={() => void disable()} disabled={busy !== null}>
                    {dirty ? 'Сохранить и выключить' : 'Выключить'}
                  </button>
                </>
              ) : (
                <>
                  <button type="button" className="btn-main btn" onClick={() => void enable()} disabled={busy !== null}>
                    {busy === 'switch' ? 'Включаем…' : dirty ? 'Сохранить и включить' : rule?.enabled ? 'Включить снова' : 'Включить'}
                  </button>
                  {floating ? null : (
                    <button type="button" className="btn-line hov" onClick={() => void save()} disabled={busy !== null || !dirty}>
                      {busy === 'save' ? 'Сохраняем…' : 'Сохранить изменения'}
                    </button>
                  )}
                  {rule?.enabled ? (
                    <button type="button" className="btn-line hov" onClick={() => void disable()} disabled={busy !== null}>
                      Выключить
                    </button>
                  ) : null}
                </>
              )}
              {id !== null ? (
                <button type="button" className="bc-link bad" onClick={() => setAsking(true)} disabled={busy !== null}>
                  Удалить правило
                </button>
              ) : null}
              <span role="status" className={note?.tone === 'bad' ? 'bad' : undefined}>
                {note?.text ?? (id !== null && dirty && !floating ? 'Есть несохранённые изменения' : '')}
              </span>
            </div>
          )}
        </section>
        {floating ? (
          <div className="bc-float">
            <button type="button" className="btn-main btn" onClick={() => void save()} disabled={busy !== null}>
              {busy === 'save' ? 'Сохраняем…' : 'Сохранить изменения'}
            </button>
            {note?.tone === 'bad' ? <span className="bad">{note.text}</span> : null}
          </div>
        ) : null}
      </div>
      <aside className="bc-side au-side">
        <DryPanel draft={draft} rule={rule} dirty={dirty} onRan={onReload} />
      </aside>
      {pending ? (
        <ArmDialog
          input={draft}
          ruleId={id}
          action={pending.action}
          busy={busy !== null}
          error={armError}
          onClose={() => setPending(null)}
          onConfirm={(confirm) => void perform(pending, true, confirm)}
        />
      ) : null}
    </div>
  );
}

function Work({ rule }: { rule: Rule }) {
  const parts: string[] = [rule.counts.fires > 0 ? `Сработало ${times(rule.counts.fires)}` : 'Ещё не срабатывало'];
  if (rule.counts.last_fired_at) {
    parts.push(`последнее ${at(rule.counts.last_fired_at)}`);
  }
  const extra = ruleExtra(rule);
  if (extra) {
    parts.push(extra);
  }
  return (
    <p className="au-sub">
      <span>{parts.join(' · ')}</span>
      {rule.counts.fires > 0 ? (
        <Link to={`${JOURNAL_ROOT}?rule=${rule.id}`} className="pr-inline-link">
          Журнал правила
        </Link>
      ) : null}
    </p>
  );
}

type SetDraft = (patch: Partial<RuleInput>) => void;

const SCAN_LABEL: Record<string, string> = { expiring: 'Срок', expired: 'Прошло', idle: 'Без подключений', traffic: 'Порог', torrents: 'Отчётов', sharing: 'Порог' };

const NEEDS: Partial<Record<TriggerKind, { id: string; title: string }>> = {
  torrents: { id: 'torrents', title: 'Торренты' },
  sharing: { id: 'antishare', title: 'Анти-шаринг' },
};

function When({ draft, set }: { draft: RuleInput; set: SetDraft }) {
  const { me } = useSession();
  const scan = isScan(draft.trigger);
  const missing = (kind: TriggerKind) => {
    const need = NEEDS[kind];
    return need && !(me.modules ?? []).includes(need.id) ? need.title : null;
  };
  const scans = SCANS.filter((s) => s.kind === draft.trigger.kind || !missing(s.kind));
  const current = SCANS.find((s) => s.kind === draft.trigger.kind);
  const lacks = missing(draft.trigger.kind);
  const value = triggerValue(draft.trigger);
  const pick = (kind: TriggerKind) => set({ trigger: triggerOf(kind, draft.trigger) });
  return (
    <section className="sec" aria-labelledby="au-when-h">
      <div className="sec-head">
        <h2 id="au-when-h" className="section-title">
          Когда
        </h2>
        <span className="muted">Событие срабатывает сразу. Расписание проверяется раз в 10 минут, и каждый случай срабатывает один раз</span>
      </div>
      <div className="row">
        <div className="rc">
          <span className="segs" role="group" aria-label="Чем запускается правило">
            <button type="button" aria-pressed={!scan} onClick={() => (scan ? pick('payment_paid') : undefined)}>
              Событие
            </button>
            <button type="button" aria-pressed={scan} onClick={() => (scan ? undefined : pick('expiring'))}>
              По расписанию
            </button>
          </span>
        </div>
      </div>
      <div className="row">
        <div className="rc bc-opts" role="radiogroup" aria-label={scan ? 'Проверка по расписанию' : 'Событие'}>
          {(scan ? scans : EVENTS).map((item) => (
            <div key={item.kind}>
              <label className="bc-opt">
                <input type="radio" name="au-trigger" checked={draft.trigger.kind === item.kind} onChange={() => pick(item.kind)} />
                <span className="bc-opt-text">
                  <span className="bc-opt-title">{item.title}</span>
                  <span className="cap">{item.hint}</span>
                </span>
              </label>
            </div>
          ))}
        </div>
      </div>
      {current && value !== null ? (
        <div className="row">
          <label className="rl" htmlFor="au-when-value">
            {SCAN_LABEL[current.kind]}
          </label>
          <div className="rc">
            <span className="au-inline">
              <input
                id="au-when-value"
                className="field num au-num"
                inputMode="numeric"
                value={value}
                onChange={(event) => set({ trigger: withValue(draft.trigger, digits(event.target.value, current.max)) })}
              />
              <span>{current.unit}</span>
            </span>
            <span className="cap">
              От {current.min} до {current.max}
              {current.kind === 'expired' ? '. 0 — в день окончания' : ''}
              {lacks ? `. Модуль «${lacks}» выключен, поэтому правило не срабатывает` : ''}
            </span>
          </div>
        </div>
      ) : null}
      {draft.trigger.kind === 'status_changed' ? (
        <div className="row">
          <label className="rl" htmlFor="au-when-status">
            Что случилось
          </label>
          <div className="rc">
            <select
              id="au-when-status"
              className="field au-short"
              value={draft.trigger.status}
              onChange={(event) => set({ trigger: { kind: 'status_changed', status: event.target.value as Status } })}
            >
              {STATUSES.map((s) => (
                <option key={s.status} value={s.status}>
                  {s.title}
                </option>
              ))}
            </select>
            <span className="cap">Изменения, которые сделало само правило автоматизаций, сюда не попадают</span>
          </div>
        </div>
      ) : null}
    </section>
  );
}

const UNITS: Record<string, string> = { days_left: 'дн.', traffic_percent: '%', idle_days: 'дн.', days_registered: 'дн.' };

function choicesOf(field: FieldInfo, options: Options): Choice[] {
  if (field.shape === 'tariff') {
    return options.tariffs;
  }
  if (field.key === 'provider') {
    return options.providers.map((p) => ({ value: p, title: p }));
  }
  return field.choices;
}

function fresh(field: FieldInfo, op: Op, choices: Choice[]): unknown {
  if (op === 'in' || op === 'not_in') {
    return [];
  }
  if (field.shape === 'flag') {
    return true;
  }
  if (field.shape === 'number' || field.shape === 'money') {
    return '';
  }
  const first = choices[0]?.value ?? '';
  return field.shape === 'tariff' && first ? Number(first) : first;
}

function reshape(value: unknown, op: Op, field: FieldInfo, choices: Choice[]): unknown {
  const list = op === 'in' || op === 'not_in';
  if (field.shape !== 'choice' && field.shape !== 'tariff') {
    return value;
  }
  if (list) {
    return Array.isArray(value) ? value : value === '' || value === null || value === undefined ? [] : [value];
  }
  if (Array.isArray(value)) {
    return value[0] ?? fresh(field, op, choices);
  }
  return value;
}

function ConditionsEditor({ options, draft, set }: { options: Options; draft: RuleInput; set: SetDraft }) {
  const items = draft.conditions.items;
  const allowed = options.fields.filter((f) => fieldAllowed(f, draft.trigger));
  const write = (next: Condition[]) => set({ conditions: { ...draft.conditions, items: next } });
  const add = () => {
    const field = allowed[0];
    if (!field) {
      return;
    }
    const op = firstOp(field.shape);
    write([...items, { field: field.key, op, value: fresh(field, op, choicesOf(field, options)) }]);
  };
  return (
    <div className="au-conds">
      {items.length > 1 ? (
        <span className="segs" role="group" aria-label="Как сочетать условия">
          <button type="button" aria-pressed={draft.conditions.match === 'all'} onClick={() => set({ conditions: { ...draft.conditions, match: 'all' } })}>
            Все условия
          </button>
          <button type="button" aria-pressed={draft.conditions.match === 'any'} onClick={() => set({ conditions: { ...draft.conditions, match: 'any' } })}>
            Любое из условий
          </button>
        </span>
      ) : null}
      {items.length === 0 ? <span className="cap">Без условий правило срабатывает для всех, у кого наступило событие или подошёл срок</span> : null}
      {items.map((condition, index) => (
        <ConditionRow
          key={index}
          index={index}
          condition={condition}
          options={options}
          draft={draft}
          onChange={(next) => write(items.map((c, i) => (i === index ? next : c)))}
          onRemove={() => write(items.filter((_, i) => i !== index))}
        />
      ))}
      {items.length < CONDITIONS_MAX && allowed.length > 0 ? (
        <button type="button" className="b34 hov au-add" onClick={add}>
          <Icon name="plus" size={16} /> Добавить условие
        </button>
      ) : null}
    </div>
  );
}

type RowProps = {
  index: number;
  condition: Condition;
  options: Options;
  draft: RuleInput;
  onChange: (next: Condition) => void;
  onRemove: () => void;
};

function ConditionRow({ index, condition, options, draft, onChange, onRemove }: RowProps) {
  const field = options.fields.find((f) => f.key === condition.field);
  const n = index + 1;
  if (!field) {
    return (
      <div className="au-cond-wrap">
        <span className="cap au-warn">Условие {n}: поле больше не поддерживается</span>
        <button type="button" className="b34 hov" aria-label={`Убрать условие ${n}`} onClick={onRemove}>
          <Icon name="close" size={16} />
        </button>
      </div>
    );
  }
  const fields = options.fields.filter((f) => fieldAllowed(f, draft.trigger) || f.key === field.key);
  const ops = opsFor(field.shape);
  const choices = choicesOf(field, options);
  const list = condition.op === 'in' || condition.op === 'not_in';
  const picked = Array.isArray(condition.value) ? condition.value.map(String) : [];
  const toggle = (value: string) => {
    const next = picked.includes(value) ? picked.filter((v) => v !== value) : [...picked, value];
    onChange({ ...condition, value: field.shape === 'tariff' ? next.map(Number) : next });
  };
  let input = null;
  if (field.shape === 'flag') {
    input = (
      <select
        className="field"
        aria-label={`Условие ${n}: значение`}
        value={condition.value === false ? 'no' : 'yes'}
        onChange={(event) => onChange({ ...condition, value: event.target.value === 'yes' })}
      >
        <option value="yes">да</option>
        <option value="no">нет</option>
      </select>
    );
  } else if (field.shape === 'number' || field.shape === 'money') {
    const unit = field.shape === 'money' ? options.currency : UNITS[field.key];
    input = (
      <span className="au-inline">
        <input
          className="field num au-num"
          inputMode={field.shape === 'money' ? 'decimal' : 'numeric'}
          aria-label={`Условие ${n}: значение`}
          value={condition.value === null || condition.value === undefined ? '' : String(condition.value)}
          onChange={(event) => onChange({ ...condition, value: event.target.value })}
        />
        {unit ? <span>{unit}</span> : null}
      </span>
    );
  } else if (!list && choices.length > 0) {
    input = (
      <select
        className="field"
        aria-label={`Условие ${n}: значение`}
        value={String(condition.value ?? '')}
        onChange={(event) => onChange({ ...condition, value: field.shape === 'tariff' ? Number(event.target.value) : event.target.value })}
      >
        {choices.map((c) => (
          <option key={c.value} value={c.value}>
            {c.title}
          </option>
        ))}
      </select>
    );
  } else if (!list) {
    input = (
      <input
        className="field"
        aria-label={`Условие ${n}: значение`}
        value={String(condition.value ?? '')}
        onChange={(event) => onChange({ ...condition, value: event.target.value })}
      />
    );
  }
  return (
    <div className="au-cond-wrap">
      <div className="au-cond">
        <select
          className="field"
          aria-label={`Условие ${n}: что проверить`}
          value={field.key}
          onChange={(event) => {
            const next = options.fields.find((f) => f.key === event.target.value);
            if (next) {
              const op = firstOp(next.shape);
              onChange({ field: next.key, op, value: fresh(next, op, choicesOf(next, options)) });
            }
          }}
        >
          {fields.map((f) => (
            <option key={f.key} value={f.key}>
              {f.title}
            </option>
          ))}
        </select>
        {ops.length > 1 ? (
          <select
            className="field au-op"
            aria-label={`Условие ${n}: сравнение`}
            value={condition.op}
            onChange={(event) => {
              const op = event.target.value as Op;
              onChange({ ...condition, op, value: reshape(condition.value, op, field, choices) });
            }}
          >
            {ops.map((o) => (
              <option key={o.op} value={o.op}>
                {o.title}
              </option>
            ))}
          </select>
        ) : (
          <span className="au-op-text">—</span>
        )}
        {input ?? <span />}
        <button type="button" className="b34 hov" aria-label={`Убрать условие ${n}`} onClick={onRemove}>
          <Icon name="close" size={16} />
        </button>
      </div>
      {list ? (
        choices.length > 0 ? (
          <div className="au-picks" role="group" aria-label={`Условие ${n}: значения`}>
            {choices.map((c) => (
              <label key={c.value} className="pf-check">
                <input type="checkbox" checked={picked.includes(String(c.value))} onChange={() => toggle(String(c.value))} />
                <span>{c.title}</span>
              </label>
            ))}
          </div>
        ) : (
          <span className="cap">Выбирать пока не из чего</span>
        )
      ) : null}
      {!fieldAllowed(field, draft.trigger) ? <span className="cap au-warn">Не подходит к выбранному событию — уберите условие</span> : null}
    </div>
  );
}

function StepsEditor({ draft, set, squads, squadError }: { draft: RuleInput; set: SetDraft; squads: Squad[] | null; squadError: string | null }) {
  const steps = draft.steps;
  const write = (next: Step[]) => set({ steps: next });
  const change = (index: number, patch: Partial<Step>) => write(steps.map((s, i) => (i === index ? { ...s, ...patch } : s)));
  const add = () => {
    const last = steps[steps.length - 1]?.delay_hours ?? 0;
    write([...steps, { delay_hours: Math.min(last + 24, 720), action: { type: 'notify' } }]);
  };
  const actionOf = (type: ActionType, previous: Action): Action => {
    if (type === 'squad') {
      if (previous.type === 'squad') {
        return previous;
      }
      const first = squads?.[0];
      return { type: 'squad', squad: first?.uuid ?? '', squad_name: first?.name ?? null };
    }
    if (type === 'notify') {
      return { type: 'notify' };
    }
    return { type } as Action;
  };
  return (
    <ol className="rc au-chain">
      {steps.map((step, index) => {
        const warn = stepWarning(steps, index);
        const lifting = step.action.type === 'enable' || step.action.type === 'unsquad';
        const blocked = !actionAllowed(step.action.type, draft.trigger);
        const known = step.action.type === 'squad' ? squads?.some((s) => step.action.type === 'squad' && s.uuid === step.action.squad) : true;
        return (
          <li key={index}>
            <span className="au-dot">{index + 1}</span>
            <span className="au-step">
              <span className="au-inline">
                <label className="cap" htmlFor={`au-delay-${index}`}>
                  Через
                </label>
                <input
                  id={`au-delay-${index}`}
                  className="field num au-num"
                  inputMode="numeric"
                  value={step.delay_hours}
                  onChange={(event) => change(index, { delay_hours: digits(event.target.value, 720) })}
                />
                <span className="cap au-after">ч после срабатывания{step.delay_hours === 0 ? ' — сразу' : ''}</span>
              </span>
              <span className="au-inline au-act-row">
                <select
                  className="field au-action"
                  aria-label={`Шаг ${index + 1}: действие`}
                  value={step.action.type}
                  onChange={(event) => change(index, { action: actionOf(event.target.value as ActionType, step.action) })}
                >
                  {ACTIONS.filter((a) => actionAllowed(a.type, draft.trigger) || a.type === step.action.type).map((a) => (
                    <option key={a.type} value={a.type}>
                      {a.title}
                    </option>
                  ))}
                </select>
                {step.action.type === 'squad' ? (
                  <select
                    className="field au-squad"
                    aria-label={`Шаг ${index + 1}: сквад`}
                    value={step.action.squad}
                    onChange={(event) => {
                      const squad = squads?.find((s) => s.uuid === event.target.value);
                      change(index, { action: { type: 'squad', squad: event.target.value, squad_name: squad?.name ?? null } });
                    }}
                  >
                    {step.action.squad === '' ? <option value="">Выберите сквад</option> : null}
                    {step.action.squad && !known ? <option value={step.action.squad}>{step.action.squad_name ?? 'Сквад'}</option> : null}
                    {(squads ?? []).map((s) => (
                      <option key={s.uuid} value={s.uuid}>
                        {s.name}
                      </option>
                    ))}
                  </select>
                ) : null}
                {steps.length > 1 ? (
                  <button type="button" className="b34 hov" aria-label={`Убрать шаг ${index + 1}`} onClick={() => write(steps.filter((_, i) => i !== index))}>
                    <Icon name="close" size={16} />
                  </button>
                ) : null}
              </span>
              {step.action.type === 'notify' ? (
                <input
                  className="field"
                  aria-label={`Шаг ${index + 1}: текст для администраторов`}
                  maxLength={NOTE_MAX}
                  placeholder="Текст для администраторов, необязательно"
                  value={step.action.note ?? ''}
                  onChange={(event) => change(index, { action: { type: 'notify', note: event.target.value } })}
                />
              ) : null}
              {step.action.type === 'squad' && squadError ? <span className="cap">{squadError}</span> : null}
              {step.action.type === 'disable' ? <span className="cap">Подписка выключится в панели и в Remnawave. Клиенту правило не пишет</span> : null}
              {step.action.type === 'squad' ? <span className="cap">Прежние сквады запоминаются: их вернёт шаг «Вернуть прежние сквады» или кнопка «Снять»</span> : null}
              {lifting ? <span className="cap">Снимает только меру, которую наложило правило автоматизаций</span> : null}
              {blocked ? <span className="cap au-warn">У нового клиента ещё нет подписки — для регистрации подходит только уведомление</span> : null}
              {warn ? <span className="cap au-warn">{warn}</span> : null}
            </span>
          </li>
        );
      })}
      {steps.length < STEPS_MAX ? (
        <li className="au-chain-add">
          <span className="au-dot">+</span>
          <button type="button" className="b34 hov" onClick={add}>
            Добавить шаг
          </button>
        </li>
      ) : null}
    </ol>
  );
}

function Guard({ draft, set, measures }: { draft: RuleInput; set: SetDraft; measures: boolean }) {
  const scan = isScan(draft.trigger);
  const word = plural(draft.run_limit, 'срабатывания', 'срабатываний', 'срабатываний');
  let hint: string;
  if (scan) {
    hint = measures
      ? 'Подойдёт больше — правило встанет на паузу, ничего не сделает и пришлёт уведомление'
      : 'Подойдёт больше — сработает для первых, остальные — в следующий прогон';
  } else {
    hint = measures ? 'Событий за час больше — правило встанет на паузу и пришлёт уведомление' : 'Событий за час больше — лишние пропустятся, придёт уведомление';
  }
  return (
    <section className="sec" aria-labelledby="au-guard-h">
      <div className="sec-head">
        <h2 id="au-guard-h" className="section-title">
          Защита
        </h2>
        <span className="muted">Чтобы ошибка в условиях не задела всех клиентов сразу</span>
      </div>
      <div className="row">
        <label className="rl" htmlFor="au-cooldown">
          Пауза на клиента
        </label>
        <div className="rc">
          <span className="au-inline">
            <input
              id="au-cooldown"
              className="field num au-num"
              inputMode="numeric"
              value={draft.cooldown_hours}
              onChange={(event) => set({ cooldown_hours: digits(event.target.value, 720) })}
            />
            <span>ч</span>
          </span>
          <span className="cap">Столько часов после срабатывания правило не трогает того же клиента. 0 — без паузы</span>
        </div>
      </div>
      <div className="row">
        <label className="rl" htmlFor="au-limit">
          {scan ? 'За прогон' : 'За час'}
        </label>
        <div className="rc">
          <span className="au-inline">
            <span>не больше</span>
            <input
              id="au-limit"
              className="field num au-num"
              inputMode="numeric"
              value={draft.run_limit}
              onChange={(event) => set({ run_limit: digits(event.target.value, 500) })}
            />
            <span>{word}</span>
          </span>
          <span className="cap">{hint}</span>
        </div>
      </div>
      {measures ? (
        <div className="row">
          <div className="rc">
            <span className="cap">Включить правило с мерами можно только после подтверждения. Снять меры — кнопкой «Снять» в журнале или «Снять все меры» на странице модуля</span>
          </div>
        </div>
      ) : null}
    </section>
  );
}

