import { useEffect, useMemo, useState } from 'react';
import { api } from '../../lib/api';
import { useSession } from '../session';
import { MessageFields, TestFields, checkMessage, messageFrom, subjectOf, toDraft, toSpec, type MessageValue, type Note } from './Message';
import { ChannelPreview } from './Preview';
import { ClientList, useClientList } from './ClientList';
import { SiteFields } from './Site';
import { siteBody, siteFrom, siteReach, siteShown, siteTail, untilProblem, type SiteDraft } from './siteShow';
import {
  BASE,
  addresses,
  at,
  clients,
  conditionsOf,
  count,
  hasBot,
  hasEmail,
  isLegacy,
  reachText,
  reachTotal,
  surveyOf,
  failText,
  localInput,
  zoneLabel,
  type Audience,
  type Broadcast,
  type Channel,
  type Options,
  type Reach,
} from './model';
import { usePhone } from '../../lib/media';
import { useSearchParams } from 'react-router';
import { FilterBar, filterCount } from '../clients/Conditions';
import { readParams, toAudience, type Conditions } from '../clients/filters';
import { AWAITING } from './remote';
import { SavedTemplate, TemplateAsk } from './Template';
import { cleanName, suggestName } from './templateName';
import '../form.css';

function fromLink(cond: Conditions): Conditions {
  return cond.status === 'blocked' ? { ...cond, status: null } : cond;
}

function fromAnswer(params: URLSearchParams): Audience | null {
  const answer = params.get('leaving');
  const title = params.get('reason');
  if (answer && title) {
    return { kind: 'leaving', answer, title };
  }
  const survey = Number(params.get('survey'));
  const question = params.get('question');
  return survey > 0 && question && title ? { kind: 'survey', survey_id: survey, question, option: params.get('option') || null, title } : null;
}

function useSkipped(survey: number | null, audienceKey: string, channel: Channel): number {
  const [skipped, setSkipped] = useState(0);
  useEffect(() => {
    setSkipped(0);
    const audience = JSON.parse(audienceKey) as Audience | null;
    if (survey === null || !audience) {
      return;
    }
    let alive = true;
    const timer = window.setTimeout(() => {
      api<{ skipped: number }>(`/api/admin/m/leaving/surveys/${survey}/skipped`, { method: 'POST', body: { audience, channel } })
        .then((found) => alive && setSkipped(found.skipped))
        .catch(() => undefined);
    }, 250);
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
  }, [survey, audienceKey, channel]);
  return skipped;
}

function nextHour(): Date {
  const date = new Date(Date.now() + 3_600_000);
  date.setMinutes(0, 0, 0);
  return date;
}

type Props = {
  options: Options;
  initial: Broadcast | null;
  template?: boolean;
  onSaved: (broadcast: Broadcast) => void;
  onCopy: (broadcast: Broadcast) => void;
  onDeleted: () => void;
};

