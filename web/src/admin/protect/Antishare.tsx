import { useCallback, useEffect, useRef, useState } from 'react';
import { Link } from 'react-router';
import { api } from '../../lib/api';
import { count, dateLong, days } from '../../lib/format';
import { usePhone } from '../../lib/media';
import { Avatar } from '../Avatar';
import { personName } from '../home/model';
import { PhoneHeader } from '../phone';
import { NoAccess } from '../promo/Promo';
import { contactLine } from '../referral/model';
import { useSession } from '../session';
import { Switch } from '../ui';
import {
  ANTISHARE,
  ANTISHARE_LEAD,
  ANTISHARE_PAGE,
  checkedText,
  decisionText,
  devicesText,
  firstText,
  mainReason,
  otherReasons,
  planName,
  troubles,
  untilText,
  whenText,
  type Case,
  type CasePage,
  type Preview,
  type ShareSummary,
  type Skip,
} from './shareModel';
import { anyOn, type Measures } from './shareMeasures';
import { forecastAt, sinceDays, type Forecast } from './shareTime';
import { AntishareHalt, AntishareMeasures, AntishareMeasuresPhone } from './AntishareMeasures';
import { AntishareSlider } from './AntishareSlider';
import { ClientsTabs } from './ClientsTabs';
import { failText, isOff } from './model';
import { PROTECT_CLOSED, seesProtect } from './sections';
import '../form.css';
import '../promo/promo.css';
import '../referral/referral.css';
import '../home/phone.css';
import './protect.css';
import './antishare.css';

const POLL_MS = 60_000;
const SAVE_MS = 500;
const MODULE_PAGE = '/admin/modules/antishare';

type Shown = 'open' | 'done';

function useShares() {
  const [summary, setSummary] = useState<ShareSummary | null>(null);
  const [preview, setPreview] = useState<Preview | null>(null);
  const [measures, setMeasures] = useState<Measures | null>(null);
  const [shown, setShown] = useState<Shown>('open');
  const [list, setList] = useState<CasePage | null>(null);
  const [off, setOff] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [more, setMore] = useState(false);
  const turn = useRef(0);
  const paged = useRef(false);

  const loadState = useCallback(async () => {
    try {
      const [state, forecast, rules] = await Promise.all([
        api<ShareSummary>(`${ANTISHARE}/summary`),
        api<Preview>(`${ANTISHARE}/preview`),
        api<Measures>(`${ANTISHARE}/measures`),
      ]);
      setSummary(state);
      setPreview(forecast);
      setMeasures(rules);
      setOff(false);
      setError(null);
    } catch (err) {
      setOff(isOff(err));
      setError(failText(err, 'Анти-шаринг не загрузился'));
    }
  }, []);

  const loadList = useCallback(async () => {
    const mine = (turn.current += 1);
    try {
      const page = await api<CasePage>(`${ANTISHARE}/cases?state=${shown}`);
      if (mine === turn.current) {
        paged.current = false;
        setList(page);
      }
    } catch (err) {
      if (mine === turn.current) {
        setOff(isOff(err));
        setError(failText(err, 'Список не загрузился'));
        setList((old) => old ?? { items: [], next: null });
      }
    }
  }, [shown]);

  const refresh = useCallback(async () => {
    await Promise.all([loadState(), loadList()]);
  }, [loadState, loadList]);

  useEffect(() => {
    void loadState();
  }, [loadState]);

  useEffect(() => {
    void loadList();
    const timer = window.setInterval(() => {
      if (document.visibilityState !== 'visible') {
        return;
      }
      void loadState();
      if (!paged.current) {
        void loadList();
      }
    }, POLL_MS);
    return () => window.clearInterval(timer);
  }, [loadState, loadList]);

  const show = (next: Shown) => {
    if (next !== shown) {
      setList(null);
      setShown(next);
    }
  };

  const loadMore = async () => {
    if (!list || list.next === null) {
      return;
    }
    const mine = turn.current;
    setMore(true);
    try {
      const page = await api<CasePage>(`${ANTISHARE}/cases?state=${shown}&after=${list.next}`);
      if (mine === turn.current) {
        paged.current = true;
        setList((old) => {
          const known = new Set((old?.items ?? []).map((item) => item.subscription_id));
          return { items: [...(old?.items ?? []), ...page.items.filter((item) => !known.has(item.subscription_id))], next: page.next };
        });
      }
    } catch (err) {
      setError(failText(err, 'Список не загрузился'));
    } finally {
      setMore(false);
    }
  };

  return { summary, preview, measures, shown, show, list, off, error, more, loadMore, refresh };
}

