import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Link, useNavigate, useParams } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { Icon } from '../../lib/icons';
import { usePhone } from '../../lib/media';
import { plural, timeHM } from '../../lib/format';
import { PhoneHeader } from '../phone';
import { useSession } from '../session';
import { BotWarning } from './List';
import {
  MessageFields,
  TestFields,
  checkMessage,
  messageFrom,
  subjectOf,
  toDraft,
  toSpec,
  type ButtonDraft,
  type MessageCheck,
  type MessageValue,
  type Note,
} from './Message';
import { ChannelPreview } from './Preview';
import { RuleSalesSection } from './SalesView';
import { RuleSiteFields } from './Site';
import { ruleSiteBody, ruleSiteFrom, ruleSiteOk, type RuleSiteDraft } from './siteShow';
import { CatchUpChoice, CatchUpState } from './CatchUp';
import { pace } from './pace';
import {
  firstSum,
  hasTariff,
  lastDay,
  promoBody,
  readSum,
  placeProblem,
  subjectSample,
  sumText,
  tariffProblem,
  tariffSubject,
  tariffText,
  textSample,
  swapLine,
  withLine,
  type Offer,
  type Shape,
  type RulePromo,
} from './promo';
import { AWAITING } from './remote';
import { FilterBar } from '../clients/Conditions';
import { EMPTY, conditionsJson, fromAudience, type Conditions, type Kind } from '../clients/filters';
import {
  AUTO_ROOT,
  BASE,
  TRIGGER_HINTS,
  TRIGGER_WHEN,
  addresses,
  at,
  clients,
  count,
  failText,
  hasBot,
  hasEmail,
  timing,
  unitWord,
  withoutSurveys,
  type AutoReach,
  type Channel,
  type Earlier,
  type Localized,
  type Options,
  type Rule,
  type Trigger,
  type Unit,
} from './model';
import '../form.css';
import './broadcast.css';

type Failure = { text: string; disabled: boolean };

function failure(err: unknown, fallback: string): Failure {
  return {
    text: failText(err, fallback),
    disabled: err instanceof ApiError && err.code === 'module.disabled',
  };
}

export function RuleDetail() {
  const { id = 'new' } = useParams();
  const navigate = useNavigate();
  const phone = usePhone();
  const [options, setOptions] = useState<Options | null>(null);
  const [current, setCurrent] = useState<Rule | null>(null);
  const [version, setVersion] = useState(0);
  const [loading, setLoading] = useState(id !== 'new');
  const [error, setError] = useState<Failure | null>(null);
  const latest = useRef<Rule | null>(null);
  latest.current = current;

  useEffect(() => {
    api<Options>(`${BASE}/options`)
      .then(setOptions)
      .catch((err) => setError(failure(err, 'Раздел не загрузился')));
  }, []);

  useEffect(() => {
    if (id === 'new') {
      setCurrent(null);
      setVersion((v) => v + 1);
      setLoading(false);
      return;
    }
    if (latest.current && String(latest.current.id) === id) {
      setLoading(false);
      return;
    }
    let alive = true;
    setLoading(true);
    api<Rule>(`${BASE}/auto/${encodeURIComponent(id)}`)
      .then((rule) => {
        if (alive) {
          setCurrent(rule);
          setVersion((v) => v + 1);
          setError(null);
        }
      })
      .catch((err) => {
        if (alive) {
          setError(failure(err, 'Правило не загрузилось'));
        }
      })
      .finally(() => {
        if (alive) {
          setLoading(false);
        }
      });
    return () => {
      alive = false;
    };
  }, [id]);

  const live = current?.catch_up?.state === 'running' ? current.id : null;
  useEffect(() => {
    if (live === null) {
      return;
    }
    const timer = window.setInterval(() => {
      api<Rule>(`${BASE}/auto/${live}`)
        .then((rule) => setCurrent((shown) => (shown?.id === rule.id ? rule : shown)))
        .catch(() => undefined);
    }, 10000);
    return () => window.clearInterval(timer);
  }, [live]);

  const saved = useCallback(
    (rule: Rule) => {
      setCurrent(rule);
      if (String(rule.id) !== id) {
        navigate(`${AUTO_ROOT}/${rule.id}`, { replace: true });
      }
    },
    [id, navigate],
  );

  const title = current ? current.title : id === 'new' ? 'Новое правило' : 'Правило';

  let body;
  if (error) {
    body = (
      <section className="card card-pad" role="alert">
        <p className="err" style={{ fontSize: 15 }}>
          {error.text}
        </p>
        {error.disabled ? (
          <p className="muted">
            Включить модуль можно в разделе <Link to="/admin/modules/broadcast">«Модули»</Link>.
          </p>
        ) : null}
      </section>
    );
  } else if (!options || loading) {
    body = <p className="muted">Загружаем…</p>;
  } else {
    body = <RuleEditor key={version} options={options} rule={current} onSaved={saved} onDeleted={() => navigate(AUTO_ROOT)} />;
  }

  if (phone) {
    return (
      <div className="hp bc-phone">
        <PhoneHeader title={title} back={{ to: AUTO_ROOT, label: 'Все правила' }} />
        <BotWarning options={options} />
        {body}
      </div>
    );
  }

  return (
    <>
      <Link to={AUTO_ROOT} className="bc-back hov">
        <Icon name="chevron-left" size={18} />
        Все правила
      </Link>
      <h1 className="page-title tight">{title}</h1>
      <BotWarning options={options} />
      {body}
    </>
  );
}

function reachLine(reach: AutoReach, channel: Channel): string | null {
  const parts = [
    hasBot(channel) && reach.recipients > 0 ? `${clients(reach.recipients)} в${' '}бот` : null,
    hasEmail(channel) && reach.emails > 0 ? `письмом на${' '}${addresses(reach.emails)}` : null,
  ].filter((part): part is string => part !== null);
  return parts.length ? parts.join(' и ') : null;
}

type WorkProps = { rule: Rule; siteOn: boolean; stopping: boolean; onStop: () => void };

