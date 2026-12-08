import { useEffect, useState } from 'react';
import { Link, useNavigate } from 'react-router';
import { api } from '../../lib/api';
import { plural } from '../../lib/format';
import { Icon } from '../../lib/icons';
import { usePhone } from '../../lib/media';
import { PhoneHeader } from '../phone';
import { BotWarning } from './List';
import { BASE, channelLabel, failText, isVideo, ROOT, TEMPLATES_ROOT, type Broadcast, type Options, type TemplateItem } from './model';
import { BroadcastTabs } from './Tabs';
import '../form.css';
import '../home/phone.css';

function meta(item: TemplateItem): string {
  const parts = [item.audience_label, channelLabel(item.channel)];
  if (item.image) {
    parts.push(isVideo(item.image) ? 'с видео' : 'с картинкой');
  }
  if (item.buttons.length > 0) {
    parts.push(`${item.buttons.length} ${plural(item.buttons.length, 'кнопка', 'кнопки', 'кнопок')}`);
  }
  return parts.join(' · ');
}

function useTemplates() {
  const navigate = useNavigate();
  const [items, setItems] = useState<TemplateItem[] | null>(null);
  const [options, setOptions] = useState<Options | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<number | null>(null);

  useEffect(() => {
    let alive = true;
    Promise.all([api<{ items: TemplateItem[] }>(`${BASE}/templates`), api<Options>(`${BASE}/options`)])
      .then(([page, opts]) => {
        if (alive) {
          setItems(page.items);
          setOptions(opts);
          setError(null);
        }
      })
      .catch((err) => {
        if (alive) {
          setItems((current) => current ?? []);
          setError(failText(err, 'Шаблоны не загрузились'));
        }
      });
    return () => {
      alive = false;
    };
  }, []);

  const create = async (item: TemplateItem) => {
    setBusy(item.id);
    setError(null);
    try {
      const draft = await api<Broadcast>(`${BASE}/broadcasts/${item.id}/copy`, { method: 'POST' });
      navigate(`${ROOT}/${draft.id}`);
    } catch (err) {
      setError(failText(err, 'Рассылка не создалась'));
      setBusy(null);
    }
  };

  return { items, options, error, busy, create };
}

type Data = ReturnType<typeof useTemplates>;

export function Templates() {
  const phone = usePhone();
  const data = useTemplates();
  return phone ? <TemplatesPhone {...data} /> : <TemplatesDesktop {...data} />;
}

const LEAD = 'Заготовки сообщений, которые отправляют не раз. Из шаблона создаётся черновик рассылки, сам шаблон остаётся как был.';
const EMPTY =
  'Шаблонов пока нет. Сохраните удачную рассылку кнопкой «Сохранить как шаблон» — в черновике или после отправки — или соберите шаблон здесь.';

function Top() {
  return (
    <>
      <div className="bc-top">
        <h1 className="page-title tight">Рассылки</h1>
        <Link to={`${TEMPLATES_ROOT}/new`} className="btn-main btn">
          Новый шаблон
        </Link>
      </div>
      <BroadcastTabs />
    </>
  );
}

function PhoneTop() {
  return (
    <>
      <PhoneHeader title="Рассылки">
        <Link to={`${TEMPLATES_ROOT}/new`} className="ph-circ press" aria-label="Новый шаблон">
          <span className="ph-dot">
            <Icon name="plus" size={20} />
          </span>
        </Link>
      </PhoneHeader>
      <BroadcastTabs />
    </>
  );
}

function Empty() {
  return (
    <div className="bc-empty">
      <p>{EMPTY}</p>
      <Link to={`${TEMPLATES_ROOT}/new`} className="btn-main btn">
        Новый шаблон
      </Link>
    </div>
  );
}

type CreateProps = { item: TemplateItem; busy: number | null; create: Data['create']; className: string; short?: boolean };

function CreateButton({ item, busy, create, className, short }: CreateProps) {
  return (
    <button type="button" className={className} onClick={() => void create(item)} disabled={busy !== null} aria-label={`Создать рассылку из шаблона «${item.name}»`}>
      {busy === item.id ? 'Создаём…' : short ? 'Создать' : 'Создать рассылку'}
    </button>
  );
}

function TemplatesDesktop({ items, options, error, busy, create }: Data) {
  return (
    <>
      <Top />
      <BotWarning options={options} />
      <div className="bc-lead">
        <p>{LEAD}</p>
      </div>
      <section className="card bc-list" aria-label="Шаблоны">
        {error ? (
          <p className="err bc-pad" role="alert">
            {error}
          </p>
        ) : null}
        {items === null ? <p className="muted bc-pad">Загружаем шаблоны…</p> : null}
        {items !== null && items.length === 0 && !error ? <Empty /> : null}
        {items?.map((item) => (
          <div key={item.id} className="bc-rule">
            <Link to={`${TEMPLATES_ROOT}/${item.id}`} className="bc-row hov">
              <span className="bc-main">
                <span className="bc-line">{item.name}</span>
                <span className="bc-meta bc-snippet">{item.preview}</span>
                <span className="bc-meta">{meta(item)}</span>
              </span>
            </Link>
            <CreateButton item={item} busy={busy} create={create} className="btn-line hov" />
          </div>
        ))}
      </section>
    </>
  );
}

function TemplatesPhone({ items, options, error, busy, create }: Data) {
  return (
    <div className="hp bc-phone">
      <PhoneTop />
      <BotWarning options={options} />
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      {items === null ? <p className="hp-quiet">Загружаем шаблоны…</p> : null}
      {items !== null && items.length === 0 && !error ? (
        <section className="hp-group">
          <div className="hp-card">
            <Empty />
          </div>
        </section>
      ) : null}
      {items && items.length > 0 ? (
        <section className="hp-group" aria-label="Шаблоны">
          <div className="hp-card hp-list">
            {items.map((item) => (
              <div key={item.id} className="hp-todo bc-prule bc-ptpl">
                <Link to={`${TEMPLATES_ROOT}/${item.id}`} className="hp-text bc-prow">
                  <span className="hp-title">{item.name}</span>
                  <span className="hp-note muted">{item.preview}</span>
                </Link>
                <CreateButton item={item} busy={busy} create={create} className="b36" short />
              </div>
            ))}
          </div>
          <p className="hp-quiet bc-hint-line">{LEAD}</p>
        </section>
      ) : null}
    </div>
  );
}
