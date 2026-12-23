import { useEffect, useRef, useState } from 'react';
import { ownName, subName, subTerm } from '../cabinet/subs';
import { graceOf } from '../cabinet/grace';
import { planName, type SubscriptionView } from '../cabinet/model';
import { api, ApiError } from '../lib/api';
import { days, dateLong } from '../lib/format';
import { t } from '../lib/i18n';
import type { Site } from '../lib/types';
import { losesTerm, menuItems, NAME_MAX, nameLength, type Act, type Changed, type Item } from './ownSub';
import { Window } from './Window';
import './ownsub.css';

type Props = {
  view: SubscriptionView;
  list: SubscriptionView[];
  site: Site;
  devices: number;
  sheet: boolean;
  onRenew?: () => void;
  onChanged: (kind: Changed, id: number) => Promise<void>;
};

const PATHS = {
  dots: 'M5 12h.01 M12 12h.01 M19 12h.01',
  renew: 'M21 12a9 9 0 1 1-3-6.7L21 8 M21 3v5h-5',
  rename: 'M12 20h9 M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4z',
  archive: 'M3 4h18v5H3z M5 9v11h14V9 M10 13h4',
  restore: 'M9 14 4 9l5-5 M4 9h10a6 6 0 0 1 0 12h-3',
  delete: 'M3 6h18 M8 6V4h8v2 M6 6l1 15h10l1-15',
  down: 'M6 9l6 6 6-6',
};

export function Glyph({ name, size = 20, heavy = false }: { name: keyof typeof PATHS; size?: number; heavy?: boolean }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={heavy ? 3 : 2} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d={PATHS[name]} />
    </svg>
  );
}

function actText(act: Act): string {
  return { rename: t('Переименовать'), archive: t('В архив'), restore: t('Вернуть из архива'), delete: t('Удалить') }[act];
}

function offText(item: Item): string | null {
  return item.off === 'active' ? t('когда закончится') : item.off === 'support' ? t('только через поддержку') : null;
}

function failText(err: unknown): string {
  return err instanceof ApiError ? err.message : t('Сервер не ответил. Попробуйте ещё раз');
}

export function OwnSubMenu({ view, list, site, devices, sheet, onRenew, onChanged }: Props) {
  const [open, setOpen] = useState(false);
  const [ask, setAsk] = useState<Act | null>(null);
  const box = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const grace = graceOf(view) !== null;
  const id = view.subscription.id;
  const name = subName(view, list, site);
  const items = menuItems(view, site.client_access?.delete === true, grace);

  useEffect(() => {
    if (!open || sheet) {
      return;
    }
    box.current?.querySelector<HTMLButtonElement>('.os-pop button:not(:disabled)')?.focus();
    const away = (event: MouseEvent) => {
      if (!box.current?.contains(event.target as Node)) {
        setOpen(false);
      }
    };
    const key = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        setOpen(false);
        button.current?.focus();
      }
    };
    document.addEventListener('mousedown', away);
    document.addEventListener('keydown', key);
    return () => {
      document.removeEventListener('mousedown', away);
      document.removeEventListener('keydown', key);
    };
  }, [open, sheet]);

  const buttons = (
    <>
      {onRenew && view.status === 'expired' ? (
        <button
          type="button"
          onClick={() => {
            setOpen(false);
            onRenew();
          }}
        >
          <Glyph name="renew" />
          <span>{t('Продлить')}</span>
        </button>
      ) : null}
      {items.map((item) => {
        const hint = offText(item);
        return (
          <button
            key={item.act}
            type="button"
            className={item.act === 'delete' ? 'bad' : undefined}
            disabled={item.off !== null}
            onClick={() => {
              setOpen(false);
              setAsk(item.act);
            }}
          >
            <Glyph name={item.act} />
            <span>
              {actText(item.act)}
              {hint ? <small>{hint}</small> : null}
            </span>
          </button>
        );
      })}
    </>
  );

  const close = () => {
    setAsk(null);
    button.current?.focus();
  };
  const done = async (kind: Changed) => {
    setAsk(null);
    await onChanged(kind, id);
  };

  return (
    <div ref={box} className="os-menu">
      <button ref={button} type="button" className="os-dots" aria-haspopup="true" aria-expanded={open} aria-label={t('Действия с подпиской «{name}»', { name })} onClick={() => setOpen(!open)}>
        <Glyph name="dots" size={22} heavy />
      </button>
      {open && !sheet ? <div className="os-pop">{buttons}</div> : null}
      {open && sheet ? (
        <Window label={t('Действия с подпиской «{name}»', { name })} sheet onClose={() => setOpen(false)}>
          <div>
            <h2>{name}</h2>
            <p className="os-sub">
              {planName(view)} · {subTerm(view, false, site).text}
            </p>
          </div>
          <div className="os-list">{buttons}</div>
        </Window>
      ) : null}
      {ask === 'rename' ? <Rename view={view} sheet={sheet} onClose={close} onDone={done} /> : null}
      {ask === 'archive' || ask === 'restore' ? <Archive view={view} name={name} away={ask === 'archive'} sheet={sheet} onClose={close} onDone={done} /> : null}
      {ask === 'delete' ? <Delete view={view} name={name} devices={devices} grace={grace} sheet={sheet} onClose={close} onDone={done} /> : null}
    </div>
  );
}

