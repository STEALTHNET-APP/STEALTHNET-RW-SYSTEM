import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { Link, useLocation } from 'react-router';
import { api, ApiError } from '../lib/api';
import { dateTime } from '../lib/format';
import { t } from '../lib/i18n';
import { Icon } from '../lib/icons';
import { TgSpan, TgText } from '../lib/TgText';
import { Card, useCabinet } from './CabinetApp';
import { bellCount, cardFits, clockOf, NEWS, NEWS_PATH, splitNews, type NewsButton, type NewsFeed, type NewsItem, type NewsNotice, type NewsVideo } from './newsDesk';
import { noticeTitle } from './noticeTitles';
import './news.css';

const CARD_BUTTONS = 2;

export function NewsBell({ className, size, named }: { className: string; size: number; named?: boolean }) {
  const { news } = useCabinet();
  const { pathname } = useLocation();
  if (!news) {
    return null;
  }
  const count = bellCount(news.unread);
  return (
    <Link
      to={NEWS_PATH}
      className={`${className} cb-bell`}
      title={named ? undefined : t('Уведомления')}
      aria-label={count ? t('Уведомления, непрочитанных: {n}', { n: news.unread }) : t('Уведомления')}
      aria-current={pathname.startsWith(NEWS_PATH) ? 'page' : undefined}
    >
      <Icon name="bell" size={size} />
      {named ? <span className="cb-side-name">{t('Уведомления')}</span> : null}
      {count ? (
        <span className="cb-bell-n" aria-hidden="true">
          {count}
        </span>
      ) : null}
    </Link>
  );
}

function NewsLinks({ buttons, small, onPick }: { buttons: NewsButton[]; small?: boolean; onPick?: () => void }) {
  return (
    <div className="cb-news-btns">
      {buttons.map((button, index) => {
        const className = `${index === 0 ? 'cb-main' : 'cb-second'}${small ? ' sm' : ''}`;
        return button.path ? (
          <Link key={index} to={button.path} className={className} onClick={onPick}>
            {button.text}
          </Link>
        ) : (
          <a key={index} href={button.url} target="_blank" rel="noopener noreferrer" className={className} onClick={onPick}>
            {button.text}
          </a>
        );
      })}
    </div>
  );
}

function useBroken(url: string | undefined): [boolean, () => void] {
  const [broken, setBroken] = useState<string | null>(null);
  return [url !== undefined && broken === url, () => setBroken(url ?? null)];
}

function NewsClip({ video, card }: { video: NewsVideo; card?: boolean }) {
  const [playing, setPlaying] = useState(false);
  const [poster, setPoster] = useState(video.poster);
  const frame = { aspectRatio: `${video.width} / ${video.height}` };
  const className = card ? 'cb-clip card' : 'cb-clip';
  if (video.missing) {
    return (
      <span className={`${className} gone`} style={frame} role="img" aria-label={t('Видео недоступно')}>
        <span className="cb-clip-gone">{t('Видео недоступно')}</span>
      </span>
    );
  }
  if (playing) {
    return <video className={`${className} on`} style={frame} src={video.url} poster={poster ?? undefined} controls autoPlay playsInline aria-label={t('Видео')} />;
  }
  const time = clockOf(video.duration);
  return (
    <button type="button" className={className} style={frame} onClick={() => setPlaying(true)} aria-label={t('Смотреть видео, {time}', { time })}>
      {poster ? <img src={poster} alt="" decoding="async" loading={card ? undefined : 'lazy'} onError={() => setPoster(null)} /> : null}
      <span className="cb-clip-play" aria-hidden="true" />
      {video.duration > 0 ? (
        <span className="cb-clip-time" aria-hidden="true">
          {time}
        </span>
      ) : null}
    </button>
  );
}

