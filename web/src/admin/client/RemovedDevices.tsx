import { useEffect, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { dateLong } from '../../lib/format';
import { historyWhen } from './history';
import { platformName } from './model';
import { removedBy } from './subscriptionText';
import type { RemovedDevice } from './types';

function useRemoved(subId: number, open: boolean): { list: RemovedDevice[] | null; error: string | null } {
  const [list, setList] = useState<RemovedDevice[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!open) {
      return;
    }
    let alive = true;
    setList(null);
    setError(null);
    api<RemovedDevice[]>(`/api/admin/subscriptions/${subId}/actions/removed-devices`, { method: 'POST' })
      .then((found) => {
        if (alive) {
          setList(found);
        }
      })
      .catch((err: unknown) => {
        if (alive) {
          setError(err instanceof ApiError ? err.message : 'Отключённые устройства не загрузились');
        }
      });
    return () => {
      alive = false;
    };
  }, [open, subId]);
  return { list, error };
}

export function RemovedDevices({ subId }: { subId: number }) {
  const { list, error } = useRemoved(subId, true);
  return (
    <div style={{ marginTop: 8 }}>
      {list === null && !error ? <p className="cc-req muted">Загружаем…</p> : null}
      {error ? (
        <p className="cc-req err" role="alert">
          {error}
        </p>
      ) : null}
      {list?.length === 0 ? <p className="cc-req muted">Устройства ещё не отключали</p> : null}
      {list?.map((device, index) => {
        const meta = [[platformName(device.platform), device.os_version].filter(Boolean).join(' '), device.app].filter(Boolean).join(' · ');
        return (
          <div key={`${device.at}-${index}`} className="cc-gone">
            <span className="cc-dev-main">
              <span className="cc-gone-name">
                {device.title}
                {meta ? <span className="muted"> · {meta}</span> : null}
              </span>
              <span className="cc-small muted">
                {historyWhen(device.at)} · {removedBy(device)}
              </span>
            </span>
            {device.added_at ? <span className="cc-small muted">Было с {dateLong(device.added_at)}</span> : null}
          </div>
        );
      })}
    </div>
  );
}

export function RemovedPhone({ subId }: { subId: number }) {
  const [open, setOpen] = useState(false);
  const { list, error } = useRemoved(subId, open);
  return (
    <>
      <button type="button" className="pc-morehist press" aria-expanded={open} onClick={() => setOpen(!open)}>
        Отключённые устройства
      </button>
      {open && list === null && !error ? <p className="pc-gone pc-muted">Загружаем…</p> : null}
      {open && error ? (
        <p className="pc-gone err" role="alert">
          {error}
        </p>
      ) : null}
      {open && list?.length === 0 ? <p className="pc-gone pc-muted">Устройства ещё не отключали</p> : null}
      {open
        ? list?.map((device, index) => (
            <div key={`${device.at}-${index}`} className="pc-gone">
              <span className="pc-ink2">{[device.title, device.app].filter(Boolean).join(' · ')}</span>
              <span className="pc-small pc-muted">
                {historyWhen(device.at)} · {removedBy(device)}
              </span>
            </div>
          ))
        : null}
    </>
  );
}