type AskProps = { view: SubscriptionView; sheet: boolean; onClose: () => void; onDone: (kind: Changed) => Promise<void> };

function useAct(onDone: AskProps['onDone']) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const run = async (kind: Changed, work: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    try {
      await work();
      await onDone(kind);
    } catch (err) {
      if (err instanceof ApiError && err.status === 404) {
        await onDone('stale');
        return;
      }
      setError(failText(err));
      setBusy(false);
    }
  };
  const errorLine = error ? (
    <p className="os-error" role="alert">
      {error}
    </p>
  ) : null;
  return { busy, run, errorLine };
}

function Rename({ view, sheet, onClose, onDone }: AskProps) {
  const [value, setValue] = useState(ownName(view) ?? '');
  const { busy, run, errorLine } = useAct(onDone);
  const length = nameLength(value);
  const long = length > NAME_MAX;
  return (
    <Window label={t('Название подписки')} sheet={sheet} busy={busy} onClose={onClose}>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          if (!long && !busy) {
            void run('renamed', () => api(`/api/client/subscriptions/${view.subscription.id}/name`, { method: 'PUT', body: { name: value } }));
          }
        }}
      >
        <h2>{t('Название подписки')}</h2>
        <input className="os-input" autoFocus autoComplete="off" value={value} placeholder={planName(view)} aria-label={t('Название подписки')} aria-invalid={long} aria-describedby="os-hint" onChange={(event) => setValue(event.target.value)} />
        <p id="os-hint" className="os-hint">
          <span>{t('Тариф, срок и ссылка не меняются.')}</span>
          <span className={long ? 'os-bad' : undefined}>
            {length}/{NAME_MAX}
          </span>
        </p>
        {errorLine}
        <div className="os-btns">
          <button type="submit" className="os-btn main" disabled={busy || long}>
            {busy ? t('Сохраняем…') : t('Сохранить')}
          </button>
          <button type="button" className="os-btn" onClick={onClose} disabled={busy}>
            {t('Отменить')}
          </button>
        </div>
      </form>
    </Window>
  );
}

