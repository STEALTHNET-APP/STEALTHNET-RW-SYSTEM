import { count, dateLong, days, money, moneyExact, periodLabel, timeHM, traffic, type Money } from '../../lib/format';
import { START_VIA_TEXT, startMark, startVia } from '../../lib/utmTags';
import { personTitle, referralCode, referralHistory } from './referralModel';
import type { Amount, HistoryItem, HistorySubscription, OrderBrief, Person, ReferralCredit } from './types';

export type HistoryLine = { key: string; when: string; what: string; sub: string; note: string; sum: string; refund?: number; from?: HistoryFrom };

export type HistoryFrom = { clientId: number; name: string; payment: number; date: string };

export type HistoryWho = { clientId: number; referrer: Person | null; referrerManual?: boolean };

function startOfDay(date: Date): number {
  return new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
}

export function historyWhen(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) {
    return '';
  }
  const diff = Math.round((startOfDay(new Date()) - startOfDay(date)) / 86_400_000);
  if (diff === 0) {
    return `Сегодня, ${timeHM(iso)}`;
  }
  if (diff === 1) {
    return `Вчера, ${timeHM(iso)}`;
  }
  return dateLong(iso);
}

export function amountText(amount: Amount): string {
  if (amount.currency === 'XTR') {
    return count(amount.minor, 'звезда', 'звезды', 'звёзд');
  }
  return money({ minor: amount.minor, currency: amount.currency });
}

const PROVIDER_TITLES: Record<string, string> = { lava: 'Lava.top', platega: 'Platega', antilopay: 'Antilopay' };
const CRYPTO = new Set(['cryptopay', 'heleket', 'hotpay']);
const CARD = new Set(['bank_card', 'card']);

export function lowerFirst(text: string): string {
  if (text.length > 1 && text.charAt(1) !== text.charAt(1).toLowerCase()) {
    return text;
  }
  return text.charAt(0).toLowerCase() + text.slice(1);
}

const PROVIDER_NAMES: Record<string, string> = { onepayment: '1Payment', cardlink: 'Cardlink', anore: 'Anore' };

export function tillNote(till: number | undefined): string {
  return !till || till < 2 ? '' : till === 2 ? ', вторая касса' : `, касса №${till}`;
}

export function methodText(provider: string, method: string | null, till?: number): string {
  return `${methodName(provider, method)}${tillNote(till)}`;
}

function methodName(provider: string, method: string | null): string {
  const m = (method ?? '').toLowerCase();
  if (provider === 'balance') {
    return 'С баланса';
  }
  if (m === 'autorenew') {
    return 'Автопродление с карты';
  }
  if (provider === 'stars') {
    return 'Звёзды Telegram';
  }
  if (provider === 'gram') {
    return 'GRAM';
  }
  if (provider === 'nano') {
    return 'Nano (XNO)';
  }
  if (CRYPTO.has(provider)) {
    return method ? `Криптовалюта, ${method.toUpperCase()}` : 'Криптовалюта';
  }
  if (m === 'sbp') {
    return 'СБП';
  }
  if (CARD.has(m)) {
    return 'Карта';
  }
  if (m === 'yoo_money' || m === 'yoomoney' || provider === 'yoomoney') {
    return 'ЮMoney';
  }
  if (m === 'sberbank' || m === 'sber_pay') {
    return 'SberPay';
  }
  if (provider === 'cloudpayments' || provider === 'lava' || provider === 'overpay') {
    return 'Карта';
  }
  return method ?? PROVIDER_NAMES[provider] ?? provider;
}

export function promoLine(order: OrderBrief | null, amount: Amount): string | null {
  const promo = order?.promo;
  if (!promo) {
    return null;
  }
  const starry = amount.currency === 'XTR' && promo.stars;
  const cut = starry ? amountText({ minor: starry.discount, currency: 'XTR' }) : money(promo.discount);
  const full = starry ? amountText({ minor: starry.full, currency: 'XTR' }) : money(promo.full);
  return `Промокод ${promo.code}, скидка ${cut} из ${full}`;
}

function period(order: OrderBrief): string {
  return periodLabel(order.days) ?? '';
}

function trialName(order: OrderBrief): string {
  const variant = order.tariff_name && order.tariff_name !== 'Пробный период' ? ` «${order.tariff_name}»` : '';
  return `Пробный период${variant}`;
}