export function NewsCard() {
  const { news, dropNews } = useCabinet();
  const { pathname } = useLocation();
  const card = news?.card ?? null;
  if (!card || !cardFits(pathname)) {
    return null;
  }
  return <Corner key={card.id} item={card} onClose={() => dropNews(card.id, 'close')} onPick={() => dropNews(card.id, 'click')} />;
}

const seen = new Set<number>();

function cardParts(item: NewsItem): { title: string | null; body: string | null } {
  return item.notice ? { title: null, body: item.text } : splitNews(item.text);
}

function NoticeHead({ notice }: { notice: NewsNotice }) {
  const name = noticeTitle(notice.kind);
  return (
    <strong className="cb-newscard-title cb-note-head">
      <Icon name={notice.icon} size={18} />
      {name ?? t('Уведомление')}
    </strong>
  );
}

function Corner({ item, onClose, onPick }: { item: NewsItem; onClose: () => void; onPick: () => void }) {
  const { title, body } = useMemo(() => cardParts(item), [item]);
  const [broken, setBroken] = useBroken(item.image?.url);
  const [cut, setCut] = useState(false);
  const box = useRef<HTMLDivElement | null>(null);
  const image = broken ? null : item.image;
  const more = cut || item.buttons.length > CARD_BUTTONS;

  useEffect(() => {
    if (seen.has(item.id)) {
      return;
    }
    seen.add(item.id);
    api(`${NEWS}/${item.id}/seen`, { method: 'POST', body: {} }).catch(() => undefined);
  }, [item.id]);

  useLayoutEffect(() => {
    const el = box.current;
    if (!el) {
      return;
    }
    const check = () => setCut(el.scrollHeight - el.clientHeight > 2);
    check();
    const watch = new ResizeObserver(check);
    watch.observe(el);
    return () => watch.disconnect();
  }, [body]);

  return (
    <aside className={image || item.video ? 'cb-newscard' : 'cb-newscard plain'} data-part="news" aria-label={item.notice ? t('Уведомление') : t('Новость')}>
      {item.video ? (
        <div className="cb-newscard-pic">
          <NewsClip video={item.video} card />
        </div>
      ) : image ? (
        <Link to={NEWS_PATH} className="cb-newscard-pic" tabIndex={-1} aria-hidden="true">
          <img src={image.url} width={image.width} height={image.height} alt="" decoding="async" onError={setBroken} />
        </Link>
      ) : null}
      <button type="button" className="cb-newscard-x" aria-label={t('Закрыть')} onClick={onClose}>
        <Icon name="close" size={18} />
      </button>
      <div className="cb-newscard-in">
        {item.notice ? <NoticeHead notice={item.notice} /> : null}
        {title ? (
          <strong className="cb-newscard-title">
            <TgSpan html={title} />
          </strong>
        ) : null}
        {body ? (
          <div ref={box} className="cb-newscard-text">
            <TgText html={body} />
          </div>
        ) : null}
        {more ? (
          <Link to={NEWS_PATH} className="cb-accent-link cb-newscard-more">
            {t('Читать полностью')}
          </Link>
        ) : null}
        {item.buttons.length > 0 ? <NewsLinks buttons={item.buttons.slice(0, CARD_BUTTONS)} small onPick={onPick} /> : null}
      </div>
    </aside>
  );
}

function NoticeRow({ item, notice }: { item: NewsItem; notice: NewsNotice }) {
  const button = item.buttons[0];
  const name = noticeTitle(notice.kind);
  return (
    <article className="cb-card cb-note" aria-label={name ?? undefined}>
      <span className="cb-note-ico" aria-hidden="true">
        <Icon name={notice.icon} size={20} />
      </span>
      <div className="cb-note-in">
        <p className="cb-news-when">
          <time dateTime={item.at}>{dateTime(item.at)}</time>
          {item.unread ? <span className="cb-news-new">{t('Новое')}</span> : null}
        </p>
        <TgText html={item.text} className="cb-note-text" />
        {button?.path ? (
          <Link to={button.path} className="cb-accent-link cb-note-go">
            {button.text}
          </Link>
        ) : null}
      </div>
    </article>
  );
}

