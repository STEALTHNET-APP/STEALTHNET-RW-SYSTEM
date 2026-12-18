import { useCallback, useEffect, useId, useState } from 'react';
import { Link } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { dateLong, dateTime } from '../../lib/format';
import { Icon } from '../../lib/icons';
import { usePhone } from '../../lib/media';
import { PhoneHeader } from '../phone';
import { useSession } from '../session';
import { NoAccess } from '../promo/Promo';
import { daysText, daysUntil, failText, fileUrl, FILTERS, personName, ROOT, STATUS, suggestedDays, summaryText, type AdminRequest, type Filter, type Listing } from './model';
import '../form.css';
import '../home/phone.css';
import '../promo/promo.css';
import './carryover.css';

const TITLE = 'Перенос подписок';

function useListing() {
  const [filter, setFilter] = useState<Filter>('open');
  const [data, setData] = useState<Listing | null>(null);
  const [off, setOff] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const load = useCallback(async () => {
    try {
      setData(await api<Listing>(`${ROOT}/requests?status=${filter}`));
      setOff(false);
      setError(null);
    } catch (err) {
      const disabled = err instanceof ApiError && err.code === 'module.disabled';
      setOff(disabled);
      setError(disabled ? null : failText(err, 'Заявки не загрузились'));
    }
  }, [filter]);
  useEffect(() => {
    void load();
  }, [load]);
  return { filter, setFilter, data, off, error, reload: load };
}

type Listed = ReturnType<typeof useListing>;

function Shots({ request, big }: { request: AdminRequest; big?: boolean }) {
  const [shown, setShown] = useState<number | null>(null);
  return (
    <>
      <ul className={big ? 'co-shots big' : 'co-shots'} aria-label="Скриншоты">
        {request.files.map((file, index) => (
          <li key={file.id}>
            <button type="button" className="co-shot hov" onClick={() => setShown(index)} aria-label={`Скриншот ${index + 1} из ${request.files.length}`}>
              <img src={fileUrl(file.id)} alt="" loading="lazy" />
            </button>
          </li>
        ))}
      </ul>
      {shown !== null ? <Viewer request={request} index={shown} onIndex={setShown} onClose={() => setShown(null)} /> : null}
    </>
  );
}

function Viewer({ request, index, onIndex, onClose }: { request: AdminRequest; index: number; onIndex: (index: number) => void; onClose: () => void }) {
  const total = request.files.length;
  const file = request.files[index];
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        onClose();
      } else if (event.key === 'ArrowRight') {
        onIndex((index + 1) % total);
      } else if (event.key === 'ArrowLeft') {
        onIndex((index + total - 1) % total);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [index, total, onIndex, onClose]);
  if (!file) {
    return null;
  }
  return (
    <div className="co-viewer" role="dialog" aria-modal="true" aria-label="Скриншот" onClick={onClose}>
      <img src={fileUrl(file.id)} alt="" onClick={(e) => e.stopPropagation()} />
      <div className="co-viewer-bar" onClick={(e) => e.stopPropagation()}>
        <button type="button" className="b34 hov" onClick={() => onIndex((index + total - 1) % total)} disabled={total < 2} aria-label="Предыдущий">
          <Icon name="chevron-left" size={18} />
        </button>
        <span className="num">
          {index + 1} из {total}
        </span>
        <button type="button" className="b34 hov" onClick={() => onIndex((index + 1) % total)} disabled={total < 2} aria-label="Следующий">
          <Icon name="chevron-right" size={18} />
        </button>
        <button type="button" className="b34 hov" onClick={onClose}>
          Закрыть
        </button>
      </div>
    </div>
  );
}

function Facts({ request }: { request: AdminRequest }) {
  const left = daysUntil(request.ends_on);
  return (
    <dl className="co-facts">
      <dt>Клиент</dt>
      <dd>
        <Link to={`/admin/clients/${request.client.id}`}>{personName(request.client)}</Link>
        <span className="pr-sub">
          {request.paid_before ? 'Уже платил у вас' : 'Оплат у вас не было'}
          {request.subscriptions.length ? ` · подписок: ${request.subscriptions.length}` : ''}
        </span>
      </dd>
      <dt>Сервис</dt>
      <dd className="co-strong">{request.service}</dd>
      <dt>Действует до</dt>
      <dd>
        {dateLong(request.ends_on)}
        {request.status === 'open' ? <span className="pr-sub">{left > 0 ? `осталось ${daysText(left)}` : 'срок уже прошёл'}</span> : null}
      </dd>
      <dt>Подана</dt>
      <dd>{dateTime(request.created_at)}</dd>
      {request.message ? (
        <>
          <dt>Сообщение</dt>
          <dd className="co-message">{request.message}</dd>
        </>
      ) : null}
      {request.status !== 'open' ? (
        <>
          <dt>Решение</dt>
          <dd>
            <span className={`co-state ${STATUS[request.status].tone}`}>{STATUS[request.status].text}</span>
            {request.status === 'approved' && request.days ? (
              <span className="pr-sub">
                {daysText(request.days)}
                {request.tariff ? `, ${request.tariff}` : ''}
              </span>
            ) : null}
            {request.decided_at ? (
              <span className="pr-sub">
                {dateTime(request.decided_at)}
                {request.decided_by ? `, ${request.decided_by}` : ''}
              </span>
            ) : null}
            {request.answer ? <span className="co-answer">{request.answer}</span> : null}
          </dd>
        </>
      ) : null}
    </dl>
  );
}

