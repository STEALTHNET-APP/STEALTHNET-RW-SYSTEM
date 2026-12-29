import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useNavigate, useParams } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { count, dateLong, days, daysLeft, money, NBSP, traffic, trafficPair } from '../../lib/format';
import { Icon, type IconName } from '../../lib/icons';
import type { Renewal, Subscription } from '../clients/types';
import { PhoneHeader } from '../phone';
import { useSession } from '../session';
import { autoRenewFact } from './autoRenew';
import { AutoRenewDialog } from './AutoRenewDialog';
import { BalanceDialog, BlockDialog, ConfirmDialog, GrantDialog, LimitsDialog, MessageDialog } from './dialogs';
import { DevicePriceFact } from './DevicePrice';
import { ClientDiscounts, DiscountDialog, useDiscounts } from './Discounts';
import { historyLine } from './history';
import { CreditFrom } from './HistoryFrom';
import { ClientReferrals } from './Referrals';
import { ClientTariffBlocks, TariffBlockDialog, useTariffBlocks } from './TariffBlocks';
import { ClientGifts } from './ClientGifts';
import { ModuleCards } from './ModuleCards';
import { ClientConsents } from './Consents';
import { PasswordDialog } from './PasswordDialog';
import { EmailDialog } from './EmailDialog';
import { TelegramDialog } from './TelegramDialog';
import { ClientProfile } from './Profile';
import { RefundDialog } from './RefundDialog';
import { LINKS_SILENT, ReissueAllDialog } from './ReissueAllDialog';
import { devicesWord, emailOf, liveSubscriptions, nextReset, oauthLogins, personName, positive, seenText, tariffOf, telegramOf } from './model';
import { AppLinkSheet } from './AppLinks';
import { KeysDrawer } from './KeysDrawer';
import { RemnaAddDialog, RemnaLinkNote } from './RemnaLink';
import { RemovedPhone } from './RemovedDevices';
import { QuotaFacts } from './QuotaFacts';
import { FreeAccess } from './FreeAccess';
import { GuestCard } from './GuestCard';
import { consentLine, graceLine, graceTrafficLine, ownSubNote, planTitle, renewalLine, renewalNote } from './SubscriptionBlock';
import { askedSubscription, keepPicked, newSubscriptionId, shownSubscription, subscriptionTabs } from './subscriptionPick';
import { SubscriptionTabs } from './SubscriptionTabs';
import { PASSWORDS_HEAD, PASSWORDS_NOTE, passwordsDone } from './subscriptionText';
import { ClientProtect } from '../protect/ClientProtect';
import type { ClientCard, Device, HistoryPage, PasswordsChanged, SubscriptionDetails } from './types';
import '../home/phone.css';
import './phone.css';
import './email.css';
import { useClientUtm } from '../utm/ClientSource';
import { Avatar } from '../Avatar';
import { ExtendDialog } from './ExtendDialog';
import { UsageBlock } from './UsageBlock';
import { hasUsage } from './usage';
import { RemoveDaysDialog } from './RemoveDaysDialog';

type View = { subscription: Subscription; subscription_url?: string | null } & Partial<SubscriptionDetails>;
type Toast = { id: number; kind: 'extend' | 'device' | 'info'; head: string; tail?: string; undo?: () => void };
type Dialogs =
  | ''
  | 'message'
  | 'balance'
  | 'grant'
  | 'change'
  | 'extend'
  | 'limits'
  | 'reissue'
  | 'reissue-all'
  | 'passwords'
  | 'app-links'
  | 'keys'
  | 'renewal'
  | 'autorenew'
  | 'block'
  | 'reset-2fa'
  | 'delete-sub'
  | 'delete'
  | 'password'
  | 'remna-add'
  | 'remove-days'
  | 'email'
  | 'telegram'
  | 'discount'
  | 'tariff-block';
type Drop = { device: Device; index: number; subId: number; timer: number };
type Tone = 'ink2' | 'warn' | 'muted' | 'bad';
type SheetItem = { key: Dialogs; icon: IconName; label: string; href?: string };

const TOAST_MS = 6000;
const FIRST_PAGE = 3;
const MORE_PAGE = 20;

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function fingerprint(card: ClientCard): string {
  return JSON.stringify(card.subscriptions.map((s) => [s.id, s.tariff_id, s.mirror.expire_at, s.ended_at, s.period_days]));
}

function shortLink(url: string): string {
  return url.length > 38 ? `${url.slice(0, 30)}…${url.slice(-4)}` : url;
}

function appShort(app: string | null): string | null {
  const name = (app ?? '').replace(/\s+\d[\d.]*$/, '').trim();
  return name || null;
}

function restore(list: Device[] | null, drop: { device: Device; index: number }): Device[] {
  const rest = (list ?? []).filter((d) => d.hwid !== drop.device.hwid);
  return [...rest.slice(0, drop.index), drop.device, ...rest.slice(drop.index)];
}

function statusOf(details: SubscriptionDetails | null, sub: Subscription, blocked: boolean, expired: boolean): { text: string; tone: Tone } {
  if (blocked) {
    return { text: 'Заблокирован', tone: 'bad' };
  }
  if (sub.mirror.status === 'limited') {
    return { text: 'Трафик исчерпан', tone: 'warn' };
  }
  if (expired) {
    return { text: 'Истекла', tone: 'muted' };
  }
  if (sub.mirror.status === 'disabled') {
    return { text: 'Отключена', tone: 'bad' };
  }
  if (sub.kind === 'trial') {
    return { text: 'Пробный период', tone: 'ink2' };
  }
  if (details?.status === 'expiring') {
    return { text: 'Истекает', tone: 'warn' };
  }
  return { text: 'Активна', tone: 'ink2' };
}