function Work({ rule, siteOn, stopping, onStop }: WorkProps) {
  const stats = rule.stats;
  const p = stats.progress;
  const codes = rule.promo_count;
  const marks = rule.site_marks;
  return (
    <section className="sec" aria-labelledby="ar-work-h">
      <div className="sec-head bc-head">
        <h2 id="ar-work-h" className="section-title">
          Работа правила
        </h2>
        <span className={`bc-status ${rule.enabled ? '' : 'muted'}`}>
          {rule.enabled ? (rule.checked_at ? `Включено, проверено в ${timeHM(rule.checked_at)}` : 'Включено, проверка в ближайшие минуты') : 'Выключено'}
        </span>
      </div>
      {stats.cases === 0 ? (
        <p className="cap bc-note">Ещё не срабатывало{rule.enabled ? ': сообщение уйдёт, когда у клиента наступит событие' : ''}</p>
      ) : (
        <>
          <div className="bc-progress">
            <dl className="bc-dl">
              <div>
                <dt>Сработало</dt>
                <dd className="num">{count(stats.cases)}</dd>
              </div>
              <div>
                <dt>{rule.channel === 'bot' ? 'Доставлено' : 'Отправлено'}</dt>
                <dd className="num">{count(p.sent)}</dd>
              </div>
              <div>
                <dt>Не доставлено</dt>
                <dd className="num">{count(p.failed)}</dd>
              </div>
              {hasBot(rule.channel) ? (
                <div>
                  <dt>Бот остановлен</dt>
                  <dd className="num">{count(p.blocked)}</dd>
                </div>
              ) : null}
              {p.pending > 0 ? (
                <div>
                  <dt>В очереди</dt>
                  <dd className="num">{count(p.pending)}</dd>
                </div>
              ) : null}
              {p.skipped > 0 ? (
                <div>
                  <dt>Не отправлено</dt>
                  <dd className="num">{count(p.skipped)}</dd>
                </div>
              ) : null}
              <div>
                <dt>Без связи</dt>
                <dd className="num">{count(stats.unreachable)}</dd>
              </div>
              {rule.promo || codes.issued > 0 ? (
                <div>
                  <dt>{rule.promo?.personal ? 'Скидок использовано' : 'Промокодов использовано'}</dt>
                  <dd className="num">
                    {count(codes.used)} из {count(codes.issued)}
                  </dd>
                </div>
              ) : null}
              {siteOn && (rule.site.shown || marks.seen > 0) ? (
                <div>
                  <dt>Увидели на сайте</dt>
                  <dd className="num">{count(marks.seen)}</dd>
                </div>
              ) : null}
              {siteOn && (rule.site.card || marks.closed > 0) ? (
                <div>
                  <dt>Закрыли карточку</dt>
                  <dd className="num">{count(marks.closed)}</dd>
                </div>
              ) : null}
              {siteOn && marks.clicked > 0 ? (
                <div>
                  <dt>Нажали на сайте</dt>
                  <dd className="num">{count(marks.clicked)}</dd>
                </div>
              ) : null}
            </dl>
          </div>
          <p className="cap bc-note">
            {stats.last_sent_at ? `Последнее сообщение — ${at(stats.last_sent_at)}. ` : ''}
            {rule.unit === 'minutes' && p.skipped > 0 ? 'Не отправлено — подписка закончилась или её продлили раньше, чем дошла очередь. ' : ''}
            Без связи — нет Telegram или бот остановлен, нет почты или адрес отписался. Такой случай засчитывается и позже не повторяется
            {siteOn && rule.site.shown && !rule.promo ? ', сообщение клиент видит только на сайте' : ''}.
          </p>
        </>
      )}
      {rule.catch_up ? <CatchUpState run={rule.catch_up} busy={stopping} onStop={onStop} /> : null}
      {rule.notice ? <p className="warn-line bc-note">{rule.notice}</p> : null}
      {rule.sending_notices.map((line) => (
        <p key={line} className="warn-line bc-note">
          {line}
        </p>
      ))}
      {rule.problems.map((problem) => (
        <div key={`${problem.channel}:${problem.error}`} className="row bc-problem">
          <span>
            {rule.channel === 'both' ? (problem.channel === 'bot' ? 'Бот: ' : 'Почта: ') : ''}
            {problem.error}
          </span>
          <span className="num">{count(problem.count)}</span>
        </div>
      ))}
    </section>
  );
}

type Confirm = 'enable' | 'earlier' | 'delete' | null;

type EditorProps = {
  options: Options;
  rule: Rule | null;
  onSaved: (rule: Rule) => void;
  onDeleted: () => void;
};

type English = { subject: string; text: string; buttons: ButtonDraft[] };

function englishOf(en: Localized | null): English | null {
  return en ? { subject: en.subject ?? '', text: en.text, buttons: en.buttons.map(toDraft) } : null;
}

function englishBody(en: English | null) {
  return en ? { subject: en.subject.trim().replace(/\s+/g, ' ') || null, text: en.text, buttons: en.buttons.map(toSpec) } : null;
}

function wholeIn(raw: string, max: number): number | null {
  const value = /^\d+$/.test(raw.trim()) ? Number.parseInt(raw, 10) : 0;
  return value >= 1 && value <= max ? value : null;
}

function noStray(check: MessageCheck, problem: string | null): MessageCheck {
  return problem ? { ...check, textProblem: problem, messageOk: false, contentOk: false } : check;
}

const OFFERS: Array<[Offer | null, string, string]> = [
  [null, 'Без скидки', 'Сообщение уйдёт без скидки.'],
  ['promo', 'Промокод', 'Каждый получит свой код: он сработает один раз и только у этого клиента. Строку с {promo} в тексте можно переставить и переписать.'],
  [
    'personal',
    'Личная скидка',
    'Скидка появится у клиента вместе с сообщением и применится сама: вводить ничего не нужно. Строку о ней в тексте можно переставить и переписать.',
  ],
];

const RULE_EXCLUDE: Kind[] = ['status', 'term', 'registered'];

function ruleExclude(option: { tariff: boolean; autorenew: boolean; connections: boolean } | undefined): Kind[] {
  const out = [...RULE_EXCLUDE];
  if (option && !option.tariff) {
    out.push('tariff', 'category');
  }
  if (option && !option.autorenew) {
    out.push('autorenew', 'extra');
  }
  if (option && !option.connections) {
    out.push('connections');
  }
  return out;
}

