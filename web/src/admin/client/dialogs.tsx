import { useEffect, useId, useMemo, useState, type ReactNode } from 'react';
import { api, ApiError } from '../../lib/api';
import { count, days, gigabytes, groupDigits, money, periodLabel, traffic, type Money } from '../../lib/format';
import type { Currency } from '../../lib/types';
import type { Subscription } from '../clients/types';
import { useSession } from '../session';
import { useAppLinks } from './AppLinks';
import { DevicePriceField } from './DevicePrice';
import { mayPrice, ownPrice, parsePrice, priceText } from './devicePriceModel';
import { customTraffic, trafficOptions, type GrantPeriodOption } from './grantTraffic';
import { QrCode } from './QrCode';
import { appLinkName } from './subscriptionText';
import { BlockedTariffNote } from './TariffBlocks';
import type { TariffBrief } from './types';
import '../form.css';

type DialogProps = { title: string; busy?: boolean; onClose: () => void; children: ReactNode; wide?: boolean };

export function Dialog({ title, busy = false, onClose, children, wide = false }: DialogProps) {
  const id = useId();
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !busy) {
        onClose();
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [busy, onClose]);
  return (
    <div className="dialog-back" role="presentation" onClick={() => (busy ? undefined : onClose())}>
      <div
        className="dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby={id}
        style={wide ? { maxWidth: 520 } : undefined}
        onClick={(event) => event.stopPropagation()}
      >
        <h2 id={id}>{title}</h2>
        {children}
      </div>
    </div>
  );
}

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

type MessageProps = {
  clientId: number;
  blockedReason: string | null;
  onClose: () => void;
  onSent: () => void;
};

export function MessageDialog({ clientId, blockedReason, onClose, onSent }: MessageProps) {
  const [text, setText] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const fieldId = useId();
  const send = async () => {
    setBusy(true);
    setError(null);
    try {
      await api(`/api/admin/clients/${clientId}/message`, { method: 'POST', body: { text } });
      onSent();
    } catch (err) {
      setError(failText(err, 'Не отправилось'));
      setBusy(false);
    }
  };
  return (
    <Dialog title="Написать клиенту" busy={busy} onClose={onClose}>
      {blockedReason ? (
        <p className="muted">{blockedReason}</p>
      ) : (
        <div className="field-row">
          <label htmlFor={fieldId}>Сообщение придёт от бота</label>
          <textarea
            id={fieldId}
            className="field"
            rows={5}
            maxLength={3500}
            value={text}
            onChange={(event) => setText(event.target.value)}
            disabled={busy}
            autoFocus
          />
          <span className="cap">{groupDigits(text.trim().length)} из 3 500 символов</span>
        </div>
      )}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        {blockedReason ? null : (
          <button type="button" className="btn-main btn" onClick={() => void send()} disabled={busy || !text.trim()}>
            {busy ? 'Отправляем…' : 'Отправить'}
          </button>
        )}
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          {blockedReason ? 'Понятно' : 'Отменить'}
        </button>
      </div>
    </Dialog>
  );
}

type BalanceProps = {
  clientId: number;
  currency: Currency;
  balance: Money;
  initial: 'add' | 'take';
  onClose: () => void;
  onDone: (balance: Money) => void;
};

export function parseMinor(raw: string): number | null {
  const clean = raw.replace(/\s/g, '').replace(',', '.');
  if (!/^\d+(\.\d{0,2})?$/.test(clean)) {
    return null;
  }
  const value = Math.round(Number(clean) * 100);
  return value > 0 && Number.isSafeInteger(value) ? value : null;
}

