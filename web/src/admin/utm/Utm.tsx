import { useEffect, useRef, useState } from 'react';
import { Link as RouterLink, useNavigate } from 'react-router';
import { ApiError, fetchBlob } from '../../lib/api';
import { count, dateLong, groupDigits, money } from '../../lib/format';
import { Icon } from '../../lib/icons';
import { usePhone } from '../../lib/media';
import { QrCode } from '../../lib/qr';
import type { Currency } from '../../lib/types';
import { ShareBar } from '../analytics/charts';
import { downloadRows, saveFile } from '../analytics/csv';
import { ListDrawer } from '../analytics/ListDrawer';
import { percentText } from '../analytics/model';
import { Picker } from '../analytics/Picker';
import { ConfirmDialog, parseMinor } from '../client/dialogs';
import { PhoneHeader } from '../phone';
import { NoAccess } from '../promo/Promo';
import { useSession } from '../session';
import { Spends } from './Spends';
import { ageDays, ageText, costOf, early, funnel, payback, paybackText, type StepKey } from './funnel';
import {
  archive,
  dates,
  draftOf,
  draftOfStat,
  EMPTY,
  FIELDS,
  keepPeriod,
  links,
  loadStep,
  param,
  PERIODS,
  purge,
  restore,
  save,
  storedPeriod,
  tag,
  tags,
  useLinks,
  type Built,
  type Data,
  type Draft,
  type Link,
  type LinkRow,
  type Period,
  type Stat,
} from './model';
import '../analytics/analytics.css';
import '../home/phone.css';
import './utm.css';

const STRAY_SHOWN = 12;

type Mode = { kind: 'link'; id: number } | { kind: 'stray'; index: number } | { kind: 'new'; draft: Draft; id: number | null } | null;

type Opened = { step: StepKey; title: string; stat: Stat } | null;

type Ctx = {
  period: Period;
  currency: Currency;
  phone: boolean;
  canList: boolean;
  seesMoney: boolean;
  scoped: boolean;
  open: (o: Opened) => void;
};

const STEP_TITLES: Record<StepKey, string> = {
  arrived: 'Пришли',
  trials: 'Попробовали',
  connected: 'Подключились',
  paid: 'Оплатили',
};

function percent(part: number, whole: number): string {
  if (!whole) {
    return '—';
  }
  const v = Math.round((part / whole) * 1000) / 10;
  return `${String(v).replace('.', ',')} %`;
}

function useCopy(): [string | null, (text: string) => void] {
  const [copied, setCopied] = useState<string | null>(null);
  const copy = (text: string) => {
    void navigator.clipboard?.writeText(text).then(() => {
      setCopied(text);
      window.setTimeout(() => setCopied(null), 1500);
    });
  };
  return [copied, copy];
}