export function ClientPhone() {
  const { id } = useParams();
  const clientId = Number(id);
  const utm = useClientUtm(clientId);
  const navigate = useNavigate();
  const { can, me } = useSession();
  const writable = can('clients_write');
  const loginOk = can('clients_login');
  const deleteOk = can('clients_delete');
  const refundsOk = can('refunds');
  const [refundFor, setRefundFor] = useState<number | null>(null);
  const [card, setCard] = useState<ClientCard | null>(null);
  const [picked, setPicked] = useState<number | null>(null);
  const [details, setDetails] = useState<SubscriptionDetails | null>(null);
  const [detailsKey, setDetailsKey] = useState(0);
  const [usageOpen, setUsageOpen] = useState(false);
  const usage = details?.usage;
  const [devices, setDevices] = useState<Device[] | null>(null);
  const [devicesFailed, setDevicesFailed] = useState(false);
  const [history, setHistory] = useState<HistoryPage | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState('');
  const [busy, setBusy] = useState(false);
  const [askReset, setAskReset] = useState(false);
  const [toast, setToast] = useState<Toast | null>(null);
  const [dialog, setDialog] = useState<Dialogs>('');
  const [sheet, setSheet] = useState(false);
  const [copied, setCopied] = useState(false);
  const [fullLink, setFullLink] = useState(false);
  const toastRef = useRef<Toast | null>(null);
  const seq = useRef(0);
  const added = useRef(0);
  const steps = useRef(0);
  const drop = useRef<Drop | null>(null);
  const shown = useRef<number | null>(null);
  const discounts = useDiscounts(clientId);
  const blocks = useTariffBlocks(clientId);

  const loadCard = useCallback(async () => {
    try {
      const data = await api<ClientCard>(`/api/admin/clients/${clientId}`);
      setCard(data);
      setPicked((prev) => keepPicked(prev, liveSubscriptions(data)));
      setNote(data.client.note ?? '');
      setError(null);
      return data;
    } catch (err) {
      setError(failText(err, 'Карточка не загрузилась'));
      return null;
    }
  }, [clientId]);

  const loadHistory = useCallback(async () => {
    try {
      setHistory(await api<HistoryPage>(`/api/admin/clients/${clientId}/history?limit=${FIRST_PAGE}`));
    } catch {
      setHistory((prev) => prev ?? { items: [], next: null, total: 0 });
    }
  }, [clientId]);

  useEffect(() => {
    setCard(null);
    setPicked(askedSubscription(new URLSearchParams(window.location.search)));
    setHistory(null);
    void loadCard();
    void loadHistory();
  }, [loadCard, loadHistory]);

  const live = useMemo(() => (card ? liveSubscriptions(card) : []), [card]);
  const tabs = useMemo(() => subscriptionTabs(live), [live]);
  const sub: Subscription | null = shownSubscription(live, picked);
  const subId = sub?.id ?? null;
  const linked = !!sub?.remna;
  const base = `/api/admin/subscriptions/${subId ?? 0}/actions`;

  useEffect(() => {
    setDetails(null);
    setDevices(null);
    setDevicesFailed(false);
    setAskReset(false);
    if (subId === null) {
      return;
    }
    let alive = true;
    api<SubscriptionDetails>(`/api/admin/subscriptions/${subId}`)
      .then((data) => {
        if (alive) {
          setDetails(data);
          setCard((prev) => (prev ? { ...prev, subscriptions: prev.subscriptions.map((s) => (s.id === data.subscription.id ? data.subscription : s)) } : prev));
        }
      })
      .catch(() => {
        if (alive) {
          setDetails(null);
        }
      });
    if (linked) {
      api<Device[]>(`/api/admin/subscriptions/${subId}/actions/devices`, { method: 'POST' })
        .then((list) => {
          if (alive) {
            setDevices(list);
          }
        })
        .catch(() => {
          if (alive) {
            setDevices([]);
            setDevicesFailed(true);
          }
        });
    } else {
      setDevices([]);
    }
    return () => {
      alive = false;
    };
  }, [subId, linked, detailsKey]);

  useEffect(() => {
    toastRef.current = toast;
    if (!toast) {
      return;
    }
    const timer = window.setTimeout(() => setToast((t) => (t?.id === toast.id ? null : t)), TOAST_MS);
    return () => window.clearTimeout(timer);
  }, [toast]);

  useEffect(() => {
    if (!sheet) {
      return;
    }
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        setSheet(false);
      }
    };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  }, [sheet]);

  const closeDialog = useCallback(() => setDialog(''), []);

  const show = useCallback((t: Omit<Toast, 'id'>) => {
    seq.current += 1;
    setToast({ ...t, id: seq.current });
  }, []);

  const flushDrop = useCallback(
    (keepalive = false) => {
      const pending = drop.current;
      if (!pending) {
        return;
      }
      window.clearTimeout(pending.timer);
      drop.current = null;
      api(`/api/admin/subscriptions/${pending.subId}/actions/disconnect-device`, { method: 'POST', body: { hwid: pending.device.hwid }, keepalive }).then(
        () => void loadHistory(),
        (err: unknown) => {
          if (shown.current === pending.subId) {
            setDevices((list) => restore(list, pending));
          }
          setError(failText(err, 'Устройство не отключилось'));
        },
      );
    },
    [loadHistory],
  );

  useEffect(() => {
    const onHide = () => flushDrop(true);
    window.addEventListener('pagehide', onHide);
    return () => {
      window.removeEventListener('pagehide', onHide);
      flushDrop();
    };
  }, [flushDrop]);

  useEffect(() => {
    shown.current = subId;
    flushDrop();
    added.current = 0;
    steps.current = 0;
    setToast((t) => (t?.undo ? null : t));
    setError(null);
    setFullLink(false);
    setCopied(false);
  }, [subId, flushDrop]);

  const applyView = useCallback((view: View) => {
    setCard((prev) => (prev ? { ...prev, subscriptions: prev.subscriptions.map((s) => (s.id === view.subscription.id ? view.subscription : s)) } : prev));
    setDetails((prev) => {
      if (!prev || prev.subscription.id !== view.subscription.id) {
        return prev;
      }
      const next = { ...prev, subscription: view.subscription };
      if (view.subscription_url !== undefined) {
        next.subscription_url = view.subscription_url;
      }
      if (view.status) {
        next.status = view.status;
      }
      if (view.progress !== undefined) {
        next.progress = view.progress;
      }
      if (view.renewal !== undefined) {
        next.renewal = view.renewal;
      }
      return next;
    });
  }, []);

  const act = async (action: string, body: unknown, fallback: string): Promise<{ result: unknown } | null> => {
    setBusy(true);
    setError(null);
    try {
      return { result: await api<unknown>(`${base}/${action}`, { method: 'POST', body }) };
    } catch (err) {
      setError(failText(err, fallback));
      return null;
    } finally {
      setBusy(false);
    }
  };

  if (!card) {
    return (
      <div className="pc">
        <PhoneHeader title="Клиент" back={{ to: '/admin/clients', label: 'Назад' }} center />
        {error ? (
          <p className="err" role="alert">
            {error}
          </p>
        ) : (
          <p className="pc-wait pc-muted">Загружаем карточку…</p>
        )}
      </div>
    );
  }

  const name = personName(card);
  const tg = telegramOf(card);
  const email = emailOf(card);
  const blocked = card.client.status === 'blocked';
  const notifies = card.bot_available && !!tg && !card.client.bot_unreachable;
  const tariff = tariffOf(card, sub);
  const mirror = sub?.mirror ?? null;
  const expireAt = mirror?.expire_at ?? null;
  const left = daysLeft(expireAt);
  const expired = !!sub && (mirror?.status === 'expired' || (left !== null && left <= 0));
  const leftDays = expired ? 0 : Math.max(left ?? 0, 0);
  const totalDays = Math.max(details?.progress?.days_total ?? 0, sub?.period_days ?? 0, leftDays);
  const share = expired || totalDays <= 0 ? 0 : Math.min(1, leftDays / totalDays);
  const status = sub ? statusOf(details, sub, blocked, expired) : null;
  const limitBytes = mirror?.traffic_limit_bytes && mirror.traffic_limit_bytes > 0 ? mirror.traffic_limit_bytes : null;
  const limited = mirror?.status === 'limited';
  const used = mirror?.traffic_used_bytes ?? 0;
  const reset = sub && limitBytes ? nextReset(sub, tariff) : '';
  const url = details?.subscription_url ?? null;
  const limit = mirror?.hwid_limit ?? null;
  const subline = [`№${card.client.id}`, ...(tg ? [tg.meta?.username ? `@${tg.meta.username}` : null, tg.value] : [email?.value ?? null, ...oauthLogins(card).map((l) => `вход через ${l.title}`)])].filter(Boolean).join(' · ');
  const seen = sub
    ? mirror?.online_at
      ? { text: `В сети ${seenText(mirror.online_at)}${details?.last_node ? ` через ${details.last_node}` : ''}`, warn: false }
      : { text: 'Подключений ещё не было', warn: true }
    : null;
  const until = sub
    ? expired
      ? expireAt
        ? `закончилась ${dateLong(expireAt)}`
        : 'закончилась'
      : [
          expireAt ? `до ${dateLong(expireAt)}` : null,
          sub.kind === 'trial'
            ? null
            : details?.renewal && (details.renewal.status === 'active' || details.renewal.status === 'cancelling')
              ? `автопродление через ${details.renewal.title}`
              : `автопродление ${sub.autorenew.enabled ? 'включено' : 'выключено'}`,
        ]
          .filter(Boolean)
          .join(', ')
    : '';
  const trafficMain = limitBytes
    ? trafficPair(used, limitBytes)
    : details?.traffic_30d_bytes !== null && details?.traffic_30d_bytes !== undefined
      ? `${traffic(details.traffic_30d_bytes)} за 30${NBSP}дней, без лимита`
      : `${traffic(used)}, без лимита`;
  const trafficTail = limitBytes && reset ? `, сброс ${reset}` : '';
  const liveRenewal = details?.renewal && (details.renewal.status === 'active' || details.renewal.status === 'cancelling');
  const autoPeriods = details?.autorenew_periods ?? [];
  const autoFact = sub && sub.kind !== 'trial' && !liveRenewal && autoPeriods.length > 0 ? autoRenewFact(sub.autorenew, autoPeriods) : null;
  const lines = (history?.items ?? []).map((item, index) => historyLine(item, index, { clientId: card.client.id, referrer: card.stats.referrer, referrerManual: card.stats.referrer_manual }));
  const deviceCount = devices ? devices.length : (mirror?.devices_count ?? 0);
  const referralBalance = positive(card.referral_balance);
  const heldBalance = positive(card.balance_held);

  const sheetItems: SheetItem[] = [];
  if (can('balance') && card.balance) {
    sheetItems.push({ key: 'balance', icon: 'wallet', label: 'Пополнить или списать баланс' });
  }
  if (can('discounts') && discounts.view) {
    sheetItems.push({ key: 'discount', icon: 'percent', label: 'Выдать личную скидку' });
  }
  if (writable && blocks.view) {
    sheetItems.push({ key: 'tariff-block', icon: 'close', label: 'Запретить тариф' });
  }
  if (writable && sub) {
    sheetItems.push({ key: 'remove-days', icon: 'minus', label: 'Убрать дни' });
    sheetItems.push({ key: 'change', icon: 'tag', label: 'Сменить тариф' });
    sheetItems.push({ key: 'limits', icon: 'sliders', label: 'Изменить лимиты' });
  }
  if (writable && linked) {
    sheetItems.push({ key: 'reissue', icon: 'refresh', label: 'Выпустить новую ссылку' });
    if (tabs.length > 1) {
      sheetItems.push({ key: 'reissue-all', icon: 'refresh', label: 'Новые ссылки на все подписки' });
    }
    sheetItems.push({ key: 'passwords', icon: 'lock', label: 'Сменить только пароли' });
  }
  if (url) {
    sheetItems.push({ key: 'app-links', icon: 'external', label: 'Ссылки для приложений' });
  }
  if (details?.remna_page) {
    sheetItems.push({ key: '', icon: 'external', label: 'Открыть в Remnawave', href: details.remna_page });
  }
  if (writable && !blocked && sub && card.multi_subscriptions) {
    sheetItems.push({ key: 'grant', icon: 'plus', label: 'Выдать ещё подписку' });
  }
  if (writable && !blocked && (!sub || card.multi_subscriptions)) {
    sheetItems.push({ key: 'remna-add', icon: 'plus', label: 'Добавить подписку из Remnawave' });
  }
  if (loginOk && writable) {
    sheetItems.push({ key: 'telegram', icon: 'send', label: tg ? 'Изменить Telegram' : 'Указать Telegram' });
  }
  if (loginOk) {
    sheetItems.push({ key: 'email', icon: 'mail', label: email ? 'Изменить почту' : 'Указать почту' });
  }

  const undoExtend = async () => {
    if (!sub || steps.current === 0) {
      return;
    }
    const n = steps.current;
    setToast(null);
    const done = await act('undo-extend', { count: n }, 'Отменить не получилось');
    if (!done) {
      return;
    }
    applyView(done.result as View);
    added.current = 0;
    steps.current = 0;
    show({ kind: 'info', head: 'Добавленные дни отменены' });
    void loadHistory();
  };

  const extend = async (n: number) => {
    if (!sub) {
      return;
    }
    if (toastRef.current?.kind !== 'extend') {
      added.current = 0;
      steps.current = 0;
    }
    const done = await act('extend', { days: n }, 'Дни не добавились');
    if (!done) {
      return;
    }
    applyView(done.result as View);
    added.current += n;
    steps.current += 1;
    show({
      kind: 'extend',
      head: `Добавлено ${days(added.current)}${notifies ? ',' : ''}`,
      tail: notifies ? ' клиент получит уведомление в боте' : undefined,
      undo: () => void undoExtend(),
    });
    void loadHistory();
  };

  const removeDays = async (n: number) => {
    const done = await act('remove-days', { days: n }, 'Дни не убрались');
    if (!done) {
      return;
    }
    const next = done.result as View;
    applyView(next);
    added.current = 0;
    steps.current = 0;
    const until = next.subscription.mirror.expire_at;
    show({ kind: 'info', head: until ? `Убрано ${days(n)}, подписка до ${dateLong(until)}` : `Убрано ${days(n)}` });
    void loadHistory();
  };

  const resetTraffic = async () => {
    const done = await act('reset-traffic', undefined, 'Трафик не сбросился');
    if (!done) {
      return;
    }
    applyView(done.result as View);
    setAskReset(false);
    void loadHistory();
  };

  const dropDevice = (device: Device) => {
    if (!sub || !devices) {
      return;
    }
    flushDrop();
    const index = Math.max(
      devices.findIndex((d) => d.hwid === device.hwid),
      0,
    );
    setDevices(devices.filter((d) => d.hwid !== device.hwid));
    const pending: Drop = { device, index, subId: sub.id, timer: window.setTimeout(() => flushDrop(), TOAST_MS) };
    drop.current = pending;
    show({
      kind: 'device',
      head: `Устройство ${device.title} отключено`,
      undo: () => {
        if (drop.current === pending) {
          window.clearTimeout(pending.timer);
          drop.current = null;
          setDevices((list) => restore(list, pending));
        }
        setToast(null);
      },
    });
  };

  const moreHistory = async () => {
    if (!history?.next) {
      return;
    }
    try {
      const page = await api<HistoryPage>(`/api/admin/clients/${clientId}/history?limit=${MORE_PAGE}&after=${history.next}`);
      setHistory((prev) => (prev ? { items: [...prev.items, ...page.items], next: page.next, total: page.total } : page));
    } catch (err) {
      setError(failText(err, 'История не загрузилась'));
    }
  };

  const saveNote = async () => {
    if (note === (card.client.note ?? '')) {
      return;
    }
    const value = note.trim() ? note.trim() : null;
    try {
      await api(`/api/admin/clients/${clientId}/note`, { method: 'PUT', body: { note: value } });
      setCard((prev) => (prev ? { ...prev, client: { ...prev.client, note: value } } : prev));
    } catch (err) {
      setError(failText(err, 'Заметка не сохранилась'));
    }
  };

  const unblock = async () => {
    setBusy(true);
    setError(null);
    try {
      await api(`/api/admin/clients/${clientId}/unblock`, { method: 'POST' });
      await loadCard();
      show({ kind: 'info', head: 'Клиент разблокирован' });
      void loadHistory();
    } catch (err) {
      setError(failText(err, 'Разблокировать не получилось'));
    } finally {
      setBusy(false);
    }
  };

  const copy = async () => {
    if (!url) {
      return;
    }
    try {
      await navigator.clipboard.writeText(url);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2000);
    } catch {
      setFullLink(true);
      setError('Браузер не дал скопировать: ссылка показана целиком, выделите её вручную');
    }
  };

  const waitForGrant = async (was: ClientCard) => {
    const before = fingerprint(was);
    const known = was.subscriptions.map((s) => s.id);
    show({ kind: 'info', head: 'Выдаём подписку…' });
    for (let attempt = 0; attempt < 12; attempt += 1) {
      await new Promise((resolve) => window.setTimeout(resolve, 1500));
      const data = await loadCard();
      if (data && fingerprint(data) !== before) {
        const fresh = newSubscriptionId(known, liveSubscriptions(data));
        if (fresh !== null) {
          setPicked(fresh);
        }
        setDetailsKey((k) => k + 1);
        show({ kind: 'info', head: 'Готово:', tail: ' подписка обновлена' });
        void loadHistory();
        return;
      }
    }
    show({ kind: 'info', head: 'Заказ создан:', tail: ' подписка появится в течение пары минут' });
    void loadHistory();
  };

  const quick: Array<{ label: string; reset?: boolean; run: () => void }> = [];
  if (sub && writable) {
    const resetButton = limitBytes ? { label: 'Сбросить трафик', reset: true, run: () => setAskReset((v) => !v) } : null;
    if (limited && resetButton) {
      quick.push(resetButton);
    }
    quick.push({ label: `+7${NBSP}дней`, run: () => void extend(7) });
    quick.push({ label: `+30${NBSP}дней`, run: () => void extend(30) });
    if (!limited && resetButton) {
      quick.push(resetButton);
    }
  }

  const blockedReason = !card.bot_available
    ? 'Бот не подключён: сообщение некуда отправить. Подключите бота в настройках.'
    : !tg
      ? 'У клиента нет Telegram: написать можно только тем, кто пришёл через бота.'
      : card.client.bot_unreachable
        ? 'Клиент остановил бота, сообщение не дойдёт.'
        : null;

  return (
    <div className="pc">
      <PhoneHeader title="Клиент" back={{ to: '/admin/clients', label: 'Назад' }} center />

      <div className="pc-who">
        <Avatar id={card.client.id} name={name} className="pc-ava" retry />
        <span className="pc-who-text">
          <h1 className="pc-name">{name}</h1>
          {subline ? <span className="pc-muted">{subline}</span> : null}
          {seen ? <span className={seen.warn ? 'pc-warn' : 'pc-ink2'}>{seen.text}</span> : null}
        </span>
      </div>

      <div className="pc-actions">
        {writable && sub ? (
          <button type="button" className="pc-main press" onClick={() => setDialog('extend')} disabled={busy}>
            Продлить
          </button>
        ) : writable && !blocked ? (
          <button type="button" className="pc-main press" onClick={() => setDialog('grant')}>
            Выдать подписку
          </button>
        ) : null}
        {writable ? (
          <button type="button" className="pc-second press" onClick={() => setDialog('message')}>
            Написать
          </button>
        ) : null}
        {sheetItems.length ? (
          <button type="button" className="pc-circ press" aria-label="Ещё действия" aria-haspopup="dialog" aria-expanded={sheet} onClick={() => setSheet(true)}>
            <Icon name="more" size={22} />
          </button>
        ) : null}
      </div>

      {error ? (
        <p className="err pc-error" role="alert">
          {error}
        </p>
      ) : null}

      {sub && status ? (
        <section className="pc-group" aria-labelledby="pc-sub">
          <h2 id="pc-sub" className="hp-h2">
            Подписка
          </h2>
          <SubscriptionTabs phone tabs={tabs} shown={sub.id} onPick={setPicked} disabled={busy} />
          <div className="pc-card pc-sub">
            <span className="pc-sub-row">
              <span className="pc-plan">{planTitle(sub, tariff)}</span>
              <span className={`pc-status ${status.tone}`}>{status.text}</span>
            </span>
            {ownSubNote(sub) ? <span className="muted">{ownSubNote(sub)}</span> : null}
            {details ? (
              <RemnaLinkNote
                phone
                sub={sub}
                missingSince={details.remna_missing_at}
                writable={writable}
                onLinked={(text) => {
                  show({ kind: 'info', head: text });
                  void loadCard();
                  setDetailsKey((k) => k + 1);
                  void loadHistory();
                }}
              />
            ) : null}
            <span className="pc-days">{days(leftDays)}</span>
            {until ? <span className="pc-small pc-muted">{until}</span> : null}
            <span
              className="pc-bar"
              role="progressbar"
              aria-label="Срок подписки"
              aria-valuemin={0}
              aria-valuemax={100}
              aria-valuenow={Math.round(share * 100)}
              aria-valuetext={expired ? `Подписка ${until}` : `Осталось ${days(leftDays)} из ${totalDays}`}
            >
              <span style={{ width: `${Math.round(share * 100)}%` }} />
            </span>
            {quick.length ? (
              <span className="pc-quick">
                {quick.map((q) => (
                  <button key={q.label} type="button" className="pc-q press" onClick={q.run} disabled={busy} aria-expanded={q.reset ? askReset : undefined}>
                    <span>{q.label}</span>
                  </button>
                ))}
              </span>
            ) : null}
            {blocked ? <span className="pc-small pc-muted">Продление не снимает блокировку</span> : null}
            {askReset && limitBytes ? (
              <div role="status" className="pc-ask">
                <span>
                  <b>Обнулить трафик?</b> Сейчас {trafficPair(used, limitBytes)}, станет 0. Отменить будет нельзя.
                </span>
                <span className="pc-ask-btns">
                  <button type="button" className="pc-ok press" onClick={() => void resetTraffic()} disabled={busy}>
                    Сбросить трафик
                  </button>
                  <button type="button" className="pc-cancel press" onClick={() => setAskReset(false)} disabled={busy}>
                    Отменить
                  </button>
                </span>
              </div>
            ) : null}
          </div>
        </section>
      ) : null}

      <dl className="pc-card pc-facts">
        {sub ? (
          <div className="pc-fact">
            <dt>Трафик</dt>
            <dd>
              <span className={limited ? 'pc-warn' : undefined}>{trafficMain}</span>
              {trafficTail}
              {hasUsage(usage) ? (
                <button type="button" className="pc-open press" aria-expanded={usageOpen} onClick={() => setUsageOpen(!usageOpen)}>
                  По дням и нодам
                </button>
              ) : null}
            </dd>
          </div>
        ) : null}
        {sub && usageOpen && hasUsage(usage) ? (
          <div className="pc-usage">
            <UsageBlock usage={usage} />
          </div>
        ) : null}
        {details?.grace?.traffic ? (
          <div className="pc-fact">
            <dt>Отсрочка</dt>
            <dd>
              {graceLine(details.grace, Date.now())}
              <span className="pc-small pc-muted" style={{ display: 'block' }}>
                {graceTrafficLine(details.grace.traffic)}
              </span>
            </dd>
          </div>
        ) : null}
        {sub ? <DevicePriceFact subscription={sub} phone /> : null}
        {sub ? <QuotaFacts clientId={sub.client_id} subscriptionId={sub.id} phone /> : null}
        {card.free ? <FreeAccess free={card.free} phone /> : null}
        {details?.squads.length ? (
          <div className="pc-fact">
            <dt>Сквады</dt>
            <dd>{details.squads.join(', ')}</dd>
          </div>
        ) : null}
        {card.balance ? (
          <div className="pc-fact">
            <dt>Баланс</dt>
            <dd>{money(card.balance)}</dd>
          </div>
        ) : null}
        {referralBalance ? (
          <div className="pc-fact">
            <dt>Реферальный баланс</dt>
            <dd>{money(referralBalance)}</dd>
          </div>
        ) : null}
        {heldBalance ? (
          <div className="pc-fact">
            <dt>Удержано</dt>
            <dd>{money(heldBalance)} до ответа платёжной системы</dd>
          </div>
        ) : null}
        {card.stats.paid_total ? (
          <div className="pc-fact">
            <dt>Всего оплачено</dt>
            <dd>
              {money(card.stats.paid_total)}
              {card.stats.payments_count ? ` за ${count(card.stats.payments_count, 'платёж', 'платежа', 'платежей')}` : ''}
            </dd>
          </div>
        ) : null}
        {!sub ? (
          <div className="pc-fact">
            <dt>Подписка</dt>
            <dd className="pc-muted">{blocked ? 'Нет, клиент заблокирован' : 'Нет активной подписки'}</dd>
          </div>
        ) : null}
        {autoFact ? (
          <div className="pc-fact pc-auto">
            <dt>{details?.renewal ? 'Продление с баланса' : 'Автопродление'}</dt>
            <dd>
              <span className="em-row">
                <span>{autoFact.line}</span>
                {writable && sub && !sub.ended_at ? (
                  <button type="button" className="em-edit" aria-haspopup="dialog" aria-label="Изменить автопродление" onClick={() => setDialog('autorenew')}>
                    Изменить
                  </button>
                ) : null}
              </span>
              {autoFact.notes.map((note) => (
                <span key={note} className="pc-small pc-muted" style={{ display: 'block' }}>
                  {note}
                </span>
              ))}
            </dd>
          </div>
        ) : null}
        {details?.renewal ? (
          <div className="pc-fact">
            <dt>Автопродление</dt>
            <dd>
              {renewalLine(details.renewal)}
              <span className="pc-small pc-muted" style={{ display: 'block' }}>
                {renewalNote(details.renewal)}
              </span>
              {details.renewal.consent ? (
                <span className="pc-small pc-muted" style={{ display: 'block' }}>
                  {consentLine(details.renewal.consent)}
                </span>
              ) : null}
              {writable && details.renewal.status === 'active' ? (
                <button type="button" className="pc-text press" onClick={() => setDialog('renewal')}>
                  Отменить автопродление
                </button>
              ) : null}
            </dd>
          </div>
        ) : null}
        {url ? (
          <div className="pc-link">
            <dt>Ссылка подписки</dt>
            <dd className={fullLink ? 'pc-url mono full' : 'pc-url mono'}>{fullLink ? url : shortLink(url)}</dd>
            <dd className="pc-link-btns">
              <button type="button" className="hp-pill press" onClick={() => void copy()}>
                <span>{copied ? 'Скопировано' : 'Скопировать'}</span>
              </button>
              <button type="button" className="hp-pill press" aria-haspopup="dialog" onClick={() => setDialog('keys')}>
                <span>Ключи</span>
              </button>
            </dd>
          </div>
        ) : null}
      </dl>

      {sub ? (
        <section className="pc-group" aria-labelledby="pc-dev">
          <h2 id="pc-dev" className="hp-h2">
            Устройства {deviceCount}
            {limit ? `${NBSP}из${NBSP}${limit}` : ''}
          </h2>
          <div className="pc-card pc-list">
            {devices === null ? <p className="pc-empty">Загружаем устройства…</p> : null}
            {devices && devices.length === 0 ? (
              <p className="pc-empty">
                {devicesFailed ? 'Remnawave не ответил, устройства не загрузились' : linked ? 'Устройств нет: появятся, когда клиент добавит подписку в приложение' : 'Подписка не связана с Remnawave'}
              </p>
            ) : null}
            {devices?.map((d) => {
              const app = appShort(d.app);
              return (
                <div key={d.hwid} className="pc-dev">
                  <span className="pc-dev-icon" aria-hidden="true">
                    <Icon name={devicesWord(d.platform)} size={22} />
                  </span>
                  <span className="pc-dev-body">
                    <span className="pc-dev-text">
                      <span className="pc-dev-name">
                        <b>{d.title}</b>
                        {app ? <span className="pc-ink2">{` · ${app}`}</span> : null}
                      </span>
                      <span className="pc-small pc-muted">Добавлено {dateLong(d.added_at)}</span>
                    </span>
                    {writable || (can('clients_disconnect') && !sub.ended_at) ? (
                      <button type="button" className="pc-text press" aria-label={`Отключить ${d.title}`} onClick={() => dropDevice(d)}>
                        Отключить
                      </button>
                    ) : null}
                  </span>
                </div>
              );
            })}
            {linked ? <RemovedPhone key={`${sub.id}-${deviceCount}`} subId={sub.id} /> : null}
          </div>
        </section>
      ) : null}

      <ClientDiscounts
        phone
        clientId={clientId}
        view={discounts.view}
        onGrant={() => setDialog('discount')}
        onView={discounts.setView}
        onChanged={(text) => {
          show({ kind: 'info', head: text });
          void loadHistory();
        }}
      />
      <ClientTariffBlocks
        phone
        clientId={clientId}
        view={blocks.view}
        onAdd={() => setDialog('tariff-block')}
        onView={blocks.setView}
        onReload={blocks.load}
        onChanged={(text) => {
          show({ kind: 'info', head: text });
          setDetailsKey((k) => k + 1);
          void loadHistory();
        }}
      />
      <ClientProfile phone card={card} utm={utm} onTelegram={() => setDialog('telegram')} onEmail={() => setDialog('email')} />
      <ClientReferrals phone clientId={clientId} botNote={blockedReason} onChanged={() => void loadHistory()} onBalance={() => void loadCard()} />
      <GuestCard phone clientId={clientId} />
      <ModuleCards phone clientId={clientId} onChanged={() => void loadHistory()} />
      {can('clients_finance') ? <ClientGifts phone key={clientId} clientId={clientId} /> : null}

      {lines.length ? (
        <section className="pc-group" aria-labelledby="pc-hist">
          <h2 id="pc-hist" className="hp-h2">
            История
          </h2>
          <div className="pc-card pc-list">
            {lines.map((l, index) => (
              <div key={l.key} className="pc-hist">
                <span className="pc-hist-text">
                  <b>{l.what}</b>
                  {l.sub ? <span className="pc-small">{l.sub}</span> : null}
                  {l.from ? <CreditFrom from={l.from} className="pc-small pc-his-from" /> : null}
                  {l.note && (l.from || history?.items[index]?.type === 'payment') ? <span className="pc-small pc-muted">{l.note}</span> : null}
                  <span className="pc-small pc-muted">{l.when}</span>
                  {refundsOk && l.refund ? (
                    <button type="button" className="pc-his-act press" onClick={() => setRefundFor(l.refund ?? null)}>
                      Вернуть деньги
                    </button>
                  ) : null}
                </span>
                {l.sum ? <b className="num pc-sum">{l.sum}</b> : null}
              </div>
            ))}
            {history?.next ? (
              <button type="button" className="pc-morehist press" onClick={() => void moreHistory()}>
                Показать ещё
              </button>
            ) : null}
          </div>
        </section>
      ) : null}

      <ClientConsents phone records={card.consents} />

      <ClientProtect phone clientId={clientId} />

      <section className="pc-group">
        <label htmlFor="pc-note" className="hp-h2">
          Заметка
        </label>
        <textarea
          id="pc-note"
          className="pc-note"
          rows={2}
          value={note}
          placeholder="Видят только администраторы"
          onChange={(e) => setNote(e.target.value)}
          onBlur={() => void saveNote()}
          readOnly={!writable}
        />
      </section>

      {writable ? (
        <details className="pc-card pc-danger">
          <summary className="press">
            <span>Опасные действия</span>
            <Icon name="chevron-down" size={20} />
          </summary>
          <div className="pc-danger-grid">
            {blocked ? (
              <button type="button" className="pc-dbtn neutral press" onClick={() => void unblock()} disabled={busy}>
                Разблокировать
              </button>
            ) : (
              <button type="button" className="pc-dbtn press" onClick={() => setDialog('block')}>
                Заблокировать
              </button>
            )}
            {loginOk ? (
              <button type="button" className="pc-dbtn press" onClick={() => setDialog('reset-2fa')} disabled={!card.two_factor.enabled}>
                Сбросить 2FA
              </button>
            ) : null}
            {loginOk && emailOf(card) ? (
              <button type="button" className="pc-dbtn wide press" onClick={() => setDialog('password')}>
                Новый пароль для сайта
              </button>
            ) : null}
            {deleteOk && sub ? (
              <button type="button" className="pc-dbtn wide press" onClick={() => setDialog('delete-sub')}>
                Удалить подписку
              </button>
            ) : null}
            {deleteOk ? (
              <button type="button" className="pc-dbtn wide press" onClick={() => setDialog('delete')}>
                Удалить клиента
              </button>
            ) : null}
          </div>
          <p className="pc-small pc-muted pc-danger-note">
            {card.two_factor.enabled ? `2FA включена${card.two_factor.enabled_at ? ` ${dateLong(card.two_factor.enabled_at)}` : ''}` : '2FA у клиента не включена'}
          </p>
        </details>
      ) : null}

      <div role="status" className="pc-toast-zone">
        {toast ? (
          <div className="pc-toast">
            <span className="pc-toast-text">
              <b>{toast.head}</b>
              {toast.tail ?? ''}
            </span>
            {toast.undo ? (
              <button type="button" className="pc-undo press" onClick={toast.undo}>
                Отменить
              </button>
            ) : null}
          </div>
        ) : null}
      </div>

      {sheet ? (
        <div className="psheet-back" role="presentation" onClick={() => setSheet(false)}>
          <div className="psheet" role="dialog" aria-modal="true" aria-label="Ещё действия" onClick={(event) => event.stopPropagation()}>
            <div className="psheet-list">
              {sheetItems.map((item) =>
                item.href ? (
                  <a key={item.href} className="psheet-row press" href={item.href} target="_blank" rel="noreferrer" onClick={() => setSheet(false)}>
                    <Icon name={item.icon} size={21} />
                    <span className="psheet-name">{item.label}</span>
                  </a>
                ) : (
                  <button
                    key={item.key}
                    type="button"
                    className="psheet-row press"
                    onClick={() => {
                      setSheet(false);
                      setDialog(item.key);
                    }}
                  >
                    <Icon name={item.icon} size={21} />
                    <span className="psheet-name">{item.label}</span>
                  </button>
                ),
              )}
            </div>
          </div>
        </div>
      ) : null}

      {refundFor !== null ? (
        <RefundDialog
          paymentId={refundFor}
          onClose={() => setRefundFor(null)}
          onDone={(_, text) => {
            setRefundFor(null);
            show({ kind: 'info', head: text });
            void loadCard();
            setDetailsKey((k) => k + 1);
            void loadHistory();
          }}
        />
      ) : null}
      {dialog === 'message' ? (
        <MessageDialog
          clientId={clientId}
          blockedReason={blockedReason}
          onClose={() => setDialog('')}
          onSent={() => {
            setDialog('');
            show({ kind: 'info', head: 'Сообщение отправлено,', tail: ' бот доставит его в течение минуты' });
            void loadHistory();
          }}
        />
      ) : null}
      {dialog === 'discount' && discounts.view ? (
        <DiscountDialog
          clientId={clientId}
          view={discounts.view}
          botNote={blockedReason}
          onClose={() => setDialog('')}
          onDone={(next, percent) => {
            discounts.setView(next);
            setDialog('');
            show({ kind: 'info', head: `Выдана личная скидка ${percent}${NBSP}%` });
            void loadHistory();
          }}
        />
      ) : null}
      {dialog === 'tariff-block' && blocks.view ? (
        <TariffBlockDialog
          clientId={clientId}
          view={blocks.view}
          onClose={() => setDialog('')}
          onDone={(next, text) => {
            blocks.setView(next);
            setDialog('');
            show({ kind: 'info', head: text });
            void loadHistory();
          }}
        />
      ) : null}
      {dialog === 'balance' && card.balance ? (
        <BalanceDialog
          clientId={clientId}
          currency={me.currency}
          balance={card.balance}
          initial="add"
          onClose={() => setDialog('')}
          onDone={(next) => {
            setDialog('');
            setCard((prev) => (prev ? { ...prev, balance: next } : prev));
            show({ kind: 'info', head: 'Баланс изменён:', tail: ` теперь ${money(next)}` });
            void loadHistory();
          }}
        />
      ) : null}
      {dialog === 'extend' && sub ? (
        <ExtendDialog until={sub.mirror.expire_at} onExtend={(n) => extend(n)} onClose={() => setDialog('')} />
      ) : null}
      {dialog === 'remove-days' && sub ? (
        <RemoveDaysDialog until={sub.mirror.expire_at} onRemove={(n) => removeDays(n)} onClose={() => setDialog('')} />
      ) : null}
      {dialog === 'grant' || dialog === 'change' ? (
        <GrantDialog
          clientId={clientId}
          subscriptionId={dialog === 'change' && sub ? sub.id : null}
          currentTariffId={dialog === 'change' && sub ? sub.tariff_id : null}
          currentTrial={dialog === 'change' && sub?.kind === 'trial'}
          ownDevicePrice={dialog === 'change' && !!sub?.device_price}
          held={live.map((s) => ({ id: s.id, tariff_id: s.tariff_id }))}
          onClose={() => setDialog('')}
          onDone={() => {
            setDialog('');
            void waitForGrant(card);
          }}
        />
      ) : null}
      {dialog === 'limits' && sub ? (
        <LimitsDialog
          subscription={sub}
          tariff={tariff}
          trafficLimit={limitBytes}
          onClose={() => setDialog('')}
          onDone={(view) => {
            setDialog('');
            applyView(view as View);
            setDetailsKey((k) => k + 1);
            void loadHistory();
          }}
        />
      ) : null}
      {dialog === 'reissue' && sub ? (
        <ConfirmDialog
          title="Выпустить новую ссылку"
          text="Старая ссылка перестанет работать, а с ней все устройства клиента. Новую ссылку клиент получит в боте и в кабинете."
          confirm="Выпустить ссылку"
          onClose={() => setDialog('')}
          run={async () => {
            const next = await api<unknown>(`${base}/reissue-link`, { method: 'POST' });
            applyView({ subscription: sub, subscription_url: typeof next === 'string' ? next : null });
            setDialog('');
            setFullLink(false);
            setDetailsKey((k) => k + 1);
            show({ kind: 'info', head: 'Новая ссылка выпущена,', tail: ' клиент получит её в боте и в кабинете' });
            void loadHistory();
          }}
        />
      ) : null}
      {dialog === 'reissue-all' ? (
        <ReissueAllDialog
          clientId={clientId}
          silent={notifies || email ? null : LINKS_SILENT}
          onClose={() => setDialog('')}
          onChanged={() => {
            setFullLink(false);
            setDetailsKey((k) => k + 1);
            void loadHistory();
          }}
        />
      ) : null}
      {dialog === 'passwords' && sub ? (
        <ConfirmDialog
          title="Сменить только пароли"
          text={`${PASSWORDS_HEAD} ${PASSWORDS_NOTE}`}
          confirm="Сменить пароли"
          onClose={() => setDialog('')}
          run={async () => {
            const done = await api<PasswordsChanged>(`${base}/change-passwords`, { method: 'POST' });
            setDialog('');
            show({ kind: 'info', ...passwordsDone(done) });
            void loadHistory();
          }}
        />
      ) : null}
      {dialog === 'keys' && sub ? <KeysDrawer subId={sub.id} onClose={closeDialog} /> : null}
      {dialog === 'app-links' && sub ? <AppLinkSheet subId={sub.id} onClose={() => setDialog('')} /> : null}
      {dialog === 'autorenew' && sub && autoFact ? (
        <AutoRenewDialog
          subscriptionId={sub.id}
          autorenew={sub.autorenew}
          periods={details?.autorenew_periods ?? []}
          onClose={() => setDialog('')}
          onDone={(autorenew) => {
            setDialog('');
            applyView({ subscription: { ...sub, autorenew } });
            show({ kind: 'info', head: 'Автопродление сохранено' });
            void loadHistory();
          }}
        />
      ) : null}
      {dialog === 'renewal' && sub && details?.renewal ? (
        <ConfirmDialog
          title="Отменить автопродление"
          text={`${details.renewal.title} больше не будет списывать деньги.${expireAt ? ` Подписка доработает до ${dateLong(expireAt)}.` : ''} Клиент получит сообщение.`}
          confirm="Отменить автопродление"
          onClose={() => setDialog('')}
          run={async () => {
            const next = await api<Renewal | null>(`${base}/renewal-cancel`, { method: 'POST' });
            applyView({ subscription: sub, renewal: next });
            setDialog('');
            show({ kind: 'info', head: next?.status === 'cancelling' ? 'Отмена отправлена,' : 'Автопродление отменено,', tail: next?.status === 'cancelling' ? ' ждём ответа платёжной системы' : ' клиент получит сообщение' });
            void loadHistory();
          }}
        />
      ) : null}
      {dialog === 'remna-add' ? (
        <RemnaAddDialog
          clientId={clientId}
          phone
          onClose={() => setDialog('')}
          onDone={(text, subscriptionId) => {
            setDialog('');
            show({ kind: 'info', head: text });
            void loadCard().then((data) => {
              if (data && subscriptionId > 0) {
                setPicked(subscriptionId);
              }
            });
            setDetailsKey((k) => k + 1);
            void loadHistory();
          }}
        />
      ) : null}
      {dialog === 'block' ? (
        <BlockDialog
          clientId={clientId}
          onClose={() => setDialog('')}
          onDone={() => {
            setDialog('');
            show({ kind: 'info', head: 'Клиент заблокирован' });
            void loadCard();
            void loadHistory();
          }}
        />
      ) : null}
      {dialog === 'password' && emailOf(card) ? (
        <PasswordDialog clientId={clientId} email={emailOf(card)?.value ?? ''} onClose={() => setDialog('')} onIssued={() => undefined} />
      ) : null}
      {dialog === 'email' ? (
        <EmailDialog
          clientId={clientId}
          current={email}
          canMove={writable}
          clientName={name}
          onClose={() => setDialog('')}
          onDone={(text) => {
            setDialog('');
            show({ kind: 'info', head: text });
            void loadCard();
            void loadHistory();
          }}
        />
      ) : null}
      {dialog === 'telegram' ? (
        <TelegramDialog
          clientId={clientId}
          current={tg}
          hasOtherLogin={card.identities.some((i) => i.kind !== 'telegram')}
          hasEmail={!!email}
          clientName={name}
          onClose={() => setDialog('')}
          onDone={(text) => {
            setDialog('');
            show({ kind: 'info', head: text });
            void loadCard();
            void loadHistory();
          }}
        />
      ) : null}
      {dialog === 'reset-2fa' ? (
        <ConfirmDialog
          title="Сбросить 2FA"
          text="Клиент войдёт в кабинет на сайте без кода из приложения и сможет заново включить защиту в разделе «Безопасность». Все входы в кабинет на сайте закроются, мини-приложение в Telegram продолжит работать."
          confirm="Сбросить 2FA"
          onClose={() => setDialog('')}
          run={async () => {
            await api(`/api/admin/clients/${clientId}/totp/reset`, { method: 'POST', body: {} });
            setDialog('');
            show({ kind: 'info', head: '2FA сброшена,', tail: ' при следующем входе код не понадобится' });
            await loadCard();
            void loadHistory();
          }}
        />
      ) : null}
      {dialog === 'delete-sub' && sub ? (
        <ConfirmDialog
          title="Удалить подписку"
          text="Пользователь удалится в Remnawave, ссылка и все устройства перестанут работать. Вернуть подписку будет нельзя, только выдать новую. Оплаты останутся в истории."
          confirm="Удалить подписку"
          onClose={() => setDialog('')}
          run={async () => {
            await api(`${base}/delete`, { method: 'POST', body: {} });
            setDialog('');
            show({ kind: 'info', head: 'Подписка удалена' });
            await loadCard();
            void loadHistory();
          }}
        />
      ) : null}
      {dialog === 'delete' ? (
        <ConfirmDialog
          title="Удалить клиента"
          text="Удалятся пользователи всех подписок в Remnawave, вход в кабинет, история, вращения рулетки, обращения с файлами, бонусы и личные промокоды. В журнале действий сотрутся почта, Telegram ID и IP клиента. Оплаты останутся в выручке и отчётах, но без данных человека. Если человек вернётся, то придёт как новый клиент и снова сможет взять пробный период. Отменить удаление нельзя."
          confirm="Удалить клиента"
          onClose={() => setDialog('')}
          run={async () => {
            await api(`/api/admin/clients/${clientId}/delete`, { method: 'POST', body: {} });
            navigate('/admin/clients', { replace: true });
          }}
        />
      ) : null}
    </div>
  );
}
