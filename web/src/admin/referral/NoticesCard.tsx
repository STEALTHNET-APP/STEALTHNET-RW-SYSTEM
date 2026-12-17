import { useEffect, useState } from 'react';
import { Link } from 'react-router';
import { api } from '../../lib/api';
import { useSession } from '../session';
import { Switch } from '../ui';
import { failText } from './model';

type Notice = { key: string; title: string; text: string; text_en?: string; own: boolean };
type Notices = { joined_on: boolean; joined: Notice; levels: Notice[]; common: Notice };

const textLink = (notice: Notice) => `/admin/settings/bot/texts?section=notify&q=${encodeURIComponent(notice.title)}`;

export function NoticesCard({ phone = false, gift }: { phone?: boolean; gift: boolean }) {
  const { can } = useSession();
  const [notices, setNotices] = useState<Notices | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let alive = true;
    api<Notices>('/api/admin/m/referral/notices')
      .then((found) => {
        if (alive) {
          setNotices(found);
        }
      })
      .catch((err: unknown) => {
        if (alive) {
          setError(failText(err, 'Сообщения пригласившему не загрузились'));
        }
      });
    return () => {
      alive = false;
    };
  }, []);

  if (!notices) {
    return error ? (
      <p className={phone ? 'hp-quiet hp-card' : 'rf-lead'} role="alert">
        <span className="err">{error}</span>
      </p>
    ) : null;
  }

  const on = notices.joined_on;
  const toggle = async () => {
    setBusy(true);
    setError(null);
    try {
      await api('/api/admin/modules/referral/config', { method: 'PUT', body: { config: { notify_joined: !on }, clear: [] } });
      setNotices({ ...notices, joined_on: !on });
    } catch (err) {
      setError(failText(err, 'Настройка не сохранилась'));
    } finally {
      setBusy(false);
    }
  };

  const edit = (notice: Notice) =>
    can('settings') ? (
      <Link to={textLink(notice)} className={phone ? 'hp-pill rf-set' : 'b34 hov rf-set'} aria-label={`Изменить текст: ${notice.title}`}>
        <span>Изменить текст</span>
      </Link>
    ) : null;

  const words = (notice: Notice) => (
    <>
      <p>{notice.text}</p>
      {notice.text_en ? <p lang="en" className="rf-msg-en">{notice.text_en}</p> : null}
    </>
  );

  const rows = (
    <>
      <div className="rf-msg">
        <div className="rf-msg-text">
          <span className="rf-msg-name">{notices.joined.title}</span>
          {words(notices.joined)}
          <span className="cap">
            {on ? 'Уходит один раз, когда по ссылке зарегистрировался новый клиент' : 'Выключено: о регистрации друга бот не пишет'}
            {can('modules') ? '' : '. Менять можно с правом «Модули»'}
          </span>
          {error ? (
            <span className="err" role="alert">
              {error}
            </span>
          ) : null}
        </div>
        <div className="rf-msg-acts">
          {edit(notices.joined)}
          <Switch on={on} onToggle={() => void toggle()} label="Писать пригласившему о новом реферале" disabled={busy || !can('modules')} />
        </div>
      </div>
      {gift
        ? null
        : notices.levels.map((notice) => (
            <div key={notice.key} className="rf-msg">
              <div className="rf-msg-text">
                <span className="rf-msg-name">{notice.title}</span>
                {words(notice)}
                <span className="cap">{notice.own ? 'Свой текст' : `Общий текст «${notices.common.title}»`}</span>
              </div>
              <div className="rf-msg-acts">{edit(notice)}</div>
            </div>
          ))}
      {gift ? null : (
        <p className="rf-msg-note">
          Об оплате друга третьего уровня бот пишет общим текстом «{notices.common.title}».{' '}
          {can('settings') ? (
            <Link to={textLink(notices.common)} className="pr-inline-link">
              Изменить общий текст
            </Link>
          ) : null}
        </p>
      )}
    </>
  );

  if (phone) {
    return (
      <section className="hp-group" aria-labelledby="rf-pn">
        <h2 id="rf-pn" className="hp-h2">
          Сообщения пригласившему
        </h2>
        <div className="hp-card rf-pcard">{rows}</div>
      </section>
    );
  }
  return (
    <section className="card pr-list" aria-labelledby="rf-n-h">
      <div className="pr-top">
        <h2 id="rf-n-h" className="section-title">
          Сообщения пригласившему
        </h2>
      </div>
      {rows}
    </section>
  );
}