type Data = ReturnType<typeof useShares>;

export function Antishare() {
  const { can } = useSession();
  return seesProtect(can) ? <AntishareList /> : <NoAccess title="Анти-шаринг" text={PROTECT_CLOSED} />;
}

function AntishareList() {
  const phone = usePhone();
  const data = useShares();
  return phone ? <AntisharePhone data={data} /> : <AntishareDesk data={data} />;
}

export function AntishareOff({ phone }: { phone?: boolean }) {
  const text = (
    <>
      <span className="muted">Модуль «Анти-шаринг» выключен. </span>
      <Link to={MODULE_PAGE} className="pr-inline-link">
        Включить модуль
      </Link>
    </>
  );
  return phone ? (
    <p className="hp-quiet hp-card">{text}</p>
  ) : (
    <section className="card card-pad">
      <p>{text}</p>
    </section>
  );
}

function Who({ item, link }: { item: Case; link?: boolean }) {
  const name = personName(item.client, item.client_id);
  const line = contactLine(item.client);
  const contact = line === null ? 'без Telegram и почты' : line === name ? null : line;
  const body = (
    <>
      <Avatar id={item.client_id} name={name} className="rf-ava" />
      <span className="pr-cell">
        <span className="rf-name">{name}</span>
        {contact ? <span className="pr-sub">{contact}</span> : null}
      </span>
    </>
  );
  return link ? (
    <Link to={`${ANTISHARE_PAGE}/${item.subscription_id}`} className="rf-who as-go">
      {body}
    </Link>
  ) : (
    <span className="rf-who">{body}</span>
  );
}

function Row({ item, shown }: { item: Case; shown: Shown }) {
  const when = whenText(item);
  const solved = decisionText(item);
  const others = otherReasons(item);
  return (
    <div role="row" className="pt-row as-row">
      <span role="cell" className="pr-cell">
        <Who item={item} link />
      </span>
      <span role="cell" className="pr-cell">
        <span className="pt-strong">{mainReason(item)}</span>
        {others ? <span className="pr-sub">{others}</span> : null}
      </span>
      <span role="cell" className="pr-cell">
        <span>{item.limit === null ? planName(item) : `${planName(item)}, ${devicesText(item.limit)}`}</span>
        <span className="pr-sub">{untilText(item)}</span>
      </span>
      {shown === 'open' ? (
        <span role="cell" className="pr-cell">
          <span className={when.now ? 'as-now' : undefined}>{when.text}</span>
          <span className="pr-sub">{firstText(item)}</span>
        </span>
      ) : (
        <span role="cell" className="pr-cell">
          <span>{solved.title}</span>
          {solved.note ? <span className="pr-sub">{solved.note}</span> : null}
        </span>
      )}
      <span role="cell" className="as-score">
        <b>{item.score}</b>
        <span className="as-meter" aria-hidden="true">
          <span style={{ width: `${item.score}%` }} />
        </span>
      </span>
    </div>
  );
}

function emptyText(data: Data): string {
  if (data.shown === 'done') {
    return 'Здесь появятся подписки, с которыми вы разобрались';
  }
  if (data.summary?.problem) {
    return 'Подозрений нет, но последняя проверка не удалась';
  }
  return data.summary?.checked_at
    ? 'Подозрительных подписок нет'
    : 'Первые подозрения появятся минут через пятнадцать: панель смотрит, держится ли нарушение несколько проверок подряд';
}

function Amount({ found }: { found: Forecast }) {
  if (found.clients === 0) {
    return null;
  }
  return (
    <>
      <b>{found.clients}</b>
      {found.paying === 0 ? ', платящих среди них нет' : ', из них платят '}
      {found.paying === 0 ? null : <b>{found.paying}</b>}
    </>
  );
}

