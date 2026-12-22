import { useCallback, useEffect, useState, type FormEvent } from 'react';
import { Link } from 'react-router';
import { api, ApiError } from '../lib/api';
import { count, dateLong, money } from '../lib/format';
import { t } from '../lib/i18n';
import { QrCode } from '../lib/qr';
import type { Site } from '../lib/types';
import { usePhone } from '../lib/media';
import { buyPath, emailFix, pollPause, type BuyOrder } from './model';

function said(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function KeyRow({ value }: { value: string }) {
  const [note, setNote] = useState<'done' | 'failed' | null>(null);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(value);
      setNote('done');
      window.setTimeout(() => setNote(null), 1600);
    } catch {
      setNote('failed');
    }
  };
  return (
    <div className="by-field">
      <span className="by-label">{t('Ключ подписки')}</span>
      <div className="by-key">
        <code>{value}</code>
        <button type="button" onClick={() => void copy()}>
          {note === 'done' ? t('Скопировано') : t('Скопировать')}
        </button>
      </div>
      <span className="by-muted" role="status">
        {note === 'failed' ? t('Браузер не дал скопировать: выделите текст вручную') : t('Не пересылайте ключ: по нему подключаются к вашей подписке.')}
      </span>
    </div>
  );
}

function ChangeEmail({ path, onDone, onCancel }: { path: string; onDone: () => void; onCancel: () => void }) {
  const [email, setEmail] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const fix = emailFix(email);
  const send = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await api(`${path}/email`, { method: 'PUT', body: { email: email.trim() } });
      onDone();
    } catch (err) {
      setError(said(err, t('Почта не изменилась. Попробуйте ещё раз.')));
      setBusy(false);
    }
  };
  return (
    <form className="by-col" onSubmit={(event) => void send(event)} noValidate>
      <h2 className="by-h2">{t('Изменить почту')}</h2>
      <div className="by-field">
        <label htmlFor="by-new-email">{t('Новый адрес')}</label>
        <input
          id="by-new-email"
          className="by-input"
          type="email"
          autoComplete="email"
          autoFocus
          value={email}
          aria-invalid={error !== null}
          onChange={(event) => {
            setEmail(event.target.value);
            setError(null);
          }}
        />
        {fix ? (
          <button type="button" className="by-link" onClick={() => setEmail(fix)}>
            {t('Исправить на {email}', { email: fix })}
          </button>
        ) : null}
        {error ? (
          <span className="by-error" role="alert">
            {error}
          </span>
        ) : null}
      </div>
      <p className="by-muted">{t('Прошлое письмо и ключ из него перестанут работать. Если вы уже подключили устройство, добавьте новый ключ.')}</p>
      <button type="submit" className="by-btn" disabled={busy || !email.trim()}>
        {busy ? t('Отправляем…') : t('Отправить на новый адрес')}
      </button>
      <button type="button" className="by-link" onClick={onCancel}>
        {t('Отмена')}
      </button>
    </form>
  );
}

function Support({ site, number }: { site: Site; number: number }) {
  return (
    <p className="by-muted">
      {t('Заказ №{n}. Если письмо не пришло, напишите в поддержку и укажите этот номер.', { n: number })}{' '}
      {site.support_url ? (
        <a href={site.support_url} target="_blank" rel="noreferrer">
          {t('Поддержка')}
        </a>
      ) : null}
    </p>
  );
}

