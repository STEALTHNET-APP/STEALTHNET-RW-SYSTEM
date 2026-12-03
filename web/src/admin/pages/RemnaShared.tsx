import { useEffect, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { count, timeHM } from '../../lib/format';
import { parseDomain } from './linkDomain';

export type SquadOption = { uuid: string; name: string; members: number };

export type MoveView = {
  stage: 'running' | 'done' | 'failed';
  squad: string;
  started_at: string;
  updated_at: string;
  finished_at: string | null;
  scanned: number;
  ours: number;
  moved: number;
  already: number;
  foreign: number;
  changed: number;
  missing: number;
  failed: number;
  examples: string[];
  error: string | null;
  interrupted: boolean;
};

export type SharedView = {
  external_squad: string | null;
  link_domain: string | null;
  squads: SquadOption[] | null;
  squads_error: string | null;
  tariffs: Array<{ id: number; name: string; squad: string }>;
  linked: number;
  moving: MoveView | null;
};

export const SHARED_PATH = '/api/admin/settings/remnawave/shared';
const MOVE_PATH = `${SHARED_PATH}/move`;

function pathOf(domain: string | null): string {
  if (!domain) {
    return '';
  }
  const slash = domain.indexOf('/');
  return slash < 0 ? '' : domain.slice(slash).replace(/\/+$/, '');
}

export function squadLabel(view: SharedView, uuid: string): string {
  return view.squads?.find((s) => s.uuid === uuid)?.name ?? `${uuid.slice(0, 8)}…`;
}

type SquadProps = {
  view: SharedView;
  value: string;
  saved: string;
  none: string;
  hint: string;
  onChange: (value: string) => void;
};

export function SquadRow({ view, value, saved, none, hint, onChange }: SquadProps) {
  const list = view.squads ?? [];
  const known = !value || list.some((s) => s.uuid === value);
  const own = view.tariffs.filter((t) => t.squad !== value);
  return (
    <div className="row">
      <label htmlFor="sh-squad" className="rl">
        Внешний сквад панели
      </label>
      <div className="rc">
        <select
          id="sh-squad"
          className="field"
          value={value}
          style={{ maxWidth: 420 }}
          aria-describedby="sh-squad-d"
          aria-invalid={!known}
          disabled={view.squads === null}
          onChange={(e) => onChange(e.target.value)}
        >
          <option value="">{none}</option>
          {list.map((s) => (
            <option key={s.uuid} value={s.uuid}>
              {s.name} · {count(s.members, 'пользователь', 'пользователя', 'пользователей')}
            </option>
          ))}
          {!known ? <option value={value}>{value.slice(0, 8)}… — нет в Remnawave</option> : null}
        </select>
        {view.squads === null ? <span className="warn-line">Список сквадов не загрузился: {view.squads_error ?? 'нет связи с Remnawave'}</span> : null}
        {view.squads !== null && list.length === 0 ? (
          <span className="warn-line">В Remnawave нет внешних сквадов. Создайте по скваду на каждую панель и обновите страницу</span>
        ) : null}
        {!known ? <span className="err">Этого сквада больше нет в Remnawave. Выберите другой</span> : null}
        {saved && !value ? (
          <span className="warn-line">Без сквада панель снова будет работать со всеми пользователями Remnawave, в том числе с чужими</span>
        ) : null}
        {saved && value && value !== saved ? (
          <span className="warn-line">Выданные подписки останутся в скваде «{squadLabel(view, saved)}», пока вы не переведёте их кнопкой ниже</span>
        ) : null}
        <span id="sh-squad-d" className="cap">
          {hint}
        </span>
        {value && own.length > 0 ? (
          <span className="cap">
            Свой сквад у тарифов: {own.map((t) => `«${t.name}» — «${squadLabel(view, t.squad)}»`).join(', ')}
          </span>
        ) : null}
      </div>
    </div>
  );
}

type DomainProps = {
  value: string;
  remna: string | null;
  label: string;
  onChange: (value: string) => void;
};

export function DomainRow({ value, remna, label, onChange }: DomainProps) {
  const parsed = parseDomain(value);
  const shown = parsed.value ?? remna;
  const remnaPath = pathOf(remna);
  const lost = !!parsed.value && !!remnaPath && pathOf(parsed.value) !== remnaPath;
  return (
    <div className="row">
      <label htmlFor="sh-domain" className="rl">
        {label}
      </label>
      <div className="rc">
        <input
          id="sh-domain"
          className="field mono"
          type="text"
          value={value}
          maxLength={220}
          placeholder={remna ?? 'sub2.example.com'}
          spellCheck={false}
          autoComplete="off"
          aria-invalid={!!parsed.problem}
          aria-describedby={parsed.problem ? 'sh-domain-d sh-domain-e' : 'sh-domain-d'}
          onChange={(e) => onChange(e.target.value)}
        />
        {parsed.problem ? (
          <span id="sh-domain-e" className="err">
            {parsed.problem}
          </span>
        ) : null}
        {lost ? (
          <span className="warn-line">
            В Remnawave ссылка с путём {remnaPath}: страница подписки отвечает только по нему. Допишите {remnaPath} после домена
          </span>
        ) : null}
        <span id="sh-domain-d" className="cap">
          {parsed.value
            ? `Клиенты увидят ссылку https://${parsed.value}/… в кабинете, боте и мини-приложении`
            : shown
              ? `Пусто — ссылка как в Remnawave: https://${shown}/…`
              : 'Пусто — ссылка как в Remnawave'}
        </span>
      </div>
    </div>
  );
}

type MoveProps = {
  view: SharedView;
  pending: boolean;
  onMoving: (moving: MoveView) => void;
};

function outcome(m: MoveView): string[] {
  const lines: string[] = [];
  if (m.foreign > 0) {
    lines.push(`Не тронуты, они в скваде другой панели: ${m.foreign}`);
  }
  if (m.changed > 0) {
    lines.push(`Под номером подписки в Remnawave теперь другой пользователь: ${m.changed}`);
  }
  if (m.missing > 0) {
    lines.push(`Не нашлись в Remnawave: ${m.missing}`);
  }
  if (m.failed > 0) {
    lines.push(`Не перевелись из-за ошибки: ${m.failed}`);
  }
  return lines;
}

export function MoveRow({ view, pending, onMoving }: MoveProps) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const moving = view.moving;
  const running = moving?.stage === 'running' && !moving.interrupted;
  const squad = view.external_squad ? squadLabel(view, view.external_squad) : '';

  useEffect(() => {
    if (!running) {
      return;
    }
    const timer = window.setInterval(() => {
      api<MoveView | null>(MOVE_PATH)
        .then((next) => {
          if (next) {
            onMoving(next);
          }
        })
        .catch(() => undefined);
    }, 1500);
    return () => window.clearInterval(timer);
  }, [running, onMoving]);

  const start = async () => {
    setBusy(true);
    setError(null);
    try {
      onMoving(await api<MoveView>(MOVE_PATH, { method: 'POST' }));
    } catch (err) {
      setError(err instanceof ApiError ? err.message : 'Перевод не начался');
    } finally {
      setBusy(false);
    }
  };

  const finished = moving && moving.stage !== 'running' ? moving : null;
  const extra = finished ? outcome(finished) : [];
  return (
    <div className="row">
      <span className="rl">Подписки панели</span>
      <div className="rc">
        {pending ? (
          <span className="cap">Сохраните сквад, потом переведите в него подписки</span>
        ) : running && moving ? (
          <span role="status" style={{ fontWeight: 600 }}>
            Переводим подписки… просмотрено {count(moving.scanned, 'пользователь', 'пользователя', 'пользователей')} Remnawave
          </span>
        ) : moving?.interrupted ? (
          <span className="warn-line">Перевод прервался: панель перезапускалась. Нажмите кнопку ещё раз, переведённые останутся в скваде</span>
        ) : finished?.stage === 'failed' ? (
          <span className="err">{finished.error ?? 'Перевод остановился. Нажмите кнопку ещё раз'}</span>
        ) : finished ? (
          <span role="status" style={{ fontWeight: 600 }}>
            Переведено {finished.moved}, уже были в скваде {finished.already} · {timeHM(finished.finished_at)}
          </span>
        ) : (
          <span style={{ textWrap: 'pretty' }}>
            {view.linked > 0
              ? `${count(view.linked, 'подписка', 'подписки', 'подписок')} панели уже в Remnawave. Новые и продлённые сами попадут в сквад «${squad}», а уже выданные переведите кнопкой`
              : `Подписок панели в Remnawave пока нет. Новые сразу попадут в сквад «${squad}»`}
          </span>
        )}
        {extra.length > 0 ? (
          <ul className="cap" style={{ margin: 0, paddingLeft: 18 }}>
            {extra.map((line) => (
              <li key={line}>{line}</li>
            ))}
          </ul>
        ) : null}
        {finished && finished.examples.length > 0 ? (
          <details className="cap">
            <summary style={{ cursor: 'pointer' }}>Примеры</summary>
            <ul style={{ margin: '4px 0 0', paddingLeft: 18 }}>
              {finished.examples.map((line) => (
                <li key={line}>{line}</li>
              ))}
            </ul>
          </details>
        ) : null}
        {finished?.stage === 'done' && finished.moved + finished.already > 0 && extra.length === 0 ? (
          <span className="cap">Пользователей других панелей перевод не касается</span>
        ) : null}
        {error ? <span className="err">{error}</span> : null}
        {view.linked > 0 || moving ? (
          <button type="button" className="btn-line hov" style={{ alignSelf: 'flex-start' }} disabled={pending || busy || running} onClick={() => void start()}>
            {running ? 'Переводим…' : finished || moving?.interrupted ? 'Перевести ещё раз' : `Перевести в сквад «${squad}»`}
          </button>
        ) : null}
      </div>
    </div>
  );
}