export function BalanceDialog({ clientId, currency, balance, initial, onClose, onDone }: BalanceProps) {
  const [mode, setMode] = useState(initial);
  const [amount, setAmount] = useState('');
  const [comment, setComment] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const key = useMemo(() => (typeof crypto.randomUUID === 'function' ? crypto.randomUUID() : `${Date.now()}-${Math.random()}`), []);
  const amountId = useId();
  const commentId = useId();
  const minor = parseMinor(amount);
  const save = async () => {
    if (minor === null) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const result = await api<{ balance: Money }>(`/api/admin/clients/${clientId}/balance`, {
        method: 'POST',
        body: { delta: { minor: mode === 'add' ? minor : -minor, currency }, comment: comment.trim(), idempotency_key: key },
      });
      onDone(result.balance);
    } catch (err) {
      setError(failText(err, 'Баланс не изменился'));
      setBusy(false);
    }
  };
  return (
    <Dialog title="Изменить баланс" busy={busy} onClose={onClose}>
      <p className="muted">Сейчас на балансе {money(balance)}</p>
      <div role="group" aria-label="Что сделать" className="segs" style={{ alignSelf: 'flex-start' }}>
        <button type="button" aria-pressed={mode === 'add'} onClick={() => setMode('add')} disabled={busy}>
          Пополнить
        </button>
        <button type="button" aria-pressed={mode === 'take'} onClick={() => setMode('take')} disabled={busy}>
          Списать
        </button>
      </div>
      <div className="field-row">
        <label htmlFor={amountId}>Сумма, {currency === 'RUB' ? '₽' : '$'}</label>
        <input
          id={amountId}
          className="field num"
          inputMode="decimal"
          value={amount}
          onChange={(event) => setAmount(event.target.value)}
          placeholder={currency === 'RUB' ? '500' : '5.00'}
          disabled={busy}
          autoFocus
        />
      </div>
      <div className="field-row">
        <label htmlFor={commentId}>Причина</label>
        <input
          id={commentId}
          className="field"
          value={comment}
          maxLength={300}
          onChange={(event) => setComment(event.target.value)}
          placeholder="Например: компенсация за перебои 12 ноября"
          disabled={busy}
        />
        <span className="cap">Причину увидят администраторы в истории клиента</span>
      </div>
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        <button type="button" className="btn-main btn" onClick={() => void save()} disabled={busy || minor === null || !comment.trim()}>
          {busy ? 'Сохраняем…' : mode === 'add' ? 'Пополнить' : 'Списать'}
        </button>
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
    </Dialog>
  );
}

type LimitsProps = {
  subscription: Subscription;
  tariff: TariffBrief | null;
  trafficLimit: number | null;
  onClose: () => void;
  onDone: (view: unknown) => void;
};

const GIB = 1024 ** 3;
const MAX_DEVICES = 100;

function devicesNow(subscription: Subscription, tariff: TariffBrief | null): number | null {
  const mirrored = subscription.mirror.hwid_limit;
  if (mirrored !== null && mirrored !== undefined && mirrored > 0) {
    return mirrored;
  }
  if (subscription.device_limit) {
    return subscription.device_limit;
  }
  return tariff ? tariff.devices.included + subscription.extra_devices : null;
}

function devicesRule(tariff: TariffBrief | null): string {
  if (!tariff) {
    return 'У подписки нет тарифа.';
  }
  const max = tariff.devices.extra?.max ?? 0;
  return max > 0 ? `В тариф входит ${tariff.devices.included}, доп. устройств — до ${max}.` : `В тариф входит ${tariff.devices.included}.`;
}

