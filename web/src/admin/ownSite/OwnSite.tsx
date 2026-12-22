import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import { api, ApiError, uploadWithProgress } from '../../lib/api';
import { count, dateTime } from '../../lib/format';
import { Icon } from '../../lib/icons';
import { Rejected } from '../Rejected';
import { rejectionOf, type Rejection } from '../rejection';
import { archiveProblem, archiveUrl, fileSize, SAMPLE, type MainPage, type OwnSiteView } from './model';
import './own-site.css';

const VIEW = '/api/admin/settings/own-site';
const ARCHIVE = '/api/admin/settings/own-site/archive';

type Busy = 'upload' | 'switch' | 'remove' | null;

export type OwnSite = {
  view: OwnSiteView | null;
  loadError: string | null;
  busy: Busy;
  progress: number | null;
  uploading: string | null;
  error: string | null;
  rejection: Rejection | null;
  setError: (error: string | null) => void;
  upload: (file: File) => Promise<OwnSiteView | null>;
  turn: (enabled: boolean) => Promise<OwnSiteView | null>;
  remove: () => Promise<OwnSiteView | null>;
};

export function useOwnSite(): OwnSite {
  const [view, setView] = useState<OwnSiteView | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [busy, setBusy] = useState<Busy>(null);
  const [progress, setProgress] = useState<number | null>(null);
  const [uploading, setUploading] = useState<string | null>(null);
  const [error, setText] = useState<string | null>(null);
  const [rejection, setRejection] = useState<Rejection | null>(null);
  const setError = useCallback((text: string | null) => {
    setText(text);
    setRejection(null);
  }, []);

  useEffect(() => {
    api<OwnSiteView>(VIEW)
      .then(setView)
      .catch((err: unknown) => setLoadError(err instanceof ApiError ? err.message : 'Настройки своего сайта не загрузились'));
  }, []);

  const run = useCallback(async (kind: Busy, job: () => Promise<OwnSiteView>, failed: string, archive = '') => {
    setBusy(kind);
    setError(null);
    try {
      const next = await job();
      setView(next);
      return next;
    } catch (err) {
      const found = err instanceof ApiError ? rejectionOf(err.details, archive) : null;
      setError(found ? null : err instanceof ApiError ? err.message : failed);
      setRejection(found);
      return null;
    } finally {
      setBusy(null);
      setProgress(null);
      setUploading(null);
    }
  }, []);

  const upload = useCallback(
    async (file: File) => {
      const problem = view ? archiveProblem(file, view.limits) : null;
      if (problem) {
        setError(problem);
        return null;
      }
      setUploading(file.name);
      setProgress(0);
      return run(
        'upload',
        () => uploadWithProgress<OwnSiteView>(archiveUrl(file.name), file, (p) => setProgress(Math.min(100, Math.floor((p.loaded / Math.max(1, p.total)) * 100)))),
        'Архив не загрузился',
        file.name,
      );
    },
    [run, setError, view],
  );

  const turn = useCallback(
    (enabled: boolean) => run('switch', () => api<OwnSiteView>(VIEW, { method: 'PATCH', body: { enabled } }), enabled ? 'Свой сайт не включился' : 'Свой сайт не выключился'),
    [run],
  );

  const remove = useCallback(() => run('remove', () => api<OwnSiteView>(ARCHIVE, { method: 'DELETE' }), 'Архив не удалился'), [run]);

  return { view, loadError, busy, progress, uploading, error, rejection, setError, upload, turn, remove };
}

type PickerProps = {
  site: OwnSite;
  onUploaded?: (view: OwnSiteView) => void;
  children: (pick: () => void) => ReactNode;
};

function Picker({ site, onUploaded, children }: PickerProps) {
  const input = useRef<HTMLInputElement>(null);
  return (
    <>
      {children(() => input.current?.click())}
      <input
        ref={input}
        type="file"
        accept=".zip,application/zip,application/x-zip-compressed"
        hidden
        onChange={async (e) => {
          const file = e.target.files?.[0];
          e.target.value = '';
          if (!file) {
            return;
          }
          const view = await site.upload(file);
          if (view) {
            onUploaded?.(view);
          }
        }}
      />
    </>
  );
}