function ForecastLine({ preview, threshold }: { preview: Preview; threshold: number }) {
  const age = sinceDays(preview.since, Date.now());
  const week = forecastAt(preview.week, threshold);
  const month = forecastAt(preview.month, threshold);
  if (age === null || !week || !month) {
    return <>Сколько клиентов попадёт в список, будет видно после первых проверок.</>;
  }
  if (age < 7) {
    const from = `С ${dateLong(preview.since)}, когда началась проверка, таких клиентов`;
    return week.clients === 0 ? (
      <>{from} не было.</>
    ) : (
      <>
        {from} <Amount found={week} />.
      </>
    );
  }
  const long = age < 30 ? `С ${dateLong(preview.since)}` : 'За 30 дней';
  return (
    <>
      {week.clients === 0 ? (
        'За 7 дней таких клиентов не было. '
      ) : (
        <>
          За 7 дней таких клиентов было <Amount found={week} />.{' '}
        </>
      )}
      {month.clients === 0 ? (
        week.clients === 0 ? (
          `${long} тоже.`
        ) : null
      ) : (
        <>
          {long} <Amount found={month} />.
        </>
      )}
    </>
  );
}

function useThreshold(summary: ShareSummary, onSaved: () => Promise<void>) {
  const [value, setValue] = useState(summary.threshold);
  const [error, setError] = useState<string | null>(null);
  const kept = useRef(summary.threshold);

  useEffect(() => {
    kept.current = summary.threshold;
    setValue(summary.threshold);
  }, [summary.threshold]);

  useEffect(() => {
    if (value === kept.current) {
      return;
    }
    const timer = window.setTimeout(async () => {
      try {
        await api('/api/admin/modules/antishare/config', { method: 'PUT', body: { config: { threshold: value }, clear: [] } });
        kept.current = value;
        setError(null);
        await onSaved();
      } catch (err) {
        setError(failText(err, 'Порог не сохранился'));
        setValue(kept.current);
      }
    }, SAVE_MS);
    return () => window.clearTimeout(timer);
  }, [value, onSaved]);

  return { value, setValue, error };
}

function Slider({ value, onChange }: { value: number; onChange: (value: number) => void }) {
  return <AntishareSlider value={value} onChange={onChange} min={20} max={80} label="С какого балла показывать" />;
}

function leadText(measures: Measures | null, phone: boolean): string {
  if (measures && anyOn(measures)) {
    return `${ANTISHARE_LEAD} Сама панель делает с ними только то, что включено ниже.`;
  }
  return phone
    ? `${ANTISHARE_LEAD} Клиентам панель сама ничего не сделает.`
    : `${ANTISHARE_LEAD} Панель только показывает их: писать клиенту или отключать его она сама не будет.`;
}

type AlertKind = { kind: string; on: boolean; topic: string | null };
type AlertsView = { chat_id: number | null; kinds: AlertKind[] };

function useGroup() {
  const { can } = useSession();
  const allowed = can('settings');
  const [view, setView] = useState<AlertsView | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (allowed) {
      api<AlertsView>('/api/admin/alerts')
        .then(setView)
        .catch(() => setView(null));
    }
  }, [allowed]);

  const kind = view?.kinds.find((k) => k.kind === 'antishare');
  if (!view || !kind) {
    return null;
  }
  const toggle = async () => {
    setBusy(true);
    setError(null);
    try {
      setView(await api<AlertsView>('/api/admin/alerts', { method: 'PUT', body: { routes: [{ kind: kind.kind, on: !kind.on, topic: kind.topic ?? '' }] } }));
    } catch (err) {
      setError(failText(err, 'Не переключилось'));
    } finally {
      setBusy(false);
    }
  };
  return { on: kind.on, linked: view.chat_id !== null, busy, error, toggle };
}

type Group = NonNullable<ReturnType<typeof useGroup>>;

function GroupRow({ group, phone = false }: { group: Group; phone?: boolean }) {
  return (
    <div className={phone ? 'as-set phone' : 'as-set'}>
      <span className="as-set-text">
        <span className="pt-strong">Писать в группу о новых</span>
        <span className="pr-sub">
          {group.linked || group.on ? 'Имя клиента, причина и балл, без адресов' : 'Сначала подключите группу для уведомлений'}
        </span>
        {group.error ? (
          <span className="err" role="alert">
            {group.error}
          </span>
        ) : null}
      </span>
      {group.linked || group.on ? (
        <Switch on={group.on} onToggle={() => void group.toggle()} label="Писать в группу о новых подозрениях" disabled={group.busy} />
      ) : (
        <Link to="/admin/settings/alerts" className={phone ? 'hp-pill press' : 'b34 hov pr-link'}>
          <span>Подключить</span>
        </Link>
      )}
    </div>
  );
}

