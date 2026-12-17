import { useCallback, useEffect, useRef, useState } from 'react';
import { Link, useNavigate, useParams } from 'react-router';
import { api, ApiError } from '../lib/api';
import { useChatEnd } from '../lib/chatScroll';
import { dateLong, dateTime } from '../lib/format';
import { msg, t } from '../lib/i18n';
import { Icon } from '../lib/icons';
import { CLIENT_LIVE, useEvery, useLive, usePoke, useSerial } from '../lib/live';
import { supportLink, supportTickets } from '../lib/support';
import { aiAnswering, aiName, aiTyping, authorName, handoffAfter, MAX_BODY, ticketTitle, visibleMessages, type ChatThread, type TicketBrief } from '../lib/supportChat';
import { AttachButton, DraftList, MessageFiles, useAttachments, type FileLimits } from '../lib/ticketFiles';
import { freshFirst, ticketMark, unreadCount, waitingTicket, type TicketMark } from '../lib/tickets';
import { Card, useCabinet } from './CabinetApp';
import { FaqPage } from './Faq';

const FILES = '/api/client/support/files';
const TICKETS = '/api/client/support/tickets';
const LIST_REFRESH = 20_000;
const THREAD_REFRESH = 5_000;
const TYPING_REFRESH = 2_500;

const MARKS: Record<TicketMark, { text: string; tone: string }> = {
  fresh: { text: msg('Новый ответ'), tone: 'accent' },
  answered: { text: msg('Есть ответ'), tone: 'ink2' },
  waiting: { text: msg('Ждёт ответа'), tone: 'muted' },
  closed: { text: msg('Закрыто'), tone: 'muted' },
};

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function ticketState(ticket: TicketBrief): { text: string; tone: string } {
  const mark = MARKS[ticketMark(ticket)];
  return { text: t(mark.text), tone: mark.tone };
}

function LinkCard({ url, alone }: { url: string; alone: boolean }) {
  const telegram = /^https:\/\/(t\.me|telegram\.me)\//i.test(url) || url.startsWith('tg://');
  return (
    <a className="cb-card cb-help hov" href={url} target="_blank" rel="noreferrer">
      <span>
        <strong>{alone ? t('Написать в поддержку') : t('Чат поддержки')}</strong>
        <span className="cb-small cb-muted">{telegram ? t('Откроется чат в Telegram') : t('Откроется страница поддержки')}</span>
      </span>
      <Icon name="chevron-right" size={20} />
    </a>
  );
}

function FaqCard() {
  return (
    <Link className="cb-card cb-help hov" to="/cabinet/help/faq">
      <span>
        <strong>{t('Частые вопросы')}</strong>
        <span className="cb-small cb-muted">{t('Возможно, ответ уже есть')}</span>
      </span>
      <Icon name="chevron-right" size={20} />
    </Link>
  );
}

export function HelpPage() {
  const { site } = useCabinet();
  const { id } = useParams();
  if (id === 'faq' && site.faq) {
    return <FaqPage />;
  }
  const ticketId = id ? Number.parseInt(id, 10) : null;
  if (ticketId && Number.isFinite(ticketId)) {
    return <TicketPage key={ticketId} id={ticketId} />;
  }
  const link = supportLink(site);
  const tickets = supportTickets(site);
  return <TicketsPage link={link} tickets={tickets} ai={tickets && site.support_ai?.cabinet === true} limits={site.support_files ?? null} />;
}