type Verdict = 'approve' | 'reject';

function Decision({ request, listing, onDone }: { request: AdminRequest; listing: Listing; onDone: (text: string) => void }) {
  const tariffs = listing.tariffs.filter((t) => t.ready);
  const [verdict, setVerdict] = useState<Verdict>('approve');
  const [tariff, setTariff] = useState<number | null>(listing.default_tariff ?? tariffs[0]?.id ?? null);
  const [days, setDays] = useState(String(suggestedDays(request, listing.max_days) || ''));
  const active = request.subscriptions.filter((s) => s.active);
  const [target, setTarget] = useState<string>(active[0] ? String(active[0].id) : 'new');
  const [answer, setAnswer] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const ids = { tariff: useId(), days: useId(), target: useId(), answer: useId() };
  const name = personName(request.client);

  const submit = async () => {
    const count = Number(days);
    if (verdict === 'approve') {
      if (!tariff) {
        setError('Выберите тариф');
        return;
      }
      if (!Number.isInteger(count) || count < 1 || count > 3650) {
        setError('Срок — от 1 до 3650 дней');
        return;
      }
    } else if (!answer.trim()) {
      setError('Напишите причину: клиент увидит её в сообщении');
      return;
    }
    setBusy(true);
    setError(null);
    try {
      if (verdict === 'approve') {
        await api(`${ROOT}/requests/${request.id}/approve`, { method: 'POST', body: { tariff_id: tariff, days: count, subscription_id: active.length && target !== 'new' ? Number(target) : null, new_subscription: active.length > 0 && target === 'new', answer: answer.trim() || null } });
        onDone(`Заявка одобрена: ${name} получит ${daysText(count)} подписки и сообщение.`);
      } else {
        await api(`${ROOT}/requests/${request.id}/reject`, { method: 'POST', body: { answer: answer.trim() } });
        onDone(`Заявка отклонена: ${name} получит сообщение с причиной.`);
      }
    } catch (err) {
      setError(failText(err, 'Решение не сохранилось'));
      setBusy(false);
    }
  };

  return (
    <div className="co-decide">
      <div role="group" aria-label="Решение" className="segs">
        <button type="button" aria-pressed={verdict === 'approve'} onClick={() => setVerdict('approve')} disabled={busy}>
          Одобрить
        </button>
        <button type="button" aria-pressed={verdict === 'reject'} onClick={() => setVerdict('reject')} disabled={busy}>
          Отклонить
        </button>
      </div>
      {verdict === 'approve' ? (
        <div className="co-grant">
          <label className="co-fld" htmlFor={ids.tariff}>
            <span>Тариф</span>
            <select id={ids.tariff} className="field" value={tariff ?? ''} onChange={(e) => setTariff(Number(e.target.value))} disabled={busy}>
              {tariffs.map((t) => (
                <option key={t.id} value={t.id}>
                  {t.name}
                </option>
              ))}
            </select>
          </label>
          <label className="co-fld co-days" htmlFor={ids.days}>
            <span>Дней</span>
            <input id={ids.days} className="field num" inputMode="numeric" value={days} onChange={(e) => setDays(e.target.value)} disabled={busy} />
          </label>
          {active.length ? (
            <label className="co-fld co-wide" htmlFor={ids.target}>
              <span>Куда</span>
              <select id={ids.target} className="field" value={target} onChange={(e) => setTarget(e.target.value)} disabled={busy}>
                {active.map((s) => (
                  <option key={s.id} value={s.id}>
                    Добавить к подписке №{s.id}
                    {s.tariff ? `, ${s.tariff}` : ''}
                  </option>
                ))}
                <option value="new">Новая подписка</option>
              </select>
            </label>
          ) : null}
        </div>
      ) : null}
      <label className="co-fld" htmlFor={ids.answer}>
        <span>{verdict === 'approve' ? 'Сообщение клиенту, необязательно' : 'Причина для клиента'}</span>
        <textarea id={ids.answer} className="field" rows={2} maxLength={500} value={answer} onChange={(e) => setAnswer(e.target.value)} disabled={busy} placeholder={verdict === 'approve' ? 'Например: добро пожаловать' : 'Например: на скриншоте не видна дата окончания'} />
      </label>
      {listing.max_days > 0 && verdict === 'approve' ? <p className="cap">Срок подставлен по дате окончания, не больше {daysText(listing.max_days)} — так задано в настройках модуля.</p> : null}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="co-acts">
        <button type="button" className="btn-main btn" onClick={() => void submit()} disabled={busy}>
          {busy ? 'Сохраняем…' : verdict === 'approve' ? `Выдать ${daysText(Number(days) || 0)}` : 'Отклонить заявку'}
        </button>
      </div>
    </div>
  );
}

