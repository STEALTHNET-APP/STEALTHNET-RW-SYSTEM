import { useEffect, useMemo, useState } from 'react';
import { Link } from 'react-router';
import { splitNews } from '../../cabinet/newsDesk';
import { api } from '../../lib/api';
import { plural } from '../../lib/format';
import { usePhone } from '../../lib/media';
import { TgSpan, TgText } from '../../lib/TgText';
import { PhoneHeader } from '../phone';
import { Switch } from '../ui';
import {
  BASE,
  SITE_ROOT,
  at,
  count,
  coverUrl,
  failText,
  imageUrl,
  isBotOnlySection,
  isVideo,
  posterUrl,
  localInput,
  zoneLabel,
  type Broadcast,
  type ButtonSpec,
  type Channel,
  type Image,
  type Options,
  type Poster,
  type SiteSetting,
} from './model';
import { cardDays, siteBody, siteFrom, siteShown, siteState, untilProblem, type RuleSiteDraft, type SiteDraft } from './siteShow';
import { clock } from './files';
import { SiteNotices } from './SiteNotices';
import { BroadcastTabs } from './Tabs';
import '../form.css';
import './site.css';

type ToggleProps = { id: string; title: string; text: string; on: boolean; busy?: boolean; onToggle: () => void };

function Toggle({ id, title, text, on, busy, onToggle }: ToggleProps) {
  return (
    <div className="toggle-row">
      <div>
        <span className="bc-opt-title">{title}</span>
        <span id={id} className="cap">
          {text}
        </span>
      </div>
      <Switch on={on} onToggle={onToggle} label={title} describedBy={id} disabled={busy} />
    </div>
  );
}

type UntilProps = { value: SiteDraft; from: Date; days: number; feedDays: number; onChange: (patch: Partial<SiteDraft>) => void };

function Until({ value, from, days, feedDays, onChange }: UntilProps) {
  const problem = untilProblem(value, from, days);
  return (
    <div className="row">
      <span className="rl">Показывать до</span>
      <div className="rc">
        <span className="segs" role="group" aria-label="До какого времени показывать на сайте">
          <button type="button" aria-pressed={!value.limited} onClick={() => onChange({ limited: false })}>
            Без срока
          </button>
          <button type="button" aria-pressed={value.limited} onClick={() => onChange({ limited: true })}>
            До даты
          </button>
        </span>
        {value.limited ? (
          <input
            className="field bc-when"
            type="datetime-local"
            value={value.until}
            min={localInput(from)}
            max={localInput(new Date(from.getTime() + days * 86_400_000))}
            aria-label="Дата и время, до которых показывать"
            aria-invalid={problem !== null}
            onChange={(e) => onChange({ until: e.target.value })}
          />
        ) : null}
        <span className={problem ? 'err' : 'cap'}>
          {problem ??
            (value.limited
              ? `После этого сообщение пропадёт с сайта. Время этого устройства, ${zoneLabel()}`
              : `В уведомлениях сообщение останется на ${feedDays} дней`)}
        </span>
      </div>
    </div>
  );
}

const CARD_TEXT = 'Новость в углу кабинета, пока клиент её не закроет или не откроет уведомления. Одновременно видна одна карточка, самая новая';

type FieldsProps = { options: Options; channel: Channel; value: SiteDraft; from: Date; onChange: (patch: Partial<SiteDraft>) => void };