function RuleEditor({ options: all, rule, onSaved, onDeleted }: EditorProps) {
  const options = useMemo(() => withoutSurveys(all), [all]);
  const { me, can } = useSession();
  const phone = usePhone();
  const auto = options.auto;
  const first = rule ? null : TRIGGER_WHEN.no_subscription;
  const [id, setId] = useState<number | null>(rule?.id ?? null);
  const [message, setMessage] = useState<MessageValue>(() => messageFrom(rule));
  const [english, setEnglish] = useState<English | null>(() => englishOf(rule?.en ?? null));
  const [lang, setLang] = useState<'ru' | 'en'>('ru');
  const [trigger, setTrigger] = useState<Trigger>(rule?.trigger ?? 'no_subscription');
  const [amount, setAmount] = useState(String(rule ? rule.amount : (first?.amount ?? 1)));
  const [unit, setUnit] = useState<Unit>(rule?.unit ?? first?.unit ?? 'days');
  const [percent, setPercent] = useState(String(rule?.percent ?? auto.percent_default));
  const [withRenewal, setWithRenewal] = useState(rule?.with_autorenew ?? false);
  const [enabled, setEnabled] = useState(rule?.enabled ?? false);
  const [reach, setReach] = useState<AutoReach | null>(null);
  const [reachError, setReachError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [note, setNote] = useState<Note | null>(null);
  const [tried, setTried] = useState(false);
  const [awaiting, setAwaiting] = useState(false);
  const [confirm, setConfirm] = useState<Confirm>(null);
  const [choosing, setChoosing] = useState(id === null);
  const [past, setPast] = useState<Earlier | null>(null);
  const [pastError, setPastError] = useState<string | null>(null);
  const [withPast, setWithPast] = useState(false);
  const [offer, setOffer] = useState<Offer | null>(rule?.promo ? (rule.promo.personal ? 'personal' : 'promo') : null);
  const [once, setOnce] = useState(rule?.promo?.personal?.once ?? true);
  const [endless, setEndless] = useState(rule?.promo?.personal != null && rule.promo.days === 0);
  const [promoPercent, setPromoPercent] = useState(String(rule?.promo?.percent ?? auto.promo.start.percent));
  const [bySum, setBySum] = useState(rule?.promo?.amount != null);
  const [promoSum, setPromoSum] = useState(() => firstSum(rule?.promo?.amount, auto.promo.currency));
  const [promoDays, setPromoDays] = useState(String(rule?.promo?.days || auto.promo.start.days));
  const [promoRepeat, setPromoRepeat] = useState(String(rule?.promo?.repeat_days ?? auto.promo.start.repeat_days));
  const [site, setSite] = useState<RuleSiteDraft>(() => ruleSiteFrom(rule?.site));
  const [who, setWho] = useState<Conditions>(() => (rule?.audience ? fromAudience({ kind: 'filter', ...rule.audience }) : { ...EMPTY }));
  const siteOn = options.site.enabled;
  const cardMax = options.limits.card_days;
  const exclude = ruleExclude(auto.triggers.find((t) => t.key === trigger));

  const { channel, text, image, buttons } = message;
  const englishShown: MessageValue | null = english ? { ...message, subject: english.subject, text: english.text, buttons: english.buttons } : null;
  const shown = lang === 'en' && englishShown ? englishShown : message;
  const change = (patch: Partial<MessageValue>) => {
    if (lang === 'en' && english) {
      const shared: Partial<MessageValue> = {};
      if ('channel' in patch) {
        shared.channel = patch.channel;
      }
      if ('image' in patch) {
        shared.image = patch.image;
      }
      setMessage((current) => ({ ...current, ...shared }));
      setEnglish((current) =>
        current
          ? {
              subject: patch.subject ?? current.subject,
              text: patch.text ?? current.text,
              buttons: patch.buttons ?? current.buttons,
            }
          : current,
      );
      return;
    }
    setMessage((current) => ({ ...current, ...patch }));
  };
  const percentOff = wholeIn(promoPercent, auto.promo.percent_max);
  const withPromo = offer !== null;
  const own = offer === 'personal';
  const sum = offer === 'promo' && bySum;
  const daysOff = own && endless ? 0 : wholeIn(promoDays, auto.promo.days_max);
  const repeatOff = wholeIn(promoRepeat, auto.promo.repeat_max);
  const { start, currency } = auto.promo;
  const rubles = currency === 'RUB';
  const sumOff = readSum(promoSum, currency, auto.promo.amount_max);
  const savedSum = rule?.promo?.amount ?? null;
  const foreignSum = sum && savedSum !== null && savedSum.currency !== currency ? savedSum : null;
  const keptSum = sumOff ?? (promoSum.trim() ? null : foreignSum);
  const promoOk = !withPromo || ((sum ? sumOff !== null : percentOff !== null) && daysOff !== null && repeatOff !== null);
  const promo: RulePromo | null = withPromo
    ? {
        percent: percentOff ?? start.percent,
        days: daysOff ?? start.days,
        repeat_days: repeatOff ?? start.repeat_days,
        amount: sum ? (sumOff ?? savedSum ?? readSum(firstSum(null, currency), currency, auto.promo.amount_max)) : null,
        personal: own ? { once } : null,
      }
    : null;
  const promoKey = JSON.stringify(
    withPromo && daysOff !== null && repeatOff !== null && (sum ? keptSum !== null : percentOff !== null)
      ? promoBody({
          percent: percentOff ?? start.percent,
          days: daysOff,
          repeat_days: repeatOff,
          amount: sum ? keptSum : null,
          personal: own ? { once } : null,
        })
      : null,
  );
  const option = auto.triggers.find((t) => t.key === trigger);
  const named = option?.tariff ?? false;
  const filled = (value: MessageValue, locale: 'ru' | 'en'): MessageValue => {
    const offered = promo ? { ...value, subject: subjectSample(value.subject, promo, locale), text: textSample(value.text, promo, locale) } : value;
    return named ? { ...offered, subject: tariffSubject(offered.subject, locale), text: tariffText(offered.text, locale) } : offered;
  };
  const strayIn = (value: { subject: string; text: string }) => placeProblem(promo, value.subject, value.text) ?? tariffProblem(named, value.subject, value.text);
  const checkRu = noStray(checkMessage(filled(message, 'ru'), options, tried), strayIn(message));
  const checkEn = englishShown
    ? noStray(
        checkMessage(filled({ ...englishShown, subject: englishShown.subject.trim() ? englishShown.subject : message.subject }, 'en'), options, tried),
        strayIn(englishShown),
      )
    : null;
  const check = lang === 'en' && checkEn ? checkEn : checkRu;
  const byPercent = option?.percent ?? false;
  const fixed = option?.fixed ?? false;
  const minAmount = unit === 'minutes' ? auto.minutes_min : (option?.min ?? 1);
  const maxAmount = { minutes: auto.minutes_max, hours: auto.hours_max, days: option?.days_max ?? auto.days_max }[unit];
  const units: Unit[] = option?.minutes ? ['minutes', 'hours', 'days'] : ['hours', 'days'];
  const wholeDays = trigger === 'idle' || trigger === 'lapsed';
  const amountCount = Number.parseInt(amount, 10);
  const amountOk =
    byPercent ||
    fixed ||
    (/^\d+$/.test(amount.trim()) && amountCount >= minAmount && amountCount <= maxAmount && (!wholeDays || unit === 'days' || amountCount >= 24));
  const percentCount = Number.parseInt(percent, 10);
  const percentOk = !byPercent || (/^\d+$/.test(percent.trim()) && percentCount >= auto.percent_min && percentCount <= auto.percent_max);
  const whenOk = amountOk && percentOk;
  const renewal = trigger === 'expiring' && withRenewal;
  const subject = subjectOf(message);
  const whenProblem = !amountOk
    ? wholeDays && unit === 'hours' && amountCount < 24 && amountCount >= minAmount
      ? `${trigger === 'idle' ? 'Без подключений' : 'Без подписки'} — не меньше суток`
      : `Число ${unitWord(5, unit)} от ${minAmount} до ${count(maxAmount)}`
    : !percentOk
      ? `Порог от ${auto.percent_min} до ${auto.percent_max}%`
      : null;

  const body = useMemo(
    () => ({
      trigger,
      amount: byPercent || fixed || !amountOk ? 0 : amountCount,
      unit: byPercent || fixed ? 'days' : unit,
      percent: byPercent && percentOk ? percentCount : null,
      with_autorenew: renewal,
      channel,
      subject,
      text,
      image_id: image?.id ?? null,
      poster_id: message.poster?.id ?? null,
      buttons: buttons.map(toSpec),
      en: englishBody(english),
      audience: conditionsJson(who),
      promo: JSON.parse(promoKey) as RulePromo | null,
      site: siteOn ? ruleSiteBody(site, cardMax) : undefined,
    }),
    [
      trigger,
      byPercent,
      fixed,
      amountOk,
      amountCount,
      unit,
      percentOk,
      percentCount,
      renewal,
      channel,
      subject,
      text,
      image,
      buttons,
      english,
      who,
      promoKey,
      siteOn,
      site,
      cardMax,
    ],
  );
  const bodyKey = JSON.stringify(body);
  const [savedKey, setSavedKey] = useState(() => (rule ? bodyKey : ''));
  const dirty = bodyKey !== savedKey;

  const probeKey = whenOk
    ? JSON.stringify({ trigger, amount: body.amount, unit: body.unit, percent: body.percent, with_autorenew: renewal, id, audience: body.audience, promo: body.promo })
    : '';
  useEffect(() => {
    if (!probeKey) {
      setReach(null);
      return;
    }
    let alive = true;
    const timer = window.setTimeout(() => {
      api<AutoReach>(`${BASE}/auto/reach`, { method: 'POST', body: JSON.parse(probeKey) as object })
        .then((value) => {
          if (alive) {
            setReach(value);
            setReachError(null);
          }
        })
        .catch((err) => {
          if (alive) {
            setReach(null);
            setReachError(failText(err, 'Не получилось посчитать'));
          }
        });
    }, 250);
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
  }, [probeKey]);

  const catches = option?.catch_up ?? false;
  const catching = rule?.catch_up?.state === 'running';
  const pastKey =
    catches && !catching && whenOk && promoOk
      ? JSON.stringify({ ...(JSON.parse(probeKey) as object), channel })
      : '';
  const pastRound = rule?.catch_up?.finished_at ?? '';
  useEffect(() => {
    setPast(null);
    setPastError(null);
    setConfirm((current) => (current === 'earlier' ? null : current));
    if (!pastKey) {
      return;
    }
    let alive = true;
    const timer = window.setTimeout(() => {
      api<Earlier>(`${BASE}/auto/earlier`, { method: 'POST', body: JSON.parse(pastKey) as object })
        .then((value) => {
          if (alive) {
            setPast(value);
          }
        })
        .catch((err) => {
          if (alive) {
            setPastError(failText(err, 'Не получилось посчитать'));
          }
        });
    }, 600);
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
  }, [pastKey, pastRound]);
  const sendPast = withPast && past !== null && past.clients > 0;

  const pickTrigger = (next: Trigger) => {
    setTrigger(next);
    setWithPast(false);
    setNote(null);
    const nextOption = auto.triggers.find((t) => t.key === next);
    setWho((current) => ({
      ...current,
      tariff: nextOption?.tariff === false ? [] : current.tariff,
      category: nextOption?.tariff === false ? [] : current.category,
      autorenew: nextOption?.autorenew === false ? null : current.autorenew,
      extra_from: nextOption?.autorenew === false ? null : current.extra_from,
      extra_to: nextOption?.autorenew === false ? null : current.extra_to,
      connected: nextOption?.connections === false ? null : current.connected,
      connected_days: nextOption?.connections === false ? null : current.connected_days,
      idle_days: nextOption?.connections === false ? null : current.idle_days,
    }));
    if (!rule || (unit === 'minutes' && !nextOption?.minutes)) {
      setAmount(String(TRIGGER_WHEN[next].amount));
      setUnit(TRIGGER_WHEN[next].unit);
    }
  };

  const shapeOf = (kind: Offer | null, single: boolean, forever: boolean): Shape | null =>
    kind === 'personal' ? { days: forever ? 0 : start.days, personal: { once: single } } : kind === 'promo' ? { days: start.days } : null;

  const reshape = (kind: Offer | null, single: boolean, forever: boolean) => {
    const from = shapeOf(offer, once, endless);
    const to = shapeOf(kind, single, forever);
    setOffer(kind);
    setOnce(single);
    setEndless(forever);
    setMessage((current) => ({ ...current, text: swapLine(current.text, 'ru', from, to) }));
    setEnglish((current) => (current ? { ...current, text: swapLine(current.text, 'en', from, to) } : current));
    setNote(null);
  };

  const contentOk = checkRu.contentOk && (checkEn?.messageOk ?? true);
  const siteOk = !siteOn || ruleSiteOk(site, cardMax);
  const canSave = contentOk && whenOk && promoOk && siteOk && busy === null;
  const promoOff = offer === 'promo' && !auto.promo.enabled;
  const canEnable = canSave && !checkRu.mailOff && !promoOff;
  const waiting = reach ? (hasBot(channel) ? reach.recipients : 0) + (hasEmail(channel) ? reach.emails : 0) : 0;
  const problemText = !whenOk
    ? (whenProblem ?? 'Проверьте, когда отправить')
    : !promoOk
      ? 'Проверьте скидку: в ней есть ошибки'
      : !siteOk
        ? 'Проверьте, сколько дней всплывает карточка на сайте'
        : !checkRu.contentOk
          ? 'Проверьте сообщение: в нём есть ошибки'
          : 'Проверьте текст на английском: в нём есть ошибки';

  const apply = (saved: Rule) => {
    setId(saved.id);
    setEnabled(saved.enabled);
    setMessage((current) => ({ ...current, subject: saved.subject ?? '', text: saved.text, buttons: saved.buttons.map(toDraft) }));
    const savedEnglish = englishOf(saved.en);
    setEnglish(savedEnglish);
    const savedSite = ruleSiteFrom(saved.site);
    setSite(savedSite);
    setSavedKey(
      JSON.stringify({
        trigger: saved.trigger,
        amount: saved.amount,
        unit: saved.unit,
        percent: saved.percent,
        with_autorenew: saved.with_autorenew,
        channel: saved.channel,
        subject: subjectOf({ ...message, subject: saved.subject ?? '', channel: saved.channel }),
        text: saved.text,
        image_id: saved.image?.id ?? null,
        poster_id: saved.poster?.id ?? null,
        buttons: saved.buttons.map((b) => toSpec(toDraft(b))),
        en: englishBody(savedEnglish),
        audience: saved.audience && Object.keys(saved.audience).length ? saved.audience : null,
        promo: promoBody(saved.promo),
        site: siteOn ? ruleSiteBody(savedSite, cardMax) : undefined,
      }),
    );
    onSaved(saved);
  };

  const heldByVideo = (): boolean => {
    if (awaiting) {
      setConfirm(null);
      setNote({ text: AWAITING, tone: 'bad' });
    }
    return awaiting;
  };

  const save = async (on: boolean): Promise<Rule | null> => {
    setTried(true);
    if (on && heldByVideo()) {
      return null;
    }
    if (!canSave) {
      setNote({ text: problemText, tone: 'bad' });
      return null;
    }
    setBusy('save');
    setNote(null);
    try {
      const saved =
        id === null
          ? await api<Rule>(`${BASE}/auto`, { method: 'POST', body: { ...body, enabled: on } })
          : await api<Rule>(`${BASE}/auto/${id}`, { method: 'PUT', body: { ...body, enabled: on } });
      apply(saved);
      setConfirm(null);
      setNote({ text: on ? (enabled ? 'Изменения сохранены' : 'Правило включено') : enabled ? 'Правило выключено' : 'Сохранено', tone: 'ok' });
      return saved;
    } catch (err) {
      setConfirm(null);
      setNote({ text: failText(err, 'Правило не сохранилось'), tone: 'bad' });
      return null;
    } finally {
      setBusy(null);
    }
  };

  const flip = async (on: boolean): Promise<Rule | null> => {
    if (dirty || id === null) {
      return save(on);
    }
    if (on && heldByVideo()) {
      return null;
    }
    setBusy('switch');
    setNote(null);
    try {
      const saved = await api<Rule>(`${BASE}/auto/${id}/switch`, { method: 'POST', body: { enabled: on } });
      apply(saved);
      setConfirm(null);
      setNote({ text: on ? 'Правило включено' : 'Правило выключено', tone: 'ok' });
      return saved;
    } catch (err) {
      setConfirm(null);
      setNote({ text: failText(err, on ? 'Не получилось включить' : 'Не получилось выключить'), tone: 'bad' });
      return null;
    } finally {
      setBusy(null);
    }
  };

  const startPast = async (rule: Rule, expected: number) => {
    setBusy('earlier');
    try {
      const started = await api<Rule>(`${BASE}/auto/${rule.id}/catch-up`, { method: 'POST', body: { expected } });
      setWithPast(false);
      onSaved(started);
      setNote({ text: enabled ? 'Отправка началась' : 'Правило включено, отправка началась', tone: 'ok' });
    } catch (err) {
      setWithPast(false);
      setPast(null);
      const text = failText(err, 'Отправка не началась');
      setNote({ text: enabled ? text : `Правило включено, но тем, кто уже подходит, не отправлено. ${text}`, tone: 'bad' });
    } finally {
      setConfirm(null);
      setBusy(null);
    }
  };

  const enable = async () => {
    const expected = sendPast ? past.clients : 0;
    const saved = await flip(true);
    if (saved && expected > 0) {
      await startPast(saved, expected);
    }
  };

  const sendEarlier = async () => {
    if (!sendPast || !rule) {
      return;
    }
    const expected = past.clients;
    const saved = dirty ? await save(true) : rule;
    if (saved) {
      await startPast(saved, expected);
    }
  };

  const stopPast = async () => {
    if (id === null) {
      return;
    }
    setBusy('stop');
    setNote(null);
    try {
      onSaved(await api<Rule>(`${BASE}/auto/${id}/catch-up`, { method: 'DELETE' }));
    } catch (err) {
      setNote({ text: failText(err, 'Не получилось остановить'), tone: 'bad' });
    } finally {
      setBusy(null);
    }
  };

  const stopText = !canSave
    ? problemText
    : checkRu.mailOff
      ? 'Почта не отправляет: выберите «В бот» или настройте почту'
      : 'Модуль «Промокоды» выключен: включите его или уберите промокод из правила';

  const askEnable = () => {
    setTried(true);
    if (heldByVideo()) {
      return;
    }
    if (!canEnable) {
      setNote({ text: stopText, tone: 'bad' });
      return;
    }
    if (waiting > 0 || sendPast) {
      setConfirm('enable');
    } else {
      void flip(true);
    }
  };

  const askEarlier = () => {
    setTried(true);
    if (heldByVideo()) {
      return;
    }
    if (!canEnable) {
      setNote({ text: stopText, tone: 'bad' });
      return;
    }
    setNote(null);
    setConfirm('earlier');
  };

  const remove = async () => {
    if (id === null) {
      onDeleted();
      return;
    }
    setBusy('delete');
    try {
      await api(`${BASE}/auto/${id}`, { method: 'DELETE' });
      onDeleted();
    } catch (err) {
      setConfirm(null);
      setNote({ text: failText(err, 'Правило не удалилось'), tone: 'bad' });
      setBusy(null);
    }
  };

  const tariff = named && hasTariff(shown.text, shown.subject, message.subject);
  const sample = promo || tariff ? { promo, tariff, locale: lang } : null;
  const preview = (
    <ChannelPreview
      key={lang}
      channel={channel}
      subject={shown.subject.trim() ? shown.subject : message.subject}
      text={shown.text}
      image={image}
      poster={message.poster}
      buttons={shown.buttons.map(toSpec)}
      brand={me.brand_name}
      sample={sample}
      site={siteOn && site.shown ? { card: site.card } : null}
    />
  );
  const spec = TRIGGER_WHEN[trigger];
  const recipients = reach ? reachLine(reach, channel) : null;
  const languages = (
    <div className="row ar-langs">
      <span className="rl">Язык</span>
      <div className="rc">
        <span className="segs" role="group" aria-label="Язык текста">
          {(['ru', 'en'] as const).map((value) => (
            <button key={value} type="button" aria-pressed={lang === value} onClick={() => setLang(value)}>
              {value === 'ru' ? 'Русский' : 'English'}
            </button>
          ))}
        </span>
        <span className="cap">
          {lang === 'ru'
            ? english
              ? 'Клиенты, выбравшие английский, получат английский текст. Канал и картинка общие.'
              : 'Клиенты, выбравшие английский, получат этот текст: английского пока нет.'
            : auto.english
              ? 'Этот текст получат клиенты, выбравшие английский. Канал и картинка общие.'
              : 'Английский выключен в настройках «Языки»: текст сохранится и заработает, когда его включат.'}
        </span>
        {lang === 'en' && english ? (
          <button
            type="button"
            className="bc-link bad"
            onClick={() => {
              setEnglish(null);
              setLang('ru');
            }}
          >
            Убрать английский текст
          </button>
        ) : null}
      </div>
    </div>
  );

  const pickedOnly = phone && !choosing && auto.triggers.some((t) => t.key === trigger);
  const floating = phone && id !== null && dirty && confirm === null;

  return (
    <div className="bc-grid">
      <div className="bc-col">
        {rule ? <Work rule={rule} siteOn={siteOn} stopping={busy === 'stop'} onStop={() => void stopPast()} /> : null}
        {rule && rule.stats.progress.sent > 0 ? <RuleSalesSection id={rule.id} /> : null}
        <section className="sec" aria-labelledby="ar-when-h">
          <div className="sec-head">
            <h2 id="ar-when-h" className="section-title">
              Когда отправить
            </h2>
            <span className="muted">
              Правило проверяет клиентов раз в {auto.every_minutes}&nbsp;минут и пишет каждому один раз на случай. Тариф и другие условия — в разделе «Кому».
            </span>
          </div>
          <div className="row">
            <div className="rc bc-opts" role="radiogroup" aria-label="Событие">
              {(pickedOnly ? auto.triggers.filter((t) => t.key === trigger) : auto.triggers).map((t) => (
                <div key={t.key}>
                  <label className="bc-opt">
                    <input type="radio" name="ar-trigger" checked={trigger === t.key} onChange={() => pickTrigger(t.key)} />
                    <span className="bc-opt-text">
                      <span className="bc-opt-title">{t.title}</span>
                      <span className="cap">{TRIGGER_HINTS[t.key]}</span>
                    </span>
                  </label>
                </div>
              ))}
              {pickedOnly ? (
                <button type="button" className="b40 hov bc-other" onClick={() => setChoosing(true)}>
                  Другое событие
                </button>
              ) : null}
            </div>
          </div>
          {fixed ? (
            <div className="row">
              <span className="rl">Срок</span>
              <div className="rc">
                <span className="ar-fixed">Сразу, как только у подписки заняты все устройства</span>
                <span className="cap">Ещё раз — только если лимит устройств у подписки изменится</span>
              </div>
            </div>
          ) : (
          <div className="row">
            <span className="rl">{byPercent ? 'Порог' : 'Срок'}</span>
            <div className="rc">
              {byPercent ? (
                <span className="bc-extra ar-days">
                  <span>{spec.before}</span>
                  <input
                    className="fld"
                    value={percent}
                    inputMode="numeric"
                    aria-label="Доля израсходованного трафика, процентов"
                    aria-invalid={!percentOk}
                    onChange={(e) => {
                      setPercent(e.target.value.replace(/[^\d]/g, '').slice(0, 3));
                      setNote(null);
                    }}
                  />
                  <span>% {spec.after}</span>
                </span>
              ) : (
                <span className="bc-extra ar-days">
                  <span>{spec.before}</span>
                  <input
                    className="fld"
                    value={amount}
                    inputMode="numeric"
                    aria-label={`Число ${unitWord(5, unit)}`}
                    aria-invalid={!amountOk}
                    onChange={(e) => {
                      setAmount(e.target.value.replace(/[^\d]/g, '').slice(0, unit === 'minutes' ? 5 : 3));
                      setNote(null);
                    }}
                  />
                  <select
                    className="field ar-unit"
                    value={unit}
                    aria-label={option?.minutes ? 'Минуты, часы или дни' : 'Часы или дни'}
                    onChange={(e) => {
                      const next = e.target.value as Unit;
                      setUnit(next);
                      if (next === 'minutes' && !(amountCount >= auto.minutes_min)) {
                        setAmount('30');
                      }
                      setNote(null);
                    }}
                  >
                    {units.map((value) => (
                      <option key={value} value={value}>
                        {unitWord(Number.isNaN(amountCount) ? 5 : amountCount, value)}
                      </option>
                    ))}
                  </select>
                  <span>{spec.after}</span>
                </span>
              )}
              {whenProblem ? (
                <span className="err">{whenProblem}</span>
              ) : (
                <span className="cap">
                  Сообщение уйдёт{byPercent ? ',' : ''} {timing(trigger, amountCount || 0, unit, byPercent ? percentCount : null)}
                  {minAmount === 0 && !byPercent ? '. Ноль — сразу после окончания' : ''}
                  {unit === 'minutes' ? `. Подписки проверяются раз в ${auto.every_minutes} минут, поэтому может прийти чуть позже. После окончания подписки не отправится` : ''}
                  {trigger === 'trial_not_connected' ? ', если подключений так и не было. Закончится пробный период раньше — сообщения не будет' : ''}
                  {byPercent ? '. Только у подписок с лимитом трафика' : ''}
                </span>
              )}
            </div>
          </div>
          )}
          {trigger === 'expiring' ? (
            <div className="row">
              <div className="rc">
                <label className="bc-opt">
                  <input
                    type="checkbox"
                    className="ar-check"
                    checked={withRenewal}
                    onChange={(e) => {
                      setWithRenewal(e.target.checked);
                      setNote(null);
                    }}
                  />
                  <span className="bc-opt-text">
                    <span className="bc-opt-title">Писать и тем, у кого включено автопродление</span>
                    <span className="cap">Без этой отметки правило таким подпискам не пишет: бот сам спишет оплату или напомнит пополнить баланс</span>
                  </span>
                </label>
              </div>
            </div>
          ) : null}
        </section>

        <section className="sec" aria-labelledby="ar-who-h">
          <div className="sec-head">
            <h2 id="ar-who-h" className="section-title">
              Кому
            </h2>
            <span className="muted">Необязательно. Без условий правило пишет каждому, кто попал под событие.</span>
          </div>
          <div className="row">
            <div className="rc">
              <FilterBar value={who} onChange={setWho} options={options.filter} currency={me.currency} money={can('money')} mode="rule" phone={phone} exclude={exclude} />
              {option && !option.tariff ? <span className="cap">У этого события ещё нет подписки, поэтому тариф, автопродление и доп. устройства здесь не выбираются</span> : null}
              {trigger === 'unpaid_order' ? <span className="cap">Тариф — тот, который клиент выбрал в неоплаченном счёте</span> : null}
              {trigger === 'lapsed' ? <span className="cap">Тариф — тот, который был в последней подписке</span> : null}
            </div>
          </div>
          <div className="bc-reach" aria-live="polite">
            {reachError ? (
              <span className="err">{reachError}</span>
            ) : !whenOk ? (
              <span className="muted">{byPercent ? 'Уточните порог' : 'Уточните срок'}</span>
            ) : reach === null ? (
              <span className="muted">Считаем…</span>
            ) : reach.cases === 0 ? (
              <span className="muted">
                {enabled ? 'Новых случаев сейчас нет: правило подхватывает их по мере наступления' : 'Сейчас под условие никто не попадает'}
              </span>
            ) : (
              <>
                <span className="bc-reach-line">
                  <span>
                    Под условие сейчас попадают: <strong className="num">{count(reach.cases)}</strong>
                  </span>
                  <span className="muted">
                    {!recipients && siteOn && site.shown && !withPromo
                      ? 'связи с ними нет, сообщение появится только на сайте'
                      : enabled
                        ? 'им уйдёт при ближайшей проверке'
                        : `после включения им уйдёт ${recipients ?? 'никому: с ними нет связи'}`}
                  </span>
                </span>
                {hasBot(channel) && reach.stopped > 0 ? <span className="muted">У {count(reach.stopped)} бот остановлен — в бот им не отправим</span> : null}
                {hasEmail(channel) && reach.unsubscribed > 0 ? (
                  <span className="muted">
                    {count(reach.unsubscribed)} {plural(reach.unsubscribed, 'адрес отписался', 'адреса отписались', 'адресов отписались')} от рассылок — письмо им не уйдёт
                  </span>
                ) : null}
              </>
            )}
          </div>
        </section>

        <section className="sec" aria-labelledby="ar-promo-h">
          <div className="sec-head">
            <h2 id="ar-promo-h" className="section-title">
              Скидка
            </h2>
            <span className="muted">Необязательно. Клиент получит её вместе с сообщением.</span>
          </div>
          <div className="row">
            <div className="rc">
              <span className="segs ar-offer" role="group" aria-label="Скидка в сообщении">
                {OFFERS.map(([kind, label]) => (
                  <button
                    key={label}
                    type="button"
                    aria-pressed={offer === kind}
                    disabled={kind === 'promo' && offer !== 'promo' && !auto.promo.enabled}
                    onClick={() => reshape(kind, once, endless)}
                  >
                    {label}
                  </button>
                ))}
              </span>
              <span className="cap">{OFFERS.find(([kind]) => kind === offer)?.[2]}</span>
              {!auto.promo.enabled ? (
                <span className={offer === 'promo' ? 'warn-line ar-promo-note' : 'cap'}>
                  {offer === 'promo' ? 'Модуль «Промокоды» выключен: с промокодом правило не включится и не сработает.' : 'Промокод выбрать нельзя: модуль «Промокоды» выключен.'}{' '}
                  <Link to="/admin/modules/promo">Включить модуль</Link>
                </span>
              ) : null}
            </div>
          </div>
          {withPromo ? (
            <>
              <div className="row">
                <span className="rl">Размер</span>
                <div className="rc">
                  <span className="bc-extra ar-days">
                    {own ? null : (
                      <span className="segs" role="group" aria-label="Скидка по промокоду">
                        {[false, true].map((bySumNext) => (
                          <button
                            key={String(bySumNext)}
                            type="button"
                            aria-pressed={bySum === bySumNext}
                            onClick={() => {
                              setBySum(bySumNext);
                              setNote(null);
                            }}
                          >
                            {bySumNext ? 'Сумма' : 'Процент'}
                          </button>
                        ))}
                      </span>
                    )}
                    {sum ? (
                      <span className="ar-off">
                        {rubles ? null : <span>$</span>}
                        <input
                          className="fld ar-sum"
                          value={promoSum}
                          inputMode={rubles ? 'numeric' : 'decimal'}
                          maxLength={12}
                          aria-label={`Скидка по промокоду, ${rubles ? 'рублей' : 'долларов'}`}
                          aria-invalid={sumOff === null}
                          onChange={(e) => {
                            setPromoSum(e.target.value);
                            setNote(null);
                          }}
                        />
                        {rubles ? <span>₽</span> : null}
                      </span>
                    ) : (
                      <span className="ar-off">
                        <input
                          className="fld"
                          value={promoPercent}
                          inputMode="numeric"
                          aria-label={own ? 'Личная скидка, процентов' : 'Скидка по промокоду, процентов'}
                          aria-invalid={percentOff === null}
                          onChange={(e) => {
                            setPromoPercent(e.target.value.replace(/[^\d]/g, '').slice(0, 2));
                            setNote(null);
                          }}
                        />
                        <span>%</span>
                      </span>
                    )}
                  </span>
                  {foreignSum && sumOff === null ? (
                    <span className="warn-line">
                      В правиле скидка {sumText(foreignSum)}, а валюта сервиса теперь {rubles ? 'рубли' : 'доллары'}: правило ждёт. Укажите сумму заново.
                    </span>
                  ) : null}
                  {sum ? (
                    sumOff === null ? (
                      foreignSum && !promoSum.trim() ? null : (
                        <span className="err">
                          {rubles ? `Целое число рублей от 1 до ${count(auto.promo.amount_max)}` : `Сумма от $0.01 до $${count(auto.promo.amount_max)}`}
                        </span>
                      )
                    ) : (
                      <span className="cap">
                        В тексте вместо {'{discount}'} встанет {sumText(sumOff)}. Больше {auto.promo.percent_max}% цены код не снимет: бесплатной покупки не будет.
                      </span>
                    )
                  ) : percentOff === null ? (
                    <span className="err">Скидка от 1 до {auto.promo.percent_max}%</span>
                  ) : (
                    <span className="cap">
                      В тексте вместо {'{discount}'} встанет {percentOff}%.
                      {own ? ' Скидка действует на тариф и дополнительные устройства. С акцией и промокодом она не складывается: клиент получает большую.' : null}
                    </span>
                  )}
                </div>
              </div>
              {own ? (
                <div className="row">
                  <span className="rl">Сколько раз</span>
                  <div className="rc">
                    <span className="segs ar-offer" role="group" aria-label="Сколько раз действует скидка">
                      {[true, false].map((single) => (
                        <button key={String(single)} type="button" aria-pressed={once === single} onClick={() => reshape(offer, single, endless)}>
                          {single ? 'На одну оплату' : 'На все оплаты'}
                        </button>
                      ))}
                    </span>
                  </div>
                </div>
              ) : null}
              <div className="row">
                <span className="rl">Срок</span>
                <div className="rc">
                  <span className="bc-extra ar-days">
                    {own ? (
                      <span className="segs" role="group" aria-label="Срок личной скидки">
                        {[false, true].map((forever) => (
                          <button key={String(forever)} type="button" aria-pressed={endless === forever} onClick={() => reshape(offer, once, forever)}>
                            {forever ? 'Без срока' : 'На срок'}
                          </button>
                        ))}
                      </span>
                    ) : null}
                    {own && endless ? null : (
                      <span className="ar-off">
                        <input
                          className="fld"
                          value={promoDays}
                          inputMode="numeric"
                          aria-label={own ? 'Сколько дней действует скидка' : 'Сколько дней действует промокод'}
                          aria-invalid={daysOff === null}
                          onChange={(e) => {
                            setPromoDays(e.target.value.replace(/[^\d]/g, '').slice(0, 2));
                            setNote(null);
                          }}
                        />
                        <span>{plural(daysOff ?? 5, 'день', 'дня', 'дней')} после отправки</span>
                      </span>
                    )}
                  </span>
                  {daysOff === null ? (
                    <span className="err">Срок от 1 до {auto.promo.days_max} дней</span>
                  ) : daysOff === 0 ? (
                    <span className="cap">{once ? 'Скидка ждёт, пока клиент не оплатит подписку' : 'Скидка останется у клиента, пока её не отзовут в его карточке'}</span>
                  ) : (
                    <span className="cap">
                      {own ? 'Отправленная' : 'Отправленный'} сегодня действует до {lastDay(daysOff)} включительно. В тексте этот срок встанет вместо {'{until}'}
                    </span>
                  )}
                </div>
              </div>
              <div className="row">
                <span className="rl">Повтор</span>
                <div className="rc">
                  <span className="bc-extra ar-days">
                    <span>Не чаще раза в</span>
                    <input
                      className="fld"
                      value={promoRepeat}
                      inputMode="numeric"
                      aria-label={own ? 'Новая скидка не чаще раза в столько дней' : 'Новый промокод не чаще раза в столько дней'}
                      aria-invalid={repeatOff === null}
                      onChange={(e) => {
                        setPromoRepeat(e.target.value.replace(/[^\d]/g, '').slice(0, 3));
                        setNote(null);
                      }}
                    />
                    <span>{plural(repeatOff ?? 5, 'день', 'дня', 'дней')}</span>
                  </span>
                  {repeatOff === null ? (
                    <span className="err">Число дней от 1 до {auto.promo.repeat_max}</span>
                  ) : (
                    <span className="cap">
                      {own
                        ? 'Считаются скидки и промокоды из всех авторассылок. Если у клиента уже есть личная скидка не меньше этой, правило ему не пишет.'
                        : 'Считаются коды из всех авторассылок. Пока у клиента есть неиспользованный код, правило с промокодом ему не пишет.'}
                    </span>
                  )}
                  {auto.promo.gift_skips ? (
                    <span className="cap">
                      Сейчас работает «Подарок за друга» с условием «Не давать, если друг купил с промокодом или личной скидкой»: за друга, который впервые оплатит с{' '}
                      {own ? 'этой скидкой' : 'этим кодом'}, подарка не будет.
                    </span>
                  ) : null}
                </div>
              </div>
            </>
          ) : null}
        </section>

        {lang === 'en' && !english ? (
          <section className="sec" aria-labelledby="ar-en-h">
            <div className="sec-head">
              <h2 id="ar-en-h" className="section-title">
                Сообщение
              </h2>
              <span className="muted">Текст для клиентов, которые выбрали английский язык.</span>
            </div>
            {languages}
            <div className="row">
              <div className="rc">
                <span>Английского текста пока нет: клиенты с английским получат русский.</span>
                <span>
                  <button
                    type="button"
                    className="btn-line hov"
                    onClick={() => setEnglish({ subject: '', text: promo ? withLine('', 'en', promo) : '', buttons: message.buttons.map((b) => ({ ...b, text: '' })) })}
                  >
                    Добавить английский текст
                  </button>
                </span>
              </div>
            </div>
          </section>
        ) : (
          <MessageFields
            options={options}
            value={shown}
            onChange={change}
            check={check}
            tried={tried}
            busy={busy}
            setBusy={setBusy}
            onNote={setNote}
            onAwait={setAwaiting}
            preview={preview}
            placeholder={
              lang === 'en'
                ? 'For example: Your subscription ends in 3 days. Renew it now to keep the VPN running.'
                : 'Например: Подписка закончится через 3 дня. Продлите сейчас, чтобы VPN не отключился.'
            }
            subjectPlaceholder={lang === 'en' ? 'Пусто — тема как у русского письма' : 'Например: Подписка скоро закончится'}
            extra={languages}
            offer={offer}
            tariff={named}
            automatic
            onSite={siteOn && site.shown}
          />
        )}

        {siteOn ? (
          <RuleSiteFields
            options={options}
            value={site}
            discount={withPromo}
            onChange={(patch) => {
              setSite((current) => ({ ...current, ...patch }));
              setNote(null);
            }}
          />
        ) : null}

        <TestFields
          options={options}
          value={shown}
          check={check}
          busy={busy}
          setBusy={setBusy}
          onTried={() => setTried(true)}
          lead={`${
            offer === 'promo'
              ? 'Отправьте сообщение себе и посмотрите, как его увидит клиент. Вместо кода придёт пример: настоящий промокод не создаётся.'
              : offer === 'personal'
                ? 'Отправьте сообщение себе и посмотрите, как его увидит клиент. Скидка при этом не выдаётся.'
                : 'Отправьте сообщение себе и посмотрите, как его увидит клиент.'
          }${tariff ? ' Вместо названия тарифа придёт пример.' : ''}`}
          sample={sample}
        />

        <section className="sec" aria-labelledby="ar-save-h">
          <div className="sec-head">
            <h2 id="ar-save-h" className="section-title">
              {id === null ? 'Сохранение' : 'Правило'}
            </h2>
            <span className="muted">
              {id === null
                ? 'Можно сохранить выключенным и включить позже — в списке правил или здесь.'
                : enabled
                  ? 'Включено: сообщения уходят сами. Выключение останавливает и те, что ещё ждут в очереди.'
                  : catches
                    ? 'Выключено: сообщения не уходят.'
                    : 'Выключено: сообщения не уходят. Случаи, пропущенные больше суток назад, после включения не догоняются.'}
            </span>
          </div>
          {catches && !catching && confirm === null ? (
            <CatchUpChoice
              earlier={past}
              error={pastError}
              every={auto.every_minutes}
              checked={withPast}
              onChange={(on) => {
                setWithPast(on);
                setNote(null);
              }}
            />
          ) : null}
          {confirm === 'enable' ? (
            <div className="bc-ask" role="group" aria-label="Подтверждение включения">
              {waiting > 0 ? (
                <p>
                  Правило включится, и в ближайшие {auto.every_minutes}&nbsp;минут сообщение уйдёт <strong>{recipients ?? 'получателям'}</strong> — у них
                  событие наступило за последние сутки. {sendPast ? null : <span className="muted">Дальше — каждому, у кого оно наступит.</span>}
                </p>
              ) : null}
              {sendPast ? (
                <p>
                  {waiting > 0 ? 'И ещё' : 'Правило включится, и сообщение уйдёт'} <strong>{clients(past.clients)}</strong>: событие у них наступило раньше.
                  Отправим {pace(past.minutes, auto.every_minutes)}. <span className="muted">Дальше — каждому, у кого оно наступит.</span>
                </p>
              ) : null}
              <div className="bc-ask-btns">
                <button type="button" className="btn-main btn" onClick={() => void enable()} disabled={busy !== null}>
                  {busy ? 'Включаем…' : sendPast ? 'Включить и отправить' : 'Включить'}
                </button>
                <button type="button" className="btn-line hov" onClick={() => setConfirm(null)} disabled={busy !== null}>
                  Не включать
                </button>
              </div>
            </div>
          ) : confirm === 'earlier' && sendPast ? (
            <div className="bc-ask" role="group" aria-label="Подтверждение отправки">
              <p>
                Отправить сообщение <strong>{clients(past.clients)}</strong>? Событие у них наступило больше суток назад. Отправим{' '}
                {pace(past.minutes, auto.every_minutes)}. <span className="muted">Остановить можно на этой странице.</span>
              </p>
              <div className="bc-ask-btns">
                <button type="button" className="btn-main btn" onClick={() => void sendEarlier()} disabled={busy !== null}>
                  {busy ? 'Отправляем…' : 'Отправить'}
                </button>
                <button type="button" className="btn-line hov" onClick={() => setConfirm(null)} disabled={busy !== null}>
                  Не отправлять
                </button>
              </div>
            </div>
          ) : confirm === 'delete' ? (
            <div className="bc-ask" role="group" aria-label="Подтверждение удаления">
              <p>
                Удалить правило? <span className="muted">Сообщения, которые ещё ждут в очереди, не уйдут. Вернуть правило не получится.</span>
              </p>
              <div className="bc-ask-btns">
                <button type="button" className="btn-bad" onClick={() => void remove()} disabled={busy !== null}>
                  {busy === 'delete' ? 'Удаляем…' : 'Удалить'}
                </button>
                <button type="button" className="btn-line hov" onClick={() => setConfirm(null)} disabled={busy !== null}>
                  Оставить
                </button>
              </div>
            </div>
          ) : (
            <div className="bc-actions">
              {id === null ? (
                <>
                  <button type="button" className="btn-main btn" onClick={askEnable} disabled={busy !== null || (tried && !canEnable)}>
                    Сохранить и включить
                  </button>
                  <button type="button" className="btn-line hov" onClick={() => void save(false)} disabled={busy !== null}>
                    {busy === 'save' ? 'Сохраняем…' : 'Сохранить выключенным'}
                  </button>
                </>
              ) : enabled ? (
                <>
                  {sendPast ? (
                    <button type="button" className="btn-main btn" onClick={askEarlier} disabled={busy !== null}>
                      {dirty ? 'Сохранить и отправить' : 'Отправить'}
                    </button>
                  ) : floating ? null : (
                    <button type="button" className="btn-main btn" onClick={() => void save(true)} disabled={busy !== null || !dirty}>
                      {busy === 'save' ? 'Сохраняем…' : 'Сохранить изменения'}
                    </button>
                  )}
                  <button type="button" className="btn-line hov" onClick={() => void flip(false)} disabled={busy !== null}>
                    {dirty ? 'Сохранить и выключить' : 'Выключить'}
                  </button>
                </>
              ) : (
                <>
                  <button type="button" className="btn-main btn" onClick={askEnable} disabled={busy !== null || (tried && !canEnable)}>
                    {dirty ? 'Сохранить и включить' : 'Включить'}
                  </button>
                  {floating ? null : (
                    <button type="button" className="btn-line hov" onClick={() => void save(false)} disabled={busy !== null || !dirty}>
                      {busy === 'save' ? 'Сохраняем…' : 'Сохранить изменения'}
                    </button>
                  )}
                </>
              )}
              {id !== null ? (
                <button type="button" className="bc-link bad" onClick={() => setConfirm('delete')} disabled={busy !== null}>
                  Удалить правило
                </button>
              ) : null}
              <span role="status" className={note?.tone === 'bad' ? 'bad' : undefined}>
                {note?.text ?? (id !== null && dirty && !floating ? 'Есть несохранённые изменения' : '')}
              </span>
            </div>
          )}
        </section>
        {floating ? (
          <div className="bc-float">
            <button type="button" className="btn-main btn" onClick={() => void save(enabled)} disabled={busy !== null}>
              {busy === 'save' ? 'Сохраняем…' : 'Сохранить изменения'}
            </button>
            {note?.tone === 'bad' ? <span className="bad">{note.text}</span> : null}
          </div>
        ) : null}
      </div>
      <aside className="bc-side">{preview}</aside>
    </div>
  );
}