export function bought(order: OrderBrief | null): string {
  if (!order) {
    return 'Оплата заказа';
  }
  const name = order.tariff_name ? `«${order.tariff_name}»` : 'подписки';
  const span = period(order);
  switch (order.kind) {
    case 'top_up':
      return 'Пополнение баланса';
    case 'change':
      return order.tariff_name ? `Переход на «${order.tariff_name}»` : 'Смена тарифа';
    case 'module':
      return order.label ? `Оплата: ${order.label}` : 'Оплата дополнения';
    case 'trial':
      return trialName(order);
    default:
      return span ? `Оплата ${name} на ${span}` : `Оплата ${name}`;
  }
}

function actorNote(item: Extract<HistoryItem, { type: 'audit' }>): string {
  if (item.module) {
    const label = str(item.details?.label);
    return label ? `Модуль «${item.module}»: ${label}` : `Модуль «${item.module}»`;
  }
  if (item.actor_kind === 'admin') {
    return item.actor_email ?? 'Администратор';
  }
  if (item.actor_kind === 'client') {
    return 'Сам клиент';
  }
  return 'Автоматически';
}

function num(value: unknown): number | null {
  return typeof value === 'number' && Number.isFinite(value) ? value : null;
}

function str(value: unknown): string | null {
  return typeof value === 'string' && value.trim() ? value.trim() : null;
}

function movedTail(details: Record<string, unknown>): string | null {
  const closed = num(details.closed_client);
  if (closed) {
    return `пустой аккаунт №${closed} закрыт`;
  }
  return details.password_moved === true ? 'пароль перенесён' : null;
}

function cut(text: string, max = 90): string {
  return text.length > max ? `${text.slice(0, max - 1)}…` : text;
}

const AUDIT_TEXT: Record<string, string> = {
  'client.note': 'Изменена заметка',
  'client.unblock': 'Разблокировка',
  'client.telegram_login_confirmed': 'Вход в кабинет через Telegram',
  'client.telegram_bonus': 'Начислен бонус за привязку Telegram',
  'client.totp_enabled': 'Включена 2FA',
  'client.totp_disabled': 'Выключена 2FA',
  'client.totp_reset': 'Сброшена 2FA',
  'client.password_issued': 'Выдан новый пароль для сайта',
  'client.password_reset': 'Пароль восстановлен по коду из письма',
  'client.password_changed': 'Пароль изменён в кабинете',
  'guest_buy.email': 'Изменена почта покупки без регистрации',
  'guest_buy.join': 'Покупка без регистрации добавлена в кабинет',
  'guest_buy.resend': 'Письмо с ключом отправлено ещё раз',
  'client.access_code_login': 'Вход по коду доступа со старого сайта',
  'client.access_code_spent': 'Код доступа со старого сайта больше не действует',
  'subscription.reset_traffic': 'Сброшен трафик',
  'subscription.reissue_link': 'Выпущена новая ссылка подписки',
  'subscription.disconnect_all_devices': 'Отключены все устройства',
  'subscription.disconnect_device': 'Отключено устройство',
  'subscription.change_passwords': 'Сменены пароли подключения',
  'subscription.change_limits': 'Изменены лимиты',
  'subscription.block_access': 'Доступ к подписке закрыт',
  'subscription.restore_access': 'Доступ к подписке открыт',
  'subscription.release_devices': 'Освобождены места для устройств',
  'subscription.blocked_delivery': 'Выдача остановлена: клиент заблокирован',
  'subscription.traffic_restricted': 'Подписка ограничена за превышение трафика',
  'subscription.traffic_lifted': 'Ограничение по трафику снято',
  'subscription.torrents_off': 'Подписка выключена за торренты',
  'subscription.torrents_on': 'Подписка снова включена после торрентов',
  'torrents.unblocked': 'Снята блокировка адреса за торренты',
  'torrents.lifted': 'Подписка, выключенная за торренты, включена вручную',
  'subscription.device_off': 'Подписка выключена за устройство из списка блокировок',
  'subscription.device_on': 'Подписка снова включена: устройство убрано из списка блокировок',
  'subscription.device_removed': 'Убрано докупленное устройство',
  'subscription.sharing_off': 'Подписка выключена за шаринг',
  'subscription.sharing_on': 'Подписка снова включена после шаринга',
  'subscription.quota_cut': 'Снят сквад: израсходована квота на серверы',
  'subscription.quota_returned': 'Сквад после квоты на серверы возвращён',
  'subscription.grace_squads_restored': 'Возвращены сквады, которые были до отсрочки',
  'subscription.grace_exhausted': 'Отсрочка закончилась раньше: израсходован лимит трафика',
  'payment.mark_paid': 'Платёж отмечен оплаченным вручную',
  'payment.cancel': 'Неоплаченный счёт отменён вручную',
  'payment.client_cancel': 'Клиент отменил неоплаченный счёт',
  'payment.refund': 'Оформлен возврат',
  'payment.refund_requested': 'Запрошен возврат',
  'payment.refund_confirmed': 'Возврат подтверждён',
  'payment.refund_confirmed_manually': 'Возврат подтверждён вручную',
  'payment.refund_declined': 'Возврат отклонён',
  'payment.refund_canceled': 'Возврат отменён',
  'payment.refund_outside': 'Возврат отмечен как сделанный вне панели',
  'payment.underpaid_credited': 'Оплата пришла не полностью, полученное зачислено на баланс',
  'payment.underpaid_review': 'Оплата пришла не полностью, деньги ждут ручного зачисления',
  'payment.overpaid_credited': 'Излишек оплаты зачислен на баланс',
  'payment.overpaid_review': 'Излишек оплаты ждёт ручного зачисления',
  'payment.saved_method_revoked': 'Клиент отозвал автосписание, сохранённая карта снята',
  'payment.saved_method_unlinked': 'Клиент отвязал сохранённый способ оплаты в кабинете',
  'order.redeliver': 'Заказ выдан повторно',
  'order.mark_fulfilled': 'Заказ отмечен выданным',
  'order.recalculate': 'Заказ пересчитан',
  'order.cancel': 'Выдача по промокоду отменена, код можно ввести снова',
  'order.review': 'Заказ отправлен на проверку',
  'order.replaced': 'Счёт отменён: скидка перешла в новый счёт',
  'client.discount_again': 'Личная скидка использована сверх числа оплат',
  'order.attached': 'Оплата зачтена в текущую подписку: у клиента может быть только одна',
};