export function SiteFields({ options, channel, value, from, onChange }: FieldsProps) {
  return (
    <section className="sec" aria-labelledby="bc-site-h">
      <div className="sec-head">
        <h2 id="bc-site-h" className="section-title">
          На сайте
        </h2>
        <span className="muted">
          Сообщение попадает в личный кабинет, под колокольчик в шапке. Кнопка раздела бота открывает там такую же страницу. Видео с компьютера клиенты смотрят с сервера панели, у видео через Telegram на сайте только обложка.
        </span>
      </div>
      {channel === 'site' ? null : (
        <Toggle
          id="bc-site-on"
          title="Показать на сайте"
          text="Увидят все, кто подходит под условия, в том числе без бота и почты"
          on={value.shown}
          onToggle={() => onChange({ shown: !value.shown })}
        />
      )}
      {siteShown(value, channel) ? (
        <>
          <Toggle id="bc-site-card" title="Всплывающая карточка" text={CARD_TEXT} on={value.card} onToggle={() => onChange({ card: !value.card })} />
          <Until value={value} from={from} days={options.limits.site_days} feedDays={options.limits.feed_days} onChange={onChange} />
        </>
      ) : null}
    </section>
  );
}

type RuleProps = { options: Options; value: RuleSiteDraft; discount: boolean; onChange: (patch: Partial<RuleSiteDraft>) => void };

export function RuleSiteFields({ options, value, discount, onChange }: RuleProps) {
  const max = options.limits.card_days;
  const days = cardDays(value, max);
  return (
    <section className="sec" aria-labelledby="ar-site-h">
      <div className="sec-head">
        <h2 id="ar-site-h" className="section-title">
          На сайте
        </h2>
        <span className="muted">
          Сообщение правила повторяется в личном кабинете, под колокольчиком в шапке. Переключатели действуют и на то, что правило уже отправило.
        </span>
      </div>
      <Toggle
        id="ar-site-on"
        title="Показать на сайте"
        text={
          discount
            ? 'Увидят те, кто получил скидку в боте или письмом'
            : 'Увидят все, у кого наступило событие, в том числе без бота и почты'
        }
        on={value.shown}
        onToggle={() => onChange({ shown: !value.shown })}
      />
      {value.shown ? <Toggle id="ar-site-card" title="Всплывающая карточка" text={CARD_TEXT} on={value.card} onToggle={() => onChange({ card: !value.card })} /> : null}
      {value.shown && value.card ? (
        <div className="row">
          <label className="rl" htmlFor="ar-site-days">
            Сколько всплывает
          </label>
          <div className="rc">
            <span className="bc-extra ar-days">
              <input
                id="ar-site-days"
                className="fld"
                value={value.days}
                inputMode="numeric"
                aria-invalid={days === null}
                onChange={(e) => onChange({ days: e.target.value.replace(/[^\d]/g, '').slice(0, 2) })}
              />
              <span>{plural(days ?? 5, 'день', 'дня', 'дней')} после сообщения</span>
            </span>
            <span className={days === null ? 'err' : 'cap'}>
              {days === null
                ? `Число дней от 1 до ${max}`
                : `Потом сообщение останется только в уведомлениях. Раньше карточка пропадёт, если клиент оплатит подписку${discount ? ' или скидка закончится' : ''}`}
            </span>
          </div>
        </div>
      ) : null}
    </section>
  );
}

type ReportProps = { broadcast: Broadcast; options: Options; onChange: (broadcast: Broadcast) => void };