export function OrderView({ site, id }: { site: Site; id: string }) {
  const path = `/api/public/buy/orders/${encodeURIComponent(id)}`;
  const phone = usePhone();
  const [order, setOrder] = useState<BuyOrder | null>(null);
  const [failed, setFailed] = useState<{ text: string; lost: boolean } | null>(null);
  const [changing, setChanging] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [turn, setTurn] = useState(0);
  const [opened, setOpened] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setOrder(await api<BuyOrder>(path));
      setFailed(null);
    } catch (err) {
      setFailed({ text: said(err, t('Страница не загрузилась. Проверьте интернет и попробуйте ещё раз.')), lost: err instanceof ApiError && err.code === 'guest_buy.not_found' });
    } finally {
      setTurn((n) => n + 1);
    }
  }, [path]);

  useEffect(() => {
    void load();
  }, [load]);

  const pause = order ? pollPause(order.state, order.letter, turn) : failed && !failed.lost ? 10_000 : null;
  useEffect(() => {
    if (pause === null) {
      return;
    }
    const timer = window.setTimeout(() => void load(), pause);
    return () => window.clearTimeout(timer);
  }, [pause, turn, load]);

  const key = order?.state === 'ready' ? order.key : null;
  useEffect(() => {
    setOpened(null);
    if (!key) {
      return;
    }
    let gone = false;
    api<{ path: string }>(`${path}/open`, { method: 'POST' })
      .then((link) => !gone && setOpened(link.path))
      .catch(() => undefined);
    return () => {
      gone = true;
    };
  }, [key, path]);

  if (!order) {
    if (!failed) {
      return (
        <p className="by-muted" aria-busy="true">
          {t('Загружаем…')}
        </p>
      );
    }
    return (
      <div className="by-col">
        <h1>{failed.lost ? t('Заказ здесь не открывается') : t('Не загрузилось')}</h1>
        <p className="by-soft">{failed.text}</p>
        {failed.lost ? (
          <Link className="by-btn" to="/buy/resend">
            {t('Получить ключ ещё раз')}
          </Link>
        ) : null}
      </div>
    );
  }

  const act = async (run: () => Promise<unknown>, done: string, fallback: string) => {
    setBusy(true);
    setNote(null);
    try {
      await run();
      setNote(done);
      await load();
    } catch (err) {
      setNote(said(err, fallback));
    } finally {
      setBusy(false);
    }
  };

  const again = order.tariff_id && order.period_id ? buyPath({ tariff: order.tariff_id, period: order.period_id }, true) : '/#plans';

  if (changing) {
    return (
      <ChangeEmail
        path={path}
        onCancel={() => setChanging(false)}
        onDone={() => {
          setChanging(false);
          setNote(t('Почта изменена'));
          void load();
        }}
      />
    );
  }

  const change = order.can_change ? (
    <button type="button" className="by-link" onClick={() => setChanging(true)}>
      {t('Изменить почту')}
    </button>
  ) : null;
  const status = note ? (
    <p className="by-soft" role="status">
      {note}
    </p>
  ) : null;

  if (order.state === 'waiting') {
    return (
      <div className="by-col">
        <h1>{t('Ждём оплату')}</h1>
        <p className="by-soft">{t('Обычно это меньше минуты. Страница обновится сама.')}</p>
        <p className="by-soft">{t('Страницу можно закрыть: когда оплата придёт, отправим ключ на {email}.', { email: order.email ?? '' })}</p>
        <button
          type="button"
          className="by-btn"
          disabled={busy || !order.payment_id}
          onClick={() => void act(() => api(`/api/public/pay/${order.payment_id}/check`, { method: 'POST' }), t('Проверили: статус на странице обновлён.'), t('Не получилось проверить. Проверьте интернет.'))}
        >
          {busy ? t('Проверяем…') : t('Проверить оплату')}
        </button>
        {order.pay_url ? (
          <a className="by-btn line" href={order.pay_url}>
            {t('Вернуться к оплате')}
          </a>
        ) : null}
        <div className="by-acts">
          <Link className="by-link" to={again}>
            {t('Оплатить другим способом')}
          </Link>
          {change}
        </div>
        {status}
      </div>
    );
  }

  if (order.state === 'preparing' || order.state === 'review') {
    return (
      <div className="by-col">
        <h1>{t('Оплата получена')}</h1>
        <p className="by-soft">
          {order.state === 'review'
            ? t('Заказ проверяет поддержка, платить ещё раз не нужно.')
            : t('Готовим подписку. Это занимает чуть дольше обычного, платить ещё раз не нужно.')}
        </p>
        {order.email ? <p className="by-soft">{t('Ключ появится здесь и придёт на {email}.', { email: order.email })}</p> : null}
        <div className="by-acts">{change}</div>
        {status}
        <Support site={site} number={order.number} />
      </div>
    );
  }

  if (order.state === 'failed') {
    return (
      <div className="by-col">
        <h1>{t('Оплата не прошла')}</h1>
        <p className="by-soft">{t('Счёт закрыт, подписка не оформлена. Если деньги всё же списались, напишите в поддержку.')}</p>
        <Link className="by-btn" to={again}>
          {t('Оплатить заново')}
        </Link>
        <Support site={site} number={order.number} />
      </div>
    );
  }

  if (order.state === 'refunded') {
    return (
      <div className="by-col">
        <h1>{t('Деньги возвращены')}</h1>
        <p className="by-soft">{t('Вернули {amount} по заказу №{n}. Срок зачисления зависит от банка.', { amount: money(order.amount), n: order.number })}</p>
        <Link className="by-btn line" to="/">
          {t('На главную')}
        </Link>
      </div>
    );
  }

  if (order.state === 'closed' || !order.key) {
    return (
      <div className="by-col">
        <h1>{order.entered ? t('Подписка в кабинете') : t('Страница закрыта')}</h1>
        <p className="by-soft">
          {order.entered ? t('Вы уже вошли по письму. Ключ и настройки теперь в кабинете.') : t('Ключ показываем здесь сутки после оплаты. Он есть в письме, его можно отправить ещё раз.')}
        </p>
        <Link className="by-btn" to={order.entered ? '/cabinet' : '/buy/resend'}>
          {order.entered ? t('Открыть кабинет') : t('Получить ключ ещё раз')}
        </Link>
      </div>
    );
  }

  const open = opened ? new URL(opened, window.location.origin).href : null;
  const facts = [order.tariff, order.devices ? count(order.devices, 'устройство', 'устройства', 'устройств') : null].filter(Boolean).join(', ');
  return (
    <div className="by-col wide">
      <div>
        <h1>{t('Подписка готова')}</h1>
        <p className="by-soft">
          {facts}. {order.expire_at ? t('Действует до {date}.', { date: dateLong(order.expire_at) }) : null}
        </p>
      </div>
      <div className={phone || !open ? undefined : 'by-split'}>
        <div className="by-col wide">
          {open ? (
            <a className="by-btn" href={open}>
              {t('Подключить это устройство')}
            </a>
          ) : null}
          <KeyRow value={order.key} />
        </div>
        {open && !phone ? (
          <figure className="by-qr">
            <QrCode text={open} size={180} label={t('QR-код для подключения телефона')} />
            <figcaption className="by-muted">{t('Для телефона: наведите камеру')}</figcaption>
          </figure>
        ) : null}
      </div>
      <div className="by-sec">
        <p>
          {order.letter === 'sent'
            ? t('Ключ и вход в кабинет отправили на {email}', { email: order.email ?? '' })
            : order.letter === 'failed'
              ? t('Письмо на {email} не ушло. Сохраните ключ и проверьте адрес.', { email: order.email ?? '' })
              : t('Отправляем ключ и вход в кабинет на {email}', { email: order.email ?? '' })}
        </p>
        <div className="by-acts">
          <button type="button" className="by-link" disabled={busy} onClick={() => void act(() => api(`${path}/resend`, { method: 'POST' }), t('Письмо отправлено ещё раз. Проверьте папку «Спам».'), t('Письмо не отправилось. Попробуйте ещё раз.'))}>
            {t('Отправить ещё раз')}
          </button>
          {change}
        </div>
        {status}
        <Support site={site} number={order.number} />
      </div>
    </div>
  );
}