function Detail({ request, listing, onDone, big }: { request: AdminRequest; listing: Listing; onDone: (text: string) => void; big?: boolean }) {
  return (
    <div className="co-detail">
      <Facts request={request} />
      <Shots request={request} big={big} />
      {request.status === 'open' ? <Decision key={request.id} request={request} listing={listing} onDone={onDone} /> : null}
    </div>
  );
}

function Head({ listed, children }: { listed: Listed; children?: React.ReactNode }) {
  return (
    <div className="pr-top">
      <div>
        <h2 className="section-title">Заявки</h2>
        {listed.data ? <p className="pr-sub co-sum">{summaryText(listed.data.counts)}</p> : null}
      </div>
      <div className="co-tools">
        {children}
        <div role="group" aria-label="Какие заявки показать" className="segs">
          {FILTERS.map(([key, label]) => (
            <button key={key} type="button" aria-pressed={listed.filter === key} onClick={() => listed.setFilter(key)}>
              {label}
            </button>
          ))}
        </div>
      </div>
    </div>
  );
}

function Empty({ listed }: { listed: Listed }) {
  if (listed.error) {
    return (
      <p className="pr-pad">
        <span className="err" role="alert">
          {listed.error}
        </span>
      </p>
    );
  }
  if (!listed.data) {
    return <p className="muted pr-pad">Загружаем заявки…</p>;
  }
  return listed.data.items.length ? null : <p className="muted pr-pad">{listed.filter === 'open' ? 'Новых заявок нет: они появятся здесь, когда клиенты отправят форму' : 'Заявок нет'}</p>;
}

function Queue({ listed, onDone, phone }: { listed: Listed; onDone: (text: string) => void; phone: boolean }) {
  const listing = listed.data;
  const items = listing?.items ?? [];
  const [picked, setPicked] = useState<number | null>(null);
  const current = items.find((r) => r.id === picked) ?? (phone ? null : (items[0] ?? null));
  if (phone && current && listing) {
    return (
      <section className="card co-pane">
        <button type="button" className="co-back hov" onClick={() => setPicked(null)}>
          <Icon name="chevron-left" size={18} />
          Все заявки
        </button>
        <Detail
          request={current}
          listing={listing}
          big
          onDone={(text) => {
            setPicked(null);
            onDone(text);
          }}
        />
      </section>
    );
  }
  return (
    <section className="card pr-list co-queue">
      <Head listed={listed} />
      <Empty listed={listed} />
      {listing && items.length ? (
        <div className="co-split">
          <ul className="co-cards" aria-label="Заявки на перенос">
            {items.map((r) => (
              <li key={r.id}>
                <button type="button" className="co-card hov" aria-current={current?.id === r.id ? 'true' : undefined} onClick={() => setPicked(r.id)}>
                  <span className="co-card-top">
                    <strong>{personName(r.client)}</strong>
                    <span className="pr-sub">{dateTime(r.created_at)}</span>
                  </span>
                  <span className="co-card-line">
                    {r.service} · до {dateLong(r.ends_on)}
                  </span>
                  <span className="pr-sub">
                    {r.status === 'open' ? (daysUntil(r.ends_on) > 0 ? `осталось ${daysText(daysUntil(r.ends_on))}` : 'срок прошёл') : STATUS[r.status].text} · скриншотов: {r.files.length}
                  </span>
                </button>
              </li>
            ))}
          </ul>
          {current && !phone ? (
            <div className="co-pane">
              <Detail key={current.id} request={current} listing={listing} onDone={onDone} big />
            </div>
          ) : null}
        </div>
      ) : null}
    </section>
  );
}

export function Carryover() {
  const { can } = useSession();
  const phone = usePhone();
  const listed = useListing();
  const [done, setDone] = useState<string | null>(null);
  if (!can('clients_write')) {
    return <NoAccess title={TITLE} text="Раздел доступен администраторам с правом «Клиенты: изменение»." />;
  }
  const onDone = (text: string) => {
    setDone(text);
    void listed.reload();
  };
  const head = phone ? (
    <PhoneHeader title={TITLE} />
  ) : (
    <div className="pr-head">
      <h1 className="page-title tight">{TITLE}</h1>
      <span className="pr-head-acts">
        <Link to="/admin/modules/carryover" className="btn-line hov pr-link">
          Настроить
        </Link>
      </span>
    </div>
  );
  if (listed.off) {
    return (
      <div className="pr-page">
        {head}
        <section className="card card-pad">
          <p>
            <span className="muted">Модуль выключен. </span>
            <Link to="/admin/modules/carryover" className="pr-inline-link">
              Включить модуль
            </Link>
          </p>
        </section>
      </div>
    );
  }
  return (
    <div className={phone ? 'pr-page co-page phone' : 'pr-page co-page'}>
      {head}
      {done ? (
        <p className="co-done" role="status">
          {done}
        </p>
      ) : null}
      <Queue listed={listed} onDone={onDone} phone={phone} />
    </div>
  );
}