function TicketsPage({ link, tickets, ai, limits }: { link: string | null; tickets: boolean; ai: boolean; limits: FileLimits | null }) {
  const navigate = useNavigate();
  const { site, setUnread } = useCabinet();
  const [list, setList] = useState<TicketBrief[] | null>(null);
  const [lost, setLost] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [body, setBody] = useState('');
  const [busy, setBusy] = useState(false);
  const files = useAttachments(FILES, limits);
  const canSend = (body.trim() !== '' || files.ids.length > 0) && files.ready;

  const load = useSerial(async () => {
    try {
      const found = await api<TicketBrief[]>(TICKETS);
      setList(found);
      setUnread(unreadCount(found));
      setLost(null);
    } catch (err) {
      setLost(failText(err, t('Обращения не загрузились')));
    }
  });
  const poke = usePoke(() => void load());
  const live = useLive(CLIENT_LIVE, poke);
  useEvery(live === 'down', LIST_REFRESH, () => void load());

  useEffect(() => {
    void load();
  }, [load]);

  const send = async () => {
    const text = body.trim();
    if (!canSend || busy) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const res = await api<{ ticket_id: number }>(TICKETS, { method: 'POST', body: { body: text, files: files.ids } });
      setBody('');
      files.reset();
      navigate(`/cabinet/help/${res.ticket_id}`);
    } catch (err) {
      setError(failText(err, t('Сообщение не отправилось')));
    } finally {
      setBusy(false);
    }
  };

  const rows = freshFirst(list ?? []);
  const waiting = waitingTicket(rows);
  const problem = error ?? (list ? null : lost);
  const [waitingBefore, waitingAfter] = waiting ? t('Обращение №{id} ещё ждёт ответа. Дополнить его можно {link}.', { id: waiting.id }).split('{link}') : [];

  return (
    <div className="cb-history">
      <header className="cb-pay-head">
        <h1 className="cb-title">{t('Помощь')}</h1>
        <p className="cb-lead muted">
          {tickets
            ? ai
              ? t('Опишите вопрос — сначала ответит {ai}. Если он не справится или вы попросите, подключится оператор.', { ai: aiName() })
              : link
                ? t('Напишите здесь — ответ появится на этой странице. Или откройте чат поддержки.')
                : t('Опишите вопрос — ответ появится на этой странице.')
            : link || !site.faq
              ? t('Поддержка отвечает в чате — кнопка ниже откроет его.')
              : t('Здесь собраны ответы на частые вопросы.')}
        </p>
      </header>
      {site.faq ? <FaqCard /> : null}
      {link ? <LinkCard url={link} alone={!tickets} /> : null}
      {tickets ? (
        <Card className="cb-newticket" label={t('Новое обращение')}>
          <h2 className="cb-h2">{waiting ? t('Ещё вопрос') : t('Новое обращение')}</h2>
          {waiting ? (
            <p className="cb-small cb-muted">
              {waitingBefore}
              <Link to={`/cabinet/help/${waiting.id}`} className="cb-accent-link">
                {t('в переписке')}
              </Link>
              {waitingAfter}
            </p>
          ) : null}
          <label className="cb-field">
            <span className="cb-sr">{t('Сообщение')}</span>
            <textarea
              rows={4}
              maxLength={MAX_BODY}
              value={body}
              placeholder={t('Что случилось? Например: не подключается iPhone, после оплаты не продлилась подписка')}
              onChange={(e) => setBody(e.target.value)}
              onPaste={(e) => {
                if (files.enabled && e.clipboardData.files.length) {
                  e.preventDefault();
                  files.add(e.clipboardData.files);
                }
              }}
              disabled={busy}
            />
          </label>
          <DraftList files={files} prefix="cb" disabled={busy} />
          <div className="cb-btns">
            <button type="button" className="cb-main" onClick={() => void send()} disabled={busy || !canSend}>
              {busy ? t('Отправляем…') : t('Отправить')}
            </button>
            <AttachButton files={files} className="cb-text cb-clip" disabled={busy} label={t('Прикрепить файл')} />
          </div>
        </Card>
      ) : null}
      {problem ? (
        <p className="cb-error" role="alert">
          {problem}
        </p>
      ) : null}
      {rows.length > 0 ? (
        <Card className="cb-paylist" label={t('Обращения')}>
          <ul className="cb-payrows">
            {rows.map((ticket) => {
              const st = ticketState(ticket);
              return (
                <li key={ticket.id} className="cb-payrow cb-ticketrow">
                  <Link to={`/cabinet/help/${ticket.id}`} className="cb-ticketlink">
                    <span className="cb-payrow-main">
                      <strong>{ticketTitle(ticket)}</strong>
                      <span className="cb-small cb-muted">{dateTime(ticket.status === 'closed' && ticket.closed_at ? ticket.closed_at : ticket.updated_at)}</span>
                    </span>
                    <span className="cb-payrow-side">
                      <span className={`cb-small cb-status ${st.tone}`}>{st.text}</span>
                    </span>
                  </Link>
                </li>
              );
            })}
          </ul>
        </Card>
      ) : null}
    </div>
  );
}

