import { useEffect, useRef, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { Icon } from '../../lib/icons';
import { TelegramText } from '../pages/telegram';
import { clock } from './files';
import { themed } from '../pages/mailLayout';
import { BASE, hasBot, hasEmail, imageUrl, isVideo, posterUrl, type ButtonSpec, type Channel, type Image, type Poster } from './model';
import { premiumCount } from './emoji';
import { SitePreview } from './Site';
import { subjectFor, textFor, type Sample } from './promo';
import '../pages/bot.css';

type Props = {
  text: string;
  image: Image | null;
  buttons: ButtonSpec[];
  className?: string;
};

function Clip({ image }: { image: Image }) {
  const [playing, setPlaying] = useState(false);
  const src = imageUrl(image.id);
  if (image.missing) {
    return <span className="bt-preview-img bt-clip-blank" style={{ aspectRatio: `${image.width} / ${image.height}` }} title="Файл ролика пропал с диска панели" />;
  }
  if (image.telegram) {
    return (
      <span className="bt-clip still" title="Ролик хранится в Telegram: посмотреть его можно в чате с ботом">
        {image.poster ? (
          <img src={posterUrl(image.id)} alt="Обложка видео" className="bt-preview-img" />
        ) : (
          <span className="bt-preview-img bt-clip-blank" style={{ aspectRatio: `${image.width} / ${image.height}` }} />
        )}
        <span className="bt-clip-time">{clock(image.duration)}</span>
        <span className="bt-clip-play" aria-hidden="true" />
      </span>
    );
  }
  if (playing) {
    return <video src={src} className="bt-preview-img bt-clip" controls autoPlay playsInline aria-label="Видео сообщения" />;
  }
  return (
    <button type="button" className="bt-clip" onClick={() => setPlaying(true)} aria-label="Посмотреть видео">
      <video src={`${src}#t=0.1`} className="bt-preview-img" preload="metadata" muted playsInline tabIndex={-1} />
      <span className="bt-clip-time">{clock(image.duration)}</span>
      <span className="bt-clip-play" aria-hidden="true" />
    </button>
  );
}

export function Preview({ text, image, buttons, className }: Props) {
  return (
    <div className={`bc-preview ${className ?? ''}`} aria-label="Как увидит клиент">
      <span className="bc-preview-cap">Так увидит клиент</span>
      <div className="bt-preview">
        {image && isVideo(image) ? <Clip key={image.id} image={image} /> : image ? <img src={imageUrl(image.id)} alt="" className="bt-preview-img" /> : null}
        {text.trim() ? (
          <div className="bt-bubble">
            <TelegramText html={text} />
          </div>
        ) : (
          <span className="cap">Здесь появится текст сообщения</span>
        )}
      </div>
      {buttons.length ? (
        <div className="bc-keys">
          {buttons.map((button, index) => (
            <span key={index} className={`bt-tg-btn bc-key ${button.style ?? ''}`}>
              {button.emoji_id ? <span className="bt-icon" title="Значок из премиум-эмодзи" aria-hidden="true" /> : null}
              <span>{button.text.trim() || 'Кнопка'}</span>
              {button.url !== undefined && !button.section ? <Icon name="external" size={13} /> : null}
            </span>
          ))}
        </div>
      ) : null}
      {premiumCount(text) || buttons.some((button) => button.emoji_id) ? (
        <span className="cap bc-preview-note">Премиум-эмодзи здесь показаны обычными и подчёркнуты пунктиром, значок кнопки — серым квадратом.</span>
      ) : null}
    </div>
  );
}

type MailProps = {
  subject: string;
  text: string;
  image: Image | null;
  buttons: ButtonSpec[];
  brand: string;
  sample?: Sample | null;
};

type Letter = { subject: string; html: string };

export function MailPreview({ subject, text, image, buttons, brand, sample }: MailProps) {
  const [html, setHtml] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const asked = useRef(0);
  const video = isVideo(image);
  const imageId = image && !video ? image.id : null;
  const filled = text.trim() !== '';
  const ask = JSON.stringify({ subject, text, image_id: imageId, buttons, ...sample });
  const title = sample ? subjectFor(subject, sample) : subject;

  useEffect(() => {
    const ticket = ++asked.current;
    if (!filled) {
      setHtml(null);
      setProblem(null);
      return;
    }
    const timer = window.setTimeout(() => {
      api<Letter>(`${BASE}/letter`, { method: 'POST', body: JSON.parse(ask) as unknown })
        .then((letter) => {
          if (ticket === asked.current) {
            setHtml(letter.html);
            setProblem(null);
          }
        })
        .catch((err: unknown) => {
          if (ticket === asked.current) {
            setProblem(err instanceof ApiError ? err.message : 'Письмо не собралось');
          }
        });
    }, 400);
    return () => window.clearTimeout(timer);
  }, [ask, filled]);

  return (
    <div className="bc-preview" aria-label="Как выглядит письмо">
      <span className="bc-preview-cap">Так выглядит письмо</span>
      <div className="bc-mail">
        <div className="bc-mail-head">
          <span className="bc-mail-from">{brand}</span>
          <span className="bc-mail-subject">{title.trim() || 'Тема письма'}</span>
        </div>
        {video ? <span className="cap">Видео в письмо не попадёт: его увидят только в Telegram.</span> : null}
        {!filled ? (
          <span className="cap">Здесь появится текст письма</span>
        ) : html ? (
          <iframe
            className="bc-mail-frame"
            title="Письмо"
            sandbox="allow-same-origin"
            srcDoc={themed(html, 'light')}
            onLoad={(event) => {
              const frame = event.currentTarget;
              const root = frame.contentDocument?.documentElement;
              if (!root) {
                return;
              }
              frame.style.height = '0px';
              frame.style.height = `${root.scrollHeight}px`;
            }}
          />
        ) : problem ? null : (
          <span className="cap">Собираем письмо…</span>
        )}
        {problem ? <span className="err">{problem}</span> : null}
      </div>
    </div>
  );
}

type ChannelProps = {
  channel: Channel;
  subject: string;
  text: string;
  image: Image | null;
  buttons: ButtonSpec[];
  brand: string;
  sample?: Sample | null;
  site?: { card: boolean } | null;
  poster?: Poster | null;
};

const VIEWS = { bot: 'Telegram', email: 'Письмо', site: 'Сайт' };

export function ChannelPreview({ channel, subject, text, image, buttons, brand, sample, site, poster = null }: ChannelProps) {
  const views = [hasBot(channel) ? 'bot' : null, hasEmail(channel) ? 'email' : null, site || channel === 'site' ? 'site' : null].filter(
    (view): view is keyof typeof VIEWS => view !== null,
  );
  const [picked, setPicked] = useState<keyof typeof VIEWS>(channel === 'email' ? 'email' : 'bot');
  const shown = views.includes(picked) ? picked : views[0];
  const filled = sample ? textFor(text, sample) : text;
  return (
    <div className="bc-preview-wrap">
      {views.length > 1 ? (
        <span className="segs bc-preview-tabs" role="group" aria-label="Что показать">
          {views.map((view) => (
            <button key={view} type="button" aria-pressed={shown === view} onClick={() => setPicked(view)}>
              {VIEWS[view]}
            </button>
          ))}
        </span>
      ) : null}
      {shown === 'site' ? (
        <SitePreview text={filled} image={image} poster={poster} buttons={buttons} card={site?.card ?? false} />
      ) : shown === 'email' ? (
        <MailPreview subject={subject} text={text} image={image} buttons={buttons} brand={brand} sample={sample} />
      ) : (
        <Preview text={filled} image={image} buttons={buttons} />
      )}
    </div>
  );
}
