import { useState, type FormEvent, type ReactNode } from 'react';
import { Link } from 'react-router';
import { api } from '../../lib/api';
import { personName } from '../home/model';
import { useSession } from '../session';
import { Switch } from '../ui';
import { AntishareSlider } from './AntishareSlider';
import { ANTISHARE, ANTISHARE_PAGE } from './shareModel';
import {
  anyOn,
  askTitle,
  fieldProblem,
  leadText,
  monthText,
  nowText,
  numberOf,
  offText,
  people,
  resumeText,
  rulesOf,
  SCORES,
  scoreText,
  stepNote,
  STEPS,
  stepTitle,
  type Field,
  type Measures,
  type MeasuresPreview,
  type Rules,
  type Step,
} from './shareMeasures';
import { failText } from './model';

const NAMES = 5;

type Place = Step | 'paying' | 'form';
type Asking = { place: Place; next: Rules; preview: MeasuresPreview | null };

function useChange(onSaved: () => Promise<void>) {
  const [asking, setAsking] = useState<Asking | null>(null);
  const [busy, setBusy] = useState<Place | null>(null);
  const [error, setError] = useState<{ place: Place; text: string } | null>(null);

  const run = async (place: Place, work: () => Promise<boolean>): Promise<boolean> => {
    setBusy(place);
    setError(null);
    try {
      return await work();
    } catch (err) {
      setError({ place, text: failText(err, 'Не сохранилось') });
      return false;
    } finally {
      setBusy(null);
    }
  };

  const put = async (next: Rules, confirmed: boolean) => {
    await api(`${ANTISHARE}/measures`, { method: 'PUT', body: { ...next, confirmed } });
    setAsking(null);
    await onSaved();
    return true;
  };

  return {
    asking,
    busy,
    error,
    fail: (place: Place, text: string) => setError({ place, text }),
    ask: (next: Asking | null) => {
      setError(null);
      setAsking(next);
    },
    propose: (place: Place, next: Rules) =>
      run(place, async () => {
        setAsking(null);
        const preview = await api<MeasuresPreview>(`${ANTISHARE}/measures/preview`, { method: 'POST', body: next });
        if (preview.confirm) {
          setAsking({ place, next, preview });
          return false;
        }
        return put(next, false);
      }),
    confirm: (found: Asking) => run(found.place, () => put(found.next, true)),
  };
}

type Change = ReturnType<typeof useChange>;

type AskProps = { title: string; children: ReactNode; action: string; busyText: string; busy: boolean; onYes: () => void; onNo: () => void; phone?: boolean };

function Ask({ title, children, action, busyText, busy, onYes, onNo, phone }: AskProps) {
  const text = busy ? busyText : action;
  return phone ? (
    <div className="np-ask as-ask">
      <p>
        <strong>{title}</strong> {children}
      </p>
      <div className="np-ask-btns">
        <button type="button" className="np-ok press" disabled={busy} onClick={onYes}>
          {text}
        </button>
        <button type="button" className="np-cancel press" disabled={busy} onClick={onNo}>
          Отменить
        </button>
      </div>
    </div>
  ) : (
    <div className="pr-ask as-ask">
      <span>
        <b>{title}</b> {children}
      </span>
      <span className="pr-ask-btns">
        <button type="button" className="b34 on-surface hov" disabled={busy} onClick={onYes}>
          {text}
        </button>
        <button type="button" className="b34 on-surface hov" disabled={busy} onClick={onNo}>
          Отменить
        </button>
      </span>
    </div>
  );
}

function Names({ preview }: { preview: MeasuresPreview }) {
  const { list, more } = people(preview, NAMES);
  return (
    <>
      :{' '}
      {list.map((target, index) => (
        <span key={target.client_id}>
          {index > 0 ? ', ' : ''}
          <Link to={`${ANTISHARE_PAGE}/${target.subscription_id}`} className="pr-inline-link">
            {personName(target.client, target.client_id)}
          </Link>
        </span>
      ))}
      {more > 0 ? ` и ещё ${more}` : ''}.
    </>
  );
}

function Effect({ preview }: { preview: MeasuresPreview }) {
  return (
    <>
      {nowText(preview)}
      {preview.now > 0 ? <Names preview={preview} /> : null} {monthText(preview)}
    </>
  );
}

