import { useState, type ReactNode } from 'react';
import { Link } from 'react-router';
import { useSession } from '../session';
import { Switch } from '../ui';
import { failText } from './model';

export function useWork() {
  const [asking, setAsking] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const ask = (key: string | null) => {
    setError(null);
    setAsking((now) => (now === key ? null : key));
  };
  const run = async (work: () => Promise<unknown>, done?: (result: unknown) => void) => {
    setBusy(true);
    setError(null);
    try {
      const result = await work();
      setAsking(null);
      done?.(result);
    } catch (err) {
      setError(failText(err, 'Не получилось'));
    } finally {
      setBusy(false);
    }
  };
  return { asking, ask, busy, error, run };
}

export type Work = ReturnType<typeof useWork>;

export function Ask({ work, title, children, action, busyText, onYes, phone, bad }: { work: Work; title: string; children?: ReactNode; action: string; busyText: string; onYes: () => void; phone?: boolean; bad?: boolean }) {
  const failed = work.error ? (
    <span className="err rf-ask-err" role="alert">
      {work.error}
    </span>
  ) : null;
  if (phone) {
    return (
      <div className="np-ask pt-ask">
        <p>
          <strong>{title}</strong> {children}
        </p>
        {failed}
        <div className="np-ask-btns">
          <button type="button" className="np-ok press" disabled={work.busy} onClick={onYes}>
            {work.busy ? busyText : action}
          </button>
          <button type="button" className="np-cancel press" disabled={work.busy} onClick={() => work.ask(null)}>
            Отменить
          </button>
        </div>
      </div>
    );
  }
  return (
    <div className="pr-ask">
      <span>
        <b>{title}</b> {children}
      </span>
      <span className="pr-ask-btns">
        <button type="button" className={bad ? 'b34 on-surface hov rf-bad' : 'b34 on-surface hov'} disabled={work.busy} onClick={onYes}>
          {work.busy ? busyText : action}
        </button>
        <button type="button" className="b34 on-surface hov" disabled={work.busy} onClick={() => work.ask(null)}>
          Отменить
        </button>
      </span>
      {failed}
    </div>
  );
}

export function ModuleOff({ module, name, phone }: { module: string; name: string; phone?: boolean }) {
  const text = (
    <>
      <span className="muted">Модуль «{name}» выключен. </span>
      <Link to={`/admin/modules/${module}`} className="pr-inline-link">
        Включить модуль
      </Link>
    </>
  );
  return phone ? (
    <p className="hp-quiet hp-card">{text}</p>
  ) : (
    <section className="card card-pad">
      <p>{text}</p>
    </section>
  );
}

export function AlertRow({ id, alert, note, onSet }: { id: string; alert: { on: boolean; ready: boolean }; note: string; onSet: (on: boolean) => Promise<unknown> }) {
  const { can } = useSession();
  const work = useWork();
  const editable = can('settings');
  return (
    <div className="pt-set-block">
      <div className="pt-set">
        <div className="pt-set-text">
          <b>Написать администраторам</b>
          <span id={id} className="cap">
            {note}
          </span>
          {alert.ready ? null : (
            <span className="cap">
              Группа ещё не подключена{editable ? ': ' : ''}
              {editable ? (
                <Link to="/admin/settings/alerts" className="pr-inline-link">
                  подключить
                </Link>
              ) : null}
            </span>
          )}
        </div>
        <Switch on={alert.on} onToggle={() => void work.run(() => onSet(!alert.on))} label="Написать администраторам" describedBy={id} disabled={!editable || work.busy} />
      </div>
      {work.error ? (
        <p className="err pt-set-err" role="alert">
          {work.error}
        </p>
      ) : null}
    </div>
  );
}