function Archive({ view, name, away, sheet, onClose, onDone }: AskProps & { name: string; away: boolean }) {
  const { busy, run, errorLine } = useAct(onDone);
  const auto = view.subscription.autorenew.enabled || view.renewal?.status === 'active';
  return (
    <Window label={actText(away ? 'archive' : 'restore')} sheet={sheet} busy={busy} onClose={onClose}>
      <h2>{away ? t('Убрать «{name}» в архив?', { name }) : t('Вернуть «{name}» из архива?', { name })}</h2>
      <p className="os-text">
        {away ? t('Подписка пропадёт из списка. Вернуть или продлить её можно в любой момент.') : t('Подписка снова появится в списке. Оплата при этом не начинается.')}
        {away && auto ? ` ${t('Автопродление отключится.')}` : ''}
      </p>
      {errorLine}
      <div className="os-btns">
        <button
          type="button"
          className="os-btn main"
          disabled={busy}
          onClick={() => void run(away ? 'archived' : 'restored', () => api(`/api/client/subscriptions/${view.subscription.id}/archive`, { method: 'PUT', body: { archived: away } }))}
        >
          {away ? t('Убрать в архив') : t('Вернуть')}
        </button>
        <button type="button" className="os-btn" onClick={onClose} disabled={busy}>
          {t('Отменить')}
        </button>
      </div>
    </Window>
  );
}

function Delete({ view, name, devices, grace, sheet, onClose, onDone }: AskProps & { name: string; devices: number; grace: boolean }) {
  const [agreed, setAgreed] = useState(false);
  const { busy, run, errorLine } = useAct(onDone);
  const expire = view.subscription.mirror.expire_at;
  const loses = losesTerm(view, grace);
  const over = view.status === 'expired' || grace;
  const left = view.progress?.days_left ?? 0;
  const auto = view.subscription.autorenew.enabled || view.renewal?.status === 'active';
  const term = !expire
    ? t('без срока')
    : over
      ? t('истекла {date}', { date: dateLong(graceOf(view)?.ended_at ?? expire, false) })
      : left > 0
        ? t('до {date}, осталось {days}', { date: dateLong(expire, true), days: days(left) })
        : t('до {date}', { date: dateLong(expire, true) });
  return (
    <Window label={t('Удалить подписку «{name}»?', { name })} sheet={sheet} busy={busy} onClose={onClose}>
      <h2>{t('Удалить подписку «{name}»?', { name })}</h2>
      <dl className="os-facts">
        {ownName(view) ? (
          <>
            <dt>{t('Название')}</dt>
            <dd>{ownName(view)}</dd>
          </>
        ) : null}
        <dt>{t('Тариф')}</dt>
        <dd>{planName(view)}</dd>
        <dt>{t('Срок')}</dt>
        <dd>{term}</dd>
        <dt>{t('Подключено устройств')}</dt>
        <dd>{devices}</dd>
      </dl>
      {over ? (
        <p className="os-text">{t('Её ссылка перестанет работать, продлить подписку уже не получится. Другие подписки и история оплат останутся.')}</p>
      ) : (
        <>
          <p className="os-warn">
            {loses ? <strong>{left > 0 ? t('Оставшийся срок пропадёт: {days}.', { days: days(left) }) : t('Оставшийся срок пропадёт.')}</strong> : null}{' '}
            {devices > 0 ? t('Устройства отключатся сразу, ссылка перестанет работать. Вернуть подписку нельзя.') : t('Ссылка сразу перестанет работать. Вернуть подписку нельзя.')}
            {auto ? ` ${t('Автопродление отключится.')}` : ''}
          </p>
          <p className="os-text">{t('Другие подписки и история оплат останутся.')}</p>
          <label className="os-check">
            <input type="checkbox" checked={agreed} onChange={(event) => setAgreed(event.target.checked)} disabled={busy} />
            <span>{loses ? t('Понимаю, что оставшийся срок пропадёт') : t('Понимаю, что подписку не вернуть')}</span>
          </label>
        </>
      )}
      {errorLine}
      <div className="os-btns">
        <button
          type="button"
          className="os-btn del"
          disabled={busy || (!over && !agreed)}
          onClick={() => void run('deleted', () => api(`/api/client/subscriptions/${view.subscription.id}/delete`, { method: 'POST', body: { loss_accepted: agreed } }))}
        >
          {busy ? t('Удаляем…') : t('Удалить навсегда')}
        </button>
        <button type="button" className="os-btn" onClick={onClose} disabled={busy}>
          {t('Оставить')}
        </button>
      </div>
    </Window>
  );
}