function Question({ change, place, measures, phone }: { change: Change; place: Place; measures: Measures; phone?: boolean }) {
  const found = change.asking?.place === place ? change.asking : null;
  const error = change.error?.place === place ? change.error.text : null;
  if (!found && !error) {
    return null;
  }
  const props = {
    busy: change.busy !== null,
    onYes: () => found && void change.confirm(found),
    onNo: () => change.ask(null),
    phone,
  };
  return (
    <div className="pt-set-ask">
      {error ? (
        <p className="err as-merr" role="alert">
          {error}
        </p>
      ) : null}
      {found?.preview ? (
        <Ask {...props} title={askTitle(place)} action={place === 'form' ? 'Сохранить' : 'Включить'} busyText={place === 'form' ? 'Сохраняем…' : 'Включаем…'}>
          <Effect preview={found.preview} />
          {place === 'suspend' ? ' Пока подписка выключена, клиент не сможет её продлить.' : ''}
        </Ask>
      ) : found ? (
        <Ask {...props} title="Больше не выключать подписки?" action="Выключить меру" busyText="Выключаем…">
          {offText(measures)}
        </Ask>
      ) : null}
    </div>
  );
}

type RowProps = { place: Place; title: string; note: string; on: boolean; onToggle: () => void; change: Change; measures: Measures; phone?: boolean };

function Row({ place, title, note, on, onToggle, change, measures, phone }: RowProps) {
  const { can } = useSession();
  const id = `as-m-${place}`;
  return (
    <div className="pt-set-block">
      <div className="pt-set">
        <div className="pt-set-text">
          <b>{title}</b>
          <span id={id} className="cap">
            {note}
          </span>
        </div>
        <Switch on={on} onToggle={onToggle} label={title} describedBy={id} disabled={change.busy !== null || !can('clients_write')} />
      </div>
      <Question change={change} place={place} measures={measures} phone={phone} />
    </div>
  );
}

function Rows({ measures, change, phone }: { measures: Measures; change: Change; phone?: boolean }) {
  const rules = rulesOf(measures);
  const toggle = (step: Step) => {
    const next = { ...rules, [step]: !rules[step] };
    if (step === 'suspend' && rules.suspend && measures.suspended > 0) {
      change.ask({ place: step, next, preview: null });
    } else {
      void change.propose(step, next);
    }
  };
  return (
    <>
      {STEPS.map((step) => (
        <Row
          key={step}
          place={step}
          title={stepTitle(step, rules)}
          note={stepNote(step, rules)}
          on={rules[step]}
          onToggle={() => toggle(step)}
          change={change}
          measures={measures}
          phone={phone}
        />
      ))}
      <Row
        place="paying"
        title="Не трогать платящих"
        note={rules.spare_paying ? 'Меры только для пробных подписок' : 'Меры и для оплаченных подписок'}
        on={rules.spare_paying}
        onToggle={() => void change.propose('paying', { ...rules, spare_paying: !rules.spare_paying })}
        change={change}
        measures={measures}
        phone={phone}
      />
    </>
  );
}

const FIELDS: Array<{ field: Field; label: string }> = [
  { field: 'pause_hours', label: 'Перерыв между мерами, часов' },
  { field: 'hours', label: 'На сколько выключать, часов' },
  { field: 'hourly', label: 'Новых нарушителей в час' },
];

type FormProps = { measures: Measures; threshold: number; change: Change; onDone: () => void; phone?: boolean };

function MeasuresForm({ measures, threshold, change, onDone, phone }: FormProps) {
  const [score, setScore] = useState(measures.score);
  const [text, setText] = useState<Record<Field, string>>({
    pause_hours: String(measures.pause_hours),
    hours: String(measures.hours),
    hourly: String(measures.hourly),
  });
  const lowest = Math.min(SCORES.max, Math.max(SCORES.min, threshold));
  const busy = change.busy !== null;
  const edit = (field: Field, value: string) => {
    change.ask(null);
    setText({ ...text, [field]: value });
  };
  const save = async (event: FormEvent) => {
    event.preventDefault();
    const value = { pause_hours: numberOf(text.pause_hours), hours: numberOf(text.hours), hourly: numberOf(text.hourly) };
    const problem = FIELDS.map(({ field }) => fieldProblem(field, value[field])).find(Boolean);
    if (problem) {
      change.ask(null);
      change.fail('form', problem);
      return;
    }
    const next = { ...rulesOf(measures), score, pause_hours: value.pause_hours ?? 0, hours: value.hours ?? 0, hourly: value.hourly ?? 0 };
    if (await change.propose('form', next)) {
      onDone();
    }
  };
  const asking = change.asking?.place === 'form';
  return (
    <form className="pt-set-form as-mform" aria-label="Настройки мер" onSubmit={(event) => void save(event)}>
      <div className="as-mscore">
        <div>
          <b>Меры с {score} баллов</b>
          <p aria-live="polite">{scoreText(measures.month, score)}</p>
        </div>
        <div>
          <AntishareSlider
            value={score}
            min={lowest}
            max={SCORES.max}
            label="С какого балла применять меры"
            disabled={busy}
            onChange={(value) => {
              change.ask(null);
              setScore(value);
            }}
          />
          <div className="as-ends" aria-hidden="true">
            <span>{lowest}, больше клиентов</span>
            <span>{SCORES.max}, только явные</span>
          </div>
        </div>
      </div>
      <div className="pt-set-fields">
        {FIELDS.map(({ field, label }) => (
          <label key={field} className="pf-field">
            <span className="pf-label">{label}</span>
            <input className="field num" inputMode="numeric" value={text[field]} onChange={(event) => edit(field, event.target.value)} maxLength={4} disabled={busy} />
          </label>
        ))}
      </div>
      <p className="cap">Если за час нарушителей окажется больше, меры встанут на паузу: чаще всего это ошибка, а не шаринг.</p>
      <Question change={change} place="form" measures={measures} phone={phone} />
      {asking ? null : (
        <div className="pf-actions">
          <button type="submit" className="btn-main btn" disabled={busy}>
            {change.busy === 'form' ? 'Сохраняем…' : 'Сохранить'}
          </button>
          <button type="button" className="btn-line hov" onClick={onDone} disabled={busy}>
            Отменить
          </button>
        </div>
      )}
    </form>
  );
}

