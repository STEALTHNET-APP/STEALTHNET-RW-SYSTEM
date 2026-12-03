import { useEffect, useState } from 'react';
import { Link } from 'react-router';
import { ApiError } from '../../lib/api';
import { dateTime, groupDigits } from '../../lib/format';
import { Icon } from '../../lib/icons';
import type { Currency } from '../../lib/types';
import { downloadRows } from './csv';
import { amountText, loadList, type Devices, type ListItem, type ListPage, type ListRef, type Query } from './model';

export type Opened = { ref: ListRef; title: string };

function devicesText(d: Devices): string {
  if (d.count === null) {
    return 'нет данных';
  }
  return d.limit ? `${d.count}\u00a0из\u00a0${d.limit}` : `${d.count}, без лимита`;
}

function whenText(i: ListItem): string {
  if (!i.devices) {
    return i.at ? dateTime(i.at) : '';
  }
  if (!i.at) {
    return 'не подключались';
  }
  const at = dateTime(i.at);
  return `в сети ${at.charAt(0).toLowerCase()}${at.slice(1)}`;
}

type Props = {
  opened: Opened | null;
  q?: Query;
  load?: (page: number) => Promise<ListPage>;
  currency: Currency;
  onClose: () => void;
  phone: boolean;
};

export function ListDrawer({ opened, q, load, currency, onClose, phone }: Props) {
  const [items, setItems] = useState<ListItem[]>([]);
  const [total, setTotal] = useState(0);
  const [page, setPage] = useState(0);
  const [more, setMore] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const key = opened ? JSON.stringify(opened.ref) : '';
  const fetchPage = (ref: ListRef, n: number) => (load ? load(n) : q ? loadList(ref, q, n) : Promise.reject(new Error('нет запроса')));

  useEffect(() => {
    if (!opened) {
      return;
    }
    let alive = true;
    setBusy(true);
    setError(null);
    setItems([]);
    setPage(0);
    fetchPage(opened.ref, 0)
      .then((p) => {
        if (alive) {
          setItems(p.items);
          setTotal(p.total);
          setMore(p.more);
        }
      })
      .catch((err: unknown) => {
        if (alive) {
          setError(err instanceof ApiError ? err.message : 'Не получилось загрузить список');
        }
      })
      .finally(() => {
        if (alive) {
          setBusy(false);
        }
      });
    return () => {
      alive = false;
    };
  }, [key]);

  useEffect(() => {
    if (!opened) {
      return;
    }
    const esc = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        onClose();
      }
    };
    document.addEventListener('keydown', esc);
    return () => document.removeEventListener('keydown', esc);
  }, [opened, onClose]);

  if (!opened) {
    return null;
  }

  const next = () => {
    setBusy(true);
    fetchPage(opened.ref, page + 1)
      .then((p) => {
        setItems((cur) => [...cur, ...p.items]);
        setPage(p.page);
        setMore(p.more);
      })
      .catch(() => setError('Не получилось загрузить ещё'))
      .finally(() => setBusy(false));
  };

  const csv = () =>
    downloadRows(
      opened.title,
      items.some((i) => i.devices)
        ? [
            ['Клиент', 'ID', 'Устройств', 'Лимит', 'Подписка', 'В сети'],
            ...items.map((i) => [
              i.name,
              String(i.client_id),
              i.devices?.count == null ? '' : String(i.devices.count),
              i.devices?.limit ? String(i.devices.limit) : '',
              i.what,
              i.at ? dateTime(i.at) : '',
            ]),
          ]
        : [
            ['Клиент', 'ID', 'Что', 'Сумма', 'Когда'],
            ...items.map((i) => [i.name, String(i.client_id), i.what, amountText(i, currency), i.at ? dateTime(i.at) : '']),
          ],
    );

  const list = (
    <div className="dr-list">
      {error ? <p className="dr-say" role="alert">{error}</p> : null}
      {items.map((i, n) => (
        <Link key={`${i.client_id}-${n}`} to={`/admin/clients/${i.client_id}`} className="dr-row hov">
          <span className="dr-who">{i.name}</span>
          <span className={i.devices?.count === null ? 'dr-sum num muted' : 'dr-sum num'}>{i.devices ? devicesText(i.devices) : amountText(i, currency)}</span>
          <span className="dr-what">{i.what}</span>
          <span className="dr-when">{whenText(i)}</span>
        </Link>
      ))}
      {!busy && !error && items.length === 0 ? <p className="dr-say muted">Здесь пусто</p> : null}
      {more ? (
        <button type="button" className="dr-more hov" onClick={next} disabled={busy}>
          {busy ? 'Загружаем…' : 'Показать ещё'}
        </button>
      ) : null}
    </div>
  );

  const head = (
    <>
      <h2 className="dr-title">{opened.title}</h2>
      <p className="dr-say">{busy && !items.length ? 'Загружаем…' : `Всего ${groupDigits(total)}`}</p>
    </>
  );

  if (phone) {
    return (
      <>
        <div className="sheet-back" onClick={onClose} />
        <div className="sheet" role="dialog" aria-label={opened.title}>
          <div className="sheet-grip" />
          <div className="sheet-head">{head}</div>
          {list}
          <div className="sheet-foot">
            <button type="button" onClick={onClose}>
              Закрыть
            </button>
            <button type="button" style={{ flex: '0 0 88px' }} onClick={csv} disabled={!items.length}>
              CSV
            </button>
          </div>
        </div>
      </>
    );
  }

  return (
    <>
      <div className="dr-back" onClick={onClose} />
      <aside className="dr" role="dialog" aria-label={opened.title}>
        <div className="dr-head">
          <div className="dr-top">
            <div>{head}</div>
            <button type="button" className="dr-x hov" aria-label="Закрыть" onClick={onClose}>
              <Icon name="close" size={20} stroke={2} />
            </button>
          </div>
        </div>
        {list}
        <div className="dr-foot">
          <span className="dr-back-note">{items.length < total ? `Показаны ${groupDigits(items.length)} из ${groupDigits(total)}` : ''}</span>
          <button type="button" className="b36 hov" onClick={csv} disabled={!items.length}>
            CSV
          </button>
        </div>
      </aside>
    </>
  );
}