export function SiteReport({ broadcast, options, onChange }: ReportProps) {
  const site = broadcast.site;
  const [draft, setDraft] = useState<SiteDraft>(() => siteFrom(site));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const key = JSON.stringify([site?.card, site?.until]);

  useEffect(() => {
    setDraft(siteFrom(site));
  }, [key]);

  if (!site || !site.shown) {
    return null;
  }
  const limits = options.limits;
  const state = siteState(site, broadcast.started_at, limits.feed_days);
  const off = !options.site.enabled;
  const now = new Date();
  const problem = untilProblem(draft, now, limits.site_days);
  const until = siteBody(draft, 'site').until;
  const changed = until !== siteBody(siteFrom(site), 'site').until;

  const act = async (body: { card: boolean; until: string | null } | null) => {
    setBusy(true);
    setError(null);
    try {
      const path = `${BASE}/broadcasts/${broadcast.id}/site`;
      onChange(await (body ? api<Broadcast>(path, { method: 'PUT', body }) : api<Broadcast>(path, { method: 'DELETE' })));
    } catch (err) {
      setError(failText(err, 'Изменение не сохранилось'));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="sec" aria-labelledby="bc-site-h">
      <div className="sec-head bc-head">
        <h2 id="bc-site-h" className="section-title">
          На сайте
        </h2>
        <span className={`bc-status ${off ? 'warn' : state.live ? 'ok' : 'muted'}`}>{off ? 'Показ на сайте выключен' : state.text}</span>
      </div>
      <div className="bc-progress">
        <dl className="bc-dl">
          <div>
            <dt>Кому доступна</dt>
            <dd className="num">{count(site.total)}</dd>
          </div>
          <div>
            <dt>Увидели</dt>
            <dd className="num">{count(site.seen)}</dd>
          </div>
          {site.card || site.closed > 0 ? (
            <div>
              <dt>Закрыли карточку</dt>
              <dd className="num">{count(site.closed)}</dd>
            </div>
          ) : null}
          {broadcast.buttons.length > 0 ? (
            <div>
              <dt>Нажали кнопку</dt>
              <dd className="num">{count(site.clicked)}</dd>
            </div>
          ) : null}
        </dl>
      </div>
      {off ? (
        <p className="warn-line bc-note">
          Клиенты сообщение не видят. Включить показ можно на вкладке <Link to={SITE_ROOT}>«На сайте»</Link>.
        </p>
      ) : null}
      {state.live ? (
        <>
          <Toggle
            id="bc-site-card"
            title="Всплывающая карточка"
            text={CARD_TEXT}
            on={site.card}
            busy={busy}
            onToggle={() => void act({ card: !site.card, until: site.until })}
          />
          <Until value={draft} from={now} days={limits.site_days} feedDays={limits.feed_days} onChange={(patch) => setDraft({ ...draft, ...patch })} />
        </>
      ) : null}
      {error ? (
        <p className="err bc-note" role="alert">
          {error}
        </p>
      ) : null}
      {state.live || !state.over ? (
        <div className="bc-actions">
          {state.live && changed ? (
            <button type="button" className="btn-main btn" onClick={() => void act({ card: site.card, until })} disabled={busy || problem !== null}>
              Сохранить срок
            </button>
          ) : null}
          {state.live ? (
            <button type="button" className="btn-line hov" onClick={() => void act(null)} disabled={busy}>
              Убрать с сайта
            </button>
          ) : (
            <button type="button" className="btn-line hov" onClick={() => void act({ card: site.card, until: null })} disabled={busy}>
              Показать снова
            </button>
          )}
        </div>
      ) : null}
    </section>
  );
}

type PreviewProps = { text: string; image: Image | null; poster?: Poster | null; buttons: ButtonSpec[]; card: boolean };

export function SitePreview({ text, image, poster = null, buttons, card }: PreviewProps) {
  const { title, body } = useMemo(() => splitNews(text), [text]);
  const video = isVideo(image);
  const siteButtons = buttons.filter((button) => !isBotOnlySection(button.section));
  const shown = card ? siteButtons.slice(0, 2) : siteButtons;
  return (
    <div className="bc-preview" aria-label="Как выглядит на сайте">
      <span className="bc-preview-cap">{card ? 'Карточка в углу кабинета' : 'В уведомлениях кабинета'}</span>
      <div className={card ? 'bc-news card' : 'bc-news'}>
        {image && !video ? <img className="bc-news-pic" src={imageUrl(image.id)} alt="" /> : null}
        {image && video && !image.telegram ? (
          <span className="bc-news-pic bc-frame bc-news-clip" style={{ aspectRatio: `${image.width} / ${image.height}` }}>
            {poster ? <img src={coverUrl(poster)} alt="" /> : null}
            <span className="bt-clip-play" aria-hidden="true" />
            <span className="bc-time">{clock(image.duration)}</span>
          </span>
        ) : null}
        {image && video && image.telegram && image.poster ? <img className="bc-news-pic" src={posterUrl(image.id)} alt="" /> : null}
        <div className="bc-news-in">
          {title ? (
            <strong>
              <TgSpan html={title} />
            </strong>
          ) : null}
          {body ? <TgText html={body} className="bc-news-text" /> : null}
          {!title && !body ? <span className="cap">Здесь появится текст сообщения</span> : null}
          {shown.length > 0 ? (
            <div className="bc-news-btns">
              {shown.map((button, index) => (
                <span key={index} className={index === 0 ? 'bc-news-btn main' : 'bc-news-btn'}>
                  {button.text.trim() || 'Кнопка'}
                </span>
              ))}
            </div>
          ) : null}
        </div>
      </div>
      {video && image?.telegram ? <span className="cap bc-preview-note">Ролик хранится в Telegram: на сайте будут только обложка и текст.</span> : null}
      {shown.length < siteButtons.length ? <span className="cap bc-preview-note">На карточке две первые кнопки, остальные — в уведомлениях.</span> : null}
    </div>
  );
}

function points(options: Options): string[] {
  return [
    `В шапке личного кабинета — колокольчик с числом непрочитанных. Под ним лента сообщений из рассылок за ${options.limits.feed_days} дней, в том числе автоматических.`,
    'У каждой рассылки и каждого автоматического правила — раздел «На сайте»: показывать ли сообщение, всплывать ли ему карточкой в углу и сколько времени.',
    'Рассылку можно отправить «Только на сайте», без бота и почты.',
    'Видео MP4 с компьютера клиент смотрит прямо в ленте и в карточке. Ролик загружается с сервера панели, только когда клиент нажмёт воспроизведение. У видео через Telegram на сайте видна только обложка.',
    'То, что клиент получил от бота или письмом за 30 дней до включения, тоже будет в ленте, уже прочитанным.',
  ];
}

export function SiteSettings() {
  const phone = usePhone();
  const [options, setOptions] = useState<Options | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    api<Options>(`${BASE}/options`)
      .then((value) => {
        if (alive) {
          setOptions(value);
        }
      })
      .catch((err) => {
        if (alive) {
          setError(failText(err, 'Раздел не загрузился'));
        }
      });
    return () => {
      alive = false;
    };
  }, []);

  const flip = async (current: Options) => {
    setBusy(true);
    setError(null);
    try {
      const site = await api<SiteSetting>(`${BASE}/site`, { method: 'PUT', body: { enabled: !current.site.enabled } });
      setOptions({ ...current, site });
    } catch (err) {
      setError(failText(err, 'Настройка не сохранилась'));
    } finally {
      setBusy(false);
    }
  };

  const body = (
    <>
      <BroadcastTabs />
      {!options && !error ? <p className={phone ? 'hp-quiet' : 'muted'}>Загружаем…</p> : null}
      {error && !options ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      {options ? (
        <section className="sec bc-site-set" aria-label="Показ рассылок на сайте">
          <Toggle
            id="bc-site-state"
            title="Показывать рассылки на сайте"
            text={options.site.enabled ? `Включено ${at(options.site.since)}` : 'Выключено: в личном кабинете ничего не меняется'}
            on={options.site.enabled}
            busy={busy}
            onToggle={() => void flip(options)}
          />
          {error ? (
            <p className="err bc-note" role="alert">
              {error}
            </p>
          ) : null}
          <div className="row">
            <div className="rc">
              <span className="bc-opt-title">{options.site.enabled ? 'Как это работает' : 'Что появится после включения'}</span>
              <ul className="bc-site-points">
                {points(options).map((point) => (
                  <li key={point}>{point}</li>
                ))}
              </ul>
            </div>
          </div>
        </section>
      ) : null}
      {options ? <SiteNotices shown={options.site.enabled} /> : null}
    </>
  );

  return phone ? (
    <div className="hp bc-phone">
      <PhoneHeader title="Рассылки" />
      {body}
    </div>
  ) : (
    <>
      <div className="bc-top">
        <h1 className="page-title tight">Рассылки</h1>
      </div>
      {body}
    </>
  );
}
