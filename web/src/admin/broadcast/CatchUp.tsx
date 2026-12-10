import { at, clients, count, type CatchUp, type Earlier } from './model';
import { long, pace } from './pace';

type ChoiceProps = {
  earlier: Earlier | null;
  error: string | null;
  every: number;
  checked: boolean;
  onChange: (on: boolean) => void;
};

export function CatchUpChoice({ earlier, error, every, checked, onChange }: ChoiceProps) {
  const found = earlier !== null && earlier.clients > 0;
  return (
    <div className="row">
      <div className="rc">
        <label className="bc-opt">
          <input type="checkbox" className="ar-check" checked={checked && found} disabled={!found} onChange={(e) => onChange(e.target.checked)} />
          <span className="bc-opt-text">
            <span className="bc-opt-title">Отправить и тем, кто уже подходит</span>
            <span className="cap" aria-live="polite">
              Событие у них наступило больше суток назад, само правило им не напишет.{' '}
              {error ? (
                <span className="err">{error}</span>
              ) : earlier === null ? (
                'Считаем, сколько их…'
              ) : earlier.clients > 0 ? (
                <>
                  Сейчас таких клиентов: <strong className="num">{count(earlier.clients)}</strong>. Отправим {pace(earlier.minutes, every)}.
                </>
              ) : (
                'Сейчас таких нет.'
              )}
            </span>
          </span>
        </label>
      </div>
    </div>
  );
}

type StateProps = { run: CatchUp; busy: boolean; onStop: () => void };

export function CatchUpState({ run, busy, onStop }: StateProps) {
  const queued = Math.min(run.queued, run.total);
  if (run.state === 'running') {
    return (
      <div className="bc-ask" role="group" aria-label="Отправка тем, кто уже подходит">
        <p>
          Отправляем тем, кто уже подходит:{' '}
          <strong className="num">
            {count(queued)} из {count(run.total)}
          </strong>
          . <span className="muted">Ещё примерно {long(run.minutes_left)}. Если выключить правило или изменить, кому и когда оно пишет, отправка остановится.</span>
        </p>
        <div className="bc-ask-btns">
          <button type="button" className="btn-line hov" onClick={onStop} disabled={busy}>
            {busy ? 'Останавливаем…' : 'Остановить'}
          </button>
        </div>
      </div>
    );
  }
  return (
    <p className="cap bc-note">
      {run.state === 'done'
        ? `Отправка тем, кто уже подходил, закончена ${at(run.finished_at)}: сообщение ушло ${clients(run.queued)}.`
        : `Отправка тем, кто уже подходил, остановлена ${at(run.finished_at)}: отправили ${count(queued)} из ${count(run.total)}.`}
    </p>
  );
}
