import { useRef, useState, type DragEvent, type ReactNode } from 'react';
import { uploadWithProgress } from '../../lib/api';
import { Icon } from '../../lib/icons';
import { ACCEPT_ANY, ACCEPT_PHOTO, clock, fileProblem, fileSize, kindOf, wholeMb, type MediaKind } from './files';
import { BASE, count, failText, hasBot, hasEmail, imageUrl, isVideo, posterUrl, type Channel, type Image, type Options } from './model';
import { RemotePanel, useRemoteVideo, type RemoteVideo } from './TelegramVideo';
import { botName, holder, lacking, lackingLine, reachable, type BotRef } from './remote';

type Props = {
  options: Options;
  channel: Channel;
  image: Image | null;
  busy: string | null;
  setBusy: (busy: string | null) => void;
  onChange: (image: Image | null) => void;
  onAwait: (awaiting: boolean) => void;
  automatic?: boolean;
};

type Sending = { kind: MediaKind; loaded: number; total: number };

function Uploading({ sending, onCancel }: { sending: Sending; onCancel: () => void }) {
  const share = sending.total > 0 ? Math.min(100, Math.round((sending.loaded / sending.total) * 100)) : 0;
  return (
    <div className="bc-sending" role="status">
      <span className="bc-sending-line">
        <span>
          {sending.kind === 'video' ? 'Загружаем видео' : 'Загружаем картинку'}: {fileSize(sending.loaded)} из {fileSize(sending.total)}
        </span>
        <button type="button" className="bc-link" onClick={onCancel}>
          Отменить
        </button>
      </span>
      <span className="bc-bar wide" role="progressbar" aria-label="Загрузка файла" aria-valuemin={0} aria-valuemax={100} aria-valuenow={share}>
        <span style={{ width: `${share}%` }} />
      </span>
    </div>
  );
}

function describe(image: Image): string {
  const size = image.size > 0 ? fileSize(image.size) : null;
  const parts = isVideo(image)
    ? [`${image.width} × ${image.height}`, image.telegram ? null : 'MP4', size, image.telegram ? 'хранится в Telegram' : null]
    : [image.content_type === 'image/png' ? 'PNG' : 'JPEG', size];
  return parts.filter((part) => part !== null).join(', ');
}

function Attached({ image, busy, onReplace, onRemove }: { image: Image; busy: string | null; onReplace: () => void; onRemove: () => void }) {
  const src = imageUrl(image.id);
  const video = isVideo(image);
  return (
    <div className="bc-image">
      {video ? (
        <span className="bc-thumb bc-frame">
          {image.poster ? (
            <img src={posterUrl(image.id)} alt="Обложка видео" />
          ) : image.telegram ? null : (
            <video src={`${src}#t=0.1`} preload="metadata" muted playsInline aria-label="Видео сообщения" />
          )}
          <span className="bc-time">{clock(image.duration)}</span>
        </span>
      ) : (
        <img src={src} alt="Картинка сообщения" className="bc-thumb" />
      )}
      <span className="bc-image-info">
        <span>{video ? `Видео ${clock(image.duration)}` : `${image.width} × ${image.height}`}</span>
        <span className="cap">{describe(image)}</span>
      </span>
      <button type="button" className="btn-line hov" onClick={onReplace} disabled={busy !== null}>
        Заменить
      </button>
      <button type="button" className="bc-link bad" onClick={onRemove} disabled={busy !== null}>
        Убрать
      </button>
    </div>
  );
}

function ChannelNote({ channel, video }: { channel: Channel; video: boolean }) {
  if (channel === 'site') {
    return video ? <span className="err">Видео на сайте не показывается: уберите его или загрузите картинку.</span> : null;
  }
  if (video && !hasBot(channel)) {
    return <span className="err">Видео уходит только в Telegram: для письма уберите видео или загрузите картинку.</span>;
  }
  if (video && hasEmail(channel)) {
    return <span className="warn-line">В письмо видео не попадёт: письмо уйдёт с текстом и кнопками.</span>;
  }
  if (!hasBot(channel)) {
    return <span className="cap">В письмо можно приложить только картинку: видео уходит только в Telegram.</span>;
  }
  return null;
}

type MissingProps = { image: Image; bots: BotRef[]; remote: RemoteVideo; busy: string | null; automatic: boolean };

function Missing({ image, bots, remote, busy, automatic }: MissingProps) {
  const without = lacking(image, bots);
  if (without.length === 0) {
    return null;
  }
  return (
    <div className="bc-missing">
      <span className="warn-line">{lackingLine(without, automatic)}</span>
      {without.map((bot) =>
        remote.open?.image === image.id && remote.open.asked.bot.id === bot.id ? (
          <RemotePanel key={bot.id} remote={remote} source={holder(image, bots)} />
        ) : bot.username ? (
          <span key={bot.id} className="bc-remote-btns">
            <button type="button" className="btn-line hov" onClick={() => void remote.ask(bot, image.id)} disabled={busy !== null || remote.asking}>
              Отправить видео в {botName(bot)}
            </button>
          </span>
        ) : (
          <span key={bot.id} className="cap">
            {bot.name ? `Бот «${bot.name}»` : 'Основной бот'} ещё не подключился к Telegram: ссылка на него появится, когда он заработает.
          </span>
        ),
      )}
    </div>
  );
}

