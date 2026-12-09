import { useEffect, useState } from 'react';
import { api } from '../../lib/api';
import { Dialog } from '../client/dialogs';
import { BASE, clientsCount, measureVerbs, type Confirm, type DryRun, type RuleInput } from './rules';
import { failText } from './shared';

const WAIT_SECONDS = 5;

type Props = {
  input: RuleInput;
  ruleId: number | null;
  action: string;
  busy: boolean;
  error: string | null;
  onClose: () => void;
  onConfirm: (confirm: Confirm) => void;
};

export function ArmDialog({ input, ruleId, action, busy, error, onClose, onConfirm }: Props) {
  const [dry, setDry] = useState<DryRun | null>(null);
  const [dryError, setDryError] = useState<string | null>(null);
  const [checks, setChecks] = useState<Confirm>({ dry_run: false, measures: false, release: false });
  const [left, setLeft] = useState(WAIT_SECONDS);
  const body = JSON.stringify({ rule: { ...input, name: input.name.trim() || 'Пробный прогон' }, id: ruleId });
  const verbs = measureVerbs(input.steps) || 'применять меры к подпискам';

  useEffect(() => {
    let alive = true;
    api<DryRun>(`${BASE}/dry-run`, { method: 'POST', body: JSON.parse(body) })
      .then((result) => {
        if (alive) {
          setDry(result);
        }
      })
      .catch((err) => {
        if (alive) {
          setDryError(failText(err, 'Пробный прогон не получился'));
        }
      });
    return () => {
      alive = false;
    };
  }, [body]);

  useEffect(() => {
    if (left <= 0) {
      return;
    }
    const timer = window.setTimeout(() => setLeft((n) => n - 1), 1000);
    return () => window.clearTimeout(timer);
  }, [left]);

  const ready = checks.dry_run && checks.measures && checks.release && left <= 0;
  const flip = (key: keyof Confirm) => setChecks((current) => ({ ...current, [key]: !current[key] }));

  return (
    <Dialog title="Правило с мерами" busy={busy} onClose={onClose} wide>
      <p>Правило будет само {verbs} — без участия администратора. Перед каждым отложенным шагом условия проверяются заново.</p>
      {dry ? (
        <p className="au-arm-dry">
          {dry.per_hour
            ? dry.matched > 0
              ? `Правило сработает на новые события. За последние 7 дней под него подошли бы: ${clientsCount(dry.matched)}.`
              : 'Правило сработает на новые события. За последние 7 дней под него никто не подошёл бы.'
            : dry.matched > 0
              ? `В ближайшие 10 минут правило сработает. Подходят: ${clientsCount(dry.matched)}.`
              : 'Сейчас под правило никто не подходит: оно сработает, когда появятся подходящие подписки.'}
          {dry.would_pause ? <span className="warn"> Это больше предела {dry.limit} за прогон: правило встанет на паузу и ничего не сделает.</span> : null}
        </p>
      ) : dryError ? (
        <p className="err">{dryError}</p>
      ) : (
        <p className="muted">Считаем, кого правило заденет…</p>
      )}
      <div className="au-arm-checks">
        <label className="pf-check">
          <input type="checkbox" checked={checks.dry_run} onChange={() => flip('dry_run')} disabled={busy || (!dry && !dryError)} />
          <span>Пробный прогон просмотрен, список подходящих клиентов ожидаемый</span>
        </label>
        <label className="pf-check">
          <input type="checkbox" checked={checks.measures} onChange={() => flip('measures')} disabled={busy} />
          <span>Понятно, что правило будет {verbs} само, без подтверждения</span>
        </label>
        <label className="pf-check">
          <input type="checkbox" checked={checks.release} onChange={() => flip('release')} disabled={busy} />
          <span>Вернуть доступ можно кнопкой «Снять» у меры в журнале или «Снять все меры» на странице модуля</span>
        </label>
      </div>
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        <button type="button" className="btn-main btn" onClick={() => onConfirm(checks)} disabled={busy || !ready}>
          {busy ? 'Сохраняем…' : left > 0 ? `${action} · ${left}` : action}
        </button>
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Отмена
        </button>
      </div>
    </Dialog>
  );
}