function savePng(holder: HTMLDivElement | null, name: string) {
  const svg = holder?.querySelector('svg');
  if (!svg) {
    return;
  }
  const xml = new XMLSerializer().serializeToString(svg);
  const img = new Image();
  img.onload = () => {
    const size = 600;
    const canvas = document.createElement('canvas');
    canvas.width = size;
    canvas.height = size;
    const ctx = canvas.getContext('2d');
    if (!ctx) {
      return;
    }
    ctx.imageSmoothingEnabled = false;
    ctx.drawImage(img, 0, 0, size, size);
    canvas.toBlob((blob) => {
      if (!blob) {
        return;
      }
      const a = document.createElement('a');
      a.href = URL.createObjectURL(blob);
      a.download = `${name || 'qr'}.png`;
      a.click();
      URL.revokeObjectURL(a.href);
    });
  };
  img.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(xml)}`;
}

function LinksBox({ built, title, phone }: { built: Built[]; title: string; phone: boolean }) {
  const [copied, copy] = useCopy();
  const [qr, setQr] = useState(0);
  const holder = useRef<HTMLDivElement | null>(null);
  const pick = built[qr]?.url ? qr : built.findIndex((b) => b.url);
  const shown = built[pick]?.url ?? null;
  const shownName = built[pick]?.name ?? '';
  return (
    <div className={phone ? 'ut-links-box phone' : 'ut-links-box'}>
      <div className="ut-links">
        {built.map((b, i) => (
          <div key={b.name} className="ut-link">
            <span className="ut-ltext">
              <span className="ut-lname">{b.name}</span>
              {b.url ? <span className="ut-url mono">{b.url}</span> : null}
              {b.hint ? <span className="ut-hint">{b.hint}</span> : null}
            </span>
            {b.url ? (
              <span className="ut-lbtn">
                <button type="button" className="b34 hov" onClick={() => copy(b.url as string)}>
                  {copied === b.url ? 'Скопировано' : 'Скопировать'}
                </button>
                <button type="button" className="b34 hov ut-qr-btn" aria-pressed={pick === i} onClick={() => setQr(i)}>
                  QR
                </button>
              </span>
            ) : null}
          </div>
        ))}
      </div>
      {shown ? (
        <div className="ut-qr" ref={holder}>
          <QrCode text={shown} size={phone ? 168 : 132} label={`QR: ${shownName}`} />
          <span>{`QR: ${shownName.toLowerCase()}`}</span>
          <button type="button" className="b34 hov" onClick={() => savePng(holder.current, title)}>
            Скачать PNG
          </button>
        </div>
      ) : null}
    </div>
  );
}

function chain(s: Stat): string {
  return [s.registrations, s.connected, s.paid].map(groupDigits).join(' → ');
}

function sinceOf(s: Stat, link?: Link): string | null {
  return s.since ?? link?.created_at ?? null;
}

function stepTitle(key: StepKey, s: Stat): string {
  const name = tags([s.source_key, s.medium, s.campaign]) || 'метка';
  return `${STEP_TITLES[key]} · ${name}`;
}

function Funnel({ s, trials, all, since, ctx, onOpen }: { s: Stat; trials: boolean; all: boolean; since: string | null; ctx: Ctx; onOpen: (key: StepKey) => void }) {
  const days = ageDays(since, Date.now());
  const figures: Array<[string, string]> = [
    ...(s.revenue === undefined || s.revenue_all === undefined
      ? []
      : ([
          [all ? 'Выручка с запуска' : 'Выручка за период', money({ minor: s.revenue, currency: ctx.currency })],
          ['На платящего', s.paid ? money({ minor: Math.round(s.revenue_all / s.paid), currency: ctx.currency }) : '—'],
        ] as Array<[string, string]>)),
    ['Платят через месяц', percent(s.kept, s.kept_base)],
  ];
  return (
    <>
      <div className="ut-funnel">
        {s.clicks ? (
          <div className="ut-step clicks">
            <span className="ut-step-name">Перешли</span>
            <strong className="num">{groupDigits(s.clicks)}</strong>
            <span className="ut-step-share">по ссылке</span>
          </div>
        ) : null}
        {funnel(s, trials).map((st) => {
          const body = (
            <>
              <span className="ut-step-name">
                {st.title}
                {ctx.canList && st.value > 0 ? <Icon name="chevron-right" size={14} stroke={2.4} /> : null}
              </span>
              <strong className="num">{groupDigits(st.value)}</strong>
              {st.share === null ? (
                <span className="ut-step-share">{st.key === 'arrived' ? (all ? 'с меткой с запуска' : 'с меткой за период') : '—'}</span>
              ) : (
                <>
                  <span className="ut-step-share">{percentText(st.share)} от пришедших</span>
                  <ShareBar value={st.share} />
                </>
              )}
            </>
          );
          return ctx.canList && st.value > 0 ? (
            <button key={st.key} type="button" className="ut-step ut-step-btn hov" title="Показать клиентов" onClick={() => onOpen(st.key)}>
              {body}
            </button>
          ) : (
            <div key={st.key} className="ut-step">
              {body}
            </div>
          );
        })}
      </div>
      <dl className="ut-facts">
        {figures.map(([k, v]) => (
          <div key={k}>
            <dt>{k}</dt>
            <dd className="num">{v}</dd>
          </div>
        ))}
      </dl>
      {days !== null ? (
        <p className={early(days) ? 'ut-age early' : 'ut-age'}>{ageLine(days)}</p>
      ) : null}
    </>
  );
}

function CostFacts({ row, ctx }: { row: LinkRow; ctx: Ctx }) {
  const cost = costOf(row);
  if (!cost) {
    return <p className="ut-say">Расходы не указаны. Добавьте первый — здесь появятся цена клиента и окупаемость.</p>;
  }
  const s = row.launch ?? row.stats;
  const p = payback(cost.minor, s);
  const fmt = (minor: number) => money({ minor, currency: cost.currency });
  const same = cost.currency === ctx.currency;
  const dated = cost !== row.link.budget;
  const plan = dated && row.link.budget?.currency === cost.currency ? row.link.budget : undefined;
  const since = sinceOf(s, row.link);
  return (
    <div className="ut-budget">
      <h3 className="ax-h3">{since ? `Расходы и окупаемость — с запуска ${dateLong(since)}` : 'Расходы и окупаемость — с запуска'}</h3>
      <dl className="ut-facts">
        <div>
          <dt>{dated ? 'Потрачено' : 'Бюджет'}</dt>
          <dd className="num">{fmt(p.spent)}</dd>
          {plan ? <span className="ut-plan num">{`из бюджета ${money(plan)}`}</span> : null}
        </div>
        <div>
          <dt>Цена пришедшего</dt>
          <dd className="num">{p.perArrived === null ? '—' : fmt(p.perArrived)}</dd>
        </div>
        <div>
          <dt>Цена оплатившего</dt>
          <dd className="num">{p.perPaid === null ? '—' : fmt(p.perPaid)}</dd>
        </div>
        {same ? (
          <div>
            <dt>Окупаемость</dt>
            <dd className="num">{percentText(p.share)}</dd>
          </div>
        ) : null}
      </dl>
      <p className="ut-say">{same ? paybackText(p, fmt) : 'Бюджет указан в другой валюте, окупаемость не считаем.'}</p>
      {dated ? null : <p className="ut-say">Расходов по датам нет, поэтому весь бюджет считается потраченным в день создания ссылки.</p>}
    </div>
  );
}

function periodTitle(data: Data, since: string | null): string {
  const p = data.page;
  if (!p) {
    return 'За период';
  }
  if (p.all) {
    return since ? `С запуска ${dateLong(since)}` : 'С запуска';
  }
  return `${dateLong(p.from)} — ${dateLong(p.to)}`;
}

function ageLine(days: number): string {
  if (days === 0) {
    return 'Метка появилась сегодня — рано судить: пришедшие ещё не успели подключиться и оплатить.';
  }
  if (early(days)) {
    return `Метке ${ageText(days)} — рано судить: часть пришедших ещё не успела подключиться и оплатить.`;
  }
  return `Метке ${ageText(days)}.`;
}

function clickLine(s: Stat): string | null {
  return s.clicks ? `Из ${groupDigits(s.clicks)} перешедших пришли ${groupDigits(s.registrations)} — ${percent(s.registrations, s.clicks)}.` : null;
}

function analyticsLink(s: { source_key: string; campaign: string }): string {
  const src = s.campaign ? `utm:${s.source_key}/${s.campaign}` : `utm:${s.source_key}`;
  return `/admin/m/analytics?tab=sources&source=${encodeURIComponent(src)}`;
}

function Builder({
  data,
  draft,
  setDraft,
  id,
  onSaved,
  onCancel,
  ctx,
}: {
  data: Data;
  draft: Draft;
  setDraft: (d: Draft) => void;
  id: number | null;
  onSaved: (id: number) => void;
  onCancel: () => void;
  ctx: Ctx;
}) {
  const phone = ctx.phone;
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [more, setMore] = useState(Boolean(draft.content || draft.term));
  const p = param(draft);
  const built = links(data.page, draft);
  const tooLong = p.length > 64;
  const withBudget = ctx.seesMoney;
  const budget = draft.budget.trim() ? parseMinor(draft.budget) : null;
  const badBudget = withBudget && draft.budget.trim() !== '' && budget === null;
  const ready = Boolean(tag(draft.source)) && Boolean(draft.title.trim()) && !tooLong && !badBudget;
  const submit = () => {
    setBusy(true);
    setError(null);
    save(draft, id, withBudget ? budget : undefined)
      .then((l) => onSaved(l.id))
      .catch((err: unknown) => setError(err instanceof ApiError ? err.message : 'Не получилось сохранить'))
      .finally(() => setBusy(false));
  };
  const field = ([key, label, cap, ph]: (typeof FIELDS)[number]) => {
    const value = draft[key];
    const cleaned = tag(value);
    return (
      <label key={key} className={phone ? 'ut-pf' : 'ut-f'}>
        <span className="ut-flabel">{label}</span>
        <input className="field mono" value={value} placeholder={ph} onChange={(e) => setDraft({ ...draft, [key]: e.target.value })} />
        {!phone ? <span className="cap">{value && cleaned !== value.trim() ? `в ссылке: ${cleaned || 'пусто'}` : cap}</span> : null}
      </label>
    );
  };
  const visible = phone && !more ? FIELDS.slice(0, 3) : FIELDS;
  const sign = ctx.currency === 'RUB' ? '₽' : '$';
  return (
    <div className={phone ? 'ut-pbuilder hp-card' : 'ax-detail'}>
      {phone ? null : (
        <div className="ax-dhead">
          <div>
            <h2 className="ax-h2">{id === null ? 'Новая ссылка' : 'Изменить ссылку'}</h2>
            <span className="ax-sub">Латиница, цифры, «-» и «_». Кириллицу переводим в латиницу сами.</span>
          </div>
        </div>
      )}
      <div className={phone ? 'ut-pfields' : 'ut-form'}>
        {visible.map(field)}
        <label className={phone ? 'ut-pf' : 'ut-f wide'}>
          <span className="ut-flabel">Название для себя</span>
          <input className="field" value={draft.title} placeholder="например, Осенние шортсы" onChange={(e) => setDraft({ ...draft, title: e.target.value })} />
          {!phone ? <span className="cap">видно только в панели</span> : null}
        </label>
        {withBudget ? (
          <label className={phone ? 'ut-pf' : 'ut-f'}>
            <span className="ut-flabel">{`Бюджет, ${sign}`}</span>
            <input className="field num" inputMode="decimal" value={draft.budget} placeholder="необязательно" onChange={(e) => setDraft({ ...draft, budget: e.target.value })} />
            {!phone ? <span className="cap">{badBudget ? 'сумма цифрами, копейки через запятую' : 'сколько планируете потратить; расходы по датам — в карточке ссылки'}</span> : null}
          </label>
        ) : null}
      </div>
      {phone && !more ? (
        <button type="button" className="ut-more-f" onClick={() => setMore(true)}>
          Объявление и ключевое слово <Icon name="chevron-down" size={14} stroke={2.4} />
        </button>
      ) : null}
      {p ? <LinksBox built={built} title={draft.title || p} phone={phone} /> : null}
      <span className={tooLong ? 'ut-count bad' : 'ut-count'}>
        Параметр для Telegram: <b className="num">{p.length}</b> из 64 знаков
        {tooLong ? '. Длиннее Telegram не примет — сократите кампанию или уберите объявление.' : ''}
      </span>
      {error ? (
        <p className="ut-error" role="alert">
          {error}
        </p>
      ) : null}
      <div className="ut-actions">
        <button type="button" className="btn-main" disabled={!ready || busy} onClick={submit}>
          {busy ? 'Сохраняем…' : 'Сохранить ссылку'}
        </button>
        <button type="button" className="btn-line" onClick={onCancel}>
          Отмена
        </button>
      </div>
    </div>
  );
}

function LinkDetail({
  row,
  data,
  ctx,
  onEdit,
  onMoved,
  onPurged,
}: {
  row: LinkRow;
  data: Data;
  ctx: Ctx;
  onEdit: () => void;
  onMoved: (archived: boolean) => void;
  onPurged: () => void;
}) {
  const navigate = useNavigate();
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const l = row.link;
  const archived = Boolean(l.archived_at);
  const spends = ctx.seesMoney && !ctx.scoped;
  const move = (run: (id: number) => Promise<void>, to: boolean) => {
    setBusy(true);
    setError(null);
    run(l.id)
      .then(() => onMoved(to))
      .catch((err: unknown) => setError(err instanceof ApiError ? err.message : 'Не получилось'))
      .finally(() => setBusy(false));
  };
  const built = links(data.page, draftOf(l));
  const clicks = clickLine(row.stats);
  const all = data.page?.all ?? false;
  const onOpen = (key: StepKey) => ctx.open({ step: key, title: stepTitle(key, row.stats), stat: row.stats });
  return (
    <div className={ctx.phone ? 'ut-pdetail' : 'ax-detail'}>
      <div className="ax-dhead">
        <div>
          <h2 className="ax-h2">{l.title}</h2>
          <span className="ax-sub">
            <span className="mono">{tags([l.source, l.medium, l.campaign, l.content, l.term])}</span> · создана {dateLong(l.created_at)}
            {archived ? ` · в архиве с ${dateLong(l.archived_at)}` : ''}
          </span>
        </div>
        {ctx.scoped ? null : archived ? (
          <div className="ut-head-btns">
            <button type="button" className="b36 hov" disabled={busy} onClick={() => move(restore, false)}>
              Вернуть
            </button>
            <button type="button" className="b36 hov" disabled={busy} onClick={() => setAsking(true)}>
              Удалить совсем
            </button>
          </div>
        ) : (
          <div className="ut-head-btns">
            <button type="button" className="b36 hov" onClick={onEdit}>
              Изменить
            </button>
            <button type="button" className="b36 hov" disabled={busy} onClick={() => move(archive, true)}>
              В архив
            </button>
          </div>
        )}
      </div>
      {error ? (
        <p className="ut-error" role="alert">
          {error}
        </p>
      ) : null}
      {archived ? <p className="ut-say">{'Ссылка в архиве. Она по-прежнему работает: пришедшие по ней считаются здесь, а не в «Не\u00a0заведены».'}</p> : null}
      <LinksBox built={built} title={l.title} phone={ctx.phone} />
      <div className="ut-period">
        <h3 className="ax-h3">{periodTitle(data, sinceOf(row.stats, l))}</h3>
        <Funnel s={row.stats} trials={data.page?.trials ?? true} all={all} since={sinceOf(row.stats, l)} ctx={ctx} onOpen={onOpen} />
        {clicks ? <p className="ut-say">{clicks}</p> : null}
      </div>
      {costOf(row) || spends ? (
        <div className="ut-period">
          <CostFacts row={row} ctx={ctx} />
          {spends ? <Spends link={l.id} currency={ctx.currency} phone={ctx.phone} onChanged={data.reload} /> : null}
        </div>
      ) : null}
      <p className="ax-note muted">
        {`Пришли — зарегистрировались по этой ссылке ${all ? 'с запуска' : 'за период'}; остальные шаги — что они сделали потом. Подключились — хотя бы одна подписка уже подключалась к VPN. Перешли — нажали «Старт» в боте, открыли мини-приложение или сайт; считаются с обновления панели.`}
        {ctx.canList ? ' Нажмите на шаг, чтобы увидеть клиентов.' : ''}
        {ctx.scoped ? null : (
          <>
            {' '}
            <button type="button" className="ut-more" onClick={() => navigate(analyticsLink(row.stats))}>
              Подробно по дням, удержание и LTV — в аналитике <Icon name="chevron-right" size={14} stroke={2.4} />
            </button>
          </>
        )}
      </p>
      {asking ? (
        <ConfirmDialog
          title="Удалить ссылку совсем"
          text="Ссылка пропадёт из панели вместе с расходами на неё, вернуть её будет нельзя. Клиенты, которые уже пришли по ней, сохранят метку: их цифры останутся в аналитике, а метка появится в разделе «Не заведены» — её можно будет сохранить снова."
          confirm="Удалить совсем"
          onClose={() => setAsking(false)}
          run={async () => {
            await purge(l.id);
            setAsking(false);
            onPurged();
          }}
        />
      ) : null}
    </div>
  );
}

function StrayDetail({ s, data, ctx, onMake }: { s: Stat; data: Data; ctx: Ctx; onMake: () => void }) {
  const clicks = clickLine(s);
  const onOpen = (key: StepKey) => ctx.open({ step: key, title: stepTitle(key, s), stat: s });
  return (
    <div className={ctx.phone ? 'ut-pdetail' : 'ax-detail'}>
      <div className="ax-dhead">
        <div>
          <h2 className="ax-h2 mono">{tags([s.source_key, s.medium, s.campaign]) || 'Метка без источника'}</h2>
          <span className="ax-sub">Метка не заведена: клиенты пришли по ссылке, сделанной не здесь, — например, в рекламном кабинете или у блогера</span>
        </div>
        {ctx.scoped ? null : (
          <div className="ut-head-btns">
            <button type="button" className="b36 hov" onClick={onMake}>
              Сохранить метку
            </button>
          </div>
        )}
      </div>
      <div className="ut-period">
        <h3 className="ax-h3">{periodTitle(data, s.since)}</h3>
        <Funnel s={s} trials={data.page?.trials ?? true} all={data.page?.all ?? false} since={s.since} ctx={ctx} onOpen={onOpen} />
        {clicks ? <p className="ut-say">{clicks}</p> : null}
      </div>
    </div>
  );
}

function useExcel(period: Period): { busy: boolean; error: string | null; run: () => Promise<void> } {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const run = async () => {
    const { from, to } = dates(period);
    setBusy(true);
    setError(null);
    try {
      saveFile(from ? `UTM-метки ${from} ${to}` : `UTM-метки ${to}`, 'xlsx', await fetchBlob(`/api/admin/m/utm/campaigns.xlsx?${from ? `from=${from}&` : ''}to=${to}`));
    } catch (err) {
      setError(err instanceof ApiError ? err.message : 'Не получилось скачать файл, попробуйте ещё раз');
    } finally {
      setBusy(false);
    }
  };
  return { busy, error, run };
}

function csv(data: Data, currency: Currency) {
  const page = data.page;
  if (!page) {
    return;
  }
  const amount = (minor: number) => (currency === 'RUB' ? String(Math.round(minor / 100)) : (minor / 100).toFixed(2).replace('.', ','));
  const old = page.archived ?? [];
  const sums = [...page.links.map((r) => r.stats), ...old.map((r) => r.stats), ...page.stray].some((s) => s.revenue !== undefined);
  const now = Date.now();
  const share = (part: number) => (s: Stat) => (s.registrations ? percentText((part / s.registrations) * 100) : '');
  const costCells = (r: LinkRow | null) => {
    const b = r ? costOf(r) : undefined;
    if (!sums) {
      return [];
    }
    if (!r || !b) {
      return ['', '', '', '', ''];
    }
    const p = payback(b.minor, r.launch ?? r.stats);
    const same = b.currency === currency;
    return [
      amount(p.spent),
      p.perArrived === null ? '' : amount(p.perArrived),
      p.perPaid === null ? '' : amount(p.perPaid),
      same ? amount(p.returned) : '',
      same ? percentText(p.share) : '',
    ];
  };
  const row = (title: string, s: Stat, since: string | null, r: LinkRow | null) => {
    const days = ageDays(since, now);
    return [
      title,
      s.source_key,
      s.medium,
      s.campaign,
      s.clicks,
      s.registrations,
      s.trials,
      share(s.trials)(s),
      s.connected,
      share(s.connected)(s),
      s.paid,
      share(s.paid)(s),
      ...(sums ? [amount(s.revenue ?? 0), amount(s.revenue_all ?? 0)] : []),
      ...costCells(r),
      days ?? '',
      early(days) ? 'рано судить' : '',
    ];
  };
  downloadRows(page.all ? `UTM-метки с запуска по ${page.to}` : `UTM-метки ${page.from} ${page.to}`, [
    [
      'Ссылка',
      'Источник',
      'Канал',
      'Кампания',
      'Перешли',
      'Пришли',
      'Попробовали',
      'Попробовали, доля',
      'Подключились',
      'Подключились, доля',
      'Оплатили',
      'Оплатили, доля',
      ...(sums ? [page.all ? 'Выручка с запуска' : 'Выручка за период', 'За всё время'] : []),
      ...(sums ? ['Расход', 'Цена пришедшего', 'Цена оплатившего', 'Вернулось с запуска', 'Окупаемость'] : []),
      'Дней',
      'Оценка',
    ],
    ...page.links.map((r) => row(r.link.title, r.stats, sinceOf(r.stats, r.link), r)),
    ...old.map((r) => row(`${r.link.title} (в архиве)`, r.stats, sinceOf(r.stats, r.link), r)),
    ...page.stray.map((s) => row('не заведена', s, s.since, null)),
  ]);
}

export function Utm() {
  const phone = usePhone();
  const { me, can } = useSession();
  const currency = (me.currency ?? 'RUB') as Currency;
  const [period, setPeriodState] = useState<Period>(storedPeriod);
  const setPeriod = (p: Period) => {
    keepPeriod(p);
    setPeriodState(p);
  };
  const data = useLinks(period);
  const [mode, setMode] = useState<Mode>(null);
  const [draft, setDraft] = useState<Draft>(EMPTY);
  const [opened, setOpened] = useState<Opened>(null);
  const [archiveOpen, setArchiveOpen] = useState(false);
  const ctx: Ctx = {
    period,
    currency,
    phone,
    canList: can('clients_read'),
    seesMoney: can('money'),
    scoped: me.admin.utm_sources != null || me.admin.utm_links != null,
    open: setOpened,
  };
  const page = data.page;
  const file = useExcel(period);
  const strayShown = ctx.scoped ? Number.POSITIVE_INFINITY : STRAY_SHOWN;
  const scopeNote = me.admin.utm_sources
    ? `Вам открыты источники: ${me.admin.utm_sources.join(', ')}. Новые ссылки и метки появятся здесь сами, создавать и менять ссылки нельзя.`
    : 'Вам открыты только эти ссылки: цифры видно, создавать и менять ссылки нельзя.';
  const archived = page?.archived ?? [];
  const ordered = [...(page?.links ?? [])].sort(
    (a, b) => b.stats.registrations - a.stats.registrations || b.link.created_at.localeCompare(a.link.created_at),
  );
  const total = (src: string) => ordered.filter((r) => r.link.source === src).reduce((acc, r) => acc + r.stats.registrations, 0);
  const sources = Array.from(new Set(ordered.map((r) => r.link.source))).sort((a, b) => total(b) - total(a));
  const top = sources.length ? ordered.find((r) => r.link.source === sources[0]) : undefined;
  useEffect(() => {
    if (mode === null && top && !phone) {
      setMode({ kind: 'link', id: top.link.id });
    }
  }, [top, mode, phone]);
  if (!data.allowed) {
    return <NoAccess title="UTM-метки" text="Раздел доступен администраторам с правом «UTM-метки»." />;
  }
  if (data.off) {
    return (
      <section className="card card-pad an-off">
        <p>Модуль «UTM-метки» выключен.</p>
        <RouterLink to="/admin/modules" className="b40 hov an-off-link">
          Открыть модули
        </RouterLink>
      </section>
    );
  }
  const startNew = (d: Draft = EMPTY, id: number | null = null) => {
    setDraft(d);
    setMode({ kind: 'new', draft: d, id });
  };
  const selectedLink = mode?.kind === 'link' ? [...(page?.links ?? []), ...archived].find((r) => r.link.id === mode.id) : undefined;
  const selectedStray = mode?.kind === 'stray' ? page?.stray[mode.index] : undefined;
  const drawer = opened ? (
    <ListDrawer
      opened={{ ref: { kind: 'clients', set: opened.step, slice: `${opened.stat.source_key}/${opened.stat.medium}/${opened.stat.campaign}/${period}` }, title: opened.title }}
      load={(n) => loadStep(opened.step, opened.stat, period, n)}
      currency={currency}
      onClose={() => setOpened(null)}
      phone={phone}
    />
  ) : null;
  const right = () => {
    if (mode?.kind === 'new') {
      return (
        <Builder
          data={data}
          draft={draft}
          setDraft={setDraft}
          id={mode.id}
          ctx={ctx}
          onCancel={() => setMode(null)}
          onSaved={(id) => {
            setMode({ kind: 'link', id });
            data.reload();
          }}
        />
      );
    }
    if (selectedLink) {
      return (
        <LinkDetail
          key={selectedLink.link.id}
          row={selectedLink}
          data={data}
          ctx={ctx}
          onEdit={() => startNew(draftOf(selectedLink.link), selectedLink.link.id)}
          onMoved={(toArchive) => {
            if (toArchive) {
              setArchiveOpen(true);
            }
            data.reload();
          }}
          onPurged={() => {
            setMode(null);
            data.reload();
          }}
        />
      );
    }
    if (selectedStray) {
      return <StrayDetail s={selectedStray} data={data} ctx={ctx} onMake={() => startNew(draftOfStat(selectedStray))} />;
    }
    return phone ? null : (
      <div className="ax-detail">
        <p className="muted">
          {page?.links.length || archived.length ? 'Выберите ссылку слева.' : ctx.scoped ? 'Открытых для вас меток пока нет.' : 'Ссылок ещё нет. Сделайте первую — кнопка «Новая ссылка» справа вверху.'}
        </p>
      </div>
    );
  };
  const now = Date.now();
  const tagLine = (base: string, since: string | null) => (early(ageDays(since, now)) ? `${base} · рано судить` : base);
  const archivedRegs = archived.reduce((a, r) => a + r.stats.registrations, 0);
  const archivedCount = count(archived.length, 'ссылка', 'ссылки', 'ссылок');
  const oldRow = (r: LinkRow) =>
    phone ? (
      <button key={r.link.id} type="button" className="axp-row" onClick={() => setMode({ kind: 'link', id: r.link.id })}>
        <span className="ut-ptext">
          <span className="axp-name">{r.link.title}</span>
          <span className="ut-tags">{tags([r.link.source, r.link.medium, r.link.campaign])}</span>
        </span>
        <span className="axp-right">
          <span className="axp-val num">{chain(r.stats)}</span>
          <span className="axp-chg">оплатили {percent(r.stats.paid, r.stats.registrations)}</span>
        </span>
        <Icon name="chevron-right" size={16} stroke={2.2} className="chev" />
      </button>
    ) : (
      <button key={r.link.id} type="button" className={`ut-row ut-old${selectedLink?.link.id === r.link.id ? ' on' : ''}`} onClick={() => setMode({ kind: 'link', id: r.link.id })}>
        <span className="ut-title">{r.link.title}</span>
        <span className="ut-num num">{chain(r.stats)}</span>
        <span className="ut-tags">{tags([r.link.source, r.link.medium, r.link.campaign])}</span>
        <span className="ut-sub num">оплатили {percent(r.stats.paid, r.stats.registrations)}</span>
      </button>
    );
  const archiveBlock = !archived.length ? null : phone ? (
      <section className="hp-group">
        <button type="button" className="ut-parch" aria-expanded={archiveOpen} onClick={() => setArchiveOpen(!archiveOpen)}>
          <span>{`Архив · ${archivedCount}`}</span>
          <Icon name="chevron-down" size={16} stroke={2.2} />
        </button>
        {archiveOpen ? <div className="hp-card hp-list">{archived.map(oldRow)}</div> : null}
      </section>
    ) : (
      <div className="ut-group">
        <button type="button" className="ax-cap ut-cap ut-arch" aria-expanded={archiveOpen} onClick={() => setArchiveOpen(!archiveOpen)}>
          <span className="ut-arch-name">
            <Icon name={archiveOpen ? 'chevron-down' : 'chevron-right'} size={14} stroke={2.4} />
            {`Архив · ${archivedCount}`}
          </span>
          <span className="num">{groupDigits(archivedRegs)}</span>
        </button>
        {archiveOpen ? archived.map(oldRow) : null}
      </div>
    );
  const list = (
    <>
      {sources.map((src) => {
        const rows = ordered.filter((r) => r.link.source === src);
        const regs = total(src);
        return phone ? (
          <section key={src} className="hp-group">
            <h2 className="hp-h2">{src}</h2>
            <div className="hp-card hp-list">
              {rows.map((r) => (
                <button key={r.link.id} type="button" className="axp-row" onClick={() => setMode({ kind: 'link', id: r.link.id })}>
                  <span className="ut-ptext">
                    <span className="axp-name">{r.link.title}</span>
                    <span className="ut-tags">{tagLine(tags([r.link.medium, r.link.campaign]) || 'без кампании', sinceOf(r.stats, r.link))}</span>
                  </span>
                  <span className="axp-right">
                    <span className="axp-val num">{chain(r.stats)}</span>
                    <span className="axp-chg">оплатили {percent(r.stats.paid, r.stats.registrations)}</span>
                  </span>
                  <Icon name="chevron-right" size={16} stroke={2.2} className="chev" />
                </button>
              ))}
            </div>
          </section>
        ) : (
          <div key={src} className="ut-group">
            <div className="ax-cap ut-cap">
              <span>{src}</span>
              <span className="num">{groupDigits(regs)}</span>
            </div>
            {rows.map((r) => (
              <button key={r.link.id} type="button" className={`ut-row${selectedLink?.link.id === r.link.id ? ' on' : ''}`} onClick={() => setMode({ kind: 'link', id: r.link.id })}>
                <span className="ut-title">{r.link.title}</span>
                <span className="ut-num num">{chain(r.stats)}</span>
                <span className="ut-tags">{tagLine(tags([r.link.medium, r.link.campaign]) || 'без кампании', sinceOf(r.stats, r.link))}</span>
                <span className="ut-sub num">оплатили {percent(r.stats.paid, r.stats.registrations)}</span>
              </button>
            ))}
          </div>
        );
      })}
      {archiveBlock}
      {page?.stray.length ? (
        phone ? (
          <section className="hp-group">
            <h2 className="hp-h2">Не заведены</h2>
            <div className="hp-card hp-list">
              {page.stray.slice(0, strayShown).map((s, i) => (
                <button key={`${s.source_key}/${s.medium}/${s.campaign}`} type="button" className="axp-row" onClick={() => setMode({ kind: 'stray', index: i })}>
                  <span className="ut-ptext">
                    <span className="axp-name">{tags([s.source_key, s.medium, s.campaign]) || 'без источника'}</span>
                    <span className="ut-tags">{tagLine('не заведена', s.since)}</span>
                  </span>
                  <span className="axp-right">
                    <span className="axp-val num">{chain(s)}</span>
                    <span className="axp-chg">оплатили {percent(s.paid, s.registrations)}</span>
                  </span>
                  <Icon name="chevron-right" size={16} stroke={2.2} className="chev" />
                </button>
              ))}
            </div>
          </section>
        ) : (
          <div className="ut-group">
            <div className="ax-cap ut-cap">
              <span>Не заведены</span>
              <span className="num">{groupDigits(page.stray.reduce((a, s) => a + s.registrations, 0))}</span>
            </div>
            {page.stray.slice(0, strayShown).map((s, i) => (
              <button
                key={`${s.source_key}/${s.medium}/${s.campaign}`}
                type="button"
                className={`ut-row${mode?.kind === 'stray' && mode.index === i ? ' on' : ''}`}
                onClick={() => setMode({ kind: 'stray', index: i })}
              >
                <span className="ut-title">{tags([s.source_key, s.medium, s.campaign]) || 'без источника'}</span>
                <span className="ut-num num">{chain(s)}</span>
                <span className="ut-tags">{tagLine('не заведена', s.since)}</span>
                <span className="ut-sub num">оплатили {percent(s.paid, s.registrations)}</span>
              </button>
            ))}
            {page.stray.length > strayShown && !ctx.scoped ? (
              <RouterLink className="ut-list-note ut-rest" to="/admin/m/analytics?tab=sources&source=">
                {`Ещё ${groupDigits(page.stray.length - strayShown)} — в «Аналитика → Источники»`}
              </RouterLink>
            ) : null}
          </div>
        )
      ) : null}
    </>
  );
  const periodSelect = phone ? (
    <label className="anp-chip">
      <select value={period} onChange={(e) => setPeriod(e.target.value as Period)}>
        {PERIODS.map(([p, label]) => (
          <option key={p} value={p}>
            {label}
          </option>
        ))}
      </select>
      <Icon name="chevron-down" size={16} stroke={2.2} />
    </label>
  ) : (
    <Picker label="Период" value={period} choices={PERIODS} onChange={setPeriod} />
  );
  const notice = page?.preparing ? 'Считаем цифры в первый раз — займёт пару минут, страница обновится сама.' : (file.error ?? data.error);
  const span = dates(period);
  const arrivedNote = span.from ? `за ${dateLong(span.from)} — ${dateLong(span.to)}` : 'с запуска каждой ссылки';
  if (phone) {
    if (mode) {
      const title = mode.kind === 'new' ? (mode.id === null ? 'Новая ссылка' : 'Изменить ссылку') : mode.kind === 'link' ? (selectedLink?.link.title ?? '') : 'Метка';
      return (
        <div className="an anp">
          <header className="ph-head">
            <button type="button" className="ph-back press" onClick={() => setMode(null)}>
              <Icon name="chevron-left" size={24} stroke={2.2} />
              Метки
            </button>
            <h1 className="ph-title center">{title}</h1>
            <span style={{ width: 72 }} />
          </header>
          {right()}
          {drawer}
        </div>
      );
    }
    return (
      <div className="an anp">
        <PhoneHeader title="UTM-метки" />
        <div className="axp-tools">
          {periodSelect}
          {ctx.scoped ? (
            <button type="button" className="ut-pnew" onClick={() => void file.run()} disabled={!page || file.busy}>
              {file.busy ? 'Готовим…' : 'Excel'}
            </button>
          ) : (
            <button type="button" className="ut-pnew" onClick={() => startNew()}>
              Новая ссылка
            </button>
          )}
        </div>
        {notice ? <p className="anp-note">{notice}</p> : <p className="anp-note">{`Справа: пришли → подключились → оплатили ${arrivedNote}, ниже — доля оплативших от пришедших.`}</p>}
        {list}
        {!page?.links.length && !page?.stray.length && !archived.length && !data.loading ? <p className="anp-note">Ссылок ещё нет.</p> : null}
      </div>
    );
  }
  return (
    <div className="an">
      <header className="an-head">
        <h1 className="page-title tight">UTM-метки</h1>
        <div className="an-tools">
          {periodSelect}
          <button type="button" className="b40 hov an-csv-btn" onClick={() => csv(data, currency)} disabled={!page}>
            <Icon name="arrow-down" size={17} stroke={2.1} />
            CSV
          </button>
          <button type="button" className="b40 hov an-csv-btn" onClick={() => void file.run()} disabled={!page || file.busy} title="Короткий отчёт: пришли, попробовали, подключились, оплатили">
            <Icon name="arrow-down" size={17} stroke={2.1} />
            {file.busy ? 'Готовим…' : 'Excel'}
          </button>
          {ctx.scoped ? null : (
            <button type="button" className="btn-main ut-new" onClick={() => startNew()}>
              Новая ссылка
            </button>
          )}
        </div>
      </header>
      {notice ? <p className="ax-note muted">{notice}</p> : ctx.scoped ? <p className="ax-note muted">{scopeNote}</p> : null}
      <section className={data.loading && page ? 'card ax-pane ut-pane busy' : 'card ax-pane ut-pane'}>
        <div className="ut-list">
          {mode?.kind === 'new' ? (
            <div className="ut-row on">
              <span className="ut-title">{mode.id === null ? 'Новая ссылка' : 'Изменение ссылки'}</span>
              <span className="ut-num">—</span>
              <span className="ut-tags">заполняется справа</span>
              <span className="ut-sub" />
            </div>
          ) : null}
          {list}
          <p className="ut-list-note">{`Справа: пришли → подключились → оплатили, ниже — доля оплативших от пришедших. Пришли — ${arrivedNote}.`}</p>
        </div>
        {right()}
      </section>
      {drawer}
    </div>
  );
}
