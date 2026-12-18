import { useRef, useState, type DragEvent, type ReactNode } from 'react';
import { api, uploadWithProgress } from '../../lib/api';
import { Icon } from '../../lib/icons';
import { uploadInParts, type PartIo, type UploadState } from './chunked';
import { ACCEPT_ANY, ACCEPT_PHOTO, bigOnDisk, clock, fileProblem, fileSize, kindOf, wholeMb, type MediaKind } from './files';
import { BASE, count, coverUrl, failText, hasBot, hasEmail, imageUrl, isVideo, posterUrl, type Channel, type Image, type Options, type Poster } from './model';
import { Cover } from './Cover';
import { RemotePanel, useRemoteVideo, type RemoteVideo } from './TelegramVideo';
import { botName, holder, lacking, lackingLine, reachable, type BotRef } from './remote';

type Props = {
  options: Options;
  channel: Channel;
  image: Image | null;
  poster?: Poster | null;
  busy: string | null;
  setBusy: (busy: string | null) => void;
  onChange: (image: Image | null) => void;
  onPoster?: (poster: Poster) => void;
  onAwait: (awaiting: boolean) => void;
  automatic?: boolean;
  onSite?: boolean;
};

type Sending = { kind: MediaKind; loaded: number; total: number; waiting?: boolean; parts?: boolean };

function stopped(): DOMException {
  return new DOMException('aborted', 'AbortError');
}

function partIo(picked: File, signal: AbortSignal): PartIo<Image> {
  return {
    begin: () => api<UploadState>(`${BASE}/uploads`, { method: 'POST', body: { name: picked.name, size: picked.size, modified: picked.lastModified }, signal }),
    status: (key) => api<UploadState>(`${BASE}/uploads/${key}`, { signal }),
    put: (key, at, part, onSent) => uploadWithProgress<UploadState>(`${BASE}/uploads/${key}?at=${at}`, part, (progress) => onSent(progress.loaded), signal, 'PUT'),
    finish: (key) => api<Image>(`${BASE}/uploads/${key}/finish`, { method: 'POST', signal }),
    wait: (ms) =>
      new Promise<void>((resolve, reject) => {
        if (signal.aborted) {
          reject(stopped());
          return;
        }
        const timer = setTimeout(resolve, ms);
        signal.addEventListener(
          'abort',
          () => {
            clearTimeout(timer);
            reject(stopped());
          },
          { once: true },
        );
      }),
  };
}

function Uploading({ sending, onCancel }: { sending: Sending; onCancel: () => void }) {
  const share = sending.total > 0 ? Math.min(100, Math.round((sending.loaded / sending.total) * 100)) : 0;
  return (
    <div className="bc-sending" role="status">
      <span className="bc-sending-line">
        <span>
          {sending.waiting
            ? `Связь прервалась, продолжим с ${fileSize(sending.loaded)} из ${fileSize(sending.total)}, как только она вернётся`
            : `${sending.kind === 'video' ? 'Загружаем видео' : 'Загружаем картинку'}: ${fileSize(sending.loaded)} из ${fileSize(sending.total)}`}
        </span>
        <button type="button" className="bc-link" onClick={onCancel}>
          Отменить
        </button>
      </span>
      <span className="bc-bar wide" role="progressbar" aria-label="Загрузка файла" aria-valuemin={0} aria-valuemax={100} aria-valuenow={share}>
        <span style={{ width: `${share}%` }} />
      </span>
      {sending.parts ? <span className="cap">Если страница закроется, выберите тот же файл снова: загрузка продолжится с того же места.</span> : null}
    </div>
  );
}

function describe(image: Image): string {
  const size = image.size > 0 ? fileSize(image.size) : null;
  const parts = isVideo(image)
    ? [`${image.width} × ${image.height}`, image.telegram ? null : 'MP4', size, image.telegram ? 'хранится в Telegram' : image.disk ? 'хранится на диске панели' : null]
    : [image.content_type === 'image/png' ? 'PNG' : 'JPEG', size];
  return parts.filter((part) => part !== null).join(', ');
}

