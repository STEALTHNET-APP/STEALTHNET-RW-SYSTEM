import { useEffect, useState } from 'react';
import { Link } from 'react-router';
import { api } from '../../lib/api';
import { Icon } from '../../lib/icons';
import { Switch } from '../ui';
import { AUTO_ROOT, failText } from './model';
import { flipped, groupCount, moreText, NOTICES, openFirst, shownKinds, type NoticeKind, type NoticesView } from './noticeChoice';
import './site-notices.css';

type RowProps = { kind: NoticeKind; busy: boolean; onFlip: (field: 'on' | 'pop') => void };

function KindRow({ kind, busy, onFlip }: RowProps) {
  const cap = `sn-cap-${kind.id}`;
  return (
    <div className="toggle-row sn-kind">
      <div>
        <span className="bc-opt-title">{kind.title}</span>
        <span id={cap} className="cap">
          {kind.caption}
        </span>
        {kind.on ? (
          <label className="sn-pop">
            <input type="checkbox" checked={kind.pop} disabled={busy} onChange={() => onFlip('pop')} />
            <span>Всплывать карточкой в углу кабинета</span>
          </label>
        ) : null}
      </div>
      <Switch on={kind.on} onToggle={() => onFlip('on')} label={`${kind.title} на сайте`} describedBy={cap} disabled={busy} />
    </div>
  );
}

export function SiteNotices({ shown }: { shown: boolean }) {
  const [view, setView] = useState<NoticesView | null>(null);
  const [open, setOpen] = useState<string[] | null>(null);
  const [full, setFull] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    api<NoticesView>(NOTICES)
      .then((value) => {
        if (alive) {
          setView(value);
          setOpen((current) => current ?? openFirst(value));
        }
      })
      .catch((err) => {
        if (alive) {
          setError(failText(err, 'Автоуведомления не загрузились'));
        }
      });
    return () => {
      alive = false;
    };
  }, []);

  const flip = async (current: NoticesView, id: string, field: 'on' | 'pop') => {
    setBusy(true);
    setError(null);
    try {
      setView(await api<NoticesView>(NOTICES, { method: 'PUT', body: flipped(current, id, field) }));
    } catch (err) {
      setError(failText(err, 'Настройка не сохранилась'));
    } finally {
      setBusy(false);
    }
  };

  const toggle = (key: string) => setOpen((current) => ((current ?? []).includes(key) ? (current ?? []).filter((k) => k !== key) : [...(current ?? []), key]));

  return (
    <section className="sec sn-sec" aria-labelledby="sn-h">
      <div className="sec-head">
        <h2 id="sn-h" className="section-title">
          Автоуведомления на сайте
        </h2>
        <span className="muted">
          Сообщения, которые панель сама отправляет по событиям: оплата, продление, рефералы, трафик. Копия приходит в ленту «Уведомления» кабинета, в том числе клиентам без
          Telegram, текст тот же, что в боте. Всё выключено, пока не включить.
        </span>
      </div>
      <p className="sn-link">
        Автоматические рассылки показываются на сайте по своим правилам: <Link to={AUTO_ROOT}>«Автоматические» → правило → «На сайте»</Link>.
      </p>
      {shown ? null : (
        <p className="warn-line sn-off" role="status">
          Показ на сайте выключен: клиенты ленту не видят. Включите «Показывать рассылки на сайте» выше, выбор ниже сохранится.
        </p>
      )}
      {error ? (
        <p className="err sn-off" role="alert">
          {error}
        </p>
      ) : null}
      {!view && !error ? <p className="muted sn-off">Загружаем…</p> : null}
      {view
        ? view.groups.map((group) => {
            const expanded = (open ?? []).includes(group.key);
            const body = `sn-g-${group.key}`;
            const { shown, rest } = shownKinds(group, full.includes(group.key));
            return (
              <div key={group.key} className="sn-group">
                <button type="button" className="sn-gh hov" aria-expanded={expanded} aria-controls={body} onClick={() => toggle(group.key)}>
                  <span className="sn-gt">{group.title}</span>
                  <span className="cap">{groupCount(group)}</span>
                  <Icon name="chevron-down" size={18} className={expanded ? 'sn-up' : undefined} />
                </button>
                {expanded ? (
                  <div id={body} className="sn-items">
                    {shown.map((kind) => (
                      <KindRow key={kind.id} kind={kind} busy={busy} onFlip={(field) => void flip(view, kind.id, field)} />
                    ))}
                    {rest.length > 0 ? (
                      <div className="sn-more">
                        <button type="button" className="sn-more-btn" onClick={() => setFull((keys) => [...keys, group.key])}>
                          {moreText(rest)}
                        </button>
                      </div>
                    ) : null}
                  </div>
                ) : null}
              </div>
            );
          })
        : null}
    </section>
  );
}