const SOURCE_TEXT: Record<string, string> = {
  bot: 'Регистрация через бота',
  miniapp: 'Регистрация через мини-приложение',
  web: 'Регистрация в кабинете',
  admin: 'Создан администратором',
  import: 'Перенос из прежней панели',
  migration: 'Перенос из прежней панели',
};

function personText(person: Person): string {
  if (person.telegram_username) {
    return `@${person.telegram_username}`;
  }
  return person.name ?? `клиент ${person.client_id}`;
}

const CREDIT_TEXT: Record<number, string> = {
  2: 'Начислено за друга приглашённого, второй уровень',
  3: 'Начислено за друга друзей, третий уровень',
};

function referralCredit(credit: ReferralCredit): Pick<HistoryLine, 'what' | 'note' | 'from'> {
  return {
    what: CREDIT_TEXT[credit.level] ?? 'Начислено за приглашённого друга',
    note: `${bought(credit.order)}, ${amountText(credit.payment.amount)} · ${credit.percent}% на реферальный баланс`,
    from: {
      clientId: credit.client.client_id,
      name: personTitle(credit.client),
      payment: credit.payment.number,
      date: credit.paid_at ? dateLong(credit.paid_at) : '',
    },
  };
}

const BULK_BALANCE: Record<string, string> = {
  'client.balance_credited': 'Начислено на баланс, операция по нескольким клиентам',
  'client.balance_debited': 'Списано с баланса, операция по нескольким клиентам',
  'client.balance_credit_undone': 'Начисление на баланс отменено',
  'client.balance_debit_undone': 'Списание с баланса отменено',
};

function subscriptionText(sub: HistorySubscription): string {
  const trial = sub.kind === 'trial';
  const named = sub.tariff_name && !(trial && sub.tariff_name === 'Пробный период') ? `«${sub.tariff_name}»` : null;
  const known = named ?? (trial || sub.number ? null : (sub.username ?? null));
  if (!known && !trial && !sub.number) {
    return '';
  }
  const head = [trial ? 'Пробная подписка' : 'Подписка', sub.number ? String(sub.number) : null, known].filter(Boolean).join(' ');
  return [head, sub.client_name ? `у клиента «${sub.client_name}»` : null, sub.closed ? 'завершена' : null].filter(Boolean).join(', ');
}

function lineSubscription(item: HistoryItem): string {
  const sub = item.subscription;
  if (!sub) {
    return '';
  }
  if ((item.type === 'payment' || item.type === 'order') && (item.order?.tariff_name || item.order?.kind === 'trial')) {
    return sub.number ? `Подписка ${sub.number}` : '';
  }
  const ended = item.type === 'audit' && item.action === 'subscription.ended';
  return subscriptionText(ended ? { ...sub, closed: false } : sub);
}

export function historyLine(item: HistoryItem, index: number, who: HistoryWho): HistoryLine {
  return { ...describe(item, index, who), sub: lineSubscription(item) };
}