function skippedText(n: number): string {
  return `${n % 10 === 1 && n % 100 !== 11 ? 'Не проверяется' : 'Не проверяются'} ${count(n, 'клиент', 'клиента', 'клиентов')}`;
}

function useSkips(onChanged: () => Promise<void>) {
  const [open, setOpen] = useState(false);
  const [list, setList] = useState<Skip[] | null>(null);
  const [busy, setBusy] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setList(await api<Skip[]>(`${ANTISHARE}/skips`));
      setError(null);
    } catch (err) {
      setError(failText(err, 'Список не загрузился'));
    }
  }, []);

  const flip = () => {
    setOpen(!open);
    if (!open) {
      void load();
    }
  };

  const back = async (client: number) => {
    setBusy(client);
    try {
      await api(`${ANTISHARE}/skips/${client}`, { method: 'DELETE' });
      await Promise.all([load(), onChanged()]);
    } catch (err) {
      setError(failText(err, 'Не получилось'));
    } finally {
      setBusy(null);
    }
  };

  return { open, flip, list, busy, error, back };
}

type SkipsData = ReturnType<typeof useSkips>;

function SkipsList({ skips, phone }: { skips: SkipsData; phone?: boolean }) {
  const { can } = useSession();
  if (!skips.open) {
    return null;
  }
  return (
    <div id="as-skips" className={phone ? 'as-skips phone' : 'as-skips'}>
      {skips.error ? (
        <p className="err" role="alert">
          {skips.error}
        </p>
      ) : null}
      {skips.list === null && !skips.error ? <p className="muted">Загружаем…</p> : null}
      {skips.list?.length === 0 ? <p className="muted">Проверяются все клиенты</p> : null}
      {skips.list?.map((skip) => (
        <div key={skip.client_id} className="as-skip">
          <span className="as-set-text">
            <Link to={`/admin/clients/${skip.client_id}`} className="as-plain">
              {personName(skip.client, skip.client_id)}
            </Link>
            <span className="pr-sub">с {dateLong(skip.created_at)}</span>
          </span>
          {can('clients_write') ? (
            <button type="button" className={phone ? 'hp-pill press' : 'b34 hov'} disabled={skips.busy !== null} onClick={() => void skips.back(skip.client_id)}>
              <span>{skips.busy === skip.client_id ? 'Возвращаем…' : 'Проверять снова'}</span>
            </button>
          ) : null}
        </div>
      ))}
    </div>
  );
}

function SkipsNote({ summary, skips }: { summary: ShareSummary; skips: SkipsData }) {
  return summary.skipped > 0 || skips.open ? (
    <button type="button" className="as-link" aria-expanded={skips.open} aria-controls="as-skips" onClick={skips.flip}>
      {summary.skipped > 0 ? skippedText(summary.skipped) : 'Проверяются все клиенты'}
    </button>
  ) : (
    <span className="pr-sub">Проверяются все клиенты</span>
  );
}

function SettingsCard({ data, summary }: { data: Data; summary: ShareSummary }) {
  const threshold = useThreshold(summary, data.refresh);
  const group = useGroup();
  const skips = useSkips(data.refresh);
  return (
    <section className="card" aria-labelledby="as-set-h">
      <div className="as-limit">
        <div>
          <h2 id="as-set-h" className="section-title">
            Показывать с {threshold.value} баллов
          </h2>
          {data.preview ? (
            <p aria-live="polite">
              <ForecastLine preview={data.preview} threshold={threshold.value} />
            </p>
          ) : null}
          {threshold.error ? (
            <p className="err" role="alert">
              {threshold.error}
            </p>
          ) : null}
        </div>
        <div>
          <Slider value={threshold.value} onChange={threshold.setValue} />
          <div className="as-ends" aria-hidden="true">
            <span>20, больше подозрений</span>
            <span>80, только явные</span>
          </div>
        </div>
      </div>
      {group ? <GroupRow group={group} /> : null}
      <div className="as-set">
        <span className="as-set-text">
          <span className="pt-strong">
            Проверка раз в {count(summary.interval_minutes, 'минуту', 'минуты', 'минут')}, адреса хранятся {days(summary.keep_days)}
          </span>
          <SkipsNote summary={summary} skips={skips} />
        </span>
        <Link to={MODULE_PAGE} className="b34 hov pr-link">
          Настроить
        </Link>
      </div>
      <SkipsList skips={skips} />
    </section>
  );
}