export function MediaBlock({ options, channel, image, busy, setBusy, onChange, onAwait, automatic = false }: Props) {
  const file = useRef<HTMLInputElement>(null);
  const control = useRef<AbortController | null>(null);
  const [sending, setSending] = useState<Sending | null>(null);
  const [over, setOver] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const bot = hasBot(channel);
  const site = channel === 'site';
  const limits = options.limits;
  const viaBot = reachable(options.bots)[0] ?? null;
  const change = (next: Image | null) => {
    setProblem(null);
    onChange(next);
  };
  const remote = useRemoteVideo(change, onAwait);
  const replacing = remote.open !== null && remote.open.image === null;

  const askRemote = () => {
    setProblem(null);
    void remote.ask(viaBot, null);
  };

  const remove = () => {
    if (remote.open) {
      remote.cancel();
    }
    change(null);
  };

  const start = async (picked: File | undefined) => {
    if (!picked || busy !== null) {
      return;
    }
    const refusal = fileProblem(picked, limits, bot);
    const kind = kindOf(picked);
    if (refusal !== null || (kind !== 'photo' && kind !== 'video')) {
      setProblem(refusal ?? 'Нужна картинка JPEG или PNG или видео MP4');
      return;
    }
    const abort = new AbortController();
    control.current = abort;
    setBusy('upload');
    setProblem(null);
    setSending({ kind, loaded: 0, total: picked.size });
    try {
      const uploaded = await uploadWithProgress<Image>(
        `${BASE}/images`,
        picked,
        (progress) => setSending({ kind, loaded: progress.loaded, total: progress.total || picked.size }),
        abort.signal,
      );
      if (remote.open) {
        remote.cancel();
      }
      change(uploaded);
    } catch (err) {
      if (!(err instanceof DOMException && err.name === 'AbortError')) {
        setProblem(failText(err, kind === 'video' ? 'Видео не загрузилось' : 'Картинка не загрузилась'));
      }
    } finally {
      control.current = null;
      setSending(null);
      setBusy(null);
    }
  };

  const drop = (event: DragEvent<HTMLElement>) => {
    event.preventDefault();
    setOver(false);
    void start(event.dataTransfer.files[0]);
  };

  let body: ReactNode;
  if (sending) {
    body = <Uploading sending={sending} onCancel={() => control.current?.abort()} />;
  } else if (image) {
    body = (
      <>
        <Attached image={image} busy={busy} onReplace={image.telegram && viaBot ? askRemote : () => file.current?.click()} onRemove={remove} />
        {replacing ? <RemotePanel remote={remote} source={null} /> : <Missing image={image} bots={options.bots} remote={remote} busy={busy} automatic={automatic} />}
      </>
    );
  } else if (replacing) {
    body = <RemotePanel remote={remote} source={null} />;
  } else {
    body = (
      <span className="bc-drop-line">
        <button type="button" className="btn-line hov bc-upload" onClick={() => file.current?.click()} disabled={busy !== null}>
          <Icon name="paperclip" size={18} />
          &nbsp;{bot ? 'Загрузить файл' : 'Загрузить картинку'}
        </button>
        {bot && viaBot ? (
          <button type="button" className="btn-line hov" onClick={askRemote} disabled={busy !== null || remote.asking}>
            Видео через Telegram
          </button>
        ) : null}
        <span className="cap">или перетащите файл сюда</span>
      </span>
    );
  }

  return (
    <section
      className={`sec bc-media ${over ? 'over' : ''}`}
      aria-labelledby="bc-image-h"
      onDragOver={(event) => {
        event.preventDefault();
        setOver(true);
      }}
      onDragLeave={() => setOver(false)}
      onDrop={drop}
    >
      <div className="sec-head">
        <h2 id="bc-image-h" className="section-title">
          {site ? 'Картинка' : 'Картинка или видео'}
        </h2>
        {site ? (
          <span className="muted">Необязательно. JPEG или PNG до {wholeMb(limits.image_bytes)}. Высокую картинку карточка в углу обрезает сверху и снизу, лучше всего подходит 1280 × 640.</span>
        ) : (
          <span className="muted">
            Необязательно. Картинка JPEG или PNG до {wholeMb(limits.image_bytes)}, видео MP4 до {wholeMb(limits.video_bytes)}
            {viaBot ? ', через Telegram — до 2\u00a0ГБ' : ''}. Текст к ним — подпись, до {count(limits.caption)} знаков.
          </span>
        )}
      </div>
      <div className="row">
        <div className="rc">
          <input
            ref={file}
            className="sr-only"
            type="file"
            accept={bot ? ACCEPT_ANY : ACCEPT_PHOTO}
            id="bc-file"
            tabIndex={-1}
            onChange={(e) => {
              void start(e.target.files?.[0]);
              e.target.value = '';
            }}
          />
          {body}
          {problem || (remote.problem && !remote.open) ? (
            <span className="err" role="alert">
              {problem ?? remote.problem}
            </span>
          ) : null}
          <ChannelNote channel={channel} video={isVideo(image) || sending?.kind === 'video'} />
        </div>
      </div>
    </section>
  );
}