function describe(item: HistoryItem, index: number, who: HistoryWho): Omit<HistoryLine, 'sub'> {
  const base = { key: `${item.type}-${item.at}-${index}`, when: historyWhen(item.at) };
  switch (item.type) {
    case 'payment': {
      const { payment, order } = item;
      const what = bought(order);
      const paidBy = methodText(payment.provider, payment.method, payment.till);
      const code = promoLine(order, payment.amount);
      const via = code ? `${paidBy}. ${code}` : paidBy;
      const sum = amountText(payment.amount);
      if (item.review !== undefined && item.review !== null) {
        const why = str(item.review);
        return { ...base, what: 'Списание с карты ждёт ручной проверки', note: why ? `${via}: ${cut(why, 200)}` : via, sum };
      }
      if (payment.status === 'failed') {
        const reason = str(item.failure_reason);
        return { ...base, what: 'Оплата не прошла', note: reason ? `${what}, ${via}. ${cut(reason, 240)}` : `${what}, ${via}`, sum: '' };
      }
      if (payment.status === 'refunded') {
        return { ...base, what, note: `${paidBy}, деньги вернули${code ? `. ${code}` : ''}`, sum };
      }
      if (payment.status === 'partially_refunded') {
        return { ...base, what, note: `${paidBy}, часть денег вернули${code ? `. ${code}` : ''}`, sum, refund: payment.number };
      }
      if (payment.status === 'paid') {
        return { ...base, what, note: via, sum, refund: payment.number };
      }
      return { ...base, what, note: via, sum };
    }
    case 'order': {
      const { order } = item;
      if (order.kind === 'trial') {
        return { ...base, what: order.days ? `${trialName(order)} на ${days(order.days)}` : trialName(order), note: '', sum: '' };
      }
      const name = order.tariff_name ? `«${order.tariff_name}»` : 'подписка';
      const span = period(order);
      if (order.kind === 'admin_grant') {
        const granted = span ? `Выдана ${name} на ${span}` : `Выдана ${name}`;
        const volume = order.traffic_limit_bytes ? ` · ${traffic(order.traffic_limit_bytes)}` : '';
        return { ...base, what: `${granted}${volume}`, note: 'Без оплаты, администратор', sum: '' };
      }
      if (order.kind === 'module_grant') {
        return { ...base, what: order.label ?? (span ? `${name} на ${span}` : name), note: 'Без оплаты', sum: '' };
      }
      return { ...base, what: span ? `${name} на ${span}` : name, note: 'Без оплаты', sum: '' };
    }
    case 'event': {
      const event = item.event;
      switch (item.kind) {
        case 'client_registered': {
          const source = SOURCE_TEXT[String(event.source)] ?? 'Регистрация';
          const inviter = who.referrer && !who.referrerManual ? who.referrer : null;
          const code = referralCode(event.start_param);
          if (inviter || code) {
            return { ...base, what: `${source} по приглашению`, note: inviter ? `Приглашение от ${personText(inviter)}` : `Код приглашения ${code}`, sum: '' };
          }
          const mark = startMark(event.start_param);
          const via = startVia(event.start_param);
          return { ...base, what: source, note: mark ? `Метка «${cut(mark, 40)}»` : via ? START_VIA_TEXT[via] : '', sum: '' };
        }
        case 'subscription_status_changed':
          return { ...base, what: event.to === 'limited' ? 'Закончился трафик' : 'Подписка истекла', note: '', sum: '' };
        case 'ticket_opened':
          return { ...base, what: 'Обращение в поддержку', note: item.ticket?.subject ? `«${cut(item.ticket.subject)}»` : '', sum: '' };
        case 'ticket_answered':
          return { ...base, what: 'Поддержка ответила', note: item.ticket?.subject ? `«${cut(item.ticket.subject)}»` : '', sum: '' };
        case 'balance_changed': {
          const delta = event.delta as Money | undefined;
          const plus = (delta?.minor ?? 0) >= 0;
          const kind = String(event.kind);
          if (kind === 'referral_transfer_out' || kind === 'referral_transfer_in') {
            return { ...base, what: 'Перевод на основной баланс', note: 'С реферального баланса', sum: delta ? money({ ...delta, minor: Math.abs(delta.minor) }) : '' };
          }
          if (kind === 'main_to_referral_out' || kind === 'main_to_referral_in') {
            return { ...base, what: 'Перевод на реферальный баланс', note: 'С основного баланса', sum: delta ? money({ ...delta, minor: Math.abs(delta.minor) }) : '' };
          }
          const exact = kind.startsWith('topup_bonus') || kind === 'email_bonus' || kind === 'channel_bonus' || kind === 'telegram_bonus' || kind.startsWith('referral_welcome');
          const sum = delta ? `${plus ? '+' : ''}${exact ? moneyExact(delta) : money(delta)}` : '';
          if (kind === 'referral_credit' && item.referral) {
            return { ...base, ...referralCredit(item.referral), sum };
          }
          const what =
            kind === 'admin_adjust'
              ? plus
                ? 'Баланс пополнен администратором'
                : 'Списание с баланса администратором'
              : kind === 'referral_credit'
                ? 'Начислено за приглашённого друга'
                : kind === 'refund'
                  ? 'Возврат на баланс'
                  : kind === 'topup_bonus'
                    ? 'Бонус за пополнение'
                    : kind === 'topup_bonus_reversal'
                      ? 'Бонус за пополнение снят'
                      : kind === 'email_bonus'
                        ? 'Бонус за привязку почты'
                        : kind === 'channel_bonus'
                          ? 'Бонус за подписку на канал'
                          : kind === 'telegram_bonus'
                            ? 'Бонус за привязку Telegram'
                            : kind === 'referral_welcome'
                              ? 'Бонус за приглашение'
                              : kind === 'referral_welcome_reversal'
                                ? 'Бонус за приглашение снят'
                                : 'Изменение баланса';
          return { ...base, what, note: event.wallet === 'referral' ? 'Реферальный баланс' : '', sum };
        }
        default:
          return { ...base, what: item.kind, note: '', sum: '' };
      }
    }
    case 'audit': {
      const details = item.details ?? {};
      const actor = actorNote(item);
      const referral = referralHistory(item, who.clientId, actor);
      if (referral) {
        return { ...base, ...referral, sum: '' };
      }
      switch (item.action) {
        case 'client.receipt_email': {
          const email = str(details.email);
          return { ...base, what: details.changed === true ? 'Изменена почта для чеков' : 'Указана почта для чеков', note: email ? `${email}${actor ? ` · ${actor}` : ''}` : actor, sum: '' };
        }
        case 'subscription.add_days': {
          const n = num(details.days);
          const reason = str(details.reason);
          const source = reason ? `${reason.charAt(0).toUpperCase()}${reason.slice(1)}` : null;
          const note = source ? (item.actor_kind === 'system' ? source : `${source} · ${actor}`) : actor;
          return { ...base, what: n ? `Добавлено ${days(n)}` : 'Добавлены дни', note, sum: '' };
        }
        case 'subscription.renewal_started':
        case 'subscription.renewal_adopted':
        case 'subscription.renewal_cancel_requested':
        case 'subscription.renewal_cancelled':
        case 'subscription.renewal_failed':
        case 'subscription.renewal_charge_found':
        case 'subscription.renewal_charge_confirmed':
        case 'subscription.renewal_past_due': {
          const code = str(details.provider);
          const provider = code ? (PROVIDER_TITLES[code] ?? code) : 'платёжную систему';
          const source = str(details.source);
          const sources: Record<string, string> = {
            client: 'отменил клиент',
            operator: 'отменил оператор',
            provider: `отменено в ${provider}`,
            refund: 'отменено возвратом',
            tariff: 'отменено при смене тарифа',
            block: 'отменено при блокировке клиента',
            chargeback: 'отменено после чарджбэка',
            gone: 'подписки в панели уже нет',
            past_due: 'списание так и не прошло',
          };
          const what: Record<string, string> = {
            'subscription.renewal_started': `Оформлено автопродление через ${provider}`,
            'subscription.renewal_adopted': `Договор ${provider} из старой панели стал автопродлением подписки`,
            'subscription.renewal_cancel_requested': `Отправлена отмена автопродления в ${provider}`,
            'subscription.renewal_cancelled': `Автопродление через ${provider} отменено`,
            'subscription.renewal_failed': `${provider} не смогла списать за продление, автопродление закрыто`,
            'subscription.renewal_charge_found': `Сверка с ${provider} нашла продление без уведомления`,
            'subscription.renewal_charge_confirmed': `${provider} прислала уведомление о списании, которое нашла сверка`,
            'subscription.renewal_past_due': `${provider} не смогла списать за продление, ждём до конца срока`,
          };
          const note = source && sources[source] ? sources[source] : actor;
          return { ...base, what: what[item.action] ?? item.action, note, sum: '' };
        }
        case 'ext_module.reward': {
          const code = str(details.code);
          const percent = num(details.percent);
          const what =
            details.kind === 'discount' && percent
              ? `Личная скидка ${percent}% на одну оплату`
              : code && percent
                ? `Личный промокод ${code} на скидку ${percent}%`
                : 'Награда от модуля';
          return { ...base, what, note: actor, sum: '' };
        }
        case 'subscription.autorenew_stopped': {
          const note = details.reason === 'chargeback' ? 'После чарджбэка' : item.actor_kind === 'admin' ? `${actor}: возврат денег` : 'При возврате денег';
          return { ...base, what: 'Автопродление выключено', note, sum: '' };
        }
        case 'subscription.autorenew_period': {
          const enabled = details.enabled === true;
          const switched = enabled !== (details.was_enabled === true);
          const pinned = details.pinned === true;
          const to = str(details.to);
          const from = str(details.from);
          const notes = [
            actor,
            to && to !== from ? (from ? `срок ${to}, было ${from}` : `срок ${to}`) : null,
            pinned !== (details.was_pinned === true) ? (pinned ? 'срок закреплён' : 'закрепление снято') : null,
          ];
          return { ...base, what: switched ? (enabled ? 'Автопродление включено' : 'Автопродление выключено') : 'Автопродление изменено', note: notes.filter(Boolean).join(', '), sum: '' };
        }
        case 'subscription.ended': {
          const n = num(details.ended_after_days);
          return { ...base, what: n ? `Подписка завершена: ${days(n)} без продления` : 'Подписка завершена', note: actor, sum: '' };
        }
        case 'subscription.remove_days': {
          const n = num(details.days);
          return { ...base, what: n ? `Убрано ${days(n)}` : 'Убраны дни', note: actor, sum: '' };
        }
        case 'subscription.add_days_undone': {
          const n = num(details.days);
          return { ...base, what: n ? `Отменено добавление ${days(n)}` : 'Отменено добавление дней', note: actor, sum: '' };
        }
        case 'subscription.grace': {
          const n = num(details.days);
          const note = str(details.squad)
            ? 'на время отсрочки только Telegram и оплата, дни войдут в следующее продление'
            : 'дни войдут в следующее продление';
          return { ...base, what: n ? `Отсрочка после окончания: ${days(n)}` : 'Отсрочка после окончания', note, sum: '' };
        }
        case 'subscription.grace_exhausted': {
          const limit = num(details.limit_bytes);
          return { ...base, what: AUDIT_TEXT[item.action] ?? '', note: limit ? `лимит на отсрочку ${traffic(limit)}` : '', sum: '' };
        }
        case 'client.block': {
          const reason = str(details.reason);
          return { ...base, what: 'Блокировка', note: reason ? `${actor}: ${cut(reason, 70)}` : actor, sum: '' };
        }
        case 'payment.autorenew_unclear':
        case 'payment.autorenew_blocked': {
          const reason = str(details.reason);
          const what = item.action === 'payment.autorenew_unclear' ? 'Исход списания с карты неизвестен' : 'Списание с карты у заблокированного клиента';
          return { ...base, what, note: reason ? cut(reason, 160) : actor, sum: '' };
        }
        case 'order.redeliver': {
          const what = details.recalculated === true ? 'Заказ пересчитан и выдан повторно' : 'Заказ выдан повторно';
          const reason = str(details.reason);
          return { ...base, what, note: reason ? `${actor}: ${cut(reason, 70)}` : actor, sum: '' };
        }
        case 'client.email_changed': {
          const email = str(details.email);
          const previous = str(details.previous);
          const added = details.confirmed === true ? `Почта ${email} подтверждена` : `Добавлена почта ${email}`;
          const what = email ? (previous ? `Почта изменена на ${email}` : added) : 'Почта изменена';
          return { ...base, what, note: previous ? `${actor}, прежняя ${previous}` : actor, sum: '' };
        }
        case 'client.email_linked': {
          const email = str(details.email);
          const previous = str(details.previous);
          const what = email ? `Указана почта ${email} без кода` : 'Почта указана без кода';
          return { ...base, what, note: previous ? `${actor}, прежняя ${previous}` : actor, sum: '' };
        }
        case 'subscription.change_limits': {
          const before = num(details.hwid_limit_before);
          const after = num(details.hwid_limit);
          const devices = before !== null && after !== null && before !== after ? `устройств было ${before}, стало ${after}` : null;
          return { ...base, what: 'Изменены лимиты', note: devices ? `${actor}: ${devices}` : actor, sum: '' };
        }
        case 'client.email_set': {
          const email = str(details.email);
          const previous = str(details.previous);
          const from = num(details.from_client);
          const what = from
            ? `Почта ${email ?? ''} перенесена от клиента №${from}`
            : email
              ? previous
                ? `Почта изменена администратором на ${email}`
                : `Почта ${email} указана администратором`
              : 'Почта изменена администратором';
          return { ...base, what, note: [actor, previous ? `прежняя ${previous}` : null, movedTail(details)].filter(Boolean).join(', '), sum: '' };
        }
        case 'client.email_removed': {
          const email = str(details.email);
          return { ...base, what: email ? `Почта ${email} отвязана администратором` : 'Почта отвязана администратором', note: actor, sum: '' };
        }
        case 'client.email_moved': {
          const to = num(details.to_client);
          return { ...base, what: `Почта ${str(details.email) ?? ''} перенесена к клиенту №${to ?? '?'}`, note: actor, sum: '' };
        }
        case 'client.telegram_set': {
          const telegram = str(details.username) ? `@${str(details.username)}` : str(details.telegram_id);
          const before = str(details.telegram_id_before);
          const from = num(details.from_client);
          const what = from
            ? `Telegram ${telegram ?? ''} перенесён от клиента №${from}`
            : before
              ? `Telegram изменён администратором на ${telegram ?? ''}`
              : `Telegram ${telegram ?? ''} указан администратором`;
          return { ...base, what, note: [actor, before ? `прежний ${before}` : null, movedTail(details)].filter(Boolean).join(', '), sum: '' };
        }
        case 'client.telegram_removed': {
          const telegram = str(details.username) ? `@${str(details.username)}` : str(details.telegram_id);
          return { ...base, what: `Telegram ${telegram ?? ''} отвязан администратором`, note: actor, sum: '' };
        }
        case 'client.telegram_moved': {
          const telegram = str(details.username) ? `@${str(details.username)}` : str(details.telegram_id);
          const to = num(details.to_client);
          return { ...base, what: `Telegram ${telegram ?? ''} перенесён к клиенту №${to ?? '?'}`, note: actor, sum: '' };
        }
        case 'subscription.remna_linked': {
          const name = str(details.remna_username);
          return { ...base, what: name ? `Подписка привязана к пользователю Remnawave ${name}` : 'Подписка привязана к пользователю Remnawave', note: actor, sum: '' };
        }
        case 'subscription.remna_added': {
          const name = str(details.remna_username);
          return { ...base, what: name ? `Добавлена подписка из Remnawave ${name}` : 'Добавлена подписка из Remnawave', note: actor, sum: '' };
        }
        case 'client.message': {
          const text = str(details.text);
          return { ...base, what: 'Отправлено сообщение в бот', note: text ? `${actor}: «${cut(text, 70)}»` : actor, sum: '' };
        }
        case 'client.channel_bonus': {
          const chat = str(details.chat);
          return { ...base, what: chat ? `Подтверждена подписка на канал ${chat}` : 'Подтверждена подписка на канал', note: actor, sum: '' };
        }
        case 'client.referral_credited':
        case 'client.referral_debited': {
          const amount = details.amount as Money | undefined;
          const reason = str(details.reason);
          const plus = item.action === 'client.referral_credited';
          const minor = amount && typeof amount.minor === 'number' ? Math.abs(amount.minor) : null;
          const sum = amount && minor !== null ? `${plus ? '+' : ''}${moneyExact({ ...amount, minor: plus ? minor : -minor })}` : '';
          return { ...base, what: plus ? 'Начислено на реферальный баланс' : 'Списано с реферального баланса', note: reason ? `${actor}: «${cut(reason, 70)}»` : actor, sum };
        }
        case 'client.referral_from_main': {
          const amount = details.amount as Money | undefined;
          const reason = str(details.reason);
          const sum = amount && typeof amount.minor === 'number' ? moneyExact({ ...amount, minor: Math.abs(amount.minor) }) : '';
          return { ...base, what: 'Переведено с основного баланса на реферальный', note: reason ? `${actor}: «${cut(reason, 70)}»` : actor, sum };
        }
        case 'client.balance_credited':
        case 'client.balance_debited':
        case 'client.balance_credit_undone':
        case 'client.balance_debit_undone': {
          const amount = details.amount as Money | undefined;
          const reason = str(details.reason);
          const plus = item.action === 'client.balance_credited' || item.action === 'client.balance_debit_undone';
          const minor = amount && typeof amount.minor === 'number' ? Math.abs(amount.minor) : null;
          const sum = amount && minor !== null ? `${plus ? '+' : ''}${moneyExact({ ...amount, minor: plus ? minor : -minor })}` : '';
          return { ...base, what: BULK_BALANCE[item.action] ?? '', note: reason ? `${actor}: «${cut(reason, 70)}»` : actor, sum };
        }
        case 'client.referral_percent': {
          const to = num(details.to);
          const before = num(details.from);
          const was = before === null ? 'был общий' : `было ${before}%`;
          return { ...base, what: to === null ? 'Реферальный процент снова общий' : `Личный реферальный процент ${to}%`, note: `${actor}: ${was}`, sum: '' };
        }
        case 'client.referral_invited_view': {
          const seen: Record<string, string> = { none: 'ничего нового', summary: 'сводка', list: 'сводка и список' };
          const now = str(details.view) ?? '';
          const before = str(details.view_before) ?? '';
          return { ...base, what: `Что видит о приглашённых: ${seen[now] ?? 'как у всех'}`, note: `${actor}: было «${seen[before] ?? 'как у всех'}»`, sum: '' };
        }
        case 'client.referral_friends': {
          const to = str(details.to);
          const before = str(details.from);
          const touched = (num(details.granted) ?? 0) + (num(details.changed) ?? 0) + (num(details.revoked) ?? 0);
          const applied = details.invited === true ? `, изменено у приглашённых: ${touched}` : '';
          return { ...base, what: to === null ? 'Скидка приглашённым убрана' : `Скидка приглашённым ${to}`, note: `${actor}: ${before === null ? 'скидки не было' : `было ${before}`}${applied}`, sum: '' };
        }
        case 'client.discount_granted':
        case 'client.discount_revoked': {
          const percent = num(details.percent);
          const size = percent === null ? '' : ` ${percent}\u00a0%`;
          const reason = str(details.reason);
          const until = /^\d{2}\.\d{2}\.\d{4}/.exec(str(details.ends_at) ?? '')?.[0];
          const names = Array.isArray(details.tariffs) ? details.tariffs.filter((name): name is string => typeof name === 'string') : [];
          const terms = [
            details.once === true ? 'на одну оплату' : num(details.payments) ? `на ${count(num(details.payments) ?? 0, 'оплату', 'оплаты', 'оплат')}` : 'на все оплаты',
            until ? `до ${until}` : null,
            names.length ? `${names.length === 1 ? 'тариф' : 'тарифы'} ${names.join(', ')}` : null,
          ].filter(Boolean);
          const kind = details.invitation === true ? 'скидка по приглашению' : 'личная скидка';
          const what = item.action === 'client.discount_granted' ? `Выдана ${kind}${size}` : `Отозвана ${kind}${size}`;
          return { ...base, what: `${what}, ${terms.join(', ')}`, note: reason ? `${actor}: «${cut(reason, 70)}»` : actor, sum: '' };
        }
        case 'client.tariff_blocked':
        case 'client.tariff_unblocked': {
          const name = str(details.tariff);
          const reason = str(details.reason);
          const what = item.action === 'client.tariff_blocked' ? 'Запрещён тариф' : 'Снят запрет с тарифа';
          return { ...base, what: name ? `${what} «${name}»` : what, note: reason ? `${actor}: «${cut(reason, 70)}»` : actor, sum: '' };
        }
        case 'subscription.device_price': {
          const before = str(details.before);
          const after = str(details.after);
          return { ...base, what: `Цена доп. устройства: ${after ?? 'изменена'}`, note: before ? `${actor}, было ${before}` : actor, sum: '' };
        }
        case 'client.email_bonus': {
          const email = str(details.email);
          return { ...base, what: email ? `Начислен бонус за привязку почты ${email}` : 'Начислен бонус за привязку почты', note: actor, sum: '' };
        }
        case 'referral.reward': {
          const n = num(details.days);
          const friend = num(details.referral_id);
          const gift = [str(details.plan), n ? days(n) : null].filter(Boolean).join(', ');
          return { ...base, what: gift ? `Подарок за друга: ${gift}` : 'Подарок за друга', note: friend ? `${actor}, за клиента №${friend}` : actor, sum: '' };
        }
        case 'referral.reward_retry': {
          const friend = num(details.referral_id);
          return { ...base, what: 'Повторена выдача подарка за друга', note: friend ? `${actor}, за клиента №${friend}` : actor, sum: '' };
        }
        default:
          return { ...base, what: AUDIT_TEXT[item.action] ?? item.title ?? `Действие: ${item.action}`, note: actor, sum: '' };
      }
    }
  }
}

export function eventsCount(total: number): string {
  return count(total, 'событие', 'события', 'событий');
}