function Progress({ site }: { site: OwnSite }) {
  if (site.busy !== 'upload' || site.progress === null) {
    return null;
  }
  return (
    <div className="ows-progress">
      <span className="muted">
        {site.progress < 100 ? `Загружаем ${site.uploading ?? 'архив'}… ${site.progress} %` : 'Проверяем и распаковываем архив…'}
      </span>
      <span className="ows-bar" role="progressbar" aria-valuenow={site.progress} aria-valuemin={0} aria-valuemax={100} aria-label="Загрузка архива">
        <span style={{ width: `${site.progress}%` }} />
      </span>
    </div>
  );
}

function SampleLink() {
  return (
    <a className="link" href={SAMPLE} download="site-sample.zip">
      Скачать образец
    </a>
  );
}

function Archive({ site, blocks, removeAsk }: { site: OwnSite; blocks: number; removeAsk: string }) {
  const [asking, setAsking] = useState(false);
  const archive = site.view?.archive;
  if (!archive) {
    return null;
  }
  const more = archive.skipped_total - archive.skipped.length;
  return (
    <div className="ows-archive">
      <div className="ows-file">
        <Icon name="file" size={18} />
        <span className="ows-file-text">
          <span className="ows-file-name">{archive.name}</span>
          <span className="muted">
            {count(archive.files, 'файл', 'файла', 'файлов')} · {fileSize(archive.bytes)} · {dateTime(archive.uploaded_at)}
          </span>
        </span>
      </div>
      {archive.template ? (
        blocks ? (
          <span className="muted">{count(blocks, 'блок', 'блока', 'блоков')} можно править здесь</span>
        ) : null
      ) : (
        <span className="muted">
          Чтобы менять тексты, ссылки и картинки здесь, отметьте их в HTML. <SampleLink />
        </span>
      )}
      {archive.skipped_total ? (
        <details className="ows-skipped">
          <summary>Не попали на сайт: {count(archive.skipped_total, 'файл', 'файла', 'файлов')}</summary>
          <ul>
            {archive.skipped.map((item) => (
              <li key={item.path}>
                <code>{item.path}</code> — {item.label}
              </li>
            ))}
            {more > 0 ? <li className="muted">и ещё {count(more, 'файл', 'файла', 'файлов')}</li> : null}
          </ul>
        </details>
      ) : null}
      <Picker site={site}>
        {(pick) => (
          <div className="ows-acts">
            <button type="button" className="btn-line hov" onClick={pick} disabled={site.busy !== null}>
              Заменить архив
            </button>
            {asking ? (
              <span className="ows-ask" role="group" aria-label="Удаление сайта">
                <span>{removeAsk}</span>
                <button
                  type="button"
                  className="btn-line hov ows-danger"
                  disabled={site.busy !== null}
                  onClick={async () => {
                    if (await site.remove()) {
                      setAsking(false);
                    }
                  }}
                >
                  {site.busy === 'remove' ? 'Удаляем…' : 'Удалить'}
                </button>
                <button type="button" className="btn-line hov" onClick={() => setAsking(false)} disabled={site.busy !== null}>
                  Отмена
                </button>
              </span>
            ) : (
              <button type="button" className="btn-line hov" onClick={() => setAsking(true)} disabled={site.busy !== null}>
                Удалить
              </button>
            )}
          </div>
        )}
      </Picker>
    </div>
  );
}

function Empty({ site, onUploaded }: { site: OwnSite; onUploaded: (view: OwnSiteView) => void }) {
  const limits = site.view?.limits;
  return (
    <Picker site={site} onUploaded={onUploaded}>
      {(pick) => (
        <div className="ows-empty">
          <span className="muted">
            В корне архива — index.html, рядом стили, картинки и скрипты. Архив до {limits ? fileSize(limits.archive_bytes) : '20 МБ'}, до{' '}
            {limits ? count(limits.files, 'файла', 'файлов', 'файлов') : '1000 файлов'}. Чтобы потом менять тексты здесь, возьмите за основу образец. <SampleLink />
          </span>
          <button type="button" className="btn-main" onClick={pick} disabled={site.busy !== null}>
            Загрузить архив
          </button>
        </div>
      )}
    </Picker>
  );
}

