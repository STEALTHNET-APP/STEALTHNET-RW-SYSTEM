import { useCallback, useEffect, useState } from 'react';
import { Link } from 'react-router';
import { api } from '../../lib/api';
import { usePhone } from '../../lib/media';
import { Switch } from '../ui';
import { ArmDialog } from './ArmDialog';
import { BASE, JOURNAL_ROOT, RULES_ROOT, TEMPLATES_ROOT, inputOf, measuresText, ruleExtra, ruleState, stepsLine, waitingText, type Confirm, type Rule, type Summary } from './rules';
import { FailureCard, Lead, Screen, at, failText, failure, isConfirmRequired, type Failure } from './shared';

function meta(rule: Rule): string {
  return rule.conditions.items.length > 0 ? `${rule.trigger_text} · ${rule.conditions_text}` : rule.trigger_text;
}

function lastLine(rule: Rule): string {
  const parts: string[] = [];
  const extra = ruleExtra(rule);
  if (extra) {
    parts.push(extra);
  }
  if (rule.counts.last_fired_at) {
    parts.push(`последнее ${at(rule.counts.last_fired_at)}`);
  }
  return parts.join(' · ');
}

function working(rule: Rule): boolean {
  return rule.enabled && !rule.paused_at;
}

function useRules() {
  const [rules, setRules] = useState<Rule[] | null>(null);
  const [summary, setSummary] = useState<Summary | null>(null);
  const [error, setError] = useState<Failure | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [busy, setBusy] = useState<number | null>(null);
  const [arming, setArming] = useState<Rule | null>(null);
  const [armError, setArmError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const [list, sum] = await Promise.all([api<Rule[]>(`${BASE}/rules`), api<Summary>(`${BASE}/summary`)]);
      setRules(list);
      setSummary(sum);
      setError(null);
    } catch (err) {
      setRules((current) => current ?? []);
      setError(failure(err, 'Правила не загрузились'));
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const flip = async (rule: Rule, confirm?: Confirm) => {
    const enable = !working(rule);
    if (enable && rule.measures_in_steps && !confirm) {
      setArmError(null);
      setArming(rule);
      return;
    }
    setBusy(rule.id);
    setNote(null);
    try {
      await api<Rule>(`${BASE}/rules/${rule.id}/switch`, { method: 'POST', body: { enabled: enable, confirm } });
      setArming(null);
      await load();
    } catch (err) {
      if (isConfirmRequired(err) && !confirm) {
        setArmError(null);
        setArming(rule);
      } else if (confirm) {
        setArmError(failText(err, 'Не получилось включить правило'));
      } else {
        setNote(failText(err, 'Не получилось переключить правило'));
      }
    } finally {
      setBusy(null);
    }
  };

  return { rules, summary, error, note, busy, arming, armError, flip, closeArm: () => setArming(null) };
}

type Data = ReturnType<typeof useRules>;

const EMPTY = 'Правил пока нет. Начните с шаблона: например, выключать подписку после возврата платежа и включать обратно после оплаты.';

function Now({ summary }: { summary: Summary | null }) {
  if (!summary || (summary.waiting === 0 && summary.measures === 0)) {
    return null;
  }
  const parts: string[] = [];
  if (summary.waiting > 0) {
    parts.push(waitingText(summary.waiting));
  }
  if (summary.measures > 0) {
    parts.push(measuresText(summary.measures));
  }
  return (
    <p className="au-now">
      <span>
        <b>Сейчас:</b> {parts.join(', ')}
      </span>
      <Link to={JOURNAL_ROOT} className="pr-inline-link">
        Посмотреть
      </Link>
    </p>
  );
}

function Empty() {
  return (
    <div className="bc-empty">
      <p>{EMPTY}</p>
      <span className="au-empty-acts">
        <Link to={TEMPLATES_ROOT} className="btn-main btn">
          Выбрать шаблон
        </Link>
        <Link to={`${RULES_ROOT}/new`} className="btn-line hov">
          Новое правило
        </Link>
      </span>
    </div>
  );
}

function switchLabel(rule: Rule): string {
  return `${rule.name}: ${working(rule) ? 'включено' : rule.enabled ? 'на паузе' : 'выключено'}`;
}

export function RuleList() {
  const phone = usePhone();
  const data = useRules();
  const { summary, error, note, busy, arming, armError, flip, closeArm } = data;
  return (
    <Screen>
      {error ? null : <Lead summary={summary} />}
      {error ? <FailureCard error={error} /> : null}
      {note ? (
        <p className="err" role="alert">
          {note}
        </p>
      ) : null}
      <Now summary={summary} />
      {phone ? <PhoneRules data={data} /> : <DesktopRules data={data} />}
      {arming ? (
        <ArmDialog
          input={inputOf(arming)}
          ruleId={arming.id}
          action={arming.enabled ? 'Включить снова' : 'Включить правило'}
          busy={busy === arming.id}
          error={armError}
          onClose={closeArm}
          onConfirm={(confirm) => void flip(arming, confirm)}
        />
      ) : null}
    </Screen>
  );
}

function DesktopRules({ data }: { data: Data }) {
  const { rules, error, busy, flip } = data;
  if (error && rules?.length === 0) {
    return null;
  }
  return (
    <section className="card bc-list" aria-label="Правила">
      {rules === null ? <p className="muted bc-pad">Загружаем правила…</p> : null}
      {rules !== null && rules.length === 0 ? <Empty /> : null}
      {rules?.map((rule) => {
        const line = ruleState(rule);
        const more = lastLine(rule);
        return (
          <div key={rule.id} className="bc-rule">
            <Link to={`${RULES_ROOT}/${rule.id}`} className="bc-row hov">
              <span className="bc-main">
                <span className="bc-line">{rule.name}</span>
                <span className="bc-meta">{meta(rule)}</span>
                <span className="bc-meta">{stepsLine(rule.steps)}</span>
              </span>
              <span className="bc-state">
                <span className={`bc-status ${line.tone}`}>{line.text}</span>
                {rule.enabled && rule.paused_reason ? <span className="bc-meta warn">{rule.paused_reason}</span> : null}
                {more ? <span className="bc-meta">{more}</span> : null}
              </span>
            </Link>
            <Switch on={working(rule)} onToggle={() => void flip(rule)} label={switchLabel(rule)} disabled={busy !== null} />
          </div>
        );
      })}
    </section>
  );
}

function PhoneRules({ data }: { data: Data }) {
  const { rules, error, busy, flip } = data;
  if (error && rules?.length === 0) {
    return null;
  }
  if (rules === null) {
    return <p className="hp-quiet">Загружаем правила…</p>;
  }
  if (rules.length === 0) {
    return (
      <section className="hp-group">
        <div className="hp-card">
          <Empty />
        </div>
      </section>
    );
  }
  return (
    <section className="hp-group" aria-label="Правила">
      <div className="hp-card hp-list">
        {rules.map((rule) => {
          const line = ruleState(rule);
          return (
            <div key={rule.id} className="hp-todo bc-prule">
              <Link to={`${RULES_ROOT}/${rule.id}`} className="hp-text bc-prow">
                <span className="hp-title">{rule.name}</span>
                <span className="hp-note muted">{meta(rule)}</span>
                <span className={`hp-note ${line.tone === 'ink' ? '' : line.tone}`}>{line.text}</span>
                {rule.enabled && rule.paused_reason ? <span className="hp-note warn">{rule.paused_reason}</span> : null}
              </Link>
              <Switch on={working(rule)} onToggle={() => void flip(rule)} label={switchLabel(rule)} disabled={busy !== null} />
            </div>
          );
        })}
      </div>
    </section>
  );
}