function NewsRow({ item }: { item: NewsItem }) {
  if (item.notice) {
    return <NoticeRow item={item} notice={item.notice} />;
  }
  return <BroadcastRow item={item} />;
}

function BroadcastRow({ item }: { item: NewsItem }) {
  const { title, body } = useMemo(() => splitNews(item.text), [item.text]);
  const [broken, setBroken] = useBroken(item.image?.url);
  const image = broken ? null : item.image;
  return (
    <article className={item.video ? 'cb-card cb-news clip' : image ? 'cb-card cb-news pic' : 'cb-card cb-news'}>
      {item.video ? (
        <NewsClip video={item.video} />
      ) : image ? (
        <a className="cb-news-pic" href={image.url} target="_blank" rel="noopener noreferrer" aria-label={t('Открыть картинку')}>
          <img src={image.url} width={image.width} height={image.height} alt="" loading="lazy" decoding="async" onError={setBroken} />
        </a>
      ) : null}
      <div className="cb-news-in">
        <p className="cb-news-when">
          <time dateTime={item.at}>{dateTime(item.at)}</time>
          {item.unread ? <span className="cb-news-new">{t('Новое')}</span> : null}
        </p>
        {title ? (
          <h2 className="cb-h2">
            <TgSpan html={title} />
          </h2>
        ) : null}
        {body ? <TgText html={body} className="cb-news-text" /> : null}
        {item.buttons.length > 0 ? <NewsLinks buttons={item.buttons} small /> : null}
      </div>
    </article>
  );
}

export function NewsPage() {
  const { news, setNews } = useCabinet();
  const [items, setItems] = useState<NewsItem[] | null>(null);
  const [next, setNext] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const unread = news?.unread ?? 0;
  const known = useRef(unread);

  const load = useCallback(
    async (after: string | null) => {
      setBusy(true);
      setError(null);
      try {
        const page = await api<NewsFeed>(after ? `${NEWS}?after=${encodeURIComponent(after)}` : NEWS);
        setItems((prev) => (after && prev ? [...prev, ...page.items] : page.items));
        setNext(page.next);
        if (!after) {
          api<{ unread: number }>(`${NEWS}/read`, { method: 'POST', body: { at: page.now } })
            .then((left) => setNews({ unread: left.unread, card: null }))
            .catch(() => undefined);
        }
      } catch (err) {
        setError(err instanceof ApiError ? err.message : t('Уведомления не загрузились'));
      } finally {
        setBusy(false);
      }
    },
    [setNews],
  );

  useEffect(() => {
    void load(null);
  }, [load]);

  useEffect(() => {
    if (unread > known.current) {
      void load(null);
    }
    known.current = unread;
  }, [unread, load]);

  return (
    <div className="cb-history">
      <header className="cb-pay-head">
        <h1 className="cb-title">{t('Уведомления')}</h1>
      </header>
      {items === null && !error ? <p className="cb-muted">{t('Загружаем уведомления…')}</p> : null}
      {items && items.length === 0 ? (
        <Card label={t('Уведомления')}>
          <p className="cb-ink2">{t('Уведомлений пока нет. Здесь появятся новости и сообщения о подписке.')}</p>
        </Card>
      ) : null}
      {(items ?? []).map((item) => (
        <NewsRow key={item.id} item={item} />
      ))}
      {error ? (
        <div className="cb-btns">
          <p className="cb-error" role="alert">
            {error}
          </p>
          <button type="button" className="cb-second sm" onClick={() => void load(items && items.length > 0 ? next : null)} disabled={busy}>
            {t('Повторить')}
          </button>
        </div>
      ) : null}
      {next && !error ? (
        <button type="button" className="cb-second cb-more" onClick={() => void load(next)} disabled={busy}>
          {busy ? t('Загружаем…') : t('Показать ещё')}
        </button>
      ) : null}
    </div>
  );
}
