import { useEffect, useRef, useState } from 'react';
import { upload } from '../../lib/api';
import { atQuery, COVER_QUALITY, coverAt, coverLine, coverSize, firstFrame, savedAt } from './coverFrame';
import { BASE, coverUrl, failText, imageUrl, type Image, type Poster } from './model';

type Props = { image: Image; poster: Poster | null; busy: string | null; onChange: (poster: Poster) => void };

function waitFor(video: HTMLVideoElement, event: 'loadeddata' | 'seeked'): Promise<void> {
  return new Promise((resolve, reject) => {
    const done = () => {
      video.removeEventListener(event, done);
      video.removeEventListener('error', fail);
      resolve();
    };
    const fail = () => {
      video.removeEventListener(event, done);
      video.removeEventListener('error', fail);
      reject(new Error('video'));
    };
    video.addEventListener(event, done);
    video.addEventListener('error', fail);
  });
}

async function frameAt(video: HTMLVideoElement, at: number): Promise<Blob> {
  if (video.readyState < 2) {
    await waitFor(video, 'loadeddata');
  }
  if (Math.abs(video.currentTime - at) > 0.04) {
    const seeked = waitFor(video, 'seeked');
    video.currentTime = at;
    await seeked;
  }
  return toJpeg(video, video.videoWidth, video.videoHeight);
}

function toJpeg(source: CanvasImageSource, width: number, height: number): Promise<Blob> {
  const size = coverSize(width, height);
  const canvas = document.createElement('canvas');
  canvas.width = size.width;
  canvas.height = size.height;
  const paint = canvas.getContext('2d');
  if (!paint || size.width === 0) {
    return Promise.reject(new Error('canvas'));
  }
  paint.drawImage(source, 0, 0, size.width, size.height);
  return new Promise((resolve, reject) => canvas.toBlob((blob) => (blob ? resolve(blob) : reject(new Error('canvas'))), 'image/jpeg', COVER_QUALITY));
}

async function pictureJpeg(file: File): Promise<Blob> {
  const bitmap = await createImageBitmap(file);
  try {
    return await toJpeg(bitmap, bitmap.width, bitmap.height);
  } finally {
    bitmap.close();
  }
}

export function Cover({ image, poster, busy, onChange }: Props) {
  const video = useRef<HTMLVideoElement>(null);
  const file = useRef<HTMLInputElement>(null);
  const timer = useRef<number | undefined>(undefined);
  const turn = useRef(0);
  const latest = useRef(onChange);
  latest.current = onChange;
  const total = image.duration ?? 0;
  const stored = savedAt(poster?.at);
  const own = poster !== null && stored === null;
  const [at, setAt] = useState(() => stored ?? firstFrame(image.duration));
  const [live, setLive] = useState(!own);
  const [saving, setSaving] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);

  const send = async (blob: Blob, moment: number | null) => {
    const mine = ++turn.current;
    setSaving(true);
    setProblem(null);
    try {
      const next = await upload<Poster>(`${BASE}/images/${image.id}/poster${atQuery(moment)}`, blob);
      if (mine === turn.current) {
        latest.current(next);
      }
    } catch (err) {
      if (mine === turn.current) {
        setProblem(failText(err, 'Обложка не сохранилась'));
      }
    } finally {
      if (mine === turn.current) {
        setSaving(false);
      }
    }
  };

  const grab = async (moment: number) => {
    const element = video.current;
    if (!element) {
      return;
    }
    try {
      await send(await frameAt(element, moment), moment);
    } catch {
      setProblem('Кадр не получился: загрузите картинку для обложки');
    }
  };

  useEffect(() => {
    if (!poster) {
      void grab(firstFrame(image.duration));
    }
    return () => window.clearTimeout(timer.current);
  }, [image.id]);

  useEffect(() => {
    const element = video.current;
    if (element && live && element.readyState >= 1 && Math.abs(element.currentTime - at) > 0.04) {
      element.currentTime = at;
    }
  }, [at, live]);

  const move = (value: number) => {
    const moment = coverAt(value, total);
    setAt(moment);
    setLive(true);
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => void grab(moment), 600);
  };

  const pick = async (picked: File | undefined) => {
    if (!picked) {
      return;
    }
    if (picked.type !== 'image/jpeg' && picked.type !== 'image/png') {
      setProblem('Для обложки нужна картинка JPEG или PNG');
      return;
    }
    window.clearTimeout(timer.current);
    try {
      const blob = await pictureJpeg(picked);
      setLive(false);
      await send(blob, null);
    } catch {
      setProblem('Картинка не открылась: попробуйте другую');
    }
  };

  const shownAt = live ? at : stored;
  return (
    <div className="bc-cover">
      <span className="bc-opt-title" id={`bc-cover-${image.id}`}>
        Обложка на сайте
      </span>
      <div className="bc-cover-row">
        <span className="bc-thumb bc-frame bc-cover-pic">
          <video
            ref={video}
            src={imageUrl(image.id)}
            preload="auto"
            muted
            playsInline
            tabIndex={-1}
            aria-hidden="true"
            onLoadedMetadata={(event) => {
              event.currentTarget.currentTime = at;
            }}
          />
          {!live && poster ? <img src={coverUrl(poster)} alt="Обложка видео" /> : null}
        </span>
        <span className="bc-cover-pick">
          <input
            type="range"
            min={0}
            max={Math.max(total, 0.1)}
            step={0.1}
            value={shownAt ?? at}
            onChange={(event) => move(Number(event.target.value))}
            disabled={busy !== null || total <= 0}
            aria-labelledby={`bc-cover-${image.id}`}
            aria-valuetext={coverLine(shownAt, total)}
          />
          <span className="cap" role="status">
            {saving ? 'Сохраняем обложку…' : coverLine(shownAt, total)}. Двигайте ползунок или{' '}
            <button type="button" className="bc-link" onClick={() => file.current?.click()} disabled={busy !== null}>
              загрузите картинку
            </button>
          </span>
          <input
            ref={file}
            className="sr-only"
            type="file"
            accept="image/jpeg,image/png"
            tabIndex={-1}
            onChange={(event) => {
              void pick(event.target.files?.[0]);
              event.target.value = '';
            }}
          />
          {problem ? (
            <span className="err" role="alert">
              {problem}
            </span>
          ) : null}
        </span>
      </div>
    </div>
  );
}
