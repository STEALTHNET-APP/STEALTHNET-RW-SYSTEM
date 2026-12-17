import { useCallback, useEffect, useRef, useState } from 'react';
import { Link } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { NBSP, plural } from '../../lib/format';
import { Switch } from '../ui';

type View = { enabled: boolean; linked: number };

const URL = '/api/admin/settings/bot_admin';

export function useBotAdminMenu() {
  const [view, setView] = useState<View | null>(null);
  const [on, setOn] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const touched = useRef(false);

  const apply = useCallback((data: View) => {
    setView(data);
    setError(null);
    if (!touched.current) {
      setOn(data.enabled);
    }
  }, []);

  useEffect(() => {
    let alive = true;
    api<View>(URL)
      .then((data) => {
        if (alive) {
          apply(data);
        }
      })
      .catch((err: unknown) => {
        if (alive) {
          setError(err instanceof ApiError ? err.message : 'Настройка не загрузилась');
        }
      });
    return () => {
      alive = false;
    };
  }, [apply]);

  return {
    view,
    on,
    error,
    dirty: view !== null && on !== view.enabled,
    toggle: () => {
      touched.current = true;
      setOn((prev) => !prev);
    },
    reset: () => {
      touched.current = false;
      setOn(view?.enabled ?? false);
    },
    save: async () => {
      const data = await api<View>(URL, { method: 'PUT', body: { enabled: on } });
      touched.current = false;
      apply(data);
    },
  };
}

function linkedText(count: number): string {
  return count === 0 ? 'Пока никто не привязал Telegram.' : `Telegram привязан у${NBSP}${count}${NBSP}${plural(count, 'администратора', 'администраторов', 'администраторов')}.`;
}

type Props = { model: ReturnType<typeof useBotAdminMenu>; busy: boolean; onChange: () => void };

export function BotAdminMenu({ model, busy, onChange }: Props) {
  const { view, on, error } = model;
  return (
    <section className="sec" aria-labelledby="bot-admin-h">
      <div className="sec-head">
        <h2 id="bot-admin-h" className="section-title">
          Админка в боте
        </h2>
        <span className="muted">Сводка за день, поиск клиентов и последние платежи прямо в Telegram</span>
      </div>
      <div className="row">
        <span className="rl">Администраторам</span>
        <div className="rc">
          {view ? (
            <span className="gen-line" style={{ minHeight: 40 }}>
              <Switch
                on={on}
                onToggle={() => {
                  model.toggle();
                  onChange();
                }}
                label="Показывать администраторам админку в боте"
                describedBy="bot-admin-hint"
                disabled={busy}
              />
              <span>Показывать кнопку «Админка» в меню бота</span>
            </span>
          ) : null}
          {error ? (
            <span className="err" role="alert">
              {error}
            </span>
          ) : null}
          <span id="bot-admin-hint" className="cap">
            Кнопку увидит только администратор, который привязал свой Telegram в разделе{' '}
            <Link className="link" to="/admin/security">
              «Безопасность»
            </Link>
            . В боте ему доступно то же, что и в админке. Деньги, блокировки и удаление остаются в админке.
          </span>
          {view ? <span className="cap">{linkedText(view.linked)}</span> : null}
        </div>
      </div>
    </section>
  );
}
