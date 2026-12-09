import { useEffect, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { Sheet } from '../clients/Conditions';
import { appLinkName } from './subscriptionText';
import type { AppLink } from './types';

type State = { links: AppLink[] | null; error: string | null };

export function useAppLinks(subId: number): State {
  const [state, setState] = useState<State>({ links: null, error: null });
  useEffect(() => {
    let alive = true;
    setState({ links: null, error: null });
    api<AppLink[]>(`/api/admin/subscriptions/${subId}/actions/app-links`, { method: 'POST' })
      .then((links) => {
        if (alive) {
          setState({ links, error: null });
        }
      })
      .catch((err: unknown) => {
        if (alive) {
          setState({ links: null, error: err instanceof ApiError ? err.message : 'Ссылки для приложений не загрузились' });
        }
      });
    return () => {
      alive = false;
    };
  }, [subId]);
  return state;
}

export function AppLinkSheet({ subId, onClose }: { subId: number; onClose: () => void }) {
  const { links, error } = useAppLinks(subId);
  const [copied, setCopied] = useState<number | null>(null);
  const [failed, setFailed] = useState(false);
  const copy = async (index: number, link: AppLink) => {
    setFailed(false);
    try {
      await navigator.clipboard.writeText(link.link);
      setCopied(index);
    } catch {
      setFailed(true);
    }
  };
  return (
    <Sheet title="Ссылки для приложений" onClose={onClose}>
      <div className="cal-sheet">
        {error ? (
          <p role="alert" className="err">
            {error}
          </p>
        ) : null}
        {!links && !error ? <p className="pc-muted">Загружаем…</p> : null}
        {links?.length === 0 ? <p className="pc-muted">В «Приложениях для подключения» нет приложений, которые добавляют подписку по ссылке</p> : null}
        {links?.map((link, index) => (
          <div key={index} className="cal-sheet-row">
            <span className="cal-app">
              <span className="cal-name">{link.name}</span>
              <span className="pc-small pc-muted">{link.platforms.join(', ')}</span>
            </span>
            <button type="button" className="hp-pill press" aria-label={`Скопировать ссылку для ${appLinkName(links, index)}`} onClick={() => void copy(index, link)}>
              <span>{copied === index ? 'Скопировано' : 'Скопировать'}</span>
            </button>
          </div>
        ))}
        {failed ? (
          <p role="alert" className="err">
            Браузер не дал скопировать ссылку
          </p>
        ) : null}
      </div>
    </Sheet>
  );
}