function Problems({ site }: { site: OwnSite }) {
  const text = site.loadError ?? site.error;
  if (site.rejection) {
    return <Rejected rejection={site.rejection} />;
  }
  return text ? (
    <span className="err" role="alert">
      {text}
    </span>
  ) : null;
}

const PAGES: { value: MainPage; label: string }[] = [
  { value: 'landing', label: 'Лендинг' },
  { value: 'own', label: 'Свой сайт' },
  { value: 'cabinet', label: 'Кабинет' },
];

type MainPagePickerProps = {
  current: MainPage;
  wanted: MainPage | null;
  busy: boolean;
  landingLocked: string | null;
  ownOff: boolean;
  onPick: (page: MainPage) => void;
};

export function MainPagePicker({ current, wanted, busy, landingLocked, ownOff, onPick }: MainPagePickerProps) {
  const shown = wanted ?? current;
  const off = (page: MainPage) => busy || (page === 'landing' && landingLocked !== null) || (page === 'own' && ownOff);
  return (
    <span className="ows-pick">
      <span className="ows-pick-label">На главной</span>
      <span className="segs" role="group" aria-label="Что открывается на главной">
        {PAGES.map((page) => (
          <button
            key={page.value}
            type="button"
            aria-pressed={shown === page.value}
            disabled={off(page.value)}
            title={page.value === 'landing' && landingLocked ? landingLocked : undefined}
            onClick={() => onPick(page.value)}
          >
            {page.label}
          </button>
        ))}
      </span>
    </span>
  );
}

const KEEPS = 'Кабинет, мини-приложение, оплата и ссылки подписок работают как раньше.';
const LANDING_LATER = 'Встроенный лендинг можно готовить здесь, клиенты увидят его после выбора «Лендинг».';
const LANDING_ABOVE = 'Чтобы готовить встроенный лендинг, выберите «Лендинг» над превью.';

type MainPageCardProps = {
  site: OwnSite;
  page: MainPage;
  wanted: MainPage | null;
  landingLocked: string | null;
  blocks: number;
  onUploaded: (view: OwnSiteView) => void;
};

export function MainPageCard({ site, page, wanted, landingLocked, blocks, onUploaded }: MainPageCardProps) {
  const view = site.view;
  const archive = view?.archive ?? null;
  if (wanted === 'own' && view && !archive) {
    return (
      <div className="card ows">
        <span className="ows-text">
          <span className="ows-title">Загрузите свой сайт</span>
          <span className="muted">Сайт появится на главной сразу после загрузки архива. {KEEPS}</span>
        </span>
        <Empty site={site} onUploaded={onUploaded} />
        <Progress site={site} />
        <Problems site={site} />
      </div>
    );
  }
  if (page === 'own') {
    return (
      <div className="card ows">
        <span className="ows-text">
          <span className="ows-title">Свой сайт на главной</span>
          <span className="muted">
            Главная открывает ваш сайт из архива. {archive?.template ? LANDING_ABOVE : LANDING_LATER} {KEEPS}
          </span>
        </span>
        <Archive site={site} blocks={blocks} removeAsk="Удалить сайт? Главная будет вести в кабинет." />
        <Progress site={site} />
        <Problems site={site} />
      </div>
    );
  }
  if (page === 'cabinet') {
    return (
      <div className="card ows">
        <span className="ows-text">
          <span className="ows-title">Главная ведёт в кабинет</span>
          <span className="muted">
            {LANDING_LATER}
            {archive ? ' Загруженный сайт откроется на главной после выбора «Свой сайт».' : ''}
          </span>
          {landingLocked ? <span className="muted">{landingLocked}</span> : null}
        </span>
        <Archive site={site} blocks={blocks} removeAsk="Удалить сайт из панели?" />
        <Progress site={site} />
        <Problems site={site} />
      </div>
    );
  }
  if (archive) {
    return (
      <div className="card ows">
        <span className="ows-text">
          <span className="ows-title">Свой сайт загружен</span>
          <span className="muted">На главной сейчас встроенный лендинг. Ваш сайт откроется вместо него после выбора «Свой сайт».</span>
        </span>
        <Archive site={site} blocks={blocks} removeAsk="Удалить сайт из панели?" />
        <Progress site={site} />
        <Problems site={site} />
      </div>
    );
  }
  return <Problems site={site} />;
}