function AntishareDesk({ data }: { data: Data }) {
  const { summary, list, shown, measures } = data;
  const items = list?.items ?? [];
  return (
    <div className="pr-page">
      <h1 className="page-title tight">Клиенты</h1>
      <ClientsTabs />
      {data.off ? (
        <AntishareOff />
      ) : (
        <>
          <p className="rf-lead as-lead">{leadText(measures, false)}</p>
          {data.error ? (
            <p className="rf-lead" role="alert">
              <span className="err rf-err">{data.error}</span>
            </p>
          ) : null}
          {summary
            ? troubles(summary).map((text) => (
                <p key={text} className="as-trouble" role="status">
                  {text}
                </p>
              ))
            : null}
          {measures ? <AntishareHalt measures={measures} onSaved={data.refresh} /> : null}
          <section className="card pr-list" aria-labelledby="as-list-h">
            <div className="pr-top">
              <span className="pr-cell">
                <h2 id="as-list-h" className="section-title">
                  Похоже на шаринг
                </h2>
                {summary ? <span className="pr-sub">{checkedText(summary)}</span> : null}
              </span>
              <div role="group" aria-label="Какие показать" className="segs">
                <button type="button" aria-pressed={shown === 'open'} onClick={() => data.show('open')}>
                  {summary?.open ? `Не разобраны: ${summary.open}` : 'Не разобраны'}
                </button>
                <button type="button" aria-pressed={shown === 'done'} onClick={() => data.show('done')}>
                  {summary?.done ? `Разобраны: ${summary.done}` : 'Разобраны'}
                </button>
              </div>
            </div>
            {list === null ? <p className="muted pr-pad">Загружаем…</p> : null}
            {list !== null && items.length === 0 && !data.error ? <p className="muted pr-pad">{emptyText(data)}</p> : null}
            {items.length ? (
              <div role="table" aria-label="Похоже на шаринг">
                <div role="row" className="pt-row as-row pr-th">
                  <span role="columnheader">Клиент</span>
                  <span role="columnheader">Почему</span>
                  <span role="columnheader">Подписка</span>
                  <span role="columnheader">{shown === 'open' ? 'Когда' : 'Решение'}</span>
                  <span role="columnheader" className="as-right">
                    Балл
                  </span>
                </div>
                {items.map((item) => (
                  <Row key={item.subscription_id} item={item} shown={shown} />
                ))}
              </div>
            ) : null}
            {list && list.next !== null ? (
              <div className="pr-pad">
                <button type="button" className="b40 hov" onClick={() => void data.loadMore()} disabled={data.more}>
                  {data.more ? 'Загружаем…' : 'Показать ещё'}
                </button>
              </div>
            ) : null}
          </section>
          {summary && measures ? <AntishareMeasures measures={measures} threshold={summary.threshold} onSaved={data.refresh} /> : null}
          {summary ? <SettingsCard data={data} summary={summary} /> : null}
        </>
      )}
    </div>
  );
}

function PhoneItem({ item, shown }: { item: Case; shown: Shown }) {
  const when = whenText(item);
  const name = personName(item.client, item.client_id);
  return (
    <li>
      <Link to={`${ANTISHARE_PAGE}/${item.subscription_id}`} className="as-pitem press">
        <Avatar id={item.client_id} name={name} className="hp-ava" />
        <span className="hp-text">
          <b>{name}</b>
          <span>{mainReason(item)}</span>
          {shown === 'open' ? (
            <span className={when.now ? 'hp-note as-now' : 'hp-note muted'}>{when.text}</span>
          ) : (
            <span className="hp-note muted">{decisionText(item).title}</span>
          )}
        </span>
        <span className="as-pscore">{item.score}</span>
      </Link>
    </li>
  );
}