export function LimitsDialog({ subscription, tariff, trafficLimit, onClose, onDone }: LimitsProps) {
  const { me, can } = useSession();
  const now = devicesNow(subscription, tariff);
  const own = ownPrice(subscription, me.currency);
  const pricing = can('money') && mayPrice(subscription, tariff);
  const [priceRaw, setPriceRaw] = useState(priceText(own, me.currency));
  const [priceTouched, setPriceTouched] = useState(false);
  const price = pricing && priceTouched ? parsePrice(priceRaw, me.currency) : (own?.minor ?? null);
  const priceChanged = price !== undefined && price !== (own?.minor ?? null);
  const [unlimited, setUnlimited] = useState(!trafficLimit);
  const [gb, setGb] = useState(trafficLimit ? String(Math.round(trafficLimit / GIB)) : '');
  const [devices, setDevices] = useState(now !== null ? String(now) : '');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const gbId = useId();
  const devicesId = useId();
  const devicesHint = useId();
  const gbValue = Number(gb);
  const gbValid = unlimited || (Number.isInteger(gbValue) && gbValue > 0 && gbValue <= 1_000_000);
  const devicesValue = Number(devices);
  const devicesEmpty = devices.trim() === '';
  const devicesValid = devicesEmpty || (Number.isInteger(devicesValue) && devicesValue >= 1 && devicesValue <= MAX_DEVICES);
  const devicesChanged = !devicesEmpty && devicesValid && devicesValue !== now;
  const included = tariff?.devices.included ?? null;
  const priced = typeof price === 'number' && mayPrice(subscription, tariff);
  const inTariff = included !== null && devicesValue >= included && (priced || devicesValue <= included + (tariff?.devices.extra?.max ?? 0));
  const extraNext = included === null || (!devicesChanged && !priceChanged) || devicesEmpty || !devicesValid ? subscription.extra_devices : Math.max(0, devicesValue - included);
  const connected = subscription.mirror.devices_count ?? 0;
  const outcome = !devicesValid
    ? `Устройств может быть от 1 до ${MAX_DEVICES}.`
    : devicesChanged
      ? inTariff && included !== null
        ? `Доп. устройств станет ${devicesValue - included}.`
        : 'Это ручной лимит: продление и правка тарифа его не изменят, смена тарифа вернёт лимит тарифа.'
      : subscription.device_limit
        ? 'Сейчас лимит задан вручную.'
        : '';
  const save = async () => {
    const limits: Record<string, number | null> = {};
    const nextLimit = unlimited ? null : gbValue * GIB;
    if ((nextLimit ?? 0) !== (trafficLimit ?? 0)) {
      limits.traffic_limit_bytes = nextLimit;
    }
    if (devicesChanged || (priceChanged && price !== null && extraNext !== subscription.extra_devices)) {
      limits.devices = devicesValue;
    }
    if (priceChanged || (priceTouched && price === null && subscription.device_price)) {
      limits.device_price = price ?? null;
    }
    if (Object.keys(limits).length === 0) {
      onClose();
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const view = await api<unknown>(`/api/admin/subscriptions/${subscription.id}/actions/limits`, { method: 'POST', body: { limits } });
      onDone(view);
    } catch (err) {
      setError(failText(err, 'Лимиты не изменились'));
      setBusy(false);
    }
  };
  return (
    <Dialog title="Изменить лимиты" busy={busy} onClose={onClose}>
      <div className="field-row">
        <span style={{ fontWeight: 600 }}>Трафик</span>
        <div role="group" aria-label="Трафик" className="segs" style={{ alignSelf: 'flex-start' }}>
          <button type="button" aria-pressed={unlimited} onClick={() => setUnlimited(true)} disabled={busy}>
            Без лимита
          </button>
          <button type="button" aria-pressed={!unlimited} onClick={() => setUnlimited(false)} disabled={busy}>
            С лимитом
          </button>
        </div>
        {unlimited ? null : (
          <>
            <label htmlFor={gbId} className="sr-only">
              Лимит трафика, ГБ
            </label>
            <span className="unit-field">
              <input id={gbId} className="field num" inputMode="numeric" value={gb} onChange={(event) => setGb(event.target.value)} disabled={busy} />
              <span className="muted">ГБ</span>
            </span>
          </>
        )}
      </div>
      <div className="field-row">
        <label htmlFor={devicesId}>Устройств всего</label>
        <input
          id={devicesId}
          className="field num"
          inputMode="numeric"
          value={devices}
          onChange={(event) => setDevices(event.target.value)}
          aria-invalid={!devicesValid}
          aria-describedby={devicesHint}
          placeholder={now === null ? 'не задано' : undefined}
          disabled={busy}
          style={{ maxWidth: 120 }}
        />
        <span id={devicesHint} className="cap">
          {now !== null ? `Сейчас ${now}. ` : ''}
          {devicesRule(tariff)}
          {outcome ? ` ${outcome}` : ''}
        </span>
        {devicesChanged && devicesValue < connected ? (
          <span className="warn-line" role="note">
            Подключено устройств: {connected}. Лишние отключатся, сначала те, что дольше не подключались.
          </span>
        ) : null}
      </div>
      {pricing ? (
        <DevicePriceField
          subscription={subscription}
          tariff={tariff}
          value={priceRaw}
          price={price}
          extra={extraNext}
          busy={busy}
          onChange={(value) => {
            setPriceRaw(value);
            setPriceTouched(true);
          }}
        />
      ) : null}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        <button type="button" className="btn-main btn" onClick={() => void save()} disabled={busy || !gbValid || !devicesValid || price === undefined}>
          {busy ? 'Сохраняем…' : 'Сохранить'}
        </button>
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
    </Dialog>
  );
}