type Props = { measures: Measures; threshold: number; onSaved: () => Promise<void> };

function useCard({ onSaved }: Props) {
  const [editing, setEditing] = useState(false);
  const change = useChange(async () => {
    setEditing(false);
    await onSaved();
  });
  const { can } = useSession();
  return {
    change,
    editing,
    writable: can('clients_write'),
    flip: () => {
      change.ask(null);
      setEditing(!editing);
    },
    close: () => {
      change.ask(null);
      setEditing(false);
    },
  };
}

export function AntishareMeasures(props: Props) {
  const { measures, threshold } = props;
  const { change, editing, writable, flip, close } = useCard(props);
  return (
    <section className="card" aria-labelledby="as-m-h">
      <div className="pr-top">
        <span className="pr-cell">
          <h2 id="as-m-h" className="section-title">
            Что делать панели
          </h2>
          <span className="pr-sub">{leadText(measures)}</span>
        </span>
        {writable ? (
          <button type="button" className="b34 hov" aria-expanded={editing} aria-label="Настроить меры" onClick={flip}>
            Настроить
          </button>
        ) : null}
      </div>
      {editing ? <MeasuresForm measures={measures} threshold={threshold} change={change} onDone={close} /> : null}
      <Rows measures={measures} change={change} />
    </section>
  );
}

export function AntishareMeasuresPhone(props: Props) {
  const { measures, threshold } = props;
  const { change, editing, writable, flip, close } = useCard(props);
  return (
    <section className="hp-group" aria-labelledby="as-m-h">
      <h2 id="as-m-h" className="hp-h2">
        Что делать панели
      </h2>
      <div className="hp-card hp-list">
        <div className="pt-set-block">
          <div className="pt-set as-mtop">
            <span className="pt-set-text">{leadText(measures)}</span>
            {writable ? (
              <button type="button" className="hp-pill press" aria-expanded={editing} aria-label="Настроить меры" onClick={flip}>
                <span>Настроить</span>
              </button>
            ) : null}
          </div>
          {editing ? <MeasuresForm measures={measures} threshold={threshold} change={change} onDone={close} phone /> : null}
        </div>
        <Rows measures={measures} change={change} phone />
      </div>
    </section>
  );
}

export function AntishareHalt({ measures, onSaved, phone }: { measures: Measures; onSaved: () => Promise<void>; phone?: boolean }) {
  const { can } = useSession();
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  if (!measures.halted_at || !anyOn(measures)) {
    return null;
  }
  const go = async () => {
    setBusy(true);
    setError(null);
    try {
      await api(`${ANTISHARE}/measures/resume`, { method: 'POST', body: {} });
      setAsking(false);
      await onSaved();
    } catch (err) {
      setError(failText(err, 'Не получилось'));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className={phone ? 'hp-card as-halt phone' : 'as-trouble as-halt'} role="status">
      <div className="as-halt-top">
        <span className="as-set-text">
          <b>Меры на паузе</b>
          <span>
            За час нашлось больше {measures.hourly} новых нарушителей. Чаще всего это ошибка: например, клиенты пошли через общий мост. Проверьте список.
          </span>
        </span>
        {can('clients_write') && !asking ? (
          <button type="button" className={phone ? 'hp-pill press' : 'b34 hov'} onClick={() => setAsking(true)}>
            {phone ? <span>Продолжить</span> : 'Продолжить'}
          </button>
        ) : null}
      </div>
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      {asking ? (
        <Ask title="Продолжить меры?" action="Продолжить" busyText="Продолжаем…" busy={busy} onYes={() => void go()} onNo={() => setAsking(false)} phone={phone}>
          {resumeText(measures.waiting)}
        </Ask>
      ) : null}
    </div>
  );
}