function PhoneSettings({ data, summary }: { data: Data; summary: ShareSummary }) {
  const threshold = useThreshold(summary, data.refresh);
  const group = useGroup();
  const skips = useSkips(data.refresh);
  return (
    <section className="hp-group" aria-labelledby="as-pset-h">
      <h2 id="as-pset-h" className="hp-h2">
        Что показывать
      </h2>
      <div className="hp-card hp-list">
        <div className="as-plimit">
          <b>С {threshold.value} баллов</b>
          <Slider value={threshold.value} onChange={threshold.setValue} />
          {data.preview ? (
            <p className="hp-note muted" aria-live="polite">
              <ForecastLine preview={data.preview} threshold={threshold.value} />
            </p>
          ) : null}
          {threshold.error ? (
            <p className="err" role="alert">
              {threshold.error}
            </p>
          ) : null}
        </div>
        {group ? <GroupRow group={group} phone /> : null}
        <div className="as-set phone">
          <span className="as-set-text">
            <span className="pt-strong">Проверка раз в {count(summary.interval_minutes, 'минуту', 'минуты', 'минут')}</span>
            <span className="pr-sub">Адреса хранятся {days(summary.keep_days)}</span>
            <SkipsNote summary={summary} skips={skips} />
          </span>
          <Link to={MODULE_PAGE} className="hp-pill press">
            <span>Настроить</span>
          </Link>
        </div>
        <SkipsList skips={skips} phone />
      </div>
    </section>
  );
}

function AntisharePhone({ data }: { data: Data }) {
  const { summary, list, shown, measures } = data;
  const items = list?.items ?? [];
  const total = shown === 'open' ? summary?.open : summary?.done;
  const other = shown === 'open' ? summary?.done : summary?.open;
  const title = shown === 'open' ? 'Не разобраны' : 'Разобраны';
  return (
    <div className="hp pt-phone">
      <PhoneHeader title="Анти-шаринг" back={{ to: '/admin/clients', label: 'Все клиенты' }} center />
      {data.off ? (
        <AntishareOff phone />
      ) : (
        <>
          <p className="as-plead">{leadText(measures, true)}</p>
          {data.error ? (
            <p className="hp-quiet hp-card" role="alert">
              <span className="err">{data.error}</span>
            </p>
          ) : null}
          {summary
            ? troubles(summary).map((text) => (
                <p key={text} className="hp-quiet hp-card as-ptrouble" role="status">
                  {text}
                </p>
              ))
            : null}
          {measures ? <AntishareHalt measures={measures} onSaved={data.refresh} phone /> : null}
          <section className="hp-group" aria-labelledby="as-plist-h">
            <h2 id="as-plist-h" className="hp-h2">
              {total ? `${title}: ${total}` : title}
            </h2>
            {list === null ? <p className="hp-quiet hp-card">Загружаем…</p> : null}
            {list !== null && items.length === 0 && !data.error ? <p className="hp-quiet hp-card">{emptyText(data)}</p> : null}
            {items.length ? (
              <ul className="hp-card hp-list np-ul">
                {items.map((item) => (
                  <PhoneItem key={item.subscription_id} item={item} shown={shown} />
                ))}
              </ul>
            ) : null}
            {list && list.next !== null ? (
              <button type="button" className="pr-padd press" onClick={() => void data.loadMore()} disabled={data.more}>
                {data.more ? 'Загружаем…' : 'Показать ещё'}
              </button>
            ) : null}
            {summary ? <p className="hp-quiet as-pchecked">{checkedText(summary)}</p> : null}
            {shown === 'done' || other ? (
              <button type="button" className="as-pother press" onClick={() => data.show(shown === 'open' ? 'done' : 'open')}>
                {shown === 'open' ? `Показать разобранные: ${other}` : 'Показать неразобранные'}
              </button>
            ) : null}
          </section>
          {summary && measures ? <AntishareMeasuresPhone measures={measures} threshold={summary.threshold} onSaved={data.refresh} /> : null}
          {summary ? <PhoneSettings data={data} summary={summary} /> : null}
        </>
      )}
    </div>
  );
}