type QrProps = { subId: number; url: string; onClose: () => void };

export function QrDialog({ subId, url, onClose }: QrProps) {
  const { links, error } = useAppLinks(subId);
  const [picked, setPicked] = useState<number | null>(null);
  const [copied, setCopied] = useState(false);
  const [failed, setFailed] = useState(false);
  const app = picked === null ? null : (links?.[picked] ?? null);
  const shown = app?.link ?? url;
  const pick = (index: number | null) => {
    setPicked(index);
    setCopied(false);
    setFailed(false);
  };
  const copy = async () => {
    setFailed(false);
    try {
      await navigator.clipboard.writeText(shown);
      setCopied(true);
    } catch {
      setFailed(true);
    }
  };
  return (
    <Dialog title="QR-код и ссылки" onClose={onClose}>
      {links?.length === 0 ? null : (
        <div className="segs" role="group" aria-label="Чья ссылка">
          <button type="button" aria-pressed={picked === null} onClick={() => pick(null)}>
            Подписка
          </button>
          {links?.map((_, index) => (
            <button key={index} type="button" aria-pressed={picked === index} onClick={() => pick(index)}>
              {appLinkName(links, index)}
            </button>
          ))}
        </div>
      )}
      <QrCode url={shown} label={app ? `QR-код ссылки для ${app.name}` : 'QR-код ссылки подписки'} />
      <p className="mono cal-url">{shown}</p>
      {error || failed ? (
        <p role="alert" className="err">
          {failed ? 'Браузер не дал скопировать ссылку' : error}
        </p>
      ) : null}
      <div className="dialog-actions">
        <button type="button" className="btn-main btn" onClick={() => void copy()}>
          {copied ? 'Скопировано' : 'Скопировать'}
        </button>
        <button type="button" className="btn-line hov" onClick={onClose}>
          Закрыть
        </button>
      </div>
    </Dialog>
  );
}

type BlockProps = { clientId: number; onClose: () => void; onDone: () => void };

export function BlockDialog({ clientId, onClose, onDone }: BlockProps) {
  const [reason, setReason] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const fieldId = useId();
  const block = async () => {
    setBusy(true);
    setError(null);
    try {
      await api(`/api/admin/clients/${clientId}/block`, { method: 'POST', body: reason.trim() ? { reason: reason.trim() } : {} });
      onDone();
    } catch (err) {
      setError(failText(err, 'Не получилось заблокировать'));
      setBusy(false);
    }
  };
  return (
    <Dialog title="Заблокировать клиента" busy={busy} onClose={onClose}>
      <p className="muted">Подписки клиента отключатся, вход в кабинет закроется, неоплаченные счета отменятся.</p>
      <div className="field-row">
        <label htmlFor={fieldId}>Причина</label>
        <input
          id={fieldId}
          className="field"
          maxLength={500}
          value={reason}
          onChange={(event) => setReason(event.target.value)}
          placeholder="Например: злоупотребление трафиком"
          disabled={busy}
          autoFocus
        />
        <span className="cap">Видят только администраторы</span>
      </div>
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        <button type="button" className="btn-bad" onClick={() => void block()} disabled={busy}>
          {busy ? 'Блокируем…' : 'Заблокировать'}
        </button>
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
    </Dialog>
  );
}