export function Composer({ options, initial, template = false, onSaved, onCopy, onDeleted }: Props) {
  const { me, can } = useSession();
  const phone = usePhone();
  const [params] = useSearchParams();
  const limits = options.limits;
  const start: Audience = initial?.audience ?? fromAnswer(params) ?? toAudience(fromLink(readParams(params)));
  const [id, setId] = useState<number | null>(initial?.id ?? null);
  const [message, setMessage] = useState<MessageValue>(() => messageFrom(initial));
  const [site, setSite] = useState<SiteDraft>(() => siteFrom(initial?.site));
  const [cond, setCond] = useState<Conditions>(() => conditionsOf(start));
  const [legacy, setLegacy] = useState<Audience | null>(isLegacy(start) ? start : null);
  const [source, setSource] = useState<'filter' | 'list'>(start.kind === 'list' ? 'list' : 'filter');
  const list = useClientList(start.kind === 'list' ? start : null, limits);
  const byList = legacy === null && source === 'list';
  const [reach, setReach] = useState<Reach | null>(null);
  const [reachError, setReachError] = useState<string | null>(null);
  const [when, setWhen] = useState<'now' | 'later'>('now');
  const [later, setLater] = useState(() => localInput(nextHour()));
  const [confirm, setConfirm] = useState<'send' | 'delete' | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [note, setNote] = useState<Note | null>(null);
  const [tried, setTried] = useState(false);
  const [awaiting, setAwaiting] = useState(false);
  const [name, setName] = useState(initial?.template ?? '');
  const [naming, setNaming] = useState(false);
  const [kept, setKept] = useState<{ template: Broadcast; key: string } | null>(null);
  const title = cleanName(name);

  const termOk = (cond.ends === null || cond.ends > 0) && (cond.ended === null || cond.ended > 0);
  const audience: Audience | null = legacy ?? (source === 'list' ? list.value : termOk ? toAudience(cond) : null);
  const audienceKey = JSON.stringify(audience);

  const { channel, subject, text, image, poster, buttons } = message;
  const change = (patch: Partial<MessageValue>) => setMessage((current) => ({ ...current, ...patch }));
  const subjectValue = subjectOf(message);
  const siteOn = options.site.enabled;
  const onSite = siteOn && siteShown(site, channel);
  const keepsSite = siteOn || Boolean(initial?.site);
  const body = useMemo(
    () => ({
      channel,
      subject: subjectValue,
      text,
      image_id: image?.id ?? null,
      poster_id: poster?.id ?? null,
      buttons: buttons.map(toSpec),
      audience,
      site: keepsSite ? siteBody(site, channel) : undefined,
    }),
    [channel, subjectValue, text, image, poster, buttons, audience, site, keepsSite],
  );
  const bodyKey = JSON.stringify(template ? { ...body, name: title } : body);
  const [savedKey, setSavedKey] = useState(() => (initial ? bodyKey : ''));
  const dirty = bodyKey !== savedKey;

  useEffect(() => {
    const wanted = JSON.parse(audienceKey) as Audience | null;
    if (!wanted) {
      setReach(null);
      return;
    }
    let alive = true;
    const timer = window.setTimeout(() => {
      api<Reach>(`${BASE}/audience`, { method: 'POST', body: { audience: wanted } })
        .then((value) => {
          if (alive) {
            setReach(value);
            setReachError(null);
          }
        })
        .catch((err) => {
          if (alive) {
            setReach(null);
            setReachError(failText(err, 'Не получилось посчитать получателей'));
          }
        });
    }, 250);
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
  }, [audienceKey]);

  const check = checkMessage(message, options, tried);
  const { contentOk, mailOff, siteOff } = check;
  const laterDate = new Date(later);
  const laterOk =
    when === 'now' ||
    (!Number.isNaN(laterDate.getTime()) &&
      laterDate.getTime() > Date.now() + 60_000 &&
      laterDate.getTime() < Date.now() + limits.schedule_days * 86_400_000);
  const siteFromTime = when === 'later' && !Number.isNaN(laterDate.getTime()) ? laterDate : new Date();
  const siteOk = !onSite || untilProblem(site, siteFromTime, limits.site_days) === null;
  const siteTotal = siteReach(reach, onSite);
  const total = reach ? reachTotal(reach, channel) : null;
  const skipped = useSkipped(surveyOf(buttons.map(toSpec)), audienceKey, channel);
  const nobody = total !== null && total === 0 && siteTotal === 0;
  const canSend = contentOk && audience !== null && laterOk && siteOk && !mailOff && !siteOff && !(when === 'now' && nobody) && busy === null;

  const persist = async (): Promise<Broadcast> => {
    const path = template ? 'templates' : 'broadcasts';
    const payload = template ? { name: title, ...body } : body;
    const saved =
      id === null
        ? await api<Broadcast>(`${BASE}/${path}`, { method: 'POST', body: payload })
        : await api<Broadcast>(`${BASE}/${path}/${id}`, { method: 'PUT', body: payload });
    const normalized = {
      channel: saved.channel,
      subject: saved.subject,
      text: saved.text,
      image_id: saved.image?.id ?? null,
      poster_id: saved.poster?.id ?? null,
      buttons: saved.buttons.map((b) => toSpec(toDraft(b))),
      audience: saved.audience,
      site: keepsSite ? siteBody(siteFrom(saved.site), saved.channel) : undefined,
    };
    setId(saved.id);
    setSite(siteFrom(saved.site));
    setMessage((current) => ({ ...current, subject: saved.subject ?? '', text: saved.text, buttons: saved.buttons.map(toDraft) }));
    if (template) {
      setName(saved.template ?? title);
    }
    setSavedKey(JSON.stringify(template ? { ...normalized, name: saved.template ?? title } : normalized));
    onSaved(saved);
    return saved;
  };

  const ready = (): boolean => {
    setTried(true);
    if (template && !title) {
      setNote({ text: 'Напишите название шаблона', tone: 'bad' });
      return false;
    }
    if (!text.trim()) {
      setNote({ text: 'Напишите текст сообщения', tone: 'bad' });
      return false;
    }
    if (!audience) {
      setNote({ text: byList ? 'Загрузите список клиентов или выберите получателей по условиям' : 'Выберите, кому отправить', tone: 'bad' });
      return false;
    }
    return true;
  };

  const save = async () => {
    if (!ready()) {
      return;
    }
    setBusy('save');
    setNote(null);
    try {
      await persist();
      setNote({ text: template ? 'Шаблон сохранён' : 'Черновик сохранён', tone: 'ok' });
    } catch (err) {
      setNote({ text: failText(err, template ? 'Шаблон не сохранился' : 'Черновик не сохранился'), tone: 'bad' });
    } finally {
      setBusy(null);
    }
  };

  const createFrom = async () => {
    if (id === null || (dirty && !ready())) {
      return;
    }
    setBusy('create');
    setNote(null);
    try {
      if (dirty) {
        await persist();
      }
      onCopy(await api<Broadcast>(`${BASE}/broadcasts/${id}/copy`, { method: 'POST' }));
    } catch (err) {
      setNote({ text: failText(err, 'Рассылка не создалась'), tone: 'bad' });
      setBusy(null);
    }
  };

  const keep = (named: string) => api<Broadcast>(`${BASE}/templates`, { method: 'POST', body: { name: named, ...body } });

  const startNaming = () => {
    setTried(true);
    if (!text.trim()) {
      setNote({ text: 'Напишите текст сообщения', tone: 'bad' });
      return;
    }
    if (!audience) {
      setNote({ text: byList ? 'Загрузите список клиентов или выберите получателей по условиям' : 'Выберите, кому отправить', tone: 'bad' });
      return;
    }
    setNote(null);
    setKept(null);
    setConfirm(null);
    setNaming(true);
  };

  const namingAsk = naming ? (
    <TemplateAsk
      limit={limits.template_name}
      suggest={suggestName(text, hasEmail(channel) ? subjectValue : null, limits.template_name)}
      save={keep}
      onCancel={() => setNaming(false)}
      onSaved={(saved) => {
        setNaming(false);
        setKept({ template: saved, key: bodyKey });
      }}
    />
  ) : null;

  const nameRow = template ? (
    <div className="row">
      <label className="rl" htmlFor="bc-tpl-name">
        Название
      </label>
      <div className="rc">
        <input
          id="bc-tpl-name"
          className="field"
          value={name}
          maxLength={limits.template_name}
          placeholder="Например: Плановые работы"
          aria-invalid={tried && !title}
          onChange={(e) => {
            setName(e.target.value);
            setNote(null);
          }}
        />
        {tried && !title ? <span className="err">Напишите название шаблона</span> : <span className="cap">Видно только в панели, клиенты его не увидят</span>}
      </div>
    </div>
  ) : undefined;

  const heldByVideo = (): boolean => {
    if (awaiting) {
      setConfirm(null);
      setNote({ text: AWAITING, tone: 'bad' });
    }
    return awaiting;
  };

  const send = async () => {
    if (heldByVideo()) {
      return;
    }
    setBusy('send');
    setNote(null);
    try {
      const saved = await persist();
      const atIso = when === 'later' ? laterDate.toISOString() : null;
      const started = await api<Broadcast>(`${BASE}/broadcasts/${saved.id}/send`, { method: 'POST', body: { at: atIso } });
      setConfirm(null);
      onSaved(started);
    } catch (err) {
      setConfirm(null);
      setNote({ text: failText(err, 'Рассылка не отправилась'), tone: 'bad' });
    } finally {
      setBusy(null);
    }
  };

  const remove = async () => {
    if (id === null) {
      onDeleted();
      return;
    }
    setBusy('delete');
    try {
      await api(`${BASE}/broadcasts/${id}`, { method: 'DELETE' });
      onDeleted();
    } catch (err) {
      setConfirm(null);
      setNote({ text: failText(err, template ? 'Шаблон не удалился' : 'Черновик не удалился'), tone: 'bad' });
      setBusy(null);
    }
  };

  const preview = (
    <ChannelPreview
      channel={channel}
      subject={subject}
      text={text}
      image={image}
      poster={poster}
      buttons={buttons.map(toSpec)}
      brand={me.brand_name}
      site={onSite ? { card: site.card } : null}
    />
  );
  const recipients = reach === null ? null : reachText(reach, channel);
  const sendLabel =
    when === 'later'
      ? laterOk
        ? `Запланировать на ${at(laterDate.toISOString())}`
        : 'Запланировать'
      : channel === 'site'
        ? siteTotal > 0
          ? `Показать ${clients(siteTotal)}`
          : 'Показать на сайте'
        : total && total > 0
          ? channel === 'bot' && reach
            ? `Отправить ${clients(reach.recipients)}`
            : channel === 'email' && reach
              ? `Отправить на${'\u00a0'}${addresses(reach.emails)}`
              : reach
                ? `Отправить: ${count(reach.recipients)} в${'\u00a0'}бот, ${count(reach.emails)} на${'\u00a0'}почту`
                : `Отправить: ${count(total)}`
          : 'Отправить';

  return (
    <div className="bc-grid">
      <div className="bc-col">
        <MessageFields
          options={options}
          value={message}
          onChange={change}
          check={check}
          tried={tried}
          busy={busy}
          setBusy={setBusy}
          onNote={setNote}
          onAwait={setAwaiting}
          preview={preview}
          placeholder="Например: Подключили новые серверы в Нидерландах — скорость выше, пинг ниже. Обновите подписку в приложении."
          subjectPlaceholder="Например: Новые серверы в Нидерландах"
          extra={nameRow}
          onSite={onSite}
        />

        {siteOn ? (
          <SiteFields
            options={options}
            channel={channel}
            value={site}
            from={siteFromTime}
            onChange={(patch) => {
              setSite((current) => ({ ...current, ...patch }));
              setNote(null);
            }}
          />
        ) : null}

        <section className="sec" aria-labelledby="bc-who-h">
          <div className="sec-head">
            <h2 id="bc-who-h" className="section-title">
              Кому
            </h2>
            <span className="muted">
              {byList
                ? 'Сообщение получат только клиенты из списка.'
                : template
                  ? 'Условия перейдут в рассылку из шаблона, получатели соберутся в момент её отправки.'
                  : 'Список получателей соберётся в момент отправки.'}
              {channel === 'site'
                ? ' Бот и почта клиентам для этого не нужны.'
                : channel === 'bot'
                  ? ' Тем, кто остановил бота, сообщение не уходит.'
                  : channel === 'email'
                    ? ' Тем, кто отписался от рассылок, письмо не уходит.'
                    : ' Кто остановил бота, не получит сообщение в бот, кто отписался от рассылок — письмо.'}
            </span>
          </div>
          {legacy ? (
            <div className="row">
              <div className="rc">
                <span>
                  <b>{legacy.kind === 'leaving' ? `Ответили «${legacy.title}» на «Почему уходят»` : legacy.kind === 'survey' ? `Ответили в опросе: ${legacy.title}` : initial?.audience_label}</b>
                </span>
                <span className="cap">
                  {legacy.kind === 'leaving'
                    ? 'Сообщение получат все, кто так ответил боту. Можно выбрать получателей по другим условиям.'
                    : legacy.kind === 'survey'
                      ? 'Сообщение получат все, кто так ответил. Можно выбрать получателей по другим условиям.'
                    : 'Условие из прежней версии рассылок, работает как раньше. Чтобы поменять, переведите его в новые условия.'}
                </span>
                <span>
                  <button type="button" className="b38" onClick={() => setLegacy(null)}>
                    Изменить условия
                  </button>
                </span>
              </div>
            </div>
          ) : (
            <div className="row">
              <div className="rc">
                <span className="segs" role="group" aria-label="Как выбрать получателей">
                  <button type="button" aria-pressed={source === 'filter'} onClick={() => setSource('filter')}>
                    По условиям
                  </button>
                  <button type="button" aria-pressed={source === 'list'} onClick={() => setSource('list')}>
                    Список клиентов
                  </button>
                </span>
                {source === 'list' ? (
                  <ClientList list={list} limits={limits} />
                ) : (
                  <>
                    <FilterBar value={cond} onChange={setCond} options={options.filter} currency={me.currency} money={can('money')} mode="broadcast" phone={phone} />
                    {filterCount(cond, 'broadcast') === 0 ? <span className="cap">Без условий рассылка уйдёт всем клиентам</span> : null}
                  </>
                )}
              </div>
            </div>
          )}
          <div className="bc-reach" aria-live="polite">
            {reachError ? (
              <span className="err">{reachError}</span>
            ) : !audience ? (
              <span className="muted">{byList ? 'Загрузите список, чтобы посчитать получателей' : 'Уточните аудиторию'}</span>
            ) : reach === null ? (
              <span className="muted">Считаем получателей…</span>
            ) : (
              <>
                {hasBot(channel) ? (
                  <span className="bc-reach-line">
                    <span>
                      В бот: <strong className="num">{count(reach.recipients)}</strong>
                    </span>
                    {reach.stopped > 0 ? <span className="muted">ещё у {count(reach.stopped)} бот остановлен — им не отправим</span> : null}
                  </span>
                ) : null}
                {hasEmail(channel) ? (
                  <span className="bc-reach-line">
                    <span>
                      На почту: <strong className="num">{count(reach.emails)}</strong>
                    </span>
                    {reach.unsubscribed > 0 ? <span className="muted">ещё {addresses(reach.unsubscribed)} отписались — им не отправим</span> : null}
                  </span>
                ) : null}
                {onSite ? (
                  <span className="bc-reach-line">
                    <span>
                      На сайте: <strong className="num">{count(siteTotal)}</strong>
                    </span>
                  </span>
                ) : null}
                {skipped > 0 ? <span className="muted">Не отправим {clients(skipped)}: недавно уже был опрос или опросы отключены</span> : null}
              </>
            )}
          </div>
        </section>

        {channel === 'site' ? null : (
          <TestFields
            options={options}
            value={message}
            check={check}
            busy={busy}
            setBusy={setBusy}
            onTried={() => setTried(true)}
            lead={template ? 'Отправьте шаблон себе и посмотрите, как сообщение выглядит у клиента.' : 'Отправьте рассылку себе и посмотрите, как она выглядит у клиента.'}
          />
        )}

        {template ? (
          <section className="sec" aria-labelledby="bc-tpl-h">
            <div className="sec-head">
              <h2 id="bc-tpl-h" className="section-title">
                Шаблон
              </h2>
              <span className="muted">
                Шаблон не отправляется. «Создать рассылку» откроет черновик с этим сообщением и условиями: его можно поправить и отправить, шаблон
                останется как был.
              </span>
            </div>
            {confirm === 'delete' ? (
              <div className="bc-ask" role="group" aria-label="Подтверждение удаления">
                <p>
                  Удалить шаблон? <span className="muted">Рассылки, созданные из него, останутся. Вернуть шаблон не получится.</span>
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
                {id !== null ? (
                  <button type="button" className="btn-main btn" onClick={() => void createFrom()} disabled={busy !== null}>
                    {busy === 'create' ? 'Создаём…' : dirty ? 'Сохранить и создать рассылку' : 'Создать рассылку'}
                  </button>
                ) : null}
                <button
                  type="button"
                  className={id === null ? 'btn-main btn' : 'btn-line hov'}
                  onClick={() => void save()}
                  disabled={busy !== null || (id !== null && !dirty)}
                >
                  {busy === 'save' ? 'Сохраняем…' : 'Сохранить шаблон'}
                </button>
                {id !== null ? (
                  <button type="button" className="bc-link bad" onClick={() => setConfirm('delete')} disabled={busy !== null}>
                    Удалить шаблон
                  </button>
                ) : null}
                <span role="status" className={note?.tone === 'bad' ? 'bad' : undefined}>
                  {note?.text ?? (id !== null && dirty ? 'Есть несохранённые изменения' : '')}
                </span>
              </div>
            )}
          </section>
        ) : (
        <section className="sec" aria-labelledby="bc-send-h">
          <div className="sec-head">
            <h2 id="bc-send-h" className="section-title">
              Отправка
            </h2>
            <span className="muted">
              {hasBot(channel) ? 'Telegram принимает около 25 сообщений в секунду: тысяча получателей — примерно минута. ' : ''}
              {hasEmail(channel) ? 'Письма уходят по два в секунду, чтобы почтовый сервис не начал отказывать: тысяча писем — около восьми минут.' : ''}
              {channel === 'site' ? 'На сайте сообщение появляется сразу у всех.' : ''}
            </span>
          </div>
          <div className="row">
            <span className="rl">Когда</span>
            <div className="rc">
              <span className="segs" role="group" aria-label="Когда отправить">
                <button type="button" aria-pressed={when === 'now'} onClick={() => setWhen('now')}>
                  Сейчас
                </button>
                <button type="button" aria-pressed={when === 'later'} onClick={() => setWhen('later')}>
                  Запланировать
                </button>
              </span>
              {when === 'later' ? (
                <>
                  <input
                    className="field bc-when"
                    type="datetime-local"
                    value={later}
                    min={localInput(new Date(Date.now() + 120_000))}
                    max={localInput(new Date(Date.now() + limits.schedule_days * 86_400_000))}
                    aria-label="Дата и время отправки"
                    aria-invalid={!laterOk}
                    onChange={(e) => setLater(e.target.value)}
                  />
                  <span className={laterOk ? 'cap' : 'err'}>
                    {laterOk ? `Время этого устройства, ${zoneLabel()}` : `Выберите время позже текущего, не дальше ${limits.schedule_days} дней`}
                  </span>
                </>
              ) : null}
            </div>
          </div>
          {confirm === 'send' ? (
            <div className="bc-ask" role="group" aria-label="Подтверждение отправки">
              {channel === 'site' ? (
                <p>
                  {when === 'now' ? (
                    <>
                      Покажем <strong>{clients(siteTotal)}</strong> в личном кабинете сразу после подтверждения.{' '}
                    </>
                  ) : (
                    <>
                      Сообщение появится в личном кабинете <strong>{at(laterDate.toISOString())}</strong>. Получатели соберутся в этот момент
                      {siteTotal > 0 ? `, сейчас его показали бы ${clients(siteTotal)}` : ''}.{' '}
                    </>
                  )}
                  <span className="muted">Убрать с сайта можно в любой момент.</span>
                </p>
              ) : when === 'now' ? (
                <p>
                  Сообщение уйдёт <strong>{recipients ?? 'получателям'}</strong> сразу после подтверждения.{siteTail(siteTotal)}{' '}
                  <span className="muted">Отправку можно остановить, пока она идёт: у тех, кому уже ушло, сообщение останется.</span>
                </p>
              ) : (
                <p>
                  Сообщение уйдёт <strong>{at(laterDate.toISOString())}</strong>. Получатели соберутся в этот момент
                  {recipients ? `, сейчас оно ушло бы ${recipients}` : ''}. <span className="muted">До этого времени отправку можно отменить.</span>
                </p>
              )}
              <div className="bc-ask-btns">
                <button type="button" className="btn-main btn" onClick={() => void send()} disabled={!canSend}>
                  {busy === 'send' ? 'Отправляем…' : when === 'now' ? 'Отправить' : 'Запланировать'}
                </button>
                <button type="button" className="btn-line hov" onClick={() => setConfirm(null)} disabled={busy !== null}>
                  Не отправлять
                </button>
              </div>
            </div>
          ) : confirm === 'delete' ? (
            <div className="bc-ask" role="group" aria-label="Подтверждение удаления">
              <p>Удалить черновик? Вернуть его не получится.</p>
              <div className="bc-ask-btns">
                <button type="button" className="btn-bad" onClick={() => void remove()} disabled={busy !== null}>
                  {busy === 'delete' ? 'Удаляем…' : 'Удалить'}
                </button>
                <button type="button" className="btn-line hov" onClick={() => setConfirm(null)} disabled={busy !== null}>
                  Оставить
                </button>
              </div>
            </div>
          ) : naming ? (
            namingAsk
          ) : (
            <div className="bc-actions">
              <button
                type="button"
                className="btn-main btn"
                onClick={() => {
                  setTried(true);
                  if (!heldByVideo() && canSend) {
                    setConfirm('send');
                  }
                }}
                disabled={busy !== null || (tried && !canSend)}
              >
                {sendLabel}
              </button>
              <button type="button" className="btn-line hov" onClick={() => void save()} disabled={busy !== null || (id !== null && !dirty)}>
                {busy === 'save' ? 'Сохраняем…' : 'Сохранить черновик'}
              </button>
              <button type="button" className="btn-line hov" onClick={startNaming} disabled={busy !== null}>
                Сохранить как шаблон
              </button>
              {id !== null ? (
                <button type="button" className="bc-link bad" onClick={() => setConfirm('delete')} disabled={busy !== null}>
                  Удалить черновик
                </button>
              ) : null}
              <span role="status" className={note?.tone === 'bad' ? 'bad' : undefined}>
                {note?.text ??
                  (kept && kept.key === bodyKey ? (
                    <SavedTemplate template={kept.template} />
                  ) : when === 'now' && nobody ? (
                    'В этой аудитории некому отправить'
                  ) : id !== null && dirty ? (
                    'Есть несохранённые изменения'
                  ) : (
                    ''
                  ))}
              </span>
            </div>
          )}
        </section>
        )}
      </div>
      <aside className="bc-side">{preview}</aside>
    </div>
  );
}
