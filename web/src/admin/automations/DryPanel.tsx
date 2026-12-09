import { useCallback, useEffect, useRef, useState } from 'react';
import { Link } from 'react-router';
import { api } from '../../lib/api';
import { useSession } from '../session';
import { BASE, clientsCount, isScan, personLabel, problemOf, runText, type DryRun, type Rule, type RuleInput, type RunOutcome } from './rules';
import { failText } from './shared';

const SHOWN = 10;

type Props = { draft: RuleInput; rule: Rule | null; dirty: boolean; onRan: () => void };

export function DryPanel({ draft, rule, dirty, onRan }: Props) {
  const { can } = useSession();
  const [result, setResult] = useState<DryRun | null>(null);
  const [ranFor, setRanFor] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<'dry' | 'run' | null>(null);
  const [asking, setAsking] = useState(false);
  const [runNote, setRunNote] = useState<{ text: string; bad: boolean } | null>(null);
  const key = JSON.stringify(draft);
  const stale = result !== null && ranFor !== key;
  const ruleId = rule?.id ?? null;
  const started = useRef(false);

  const dry = useCallback(async (input: RuleInput, id: number | null) => {
    const problem = problemOf(input);
    if (problem) {
      setError(problem);
      return;
    }
    setBusy('dry');
    setError(null);
    try {
      const body = { rule: { ...input, name: input.name.trim() || 'Пробный прогон' }, id };
      setResult(await api<DryRun>(`${BASE}/dry-run`, { method: 'POST', body }));
      setRanFor(JSON.stringify(input));
    } catch (err) {
      setError(failText(err, 'Пробный прогон не получился'));
    } finally {
      setBusy(null);
    }
  }, []);

  useEffect(() => {
    if (!started.current && rule) {
      started.current = true;
      void dry(draft, rule.id);
    }
  }, [dry, draft, rule]);

  const scan = rule ? isScan(rule.trigger) : isScan(draft.trigger);
  const measures = rule?.measures_in_steps ?? false;
  const allowed = can('modules') && (!measures || can('clients_write'));
  let why: string | null = null;
  if (!scan) {
    why = 'Правило на событие запускается само, когда событие наступает';
  } else if (!rule) {
    why = 'Запустить можно сохранённое правило';
  } else if (!rule.enabled || rule.paused_at) {
    why = 'Запустить можно включённое правило';
  } else if (dirty) {
    why = 'Сначала сохраните изменения';
  }

  const run = async () => {
    if (ruleId === null) {
      return;
    }
    setBusy('run');
    setRunNote(null);
    try {
      const outcome = await api<RunOutcome>(`${BASE}/rules/${ruleId}/run`, { method: 'POST' });
      setRunNote({ text: runText(outcome), bad: outcome.outcome === 'paused' });
      onRan();
      void dry(draft, ruleId);
    } catch (err) {
      setRunNote({ text: failText(err, 'Запустить не получилось'), bad: true });
    } finally {
      setBusy(null);
      setAsking(false);
    }
  };

  const sample = result?.sample.slice(0, SHOWN) ?? [];
  const rest = result ? result.matched - sample.length : 0;

  return (
    <section className="card au-dry" aria-labelledby="au-dry-h">
      <h2 id="au-dry-h" className="section-title">
        Пробный прогон
      </h2>
      <p className="muted">Кого правило задело бы сейчас. Ничего не выполняется, никому не пишется.</p>
      {result ? (
        <>
          <p className="au-big">{result.matched === 0 ? 'Никого' : clientsCount(result.matched)}</p>
          <p className="cap">
            {result.window.charAt(0).toUpperCase() + result.window.slice(1)}
            {result.considered > 0 ? `: проверено ${result.considered}` : ''}
          </p>
          {stale ? <p className="cap au-warn">Правило изменилось — прогоните ещё раз</p> : null}
          {result.would_pause ? (
            <p className="cap au-warn">Больше предела {result.limit} за прогон: правило с мерами встанет на паузу и ничего не сделает</p>
          ) : !result.per_hour && result.matched > result.limit ? (
            <p className="cap">За один прогон сработает для {result.limit}, остальные — в следующих</p>
          ) : null}
          {sample.length > 0 ? (
            <ul className="au-sample">
              {sample.map((hit) => (
                <li key={`${hit.client_id}:${hit.subscription_id ?? 0}`}>
                  <Link to={`/admin/clients/${hit.client_id}`}>{personLabel(hit.client, hit.client_id)}</Link>
                  {hit.subscription_id ? <span className="cap">подписка №{hit.subscription_id}</span> : null}
                </li>
              ))}
              {rest > 0 ? <li className="cap">и ещё {rest}</li> : null}
            </ul>
          ) : null}
          {result.skipped.length > 0 ? (
            <p className="cap">Пропущены: {result.skipped.map((s) => `${s.reason} — ${s.count}`).join('; ')}</p>
          ) : null}
        </>
      ) : null}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      {asking ? (
        <div className="bc-ask" role="group" aria-label="Подтверждение запуска">
          <p>
            Запустить правило сейчас, не дожидаясь проверки по расписанию?{' '}
            <span className="muted">
              {result && !stale
                ? result.matched > 0
                  ? `Подходят: ${clientsCount(result.matched)}.`
                  : 'Сейчас никто не подходит.'
                : 'Пробный прогон покажет, кого заденет.'}
            </span>
          </p>
          <div className="bc-ask-btns">
            <button type="button" className="btn-main btn" onClick={() => void run()} disabled={busy !== null}>
              {busy === 'run' ? 'Запускаем…' : 'Запустить'}
            </button>
            <button type="button" className="btn-line hov" onClick={() => setAsking(false)} disabled={busy !== null}>
              Отмена
            </button>
          </div>
        </div>
      ) : (
        <div className="au-side-acts">
          <button type="button" className="btn-line hov" onClick={() => void dry(draft, ruleId)} disabled={busy !== null}>
            {busy === 'dry' ? 'Считаем…' : result ? 'Прогнать ещё раз' : 'Прогнать'}
          </button>
          {scan && allowed ? (
            <button type="button" className="btn-line hov" onClick={() => setAsking(true)} disabled={busy !== null || why !== null}>
              Запустить сейчас
            </button>
          ) : null}
        </div>
      )}
      {why && scan && allowed ? <p className="cap">{why}</p> : null}
      {!scan ? <p className="cap">{why}</p> : null}
      {runNote ? (
        <p role="status" className={runNote.bad ? 'au-warn' : undefined}>
          {runNote.text}
        </p>
      ) : null}
    </section>
  );
}