function packageLabel(bytes: number | null | undefined) {
  if (!bytes) {
    return 'Безлимит';
  }
  return bytes % GIB === 0 ? gigabytes(bytes / GIB) : traffic(bytes);
}

type GrantTariffOption = {
  id: number;
  name: string;
  category_id: number;
  category_limit?: number | null;
  on_sale: boolean;
  periods: GrantPeriodOption[];
  ready: boolean;
};

type GrantProps = {
  clientId: number;
  subscriptionId: number | null;
  currentTariffId: number | null;
  currentTrial: boolean;
  ownDevicePrice?: boolean;
  held?: Array<{ id: number; tariff_id: number | null }>;
  onClose: () => void;
  onDone: (result: { plan: 'new' | 'renewal' | 'change'; days: number }) => void;
};

export function GrantDialog({ clientId, subscriptionId, currentTariffId, currentTrial, ownDevicePrice = false, held = [], onClose, onDone }: GrantProps) {
  const [tariffs, setTariffs] = useState<GrantTariffOption[] | null>(null);
  const [multi, setMulti] = useState(false);
  const [tariffId, setTariffId] = useState<number | null>(null);
  const [periodId, setPeriodId] = useState<number | 'custom' | null>(null);
  const [custom, setCustom] = useState('30');
  const [trafficId, setTrafficId] = useState<number | 'custom' | null>(null);
  const [customGb, setCustomGb] = useState('');
  const gbField = useId();
  const [note, setNote] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const tariffField = useId();
  const daysField = useId();
  const noteField = useId();

  useEffect(() => {
    let cancelled = false;
    api<{ tariffs: GrantTariffOption[]; multi_subscriptions?: boolean }>('/api/admin/clients/grant-options')
      .then((data) => {
        if (cancelled) {
          return;
        }
        setMulti(data.multi_subscriptions === true);
        const usable = data.tariffs.filter((t) => t.ready && t.periods.length > 0);
        setTariffs(usable);
        const first = usable.find((t) => t.id !== currentTariffId) ?? usable[0];
        if (first) {
          setTariffId(subscriptionId && currentTariffId && usable.some((t) => t.id === currentTariffId) ? currentTariffId : first.id);
        }
      })
      .catch((err) => {
        if (!cancelled) {
          setError(failText(err, 'Тарифы не загрузились'));
          setTariffs([]);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [currentTariffId, subscriptionId]);

  const tariff = tariffs?.find((t) => t.id === tariffId) ?? null;
  const periods = (tariff?.periods ?? []).filter((p) => p.active);
  const shown = periods.length > 0 ? periods : (tariff?.periods ?? []);

  const options = trafficOptions(shown);
  const varies = options.length > 1;
  const choosingTraffic = periodId === 'custom' && options.length > 0;
  const selectedTraffic = trafficId ?? options[0]?.id;
  const choice = choosingTraffic ? customTraffic(options, selectedTraffic, customGb) : undefined;

  useEffect(() => {
    setPeriodId(shown[0]?.id ?? 'custom');
    setTrafficId(null);
    setCustomGb('');
  }, [tariffId]);

  const currentCategory = tariffs?.find((t) => t.id === currentTariffId)?.category_id ?? null;
  const plan: 'new' | 'renewal' | 'change' = !subscriptionId
    ? 'new'
    : currentTrial || !tariff || currentCategory !== tariff.category_id
      ? 'change'
      : 'renewal';
  const sameCategory = tariff
    ? held.filter((s) => s.id !== subscriptionId && s.tariff_id !== null && tariffs?.find((t) => t.id === s.tariff_id)?.category_id === tariff.category_id).length
    : 0;
  const overLimit = multi && (!subscriptionId || plan === 'change') && !!tariff?.category_limit && sameCategory >= tariff.category_limit;
  const customDays = Number(custom);
  const customValid = Number.isInteger(customDays) && customDays >= 1 && customDays <= 3650;
  const chosenDays = periodId === 'custom' ? (customValid ? customDays : 0) : (shown.find((p) => p.id === periodId)?.days ?? 0);

  const selectedPackage = periodId === 'custom' ? options.find((p) => p.id === selectedTraffic) : shown.find((p) => p.id === periodId);
  const volume = choice?.gigabytes ? gigabytes(choice.gigabytes) : selectedPackage ? packageLabel(selectedPackage.traffic_limit_bytes) : null;
  const valid = !!tariff && chosenDays > 0 && choice !== null;

  const submit = async () => {
    if (!tariff || !valid) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const body: Record<string, unknown> = { tariff_id: tariff.id };
      if (periodId === 'custom') {
        body.days = customDays;
        if (choice) {
          body.custom_traffic = choice;
        }
      } else {
        body.period_id = periodId;
      }
      if (subscriptionId) {
        body.subscription_id = subscriptionId;
      }
      if (note.trim()) {
        body.note = note.trim();
      }
      const result = await api<{ plan: 'new' | 'renewal' | 'change'; days: number }>(`/api/admin/clients/${clientId}/grant`, {
        method: 'POST',
        body,
      });
      onDone(result);
    } catch (err) {
      setError(failText(err, 'Подписка не выдалась'));
      setBusy(false);
    }
  };

  const explain =
    plan === 'new'
      ? 'Клиент получит новую подписку без оплаты. Срок начнётся сегодня.'
      : plan === 'renewal'
        ? 'Тариф той же категории: дни добавятся к текущему сроку, устройства и ссылка сохранятся.'
        : 'Срок начнётся заново с сегодняшнего дня, трафик обнулится, сквады сменятся на сквады нового тарифа. Ссылка сохранится.';

  return (
    <Dialog title={subscriptionId ? 'Сменить тариф' : 'Выдать подписку'} busy={busy} onClose={onClose} wide>
      {tariffs === null ? <p className="muted">Загружаем тарифы…</p> : null}
      {tariffs && tariffs.length === 0 && !error ? <p className="muted">Нет тарифов со сквадами и сроками. Создайте тариф в разделе «Тарифы».</p> : null}
      {tariffs && tariffs.length > 0 ? (
        <>
          <div className="field-row">
            <label htmlFor={tariffField}>Тариф</label>
            <select
              id={tariffField}
              className="field"
              value={tariffId ?? ''}
              onChange={(event) => setTariffId(Number(event.target.value))}
              disabled={busy}
            >
              {tariffs.map((t) => (
                <option key={t.id} value={t.id}>
                  {t.name}
                  {t.on_sale ? '' : ' (не продаётся)'}
                  {t.id === currentTariffId ? ' — текущий' : ''}
                </option>
              ))}
            </select>
          </div>
          <div className="field-row">
            <span style={{ fontWeight: 600 }}>{varies ? 'Срок и трафик' : 'Срок'}</span>
            <div role="group" aria-label={varies ? 'Срок и трафик' : 'Срок'} className={varies ? 'segs grant-packages' : 'segs'} style={varies ? undefined : { alignSelf: 'flex-start' }}>
              {shown.map((p) => (
                <button key={p.id} type="button" aria-pressed={periodId === p.id} onClick={() => setPeriodId(p.id)} disabled={busy}>
                  {periodLabel(p.days)}
                  {varies ? <strong>{packageLabel(p.traffic_limit_bytes)}</strong> : null}
                </button>
              ))}
              <button
                type="button"
                aria-pressed={periodId === 'custom'}
                onClick={() => {
                  if (periodId !== 'custom') {
                    setTrafficId(options.find((p) => p.traffic_limit_bytes === selectedPackage?.traffic_limit_bytes)?.id ?? null);
                    setPeriodId('custom');
                  }
                }}
                disabled={busy}
              >
                Свой срок
              </button>
            </div>
            {periodId === 'custom' ? (
              <span className="unit-field">
                <label htmlFor={daysField} className="sr-only">
                  Срок в днях
                </label>
                <input id={daysField} className="field num" inputMode="numeric" value={custom} onChange={(event) => setCustom(event.target.value)} disabled={busy} />
                <span className="muted">дней</span>
              </span>
            ) : null}
          </div>
          {choosingTraffic ? (
            <div className="field-row">
              <span style={{ fontWeight: 600 }}>Трафик</span>
              <div role="group" aria-label="Трафик" className="segs grant-traffic">
                {options.map((p) => (
                  <button key={p.id} type="button" aria-pressed={selectedTraffic === p.id} onClick={() => setTrafficId(p.id)} disabled={busy}>
                    {packageLabel(p.traffic_limit_bytes)}
                  </button>
                ))}
                <button type="button" aria-pressed={selectedTraffic === 'custom'} onClick={() => setTrafficId('custom')} disabled={busy}>
                  Свой объём
                </button>
              </div>
              {selectedTraffic === 'custom' ? (
                <>
                  <label htmlFor={gbField} className="sr-only">Лимит трафика, ГБ</label>
                  <span className="unit-field">
                    <input
                      id={gbField}
                      className="field num"
                      inputMode="numeric"
                      placeholder="От 1 до 1 000 000"
                      value={customGb}
                      onChange={(event) => setCustomGb(event.target.value)}
                      aria-invalid={!!customGb && choice === null}
                      disabled={busy}
                    />
                    <span className="muted">ГБ</span>
                  </span>
                  {customGb && choice === null ? <span className="err" role="alert">Введите целое число от 1 до 1 000 000 ГБ.</span> : null}
                </>
              ) : null}
            </div>
          ) : null}
          <p className="cap">{explain}</p>
          <BlockedTariffNote clientId={clientId} tariffId={tariffId} />
          {ownDevicePrice && tariffId !== currentTariffId ? (
            <p className="warn-line" role="note">
              Своя цена доп. устройств сбросится: на новом тарифе будет действовать его цена.
            </p>
          ) : null}
          {overLimit && tariff?.category_limit ? (
            <p className="warn-line" role="note">
              У клиента уже {count(sameCategory, 'подписка', 'подписки', 'подписок')} этой категории, а в настройках категории разрешено не больше {tariff.category_limit}.{' '}
              {subscriptionId
                ? 'Клиенту такой переход недоступен, а смена тарифа здесь всё равно переведёт подписку в эту категорию.'
                : 'Клиент в боте и кабинете новую не оформит, а выдача создаст ещё одну.'}
            </p>
          ) : null}
          <div className="field-row">
            <label htmlFor={noteField}>Комментарий</label>
            <input
              id={noteField}
              className="field"
              maxLength={500}
              value={note}
              onChange={(event) => setNote(event.target.value)}
              placeholder="Например: компенсация за перебои"
              disabled={busy}
            />
            <span className="cap">Увидят администраторы в истории клиента</span>
          </div>
        </>
      ) : null}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className={varies || choosingTraffic ? 'dialog-actions grant-actions' : 'dialog-actions'}>
        {tariffs && tariffs.length > 0 ? (
          <button type="button" className="btn-main btn" onClick={() => void submit()} disabled={busy || !valid}>
            {busy ? 'Выдаём…' : subscriptionId ? 'Сменить тариф' : `Выдать на ${days(chosenDays || 0)}`}
            {!busy && (varies || choosingTraffic) && volume ? ` · ${volume}` : null}
          </button>
        ) : null}
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
    </Dialog>
  );
}

type ConfirmProps = {
  title: string;
  text: string;
  confirm: string;
  run: () => Promise<void>;
  onClose: () => void;
  dismiss?: string;
};

export function ConfirmDialog({ title, text, confirm, run, onClose, dismiss = 'Отменить' }: ConfirmProps) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const go = async () => {
    setBusy(true);
    setError(null);
    try {
      await run();
    } catch (err) {
      setError(failText(err, 'Не получилось'));
      setBusy(false);
    }
  };
  return (
    <Dialog title={title} busy={busy} onClose={onClose}>
      <p className="muted">{text}</p>
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        <button type="button" className="btn-bad" onClick={() => void go()} disabled={busy}>
          {busy ? 'Выполняем…' : confirm}
        </button>
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          {dismiss}
        </button>
      </div>
    </Dialog>
  );
}