type AttachedProps = { image: Image; poster: Poster | null; busy: string | null; onReplace: () => void; onRemove: () => void };

function Attached({ image, poster, busy, onReplace, onRemove }: AttachedProps) {
  const src = imageUrl(image.id);
  const video = isVideo(image);
  return (
    <div className="bc-image">
      {video ? (
        <span className="bc-thumb bc-frame">
          {image.missing ? null : image.poster ? (
            <img src={posterUrl(image.id)} alt="Обложка видео" />
          ) : poster && !image.telegram ? (
            <img src={coverUrl(poster)} alt="Обложка видео" />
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
        {image.missing ? <span className="err">Файл ролика пропал с диска панели: загрузите ролик заново</span> : null}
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

type NoteProps = { channel: Channel; video: boolean; telegram: boolean; onSite: boolean };

function ChannelNote({ channel, video, telegram, onSite }: NoteProps) {
  if (channel === 'site') {
    return video && telegram ? <span className="err">Видео через Telegram на сайте не показывается: загрузите MP4 с компьютера.</span> : null;
  }
  if (video && telegram && onSite) {
    return <span className="warn-line">На сайте будут только обложка и текст: ролик хранится в Telegram.</span>;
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

export function MediaBlock({ options, channel, image, poster = null, busy, setBusy, onChange, onPoster, onAwait, automatic = false, onSite = false }: Props) {
  const file = useRef<HTMLInputElement>(null);
  const control = useRef<AbortController | null>(null);
  const [sending, setSending] = useState<Sending | null>(null);
  const [over, setOver] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const bot = hasBot(channel);
  const site = channel === 'site';
  const videos = bot || site;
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
    const disk = options.disk;
    const refusal = fileProblem(picked, limits, videos, site, disk);
    const parts = disk !== undefined && bigOnDisk(picked, limits, site, disk);
    const kind = kindOf(picked);
    if (refusal !== null || (kind !== 'photo' && kind !== 'video')) {
      setProblem(refusal ?? 'Нужна картинка JPEG или PNG или видео MP4');
      return;
    }
    const abort = new AbortController();
    control.current = abort;
    setBusy('upload');
    setProblem(null);
    setSending({ kind, loaded: 0, total: picked.size, parts });
    try {
      const uploaded =
        parts && disk
          ? await uploadInParts<Image>(picked, disk.part, partIo(picked, abort.signal), (progress) =>
              setSending({ kind, loaded: progress.loaded, total: progress.total, waiting: progress.waiting, parts }),
            )
          : await uploadWithProgress<Image>(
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
        <Attached image={image} poster={poster} busy={busy} onReplace={image.telegram && viaBot ? askRemote : () => file.current?.click()} onRemove={remove} />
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
          &nbsp;{videos ? 'Загрузить файл' : 'Загрузить картинку'}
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
          Картинка или видео
        </h2>
        {site ? (
          <span className="muted">
            Необязательно. Картинка JPEG или PNG до {wholeMb(limits.image_bytes)}, лучше всего 1280 × 640. Видео MP4 до {options.disk?.ready ? '2\u00a0ГБ' : wholeMb(limits.video_bytes)}: клиенты
            смотрят его с сервера панели, каждый просмотр — трафик.
          </span>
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
            accept={videos ? ACCEPT_ANY : ACCEPT_PHOTO}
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
          {image && isVideo(image) && !image.telegram && !image.missing && !sending && (site || onSite) ? <Cover key={image.id} image={image} poster={poster} busy={busy} onChange={(next) => onPoster?.(next)} /> : null}
          <ChannelNote channel={channel} video={isVideo(image) || sending?.kind === 'video'} telegram={image?.telegram === true} onSite={onSite} />
        </div>
      </div>
    </section>
  );
}