function TicketPage({ id }: { id: number }) {
  const { site, setUnread } = useCabinet();
  const [thread, setThread] = useState<ChatThread | null>(null);
  const [lost, setLost] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [body, setBody] = useState('');
  const [busy, setBusy] = useState(false);
  const [ask, setAsk] = useState(false);
  const files = useAttachments(FILES, site.support_files ?? null);
  const canSend = (body.trim() !== '' || files.ids.length > 0) && files.ready;
  const list = useRef<HTMLOListElement>(null);
  const bottom = useRef<HTMLDivElement>(null);
  const remember = useChatEnd(list, bottom, thread);
  const typing = aiTyping(thread);

  const show = useCallback(
    (next: ChatThread) => {
      remember();
      setThread(next);
      setUnread(next.unread ?? 0);
    },
    [setUnread, remember],
  );

  const load = useSerial(async () => {
    try {
      show(await api<ChatThread>(`${TICKETS}/${id}`));
      setLost(null);
    } catch (err) {
      setLost(err instanceof ApiError && err.status === 404 ? t('Обращение не найдено') : failText(err, t('Обращение не загрузилось')));
    }
  });
  const poke = usePoke(() => void load());
  const live = useLive(CLIENT_LIVE, (event) => {
    if (event.type === 'resync') {
      poke();
      return;
    }
    for (const change of event.changes) {
      if (change.id === id) {
        if (change.kind === 'deleted') {
          setThread(null);
        }
        poke();
      }
    }
  });
  useEvery(live === 'down', typing ? TYPING_REFRESH : THREAD_REFRESH, () => void load());

  useEffect(() => {
    void load();
  }, [load]);

  const reply = async () => {
    const text = body.trim();
    if (!canSend || busy) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      show(await api<ChatThread>(`${TICKETS}/${id}`, { method: 'POST', body: { body: text, files: files.ids } }));
      setBody('');
      files.reset();
    } catch (err) {
      setError(failText(err, t('Сообщение не отправилось')));
    } finally {
      setBusy(false);
    }
  };

  const callOperator = async () => {
    setBusy(true);
    setError(null);
    try {
      show(await api<ChatThread>(`${TICKETS}/${id}/operator`, { method: 'POST', body: {} }));
    } catch (err) {
      setError(failText(err, t('Не получилось позвать оператора')));
    } finally {
      setBusy(false);
    }
  };

  const close = async () => {
    setBusy(true);
    try {
      await api(`${TICKETS}/${id}/close`, { method: 'POST', body: {} });
      setAsk(false);
      await load();
    } catch (err) {
      setError(failText(err, t('Обращение не закрылось')));
    } finally {
      setBusy(false);
    }
  };

  const ticket = thread?.ticket ?? null;
  const problem = error ?? (thread ? null : lost);
  const st = ticket ? ticketState(ticket) : null;
  const closed = ticket?.status === 'closed';
  const messages = visibleMessages(thread);
  const handoff = handoffAfter(thread);
  const answering = aiAnswering(thread);
  const link = supportLink(site);
  const handoffNote = (
    <li key="handoff" className="cb-chat-note">
      {t('Вопрос передан оператору. Ответ придёт сюда.')}
    </li>
  );

  return (
    <div className="cb-history">
      <header className="cb-pay-head">
        <Link to="/cabinet/help" className="cb-accent-link cb-back">
          <Icon name="chevron-left" size={18} />
          {t('Все обращения')}
        </Link>
        <h1 className="cb-title">{t('Обращение №{id}', { id })}</h1>
        {ticket && st ? (
          <p className="cb-lead muted">
            {t('{state} · открыто {date}', { state: st.text, date: dateLong(ticket.created_at, true) })}
          </p>
        ) : null}
      </header>
      {problem ? (
        <p className="cb-error" role="alert">
          {problem}
        </p>
      ) : null}
      {!thread && !problem ? <p className="cb-muted">{t('Загружаем переписку…')}</p> : null}
      {thread ? (
        <Card className="cb-thread" label={t('Переписка')}>
          <ol className="cb-msgs" ref={list}>
            {messages.map((m, i) => {
              const mine = m.author === 'client';
              const key = `${m.created_at}-${i}`;
              return [
                handoff === i ? handoffNote : null,
                m.author === 'system' ? (
                  <li key={key} className="cb-chat-note">
                    {m.body}
                  </li>
                ) : (
                  <li key={key} className={mine ? 'cb-msg mine' : 'cb-msg'}>
                    <span className="cb-msg-who cb-small">{authorName(m.author)}</span>
                    {m.body ? <span className="cb-msg-body">{m.body}</span> : null}
                    <MessageFiles files={m.attachments} base={FILES} prefix="cb" box={[280, 240]} />
                    <span className="cb-msg-at cb-small cb-muted">{dateTime(m.created_at)}</span>
                  </li>
                ),
              ];
            })}
            {handoff !== null && handoff >= messages.length ? handoffNote : null}
            {typing ? (
              <li className="cb-chat-note" aria-live="polite">
                {t('{ai} пишет ответ…', { ai: aiName() })}
              </li>
            ) : null}
          </ol>
          <div ref={bottom} />
          {closed ? (
            <div className="cb-thread-end">
              <p className="cb-ink2">{t('Обращение закрыто. Если вопрос остался, начните новое.')}</p>
              <div className="cb-btns">
                <Link to="/cabinet/help" className="cb-main">
                  {t('Новое обращение')}
                </Link>
                {link ? (
                  <a className="cb-second" href={link} target="_blank" rel="noreferrer">
                    {t('Чат поддержки')}
                  </a>
                ) : null}
              </div>
            </div>
          ) : (
            <div className="cb-reply">
              <label className="cb-field">
                <span className="cb-sr">{t('Ответ')}</span>
                <textarea
                  rows={3}
                  maxLength={MAX_BODY}
                  value={body}
                  placeholder={t('Напишите сообщение')}
                  onChange={(e) => setBody(e.target.value)}
                  onPaste={(e) => {
                    if (files.enabled && e.clipboardData.files.length) {
                      e.preventDefault();
                      files.add(e.clipboardData.files);
                    }
                  }}
                  disabled={busy}
                />
              </label>
              <DraftList files={files} prefix="cb" disabled={busy} />
              <div className="cb-btns">
                <button type="button" className="cb-main" onClick={() => void reply()} disabled={busy || !canSend}>
                  {busy ? t('Отправляем…') : t('Отправить')}
                </button>
                <AttachButton files={files} className="cb-text cb-clip" disabled={busy} label={t('Прикрепить файл')} />
                {answering ? (
                  <button type="button" className="cb-text" onClick={() => void callOperator()} disabled={busy}>
                    {t('Позвать оператора')}
                  </button>
                ) : null}
                {!ask ? (
                  <button type="button" className="cb-text" onClick={() => setAsk(true)} disabled={busy}>
                    {t('Вопрос решён, закрыть')}
                  </button>
                ) : null}
              </div>
              {ask ? (
                <div className="cb-ask">
                  <p>
                    <strong>{t('Закрыть обращение?')}</strong> {t('Писать в него больше будет нельзя, но можно начать новое.')}
                  </p>
                  <span className="cb-ask-btns">
                    <button type="button" className="cb-main sm" onClick={() => void close()} disabled={busy}>
                      {t('Закрыть')}
                    </button>
                    <button type="button" className="cb-cancel" onClick={() => setAsk(false)} disabled={busy}>
                      {t('Отменить')}
                    </button>
                  </span>
                </div>
              ) : null}
            </div>
          )}
        </Card>
      ) : null}
    </div>
  );
}
