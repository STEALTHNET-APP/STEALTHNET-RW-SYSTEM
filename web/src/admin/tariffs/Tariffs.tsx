import { useCallback, useEffect, useId, useMemo, useState, type DragEvent } from 'react';
import { Link } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { count, groupDigits, money, NBSP, plural } from '../../lib/format';
import { Icon } from '../../lib/icons';
import { usePhone } from '../../lib/media';
import { Dialog } from '../client/dialogs';
import { DeleteCategory } from './DeleteCategory';
import { DeleteTariff } from './DeleteTariff';
import { DescriptionField, descriptionProblem } from './Description';
import { OwnTexts } from './OwnTexts';
import { tgLength, tgLine } from '../../lib/tgMarkup';
import { PromotionsDialog, promotionsSummary, type PromotionsView } from './Promotions';
import { useSession } from '../session';
import { Switch } from '../ui';
import {
  blankDraft,
  categoryTitle,
  devicesText,
  draftOf,
  dropPlace,
  fromRaw,
  GIB,
  botDescription,
  hasBotTexts,
  inputOf,
  LABEL_MAX,
  limitText,
  moveItem,
  nextKey,
  nextSort,
  notesOf,
  perMonthNote,
  priceOf,
  priceText,
  otherExample,
  renewalExample,
  RESETS,
  saleBody,
  saleNote,
  saleOf,
  SALES,
  salesWord,
  sortPeriodsByDays,
  periodTraffic,
  termsWithTraffic,
  termText,
  trafficText,
  type AfterEnd,
  type Applied,
  type ExternalSquads,
  type Category,
  type CategoryMenu,
  type SavedTexts,
  type MenuText,
  type Channels,
  type BoundTerm,
  type Draft,
  type DraftDiscount,
  type DraftPack,
  type DropAt,
  type Leftover,
  type OptionNote,
  type RenewalTraffic,
  type Sale,
  type Squad,
  type Tariff,
  type TrafficReset,
  type View,
} from './model';
import '../form.css';
import './tariffs.css';

type TrialVariant = { id: number; name: string; enabled: boolean; days: number; devices: number; squads: string[]; traffic: { limit_bytes: number | null; reset: TrafficReset } };
type TrialAfter = 'home' | 'connect';
type Trial = { enabled: boolean; variants: TrialVariant[]; after?: TrialAfter; each_variant?: boolean; with_subscription?: boolean };
type VariantDraft = { key: string; id: number; name: string; enabled: boolean; days: string; devices: string; gb: string; squads: string[] };

const TRIAL_AFTER: Array<[TrialAfter, string]> = [
  ['home', 'Главная'],
  ['connect', 'Подключение'],
];
const TRIAL_VARIANTS_MAX = 10;
const TRIAL_NAME_MAX = 40;

function offeredVariants(trial: Trial): TrialVariant[] {
  return trial.enabled ? trial.variants.filter((v) => v.enabled && v.squads.length > 0) : [];
}

function trialLost(trial: Trial, squads: Squad[] | null): boolean {
  if (!squads || squads.length === 0) {
    return false;
  }
  return offeredVariants(trial).some((v) => v.squads.some((uuid) => !squads.some((s) => s.uuid === uuid)));
}

function trialSummary(trial: Trial): string {
  const offered = offeredVariants(trial);
  const [only] = offered;
  if (!only) {
    return 'выключен';
  }
  if (offered.length === 1) {
    return `${only.days}${NBSP}${plural(only.days, 'день', 'дня', 'дней')}`;
  }
  return count(offered.length, 'вариант', 'варианта', 'вариантов');
}
type RenewalScope = 'any' | 'category' | 'own';
type Multi = { enabled: boolean; renewal?: RenewalScope };

const DEFAULT_CHANNELS: Channels = { bot: true, cabinet: true, miniapp: true };

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

export function Tariffs() {
  const { can, me } = useSession();
  const settingsOk = can('settings');
  const remnaOff = me.remnawave === false;
  const [view, setView] = useState<View | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [squads, setSquads] = useState<Squad[] | null>(null);
  const [external, setExternal] = useState<ExternalSquads | null>(null);
  const [category, setCategory] = useState<number | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [saved, setSaved] = useState<{ id: number; text: string; moved: boolean } | null>(null);
  const [busy, setBusy] = useState(false);
  const [reordering, setReordering] = useState(false);
  const [dragged, setDragged] = useState<number | null>(null);
  const [dropAt, setDropAt] = useState<DropAt | null>(null);
  const [movingCategories, setMovingCategories] = useState(false);
  const [draggedCategory, setDraggedCategory] = useState<number | null>(null);
  const [categoryDrop, setCategoryDrop] = useState<DropAt | null>(null);
  const phone = usePhone();
  const [formError, setFormError] = useState<string | null>(null);
  const [hwidOff, setHwidOff] = useState(false);
  const [trial, setTrial] = useState<Trial | null>(null);
  const [multi, setMulti] = useState<Multi | null>(null);
  const [dialog, setDialog] = useState<'' | 'category' | 'category-edit' | 'category-delete' | 'trial' | 'multi' | 'delete' | 'promotions'>(() =>
    new URLSearchParams(window.location.search).has('promotions') ? 'promotions' : '',
  );
  const [promotions, setPromotions] = useState<PromotionsView | null>(null);
  const loadPromotions = useCallback(async () => {
    try {
      setPromotions(await api<PromotionsView>('/api/admin/tariffs/promotions'));
    } catch {
      setPromotions(null);
    }
  }, []);

  const load = useCallback(async () => {
    try {
      const data = await api<View>('/api/admin/tariffs');
      setView(data);
      setError(null);
      setCategory((current) => (current && data.categories.some((c) => c.id === current) ? current : (data.categories[0]?.id ?? null)));
      return data;
    } catch (err) {
      setError(failText(err, 'Тарифы не загрузились'));
      return null;
    }
  }, []);

  useEffect(() => {
    void load();
    void loadPromotions();
    if (remnaOff) {
      setSquads([]);
      setHwidOff(false);
    } else {
      api<Squad[]>('/api/admin/tariffs/squads')
        .then(setSquads)
        .catch(() => setSquads([]));
      api<ExternalSquads>('/api/admin/tariffs/external-squads')
        .then(setExternal)
        .catch(() => setExternal(null));
    }
    if (settingsOk) {
      if (!remnaOff) {
        api<{ hwidSettings?: { enabled: boolean } | null }>('/api/admin/settings/subscription')
          .then((sub) => setHwidOff(sub.hwidSettings ? !sub.hwidSettings.enabled : false))
          .catch(() => setHwidOff(false));
      }
      api<Trial>('/api/admin/settings/trial')
        .then(setTrial)
        .catch(() => setTrial(null));
      api<Multi>('/api/admin/settings/multi_subscriptions')
        .then(setMulti)
        .catch(() => setMulti(null));
    }
  }, [load, loadPromotions, settingsOk, remnaOff]);

  const currency = view?.currency ?? 'USD';
  const stats = useMemo(() => new Map((view?.stats ?? []).map((s) => [s.tariff_id, s])), [view]);
  const squadName = useCallback(
    (uuid: string) => squads?.find((s) => s.uuid === uuid)?.name ?? `${uuid.slice(0, 8)}…`,
    [squads],
  );
  const counts = useMemo(() => {
    const map = new Map<number, number>();
    for (const t of view?.tariffs ?? []) {
      map.set(t.category_id, (map.get(t.category_id) ?? 0) + 1);
    }
    return map;
  }, [view]);
  const shown = (view?.tariffs ?? []).filter((t) => t.category_id === category);
  const picked = view?.categories.find((c) => c.id === category) ?? null;
  const categories = view?.categories ?? [];
  const pickedIndex = picked ? categories.findIndex((c) => c.id === picked.id) : -1;
  const categoriesMovable = categories.length > 1;
  const chipsDraggable = categoriesMovable && !phone;

  const placeCategory = async (from: number, to: number) => {
    if (!view || movingCategories || from === to || to < 0 || to >= view.categories.length) {
      return;
    }
    const prevView = view;
    const next = moveItem(view.categories, from, to).map((c, i) => ({ ...c, sort: i }));
    setView({ ...view, categories: next });
    setMovingCategories(true);
    setError(null);
    try {
      await api('/api/admin/categories/order', { method: 'PUT', body: { ids: next.map((c) => c.id) } });
      await load();
    } catch (err) {
      setView(prevView);
      setError(failText(err, 'Не получилось изменить порядок категорий'));
    } finally {
      setMovingCategories(false);
    }
  };

  const categoryDragStart = (id: number) => (event: DragEvent<HTMLButtonElement>) => {
    setDraggedCategory(id);
    event.dataTransfer.effectAllowed = 'move';
    event.dataTransfer.setData('text/plain', String(id));
  };

  const categoryDragOver = (id: number) => (event: DragEvent<HTMLButtonElement>) => {
    if (draggedCategory === null) {
      return;
    }
    event.preventDefault();
    event.dataTransfer.dropEffect = 'move';
    if (draggedCategory === id) {
      setCategoryDrop(null);
      return;
    }
    const rect = event.currentTarget.getBoundingClientRect();
    const after = event.clientX > rect.left + rect.width / 2;
    setCategoryDrop((current) => (current && current.id === id && current.after === after ? current : { id, after }));
  };

  const categoryDragEnd = () => {
    setDraggedCategory(null);
    setCategoryDrop(null);
  };

  const categoryDropOn = (event: DragEvent<HTMLButtonElement>) => {
    event.preventDefault();
    const moving = draggedCategory;
    const target = categoryDrop;
    categoryDragEnd();
    const place = moving === null || !target ? null : dropPlace(categories.map((c) => c.id), moving, target);
    if (place) {
      void placeCategory(...place);
    }
  };

  const pickCategory = (id: number) => {
    setCategory(id);
    setDraft(null);
    setSaved(null);
    setFormError(null);
  };

  const open = (tariff: Tariff) => {
    if (draft?.id === tariff.id) {
      setDraft(null);
      setFormError(null);
      return;
    }
    setSaved(null);
    setFormError(null);
    setDraft(draftOf(tariff, stats.get(tariff.id)?.channels ?? DEFAULT_CHANNELS, currency, view?.texts?.[tariff.id]));
  };

  const startNew = () => {
    if (!view || category === null) {
      setDialog('category');
      return;
    }
    setSaved(null);
    setFormError(null);
    setDraft(blankDraft(category, squads ?? [], currency, nextSort(view.tariffs, category)));
  };

  const setSale = async (tariff: Tariff, sale: Sale) => {
    if (sale === saleOf(tariff)) {
      return;
    }
    try {
      await api(`/api/admin/tariffs/${tariff.id}`, { method: 'PATCH', body: saleBody(sale) });
      setDraft((current) => (current?.id === tariff.id ? { ...current, on_sale: sale === 'sale' } : current));
      await load();
    } catch (err) {
      setError(failText(err, 'Не получилось изменить продажу'));
    }
  };

  const placeTariff = async (index: number, target: number) => {
    if (!view || category === null || reordering || target === index) {
      return;
    }
    if (target < 0 || target >= shown.length) {
      return;
    }
    const reordered = moveItem(shown, index, target).map((t, i) => ({ ...t, sort: i }));
    const nextIds = reordered.map((t) => t.id);
    const prevView = view;
    let cursor = 0;
    const nextTariffs = view.tariffs.map((t) => (t.category_id === category ? reordered[cursor++]! : t));
    setView({ ...view, tariffs: nextTariffs });
    setDraft((current) => {
      if (!current || current.id === null) {
        return current;
      }
      const nextIndex = nextIds.indexOf(current.id);
      return nextIndex === -1 ? current : { ...current, sort: nextIndex };
    });
    setReordering(true);
    setError(null);
    try {
      await api('/api/admin/tariffs/order', { method: 'PUT', body: { category_id: category, ids: nextIds } });
      await load();
    } catch (err) {
      setView(prevView);
      setError(failText(err, 'Не получилось изменить порядок тарифов'));
    } finally {
      setReordering(false);
    }
  };

  const moveTariff = (index: number, delta: -1 | 1) => placeTariff(index, index + delta);

  const dragStart = (id: number) => (event: DragEvent<HTMLSpanElement>) => {
    setDragged(id);
    event.dataTransfer.effectAllowed = 'move';
    event.dataTransfer.setData('text/plain', String(id));
    const card = event.currentTarget.closest('.tf-sec');
    if (card instanceof HTMLElement) {
      event.dataTransfer.setDragImage(card, 24, 24);
    }
  };

  const dragOver = (id: number) => (event: DragEvent<HTMLElement>) => {
    if (dragged === null || dragged === id) {
      return;
    }
    event.preventDefault();
    event.dataTransfer.dropEffect = 'move';
    const rect = event.currentTarget.getBoundingClientRect();
    const after = event.clientY > rect.top + rect.height / 2;
    setDropAt((current) => (current && current.id === id && current.after === after ? current : { id, after }));
  };

  const dragEnd = () => {
    setDragged(null);
    setDropAt(null);
  };

  const dropOn = (event: DragEvent<HTMLElement>) => {
    event.preventDefault();
    const moving = dragged;
    const target = dropAt;
    dragEnd();
    const place = moving === null || !target ? null : dropPlace(shown.map((t) => t.id), moving, target);
    if (place) {
      void placeTariff(...place);
    }
  };

  const save = async () => {
    if (!draft) {
      return;
    }
    const { body, error: invalid } = inputOf(draft, currency);
    if (invalid) {
      setFormError(invalid);
      return;
    }
    setBusy(true);
    setFormError(null);
    try {
      let id = draft.id;
      let applied: Applied = null;
      if (id === null) {
        const created = await api<Tariff>('/api/admin/tariffs', { method: 'POST', body });
        id = created.id;
      } else {
        const updated = await api<Tariff & { applied: Applied }>(`/api/admin/tariffs/${id}${draft.apply ? '?apply=true' : ''}`, {
          method: 'PUT',
          body,
        });
        applied = updated.applied;
      }
      const before = stats.get(id)?.channels ?? DEFAULT_CHANNELS;
      const c = draft.channels;
      if (c.bot !== before.bot || c.cabinet !== before.cabinet || c.miniapp !== before.miniapp) {
        await api(`/api/admin/tariffs/${id}/channels`, { method: 'PUT', body: c });
      }
      let text = 'Сохранено.';
      if (applied && (applied.squads || applied.traffic || applied.devices || applied.external)) {
        if (applied.users === 0) {
          text = 'Сохранено. Текущих подписчиков на тарифе нет';
        } else if (applied.failed > 0) {
          text = `Сохранено, но у ${groupDigits(applied.failed)} из ${groupDigits(applied.users)} подписок Remnawave не принял изменения. Повторите сохранение позже`;
        } else {
          text = `Сохранено. Изменения для текущих подписчиков отправлены в Remnawave: ${count(applied.users, 'подписка', 'подписки', 'подписок')}`;
        }
      }
      const moved = draft.id !== null && draft.category_id !== category;
      if (moved) {
        const home = categories.find((c) => c.id === draft.category_id);
        text = `${text.replace(/\.$/, '')}. Тариф теперь в категории «${home?.name ?? ''}»`;
      }
      setDraft(null);
      setSaved({ id, text, moved });
      setCategory(draft.category_id);
      await load();
    } catch (err) {
      setFormError(failText(err, 'Тариф не сохранился'));
    } finally {
      setBusy(false);
    }
  };

  const edit = (patch: Partial<Draft>) => setDraft((d) => (d ? { ...d, ...patch } : d));
  const changeCategory = (id: number) => edit(draft?.id === null ? { category_id: id, sort: nextSort(view?.tariffs ?? [], id) } : { category_id: id });

  if (error && !view) {
    return (
      <div className="tf">
        <h1 className="page-title">Тарифы</h1>
        <p className="err" role="alert">
          {error}
        </p>
      </div>
    );
  }

  const subtitle = `Что видят клиенты в боте, кабинете и мини-приложении. ${currency === 'RUB' ? 'Цены в рублях' : 'Цены в долларах'}, валюта выбирается в настройках.`;
  const isNew = draft !== null && draft.id === null;

  return (
    <div className="tf">
      <header className="tf-head">
        <div className="tf-title">
          <h1 className="page-title">Тарифы</h1>
          <span className="muted">{subtitle}</span>
        </div>
        {settingsOk && multi ? (
          <button type="button" className="b44 hov tf-trial" onClick={() => setDialog('multi')}>
            Подписок у клиента <span className="muted">{multi.enabled ? 'несколько' : 'одна'}</span>
          </button>
        ) : null}
        {settingsOk && trial ? (
          <button type="button" className="b44 hov tf-trial" onClick={() => setDialog('trial')}>
            Пробный период <span className="muted">{trialSummary(trial)}</span>
          </button>
        ) : null}
        {promotions ? (
          <button type="button" className="b44 hov tf-trial" onClick={() => setDialog('promotions')}>
            Акции <span className="muted">{promotionsSummary(promotions)}</span>
          </button>
        ) : null}
        <button type="button" className="btn-main btn" onClick={startNew} style={{ padding: '0 18px' }}>
          Новый тариф
        </button>
      </header>

      {settingsOk && trial && trialLost(trial, squads) ? (
        <p className="tf-warn" role="status">
          Пробный период не выдаётся: его сквада больше нет в Remnawave.{' '}
          <button type="button" className="tf-link" onClick={() => setDialog('trial')}>
            Выбрать сквады
          </button>
        </p>
      ) : null}

      <div role="group" aria-label="Категория" className="chips">
        {categories.map((c) => {
          const chipClass = ['chip', 'tf-chip', draggedCategory === c.id ? 'dragging' : '', categoryDrop?.id === c.id ? (categoryDrop.after ? 'drop-after' : 'drop-before') : ''].filter(Boolean).join(' ');
          return (
            <button
              key={c.id}
              type="button"
              className={chipClass}
              aria-pressed={c.id === category}
              onClick={() => pickCategory(c.id)}
              draggable={chipsDraggable && !movingCategories}
              onDragStart={chipsDraggable ? categoryDragStart(c.id) : undefined}
              onDragOver={chipsDraggable ? categoryDragOver(c.id) : undefined}
              onDrop={chipsDraggable ? categoryDropOn : undefined}
              onDragEnd={chipsDraggable ? categoryDragEnd : undefined}
              title={chipsDraggable ? 'Перетащите, чтобы поменять порядок' : undefined}
            >
              <span className="tf-chip-in">
                <span>{c.name}</span>
                <span className="chip-n">{counts.get(c.id) ?? 0}</span>
              </span>
            </button>
          );
        })}
        <button type="button" className="chip dashed hov" onClick={() => setDialog('category')}>
          Новая категория
        </button>
      </div>

      {picked ? (
        <div className="tf-cat">
          <span>
            <span className="muted">Подписок этой категории у клиента:</span> <strong>{limitText(picked.subscription_limit)}</strong>
            {view?.bot_menus?.[picked.id]?.enabled ? <span className="muted"> · Вложенный выбор в боте</span> : null}
            {picked.subscription_limit && multi && !multi.enabled ? <span className="muted"> · не действует, пока у клиента одна подписка</span> : null}
          </span>
          <span className="tf-cat-acts">
            {phone && categoriesMovable ? (
              <span className="tf-order">
                <button
                  type="button"
                  className="tf-move hov"
                  aria-label={`Сдвинуть категорию «${picked.name}» левее`}
                  title="Левее"
                  disabled={movingCategories || pickedIndex <= 0}
                  onClick={() => void placeCategory(pickedIndex, pickedIndex - 1)}
                >
                  <Icon name="arrow-left" size={16} stroke={2} />
                </button>
                <button
                  type="button"
                  className="tf-move hov"
                  aria-label={`Сдвинуть категорию «${picked.name}» правее`}
                  title="Правее"
                  disabled={movingCategories || pickedIndex < 0 || pickedIndex === categories.length - 1}
                  onClick={() => void placeCategory(pickedIndex, pickedIndex + 1)}
                >
                  <Icon name="arrow-right" size={16} stroke={2} />
                </button>
              </span>
            ) : null}
            <button type="button" className="b38 hov" onClick={() => setDialog('category-edit')}>
              Изменить категорию
            </button>
          </span>
        </div>
      ) : null}

      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}

      {isNew && draft ? (
        <section aria-label="Новый тариф" className="tf-sec">
          <div className="tf-row">
            <div className="tf-info">
              <h2 className="tf-name">Новый тариф</h2>
              <span className="muted">Заполните поля и сохраните — тариф появится в выбранной категории</span>
            </div>
          </div>
          <TariffForm
            draft={draft}
            categories={categories}
            home={null}
            currency={currency}
            squads={squads}
            external={external}
            hwidOff={hwidOff}
            busy={busy}
            error={formError}
            english={view?.english ?? false}
            renewals={[]}
            onEdit={edit}
            onCategory={changeCategory}
            onSave={() => void save()}
            onCancel={() => {
              setDraft(null);
              setFormError(null);
            }}
            onDelete={null}
          />
        </section>
      ) : null}

      {view && category !== null && shown.length === 0 && !isNew ? (
        <section className="tf-sec tf-empty">
          <p className="muted">В этой категории пока нет тарифов.</p>
          <div className="cc-btns" style={{ gap: 8 }}>
            <button type="button" className="b38 hov" onClick={startNew}>
              Создать тариф
            </button>
            <button type="button" className="b38 hov" style={{ color: 'var(--bad)' }} onClick={() => setDialog('category-delete')}>
              Удалить категорию
            </button>
          </div>
        </section>
      ) : null}

      {view && view.categories.length === 0 ? (
        <section className="tf-sec tf-empty">
          <p className="muted">Тарифов ещё нет. Начните с категории: например, «Стандарт» или «Белые списки».</p>
          <div className="cc-btns">
            <button type="button" className="b38 hov" onClick={() => setDialog('category')}>
              Создать категорию
            </button>
          </div>
        </section>
      ) : null}

      {shown.map((tariff, index) => {
        const st = stats.get(tariff.id);
        const sales = st?.sales_30d ?? 0;
        const opened = draft?.id === tariff.id;
        const packs = tariff.traffic_addon?.packs ?? [];
        const byPeriod = termsWithTraffic(tariff.periods);
        const meta = [
          devicesText(tariff.devices, tariff.device_discounts ?? []),
          byPeriod ? (tariff.periods.some((p) => p.active && !p.traffic_limit_bytes) ? `общий: ${trafficText(tariff.traffic)}` : null) : trafficText(tariff.traffic),
          packs.length ? `докупка трафика${tariff.traffic.limit_bytes ? '' : ' к квотам'} по ${packs.map((p) => p.gb).join(', ')} ГБ` : null,
          `сквады: ${tariff.squads.map(squadName).join(', ')}`,
        ]
          .filter(Boolean)
          .join(' · ');
        const movable = shown.length > 1;
        const sale = saleOf(tariff);
        const cardClass = ['tf-sec', dragged === tariff.id ? 'dragging' : '', dropAt?.id === tariff.id ? (dropAt.after ? 'drop-after' : 'drop-before') : ''].filter(Boolean).join(' ');
        return (
          <section key={tariff.id} aria-label={tariff.name} className={cardClass} onDragOver={dragOver(tariff.id)} onDrop={dropOn}>
            <div className={movable && !phone ? 'tf-row with-grip' : 'tf-row'}>
              {movable && !phone ? (
                <span className="tf-grip" draggable={!reordering && !busy} onDragStart={dragStart(tariff.id)} onDragEnd={dragEnd} title="Перетащите, чтобы поменять порядок" aria-hidden="true">
                  <Icon name="menu" size={18} />
                </span>
              ) : null}
              <div className="tf-info">
                <div className="tf-namerow">
                  <h2 className="tf-name">{tariff.name}</h2>
                  {tariff.description ? <span className="muted tf-desc-line">{tgLine(tariff.description)}</span> : null}
                </div>
                <div className="tf-prices">
                  {tariff.periods.map((p) => (
                    <span key={p.id} className="tf-price">
                      <span className="muted">{byPeriod ? `${termText(p.days)} · ${periodTraffic(p, tariff.traffic)}` : termText(p.days)}</span>
                      <strong className="num">{priceText(priceOf(p.prices, currency), currency)}</strong>
                    </span>
                  ))}
                </div>
                <span style={{ color: 'var(--ink-2)' }}>{meta}</span>
                {saleNote(sale) ? <span className="muted">{saleNote(sale)}</span> : null}
              </div>
              <div className="tf-side">
                <span className="tf-sales">
                  <strong className="num">{groupDigits(sales)}</strong>
                  <span>{salesWord(sales)}</span>
                </span>
                <span className="tf-sale">
                  <span role="group" aria-label={`Продажа: ${tariff.name}`} className="segs">
                    {SALES.map(({ value, label, short }) => (
                      <button key={value} type="button" aria-label={label} aria-pressed={sale === value} onClick={() => void setSale(tariff, value)}>
                        {phone ? short : label}
                      </button>
                    ))}
                  </span>
                </span>
                {movable && phone ? (
                  <span className="tf-order">
                    <button
                      type="button"
                      className="tf-move hov"
                      aria-label={`Поднять тариф «${tariff.name}»`}
                      title="Выше"
                      disabled={reordering || busy || index === 0}
                      onClick={() => void moveTariff(index, -1)}
                    >
                      <Icon name="arrow-up" size={16} stroke={2} />
                    </button>
                    <button
                      type="button"
                      className="tf-move hov"
                      aria-label={`Опустить тариф «${tariff.name}»`}
                      title="Ниже"
                      disabled={reordering || busy || index === shown.length - 1}
                      onClick={() => void moveTariff(index, 1)}
                    >
                      <Icon name="arrow-down" size={16} stroke={2} />
                    </button>
                  </span>
                ) : null}
                <button type="button" className="b40 hov" aria-expanded={opened} onClick={() => open(tariff)}>
                  {opened ? 'Свернуть' : 'Изменить'}
                </button>
              </div>
            </div>
            {saved?.id === tariff.id && !opened ? (
              <div style={{ padding: '0 20px 18px' }}>
                <p role="status" className="tf-saved" ref={saved.moved ? reveal : undefined}>
                  <strong>{saved.text.split(' ')[0]}</strong> {saved.text.split(' ').slice(1).join(' ')}
                </p>
              </div>
            ) : null}
            {opened && draft ? (
              <TariffForm
                draft={draft}
                categories={categories}
                home={tariff.category_id}
                currency={currency}
                squads={squads}
                external={external}
                hwidOff={hwidOff}
                busy={busy}
                error={formError}
                english={view?.english ?? false}
                renewals={(view?.renewals ?? []).filter((r) => r.tariff_id === draft.id && r.amount.currency === currency)}
                onEdit={edit}
                onCategory={changeCategory}
                onSave={() => void save()}
                onCancel={() => {
                  setDraft(null);
                  setFormError(null);
                }}
                onDelete={() => setDialog('delete')}
              />
            ) : null}
          </section>
        );
      })}

      {dialog === 'category' || (dialog === 'category-edit' && picked) ? (
        <CategoryDialog
          category={dialog === 'category-edit' ? picked : null}
          tariffs={dialog === 'category-edit' ? shown : []}
          availableInBot={(t) => t.on_sale && (stats.get(t.id)?.channels.bot ?? true)}
          canEditTemplate={settingsOk}
          menu={dialog === 'category-edit' && picked ? view?.bot_menus?.[picked.id] : undefined}
          texts={view?.texts}
          multi={multi}
          onMulti={settingsOk && multi ? () => setDialog('multi') : null}
          onClose={() => setDialog('')}
          onDelete={dialog === 'category-edit' ? () => setDialog('category-delete') : null}
          onDone={async (id) => {
            setDialog('');
            await load();
            pickCategory(id);
          }}
        />
      ) : null}
      {dialog === 'multi' && multi ? (
        <MultiDialog
          value={multi}
          onClose={() => setDialog('')}
          onDone={(next) => {
            setMulti(next);
            setDialog('');
          }}
        />
      ) : null}
      {dialog === 'promotions' && promotions ? (
        <PromotionsDialog
          view={promotions}
          tariffs={view?.tariffs ?? []}
          onClose={() => {
            setDialog('');
            if (window.location.search.includes('promotions')) {
              window.history.replaceState(null, '', window.location.pathname);
            }
          }}
          onChanged={loadPromotions}
        />
      ) : null}
      {dialog === 'trial' && trial ? (
        <TrialDialog
          trial={trial}
          multi={multi?.enabled === true}
          squads={squads ?? []}
          onClose={() => setDialog('')}
          onDone={(next) => {
            setTrial(next);
            setDialog('');
          }}
        />
      ) : null}
      {dialog === 'delete' && draft?.id ? (
        <DeleteTariff
          tariffId={draft.id}
          onSale={(view?.tariffs ?? []).find((t) => t.id === draft.id)?.on_sale ?? draft.on_sale}
          onClose={() => setDialog('')}
          onDeleted={async () => {
            setDialog('');
            setDraft(null);
            await load();
          }}
          onHidden={async () => {
            setDialog('');
            setDraft(null);
            await load();
          }}
        />
      ) : null}
      {dialog === 'category-delete' && picked ? (
        <DeleteCategory
          category={picked}
          others={categories.filter((c) => c.id !== picked.id)}
          tariffs={shown.length}
          botTexts={hasBotTexts(view?.bot_menus?.[picked.id])}
          onCreate={() => setDialog('category')}
          onClose={() => setDialog('')}
          onDeleted={async (movedTo) => {
            setDialog('');
            setDraft(null);
            setSaved(null);
            setFormError(null);
            setCategory(movedTo);
            await load();
          }}
        />
      ) : null}
    </div>
  );
}

function reveal(node: HTMLElement | null) {
  node?.scrollIntoView({ block: 'nearest' });
}

type FormProps = {
  draft: Draft;
  categories: Category[];
  home: number | null;
  currency: 'USD' | 'RUB';
  squads: Squad[] | null;
  external: ExternalSquads | null;
  hwidOff: boolean;
  busy: boolean;
  error: string | null;
  english: boolean;
  renewals: BoundTerm[];
  onEdit: (patch: Partial<Draft>) => void;
  onCategory: (id: number) => void;
  onSave: () => void;
  onCancel: () => void;
  onDelete: (() => void) | null;
};

const RENEWAL_TRAFFIC: Array<[RenewalTraffic, string]> = [
  ['grow', 'Лимит растёт'],
  ['transfer', 'Остаток переносится, счётчик с нуля'],
];
const AFTER_END: Array<[AfterEnd, string]> = [
  ['keep', 'Остаток сохраняется'],
  ['burn', 'Остаток сгорает'],
];

function TariffForm({ draft, categories, home, currency, squads, external, hwidOff, busy, error, english, renewals, onEdit, onCategory, onSave, onCancel, onDelete }: FormProps) {
  const ids = useId();
  const target = home === null || home === draft.category_id ? null : categories.find((c) => c.id === draft.category_id);
  const sym = currency === 'RUB' ? '₽' : '$';
  const base = draft.periods.find((p) => Number(p.days) === 30);
  const baseMinor = base ? fromRaw(base.price, currency) : null;
  const resetHint = draft.gb.trim() ? (RESETS.find((r) => r.value === draft.reset)?.hint ?? '') : '';
  const extraMax = Number(draft.extraMax);
  const extraWord = Number.isInteger(extraMax) && extraMax % 10 === 1 && extraMax % 100 !== 11 ? 'устройства' : 'устройств';
  const knownSquads = squads ?? [];
  const unknown = draft.squads.filter((s) => !knownSquads.some((k) => k.uuid === s));

  const setPeriod = (key: string, patch: Partial<Draft['periods'][number]>) =>
    onEdit({ periods: draft.periods.map((p) => (p.key === key ? { ...p, ...patch } : p)) });
  const setPack = (key: string, patch: Partial<DraftPack>) => onEdit({ packs: draft.packs.map((p) => (p.key === key ? { ...p, ...patch } : p)) });
  const setDiscount = (key: string, patch: Partial<DraftDiscount>) => onEdit({ discounts: draft.discounts.map((d) => (d.key === key ? { ...d, ...patch } : d)) });
  const periodic = draft.reset === 'day' || draft.reset === 'week' || draft.reset === 'month' || draft.reset === 'month_rolling';
  const leftovers: Array<[Leftover, string]> = [
    ['burn', 'Сгорает'],
    ['carry', 'Переносится'],
  ];
  const leftoverHint =
    draft.leftover === 'carry'
      ? periodic
        ? 'Что клиент не израсходовал из докупленного, остаётся и после сброса трафика.'
        : 'Что клиент не израсходовал из докупленного, добавится к лимиту после продления.'
      : periodic
        ? 'Докупленный трафик действует до ближайшего сброса трафика.'
        : 'Докупленный трафик действует до продления подписки.';
  const toggleSquad = (uuid: string) => {
    const on = draft.squads.includes(uuid);
    if (on && draft.squads.length === 1) {
      return;
    }
    onEdit({ squads: on ? draft.squads.filter((s) => s !== uuid) : [...draft.squads, uuid] });
  };
  const toggleChannel = (key: keyof Channels) => {
    const next = { ...draft.channels, [key]: !draft.channels[key] };
    if (!next.bot && !next.cabinet && !next.miniapp) {
      return;
    }
    onEdit({ channels: next });
  };

  return (
    <div className="tf-form">
      <div className="tf-grid">
        <label className="tf-field">
          <span>Название</span>
          <input className="field" type="text" value={draft.name} maxLength={100} onChange={(e) => onEdit({ name: e.target.value })} disabled={busy} />
        </label>
        {categories.length > 1 ? (
          <label className="tf-field">
            <span>Категория</span>
            <select className="field" value={draft.category_id} onChange={(e) => onCategory(Number(e.target.value))} disabled={busy}>
              {categories.map((c) => (
                <option key={c.id} value={c.id}>
                  {categoryTitle(c)}
                </option>
              ))}
            </select>
          </label>
        ) : null}
      </div>
      {target ? (
        <p className="muted tf-moving" role="status">
          Тариф встанет последним в «{target.name}», цены, сроки и подписки клиентов останутся как есть. Внутри одной категории клиент меняет тариф с сохранением оставшихся дней, при переходе в другую они не переносятся.
        </p>
      ) : null}
      <DescriptionField value={draft.description} name={draft.name} onChange={(description) => onEdit({ description })} disabled={busy} />
      <OwnTexts key={`texts-${draft.id ?? 'new'}`} texts={draft.texts} name={draft.name} english={english} onChange={(texts) => onEdit({ texts })} disabled={busy} />

      <div className="tf-block" style={{ gap: 8 }}>
        <div className="tf-block-head">
          <span className="tf-bt">Цены</span>
          {draft.periods.length > 1 ? (
            <button
              type="button"
              className="tf-sort-btn"
              onClick={() => onEdit({ periods: sortPeriodsByDays(draft.periods) })}
              disabled={busy}
            >
              Сортировать по дням
            </button>
          ) : null}
        </div>
        {draft.periods.map((p, index) => {
          const days = Number(p.days);
          const minor = fromRaw(p.price, currency);
          const note =
            Number.isInteger(days) && typeof minor === 'number' && typeof baseMinor === 'number' && p.key !== base?.key
              ? perMonthNote(days, minor, baseMinor, currency)
              : Number.isInteger(days) && typeof minor === 'number' && p.key !== base?.key
                ? perMonthNote(days, minor, null, currency)
                : '';
          const term = Number.isInteger(days) && days > 0 ? termText(days) : 'срок';
          return (
            <div key={p.key} className="tf-period">
              <label className="tf-inline">
                <span className="sr-only">Срок в днях</span>
                <input className="field num" inputMode="numeric" value={p.days} onChange={(e) => setPeriod(p.key, { days: e.target.value.replace(/\D/g, '').slice(0, 4) })} style={{ width: 88 }} disabled={busy} />
                <span className="muted" style={{ minWidth: 36 }}>
                  {plural(Number.isInteger(days) ? days : 0, 'день', 'дня', 'дней')}
                </span>
              </label>
              <label className="tf-inline">
                <span className="sr-only">Цена</span>
                {currency === 'USD' ? <span className="muted">{sym}</span> : null}
                <input className="field num" inputMode="decimal" value={p.price} onChange={(e) => setPeriod(p.key, { price: e.target.value })} style={{ width: 104 }} disabled={busy} />
                {currency === 'RUB' ? <span className="muted">{sym}</span> : null}
              </label>
              <label className="tf-inline">
                <span className="sr-only">Цена в звёздах Telegram</span>
                <input className="field num" inputMode="numeric" value={p.stars} onChange={(e) => setPeriod(p.key, { stars: e.target.value.replace(/\D/g, '').slice(0, 7) })} style={{ width: 96 }} disabled={busy} />
                <span className="muted" style={{ minWidth: 48 }}>
                  {plural(Number(p.stars) || 0, 'звезда', 'звезды', 'звёзд')}
                </span>
              </label>
              <label className="tf-inline">
                <span className="sr-only">Трафик срока, ГБ</span>
                <input
                  className="field num"
                  inputMode="numeric"
                  placeholder={draft.gb.trim() ? draft.gb : 'Без лимита'}
                  value={p.gb ?? ''}
                  onChange={(e) => setPeriod(p.key, { gb: e.target.value.replace(/\D/g, '').slice(0, 6) })}
                  style={{ width: 96 }}
                  disabled={busy}
                />
                <span className="muted">ГБ</span>
              </label>
              <span className="muted tf-note">{note}</span>
              {(() => {
                const bound = renewals.find((r) => r.period_id === p.id);
                if (!bound) {
                  return null;
                }
                const same = minor === bound.amount.minor;
                return (
                  <span className={same ? 'muted tf-renewal' : 'warn-line tf-renewal'}>
                    {same
                      ? `Срок продаётся с автопродлением ${bound.title} за ${money(bound.amount)}: меняете цену здесь — поменяйте и в ${bound.title}`
                      : `В ${bound.title} цена ${money(bound.amount)}: пока цены разные, кнопки автопродления у срока нет`}
                  </span>
                );
              })()}
              {draft.periods.length > 1 ? (
                <span className="tf-period-actions">
                  <button
                    type="button"
                    className="tf-move hov"
                    aria-label={`Поднять срок ${term}`}
                    title="Выше"
                    onClick={() => onEdit({ periods: moveItem(draft.periods, index, index - 1) })}
                    disabled={busy || index === 0}
                  >
                    <Icon name="arrow-up" size={16} stroke={2} />
                  </button>
                  <button
                    type="button"
                    className="tf-move hov"
                    aria-label={`Опустить срок ${term}`}
                    title="Ниже"
                    onClick={() => onEdit({ periods: moveItem(draft.periods, index, index + 1) })}
                    disabled={busy || index === draft.periods.length - 1}
                  >
                    <Icon name="arrow-down" size={16} stroke={2} />
                  </button>
                  <button
                    type="button"
                    className="tf-x hov"
                    aria-label={`Убрать срок ${term}`}
                    onClick={() => onEdit({ periods: draft.periods.filter((x) => x.key !== p.key) })}
                    disabled={busy}
                  >
                    <Icon name="close" size={16} stroke={2} />
                  </button>
                </span>
              ) : null}
            </div>
          );
        })}
        <span className="muted tf-cap">
          Трафик у срока необязателен: пустое поле — общий лимит из блока «Трафик»{draft.gb.trim() ? `, сейчас ${draft.gb}${NBSP}ГБ` : ', сейчас без лимита'}. Сроков с одинаковым числом дней может быть несколько, если у них разный трафик.
        </span>
        <button
          type="button"
          className="tf-add"
          onClick={() =>
            onEdit({
              periods: [...draft.periods, { key: nextKey(), id: null, days: '', price: '', stars: '', other: null, sort: draft.periods.length, active: true, gb: '' }],
            })
          }
          disabled={busy || draft.periods.length >= 8}
        >
          Добавить срок
        </button>
      </div>

      <div className="tf-block">
        <span className="tf-bt">Устройства</span>
        <div className="tf-wrap" style={{ alignItems: 'flex-end' }}>
          <label className="tf-field">
            <span>В тарифе</span>
            <input className="field num" inputMode="numeric" value={draft.included} onChange={(e) => onEdit({ included: e.target.value.replace(/\D/g, '').slice(0, 3) })} style={{ width: 104 }} disabled={busy} />
          </label>
          <span className="tf-switchrow">
            <Switch on={draft.extraOn} onToggle={() => onEdit({ extraOn: !draft.extraOn })} label="Продавать доп. устройства" />
            <span style={{ fontWeight: 600 }} aria-hidden="true">
              Продавать доп. устройства
            </span>
          </span>
          {draft.extraOn ? (
            <>
              <label className="tf-field">
                <span>Цена за устройство в месяц</span>
                <span className="tf-inline">
                  {currency === 'USD' ? <span className="muted">{sym}</span> : null}
                  <input className="field num" inputMode="decimal" value={draft.extraPrice} onChange={(e) => onEdit({ extraPrice: e.target.value })} style={{ width: 104 }} disabled={busy} />
                  {currency === 'RUB' ? <span className="muted">{sym}</span> : null}
                </span>
              </label>
              <label className="tf-field">
                <span>В звёздах</span>
                <span className="tf-inline">
                  <input className="field num" inputMode="numeric" value={draft.extraStars} onChange={(e) => onEdit({ extraStars: e.target.value.replace(/\D/g, '').slice(0, 6) })} style={{ width: 88 }} disabled={busy} />
                  <span className="muted">{plural(Number(draft.extraStars) || 0, 'звезда', 'звезды', 'звёзд')}</span>
                </span>
              </label>
              <label className="tf-field">
                <span>Не больше</span>
                <span className="tf-inline">
                  <input className="field num" inputMode="numeric" value={draft.extraMax} onChange={(e) => onEdit({ extraMax: e.target.value.replace(/\D/g, '').slice(0, 3) })} style={{ width: 88 }} disabled={busy} />
                  <span className="muted">{extraWord}</span>
                </span>
              </label>
            </>
          ) : null}
        </div>
        {draft.extraOn ? (
          <div className="tf-col" style={{ gap: 4, marginTop: 8 }}>
            <span className="tf-switchrow">
              <Switch on={draft.offerNew} onToggle={() => onEdit({ offerNew: !draft.offerNew })} label="Предлагать дополнительные устройства при покупке новой подписки" />
              <span style={{ fontWeight: 600 }} aria-hidden="true">
                Предлагать дополнительные устройства при покупке новой подписки
              </span>
            </span>
            <span className="muted">Выключено — после выбора срока клиент сразу переходит к оплате с устройствами тарифа. Докупка в подписке и продление не меняются.</span>
          </div>
        ) : null}
        {draft.extraOn ? (
          <span className="muted">
            Разрешить клиентам убирать докупленное устройство можно в{' '}
            <Link to="/admin/modules/options" className="tf-link">
              настройках модуля «Доп. опции»
            </Link>
          </span>
        ) : null}
        {draft.extraOn ? (
          <div className="tf-col" style={{ gap: 8, marginTop: 8 }}>
            <span className="tf-bt">Скидка за доп. устройства</span>
            <span className="muted">Чем больше доп. устройств, тем больше скидка. Действует только на сумму за доп. устройства: при покупке, продлении, автопродлении, смене тарифа и докупке.</span>
            {draft.discounts.map((d) => {
              const from = Number(d.from) || 0;
              return (
                <div key={d.key} className="tf-period">
                  <label className="tf-inline">
                    <span className="muted">от</span>
                    <input
                      className="field num"
                      inputMode="numeric"
                      value={d.from}
                      onChange={(e) => setDiscount(d.key, { from: e.target.value.replace(/\D/g, '').slice(0, 3) })}
                      style={{ width: 72 }}
                      aria-label="С какого числа доп. устройств"
                      disabled={busy}
                    />
                    <span className="muted" style={{ minWidth: 112 }}>
                      {plural(from, 'доп. устройства', 'доп. устройств', 'доп. устройств')}
                    </span>
                  </label>
                  <label className="tf-inline">
                    <span className="muted">скидка</span>
                    <input
                      className="field num"
                      inputMode="numeric"
                      value={d.percent}
                      onChange={(e) => setDiscount(d.key, { percent: e.target.value.replace(/\D/g, '').slice(0, 2) })}
                      style={{ width: 64 }}
                      aria-label="Скидка в процентах"
                      disabled={busy}
                    />
                    <span className="muted">%</span>
                  </label>
                  <button type="button" className="tf-x hov" aria-label={`Убрать скидку от ${d.from || ''} доп. устройств`} onClick={() => onEdit({ discounts: draft.discounts.filter((x) => x.key !== d.key) })} disabled={busy}>
                    <Icon name="close" size={16} stroke={2} />
                  </button>
                </div>
              );
            })}
            <button
              type="button"
              className="tf-add"
              onClick={() => {
                const last = draft.discounts[draft.discounts.length - 1];
                const next = last ? String(Math.min((Number(last.from) || 0) + 1, Number(draft.extraMax) || 1)) : String(Math.min(2, Number(draft.extraMax) || 1));
                onEdit({ discounts: [...draft.discounts, { key: nextKey(), from: next, percent: '' }] });
              }}
              disabled={busy || draft.discounts.length >= 10}
            >
              Добавить ступень скидки
            </button>
          </div>
        ) : null}
        {hwidOff ? (
          <p className="tf-warn">
            Лимит устройств выключен в Remnawave: клиенты подключат сколько угодно устройств.{' '}
            <a href="/admin/settings/remnawave#devices" aria-label="Включить лимит устройств в Remnawave">
              Включить
            </a>
          </p>
        ) : null}
      </div>

      <div className="tf-block">
        <span className="tf-bt">Трафик</span>
        <div className="tf-wrap" style={{ alignItems: 'flex-start' }}>
          <label className="tf-field">
            <span>Лимит трафика</span>
            <span className="tf-inline">
              <input className="field num" inputMode="numeric" placeholder="Без лимита" value={draft.gb} onChange={(e) => onEdit({ gb: e.target.value.replace(/\D/g, '').slice(0, 6) })} style={{ width: 140 }} disabled={busy} />
              <span className="muted">ГБ</span>
            </span>
          </label>
          <div className="tf-field">
            <label htmlFor={`${ids}-reset`} style={{ fontWeight: 600 }}>
              Сброс
            </label>
            <select
              id={`${ids}-reset`}
              className="field"
              value={draft.reset}
              onChange={(e) => onEdit({ reset: e.target.value as TrafficReset })}
              aria-describedby={resetHint ? `${ids}-hint` : undefined}
              disabled={busy}
              style={{ width: 300, maxWidth: '100%' }}
            >
              {RESETS.map((r) => (
                <option key={r.value} value={r.value}>
                  {r.label}
                </option>
              ))}
            </select>
            {resetHint ? (
              <span id={`${ids}-hint`} className="cap">
                {resetHint}
              </span>
            ) : null}
          </div>
        </div>
        <div className="tf-col" style={{ gap: 8, marginTop: 8 }}>
          <span className="tf-bt">Докупка трафика</span>
          <span className="muted">Пакеты, которые клиент покупает к действующей подписке. Цена пакета не зависит от того, сколько дней осталось.</span>
          {draft.gb.trim() ? null : <span className="cap">У тарифа без лимита пакеты продаются только к квоте на серверы, в которой включено «Продавать гигабайты к этой квоте»</span>}
          {draft.packs.map((pack) => (
            <div key={pack.key} className="tf-period">
              <label className="tf-inline">
                <span className="sr-only">Размер пакета</span>
                <input className="field num" inputMode="numeric" value={pack.gb} onChange={(e) => setPack(pack.key, { gb: e.target.value.replace(/\D/g, '').slice(0, 6) })} style={{ width: 88 }} disabled={busy} />
                <span className="muted" style={{ minWidth: 36 }}>
                  ГБ
                </span>
              </label>
              <label className="tf-inline">
                <span className="sr-only">Цена пакета</span>
                {currency === 'USD' ? <span className="muted">{sym}</span> : null}
                <input className="field num" inputMode="decimal" value={pack.price} onChange={(e) => setPack(pack.key, { price: e.target.value })} style={{ width: 104 }} disabled={busy} />
                {currency === 'RUB' ? <span className="muted">{sym}</span> : null}
              </label>
              <label className="tf-inline">
                <span className="sr-only">Цена пакета в звёздах Telegram</span>
                <input className="field num" inputMode="numeric" value={pack.stars} onChange={(e) => setPack(pack.key, { stars: e.target.value.replace(/\D/g, '').slice(0, 7) })} style={{ width: 96 }} disabled={busy} />
                <span className="muted" style={{ minWidth: 48 }}>
                  {plural(Number(pack.stars) || 0, 'звезда', 'звезды', 'звёзд')}
                </span>
              </label>
              <button type="button" className="tf-x hov" aria-label={`Убрать пакет ${pack.gb || ''} ГБ`} onClick={() => onEdit({ packs: draft.packs.filter((x) => x.key !== pack.key) })} disabled={busy}>
                <Icon name="close" size={16} stroke={2} />
              </button>
            </div>
          ))}
          <button
            type="button"
            className="tf-add"
            onClick={() => onEdit({ packs: [...draft.packs, { key: nextKey(), gb: '', price: '', stars: '', other: null }] })}
            disabled={busy || draft.packs.length >= 8}
          >
            Добавить пакет
          </button>
          {draft.packs.length && draft.gb.trim() ? (
            <div className="tf-col" style={{ gap: 6 }}>
              <span id={`${ids}-left`} style={{ fontWeight: 600 }}>
                Неизрасходованный докупленный трафик
              </span>
              <span role="group" aria-labelledby={`${ids}-left`} className="segs" style={{ alignSelf: 'flex-start' }}>
                {leftovers.map(([value, label]) => (
                  <button key={value} type="button" aria-pressed={draft.leftover === value} onClick={() => onEdit({ leftover: value })} disabled={busy}>
                    {label}
                  </button>
                ))}
              </span>
              <span className="cap">{leftoverHint}</span>
            </div>
          ) : null}
        </div>
      </div>

      <div className="tf-block" role="group" aria-labelledby={`${ids}-renew`}>
        <div className="tf-col" style={{ gap: 2 }}>
          <span id={`${ids}-renew`} className="tf-bt">
            Продление
          </span>
          <span className="muted">Действует со следующей оплаты: уже выданный трафик не меняется.</span>
        </div>
        {draft.gb.trim() && draft.reset === 'no_reset' ? (
          <>
            <div className="tf-col" style={{ gap: 6 }}>
              <span id={`${ids}-rest`} style={{ fontWeight: 600 }}>
                Остаток трафика при продлении
              </span>
              <span role="group" aria-labelledby={`${ids}-rest`} className="segs" style={{ alignSelf: 'flex-start' }}>
                {RENEWAL_TRAFFIC.map(([value, label]) => (
                  <button key={value} type="button" aria-pressed={draft.renewalTraffic === value} onClick={() => onEdit({ renewalTraffic: value })} disabled={busy}>
                    {label}
                  </button>
                ))}
              </span>
              <span className="cap">{renewalExample(draft.gb, draft.renewalTraffic)}</span>
            </div>
            {draft.renewalTraffic === 'transfer' ? (
              <div className="tf-col" style={{ gap: 6 }}>
                <span className="tf-switchrow">
                  <Switch on={draft.fromOther} onToggle={() => onEdit({ fromOther: !draft.fromOther })} label="Переносить и с другого тарифа" disabled={busy} />
                  <span style={{ fontWeight: 600 }} aria-hidden="true">
                    Переносить и с другого тарифа
                  </span>
                </span>
                <span className="cap">Когда клиент переходит на этот тариф с пробного периода или с тарифа другой категории. {otherExample(draft.gb)} Остаток дешёвого тарифа тоже перейдёт.</span>
              </div>
            ) : null}
            <div className="tf-col" style={{ gap: 6 }}>
              <span id={`${ids}-after`} style={{ fontWeight: 600 }}>
                Остаток после окончания подписки
              </span>
              <span role="group" aria-labelledby={`${ids}-after`} className="segs" style={{ alignSelf: 'flex-start' }}>
                {AFTER_END.map(([value, label]) => (
                  <button key={value} type="button" aria-pressed={draft.afterEnd === value} onClick={() => onEdit({ afterEnd: value })} disabled={busy}>
                    {label}
                  </button>
                ))}
              </span>
              <span className="cap">
                {draft.afterEnd === 'burn'
                  ? 'Если оплатить позже чем через час после окончания, клиент получит только лимит тарифа, счётчик начнётся с нуля. В отсрочке остаток ещё цел. Клиент увидит предупреждение до оплаты. Докупленный трафик живёт по своей настройке.'
                  : 'Клиент может продлить и после окончания: неизрасходованный трафик останется.'}
              </span>
            </div>
          </>
        ) : null}
        <div className="tf-field">
          <label htmlFor={`${ids}-pause`} style={{ fontWeight: 600 }}>
            Продлевать не чаще чем раз в
          </label>
          <span className="tf-inline">
            <input
              id={`${ids}-pause`}
              className="field num"
              inputMode="numeric"
              placeholder="Без ограничения"
              value={draft.minDays}
              onChange={(e) => onEdit({ minDays: e.target.value.replace(/\D/g, '').slice(0, 4) })}
              aria-describedby={`${ids}-pause-d`}
              style={{ width: 168 }}
              disabled={busy}
            />
            <span className="muted">{plural(Number(draft.minDays) || 0, 'день', 'дня', 'дней')}</span>
          </span>
          <span id={`${ids}-pause-d`} className="cap">
            Считается от последнего оплаченного продления, первая покупка не в счёт. До этой даты клиент не сможет продлить сам и увидит, когда снова можно. Автопродление, выдача из админки и закончившаяся подписка не ограничены.
          </span>
        </div>
      </div>

      <div className="tf-block">
        <div className="tf-col" style={{ gap: 2 }}>
          <span id={`${ids}-sq`} className="tf-bt">
            Сквады
          </span>
          <span className="muted">К каким нодам получит доступ клиент</span>
        </div>
        <div role="group" aria-labelledby={`${ids}-sq`} className="chips">
          {squads === null ? <span className="muted">Загружаем сквады…</span> : null}
          {squads && squads.length === 0 && unknown.length === 0 ? <span className="muted">Remnawave не отдал сквады: проверьте подключение в настройках</span> : null}
          {knownSquads.map((s) => {
            const on = draft.squads.includes(s.uuid);
            const lock = on && draft.squads.length === 1;
            return (
              <button key={s.uuid} type="button" className="chip" aria-pressed={on} aria-disabled={lock} onClick={() => toggleSquad(s.uuid)} style={lock ? { cursor: 'default', opacity: 1 } : undefined}>
                <span>{s.name}</span>
                {s.nodes !== null ? <span className="chip-n">{count(s.nodes, 'нода', 'ноды', 'нод')}</span> : null}
              </button>
            );
          })}
          {unknown.map((uuid) => (
            <button key={uuid} type="button" className="chip" aria-pressed="true" onClick={() => toggleSquad(uuid)} title="Сквада нет в Remnawave">
              <span>{uuid.slice(0, 8)}…</span>
              <span className="chip-n">нет в панели</span>
            </button>
          ))}
        </div>
        {draft.squads.length === 1 ? <span className="cap">Нужен хотя бы один сквад, последний снять нельзя.</span> : null}
      </div>

      {external?.panel ? (
        <div className="tf-block">
          <div className="tf-col" style={{ gap: 2 }}>
            <label htmlFor={`${ids}-ext`} className="tf-bt">
              Внешний сквад
            </label>
            <span className="muted">Remnawave общая с другой панелью: подписки тарифа получат этот сквад при выдаче и продлении</span>
          </div>
          <select
            id={`${ids}-ext`}
            className="field"
            value={draft.external_squad ?? ''}
            style={{ maxWidth: 380 }}
            aria-describedby={`${ids}-ext-d`}
            disabled={busy}
            onChange={(e) => onEdit({ external_squad: e.target.value || null })}
          >
            <option value="">Как у панели — «{external.squads.find((s) => s.uuid === external.panel)?.name ?? `${external.panel.slice(0, 8)}…`}»</option>
            {external.squads.map((s) => (
              <option key={s.uuid} value={s.uuid}>
                {s.name}
              </option>
            ))}
            {draft.external_squad && !external.squads.some((s) => s.uuid === draft.external_squad) ? (
              <option value={draft.external_squad}>{draft.external_squad.slice(0, 8)}… — нет в Remnawave</option>
            ) : null}
          </select>
          <span id={`${ids}-ext-d`} className="cap">
            Выбирайте только сквады этой панели: пользователей из них панель считает своими
          </span>
        </div>
      ) : null}

      <fieldset className="tf-fieldset">
        <legend className="tf-bt">Где показывать</legend>
        <div className="tf-wrap" style={{ gap: '10px 24px' }}>
          {(
            [
              ['bot', 'Бот'],
              ['cabinet', 'Кабинет'],
              ['miniapp', 'Мини-приложение'],
            ] as Array<[keyof Channels, string]>
          ).map(([key, label]) => (
            <label key={key} className="tf-check">
              <input type="checkbox" checked={draft.channels[key]} onChange={() => toggleChannel(key)} disabled={busy} />
              {label}
            </label>
          ))}
        </div>
      </fieldset>

      <div className="tf-col" style={{ gap: 16 }}>
        {draft.id !== null ? (
          <div className="tf-col" style={{ gap: 2 }}>
            <label className="tf-check" style={{ fontWeight: 600, width: 'fit-content', cursor: 'pointer' }}>
              <input type="checkbox" checked={draft.apply} onChange={() => onEdit({ apply: !draft.apply })} aria-describedby={`${ids}-apply`} disabled={busy} />
              <span>Применить к текущим подписчикам тарифа</span>
            </label>
            <span id={`${ids}-apply`} className="cap" style={{ paddingLeft: 25 }}>
              Без галочки изменения коснутся только новых покупок
            </span>
          </div>
        ) : null}
        {error ? (
          <p className="err" role="alert">
            {error}
          </p>
        ) : null}
        <div className="tf-actions">
          <button type="button" className="btn-main btn" onClick={onSave} disabled={busy}>
            {busy ? 'Сохраняем…' : 'Сохранить'}
          </button>
          <button type="button" className="btn-line hov" onClick={onCancel} disabled={busy} style={{ padding: '0 16px' }}>
            Отменить
          </button>
          <span style={{ flex: 1 }} />
          {onDelete ? (
            <button type="button" className="tf-del" onClick={onDelete} disabled={busy}>
              Удалить тариф
            </button>
          ) : null}
        </div>
      </div>
    </div>
  );
}

type CategoryProps = {
  menu?: CategoryMenu;
  texts?: Record<number, SavedTexts>;
  tariffs: Tariff[];
  availableInBot: (tariff: Tariff) => boolean;
  canEditTemplate: boolean;
  category: Category | null;
  multi: Multi | null;
  onMulti: (() => void) | null;
  onClose: () => void;
  onDelete: (() => void) | null;
  onDone: (id: number) => Promise<void>;
};

const TEMPLATE_LINK = `/admin/settings/bot/texts?section=buy&q=${encodeURIComponent('Вложенный выбор')}`;

function CategoryDialog({ category, menu, texts, tariffs, availableInBot, canEditTemplate, multi, onMulti, onClose, onDelete, onDone }: CategoryProps) {
  const [name, setName] = useState(category?.name ?? '');
  const [nested, setNested] = useState(menu?.enabled ?? false);
  const [prices, setPrices] = useState(menu?.show_price ?? false);
  const [description, setDescription] = useState({ text: menu?.text ?? '', text_en: menu?.text_en ?? '' });
  const [notes, setNotes] = useState<Record<number, OptionNote>>(menu?.notes ?? {});
  const [useDescriptions, setUseDescriptions] = useState(menu?.use_tariff_descriptions ?? false);
  const [option, setOption] = useState<number | null>(null);
  const [lang, setLang] = useState<'ru' | 'en'>('ru');
  const part = lang === 'ru' ? 'text' : 'text_en';
  const textOf = (value: MenuText | undefined) => (lang === 'en' && value?.text_en.trim()) || value?.text.trim() || '';
  const labelOf = (tariff: Tariff) => (lang === 'en' && notes[tariff.id]?.label_en?.trim()) || notes[tariff.id]?.label?.trim() || tariff.name;
  const labelPart = lang === 'ru' ? 'label' : 'label_en';
  const menuLength = nested ? tariffs.filter(availableInBot).reduce((length, tariff) => {
    const note = textOf(notes[tariff.id]) || (useDescriptions && botDescription(tariff, texts?.[tariff.id], lang));
    return note ? length + labelOf(tariff).length + 4 + tgLength(note) : length;
  }, name.length + 4 + tgLength(textOf(description))) : 0;
  const current = option === null ? description : notes[option] ?? { text: '', text_en: '' };
  const changeText = (value: string) => {
    const edited = { ...current, [part]: value };
    if (option === null) setDescription(edited);
    else setNotes({ ...notes, [option]: edited });
  };
  const [limit, setLimit] = useState(category?.subscription_limit ? String(category.subscription_limit) : '');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const field = useId();
  const limitField = useId();
  const labelField = useId();
  const save = async () => {
    const value = limit.trim() ? Number(limit) : null;
    if (value !== null && (!Number.isInteger(value) || value < 1 || value > 100)) {
      setError('Подписок этой категории у клиента: от 1 до 100 или пусто');
      return;
    }
    const check = (text: MenuText, id: number | null) => {
      const language = descriptionProblem(text.text) ? 'ru' : descriptionProblem(text.text_en) ? 'en' : null;
      if (!language) return true;
      setNested(true);
      setOption(id);
      setLang(language);
      setError('Исправьте оформление текста в редакторе.');
      return false;
    };
    if (!check(description, null)) return;
    for (const tariff of tariffs) {
      const note = notes[tariff.id];
      if (!note || (!note.text.trim() && !note.text_en.trim())) continue;
      if (!check(note, tariff.id)) return;
    }
    setBusy(true);
    setError(null);
    try {
      const body = {
        name: name.trim(),
        visible: category?.visible ?? true,
        subscription_limit: value,
        bot_menu: nested || menu ? {
          enabled: nested,
          show_price: prices,
          text: description.text.trim(),
          text_en: description.text_en.trim(),
          notes: notesOf(notes, tariffs),
          use_tariff_descriptions: useDescriptions,
        } : undefined,
      };
      const saved = category
        ? await api<{ id: number }>(`/api/admin/categories/${category.id}`, { method: 'PUT', body })
        : await api<{ id: number }>('/api/admin/categories', { method: 'POST', body });
      await onDone(saved.id);
    } catch (err) {
      setError(failText(err, category ? 'Категория не сохранилась' : 'Категория не создалась'));
      setBusy(false);
    }
  };
  return (
    <Dialog title={category ? 'Категория' : 'Новая категория'} wide={nested} busy={busy} onClose={onClose}>
      <div className="field-row">
        <label htmlFor={field}>Название</label>
        <input id={field} className="field" maxLength={60} value={name} onChange={(e) => setName(e.target.value)} placeholder="Например: Белые списки" disabled={busy} autoFocus />
        <span className="cap">Клиенты увидят её как раздел каталога</span>
      </div>
      <div className="field-row">
        <label htmlFor={limitField}>Подписок этой категории у клиента</label>
        <span className="tf-inline">
          <input
            id={limitField}
            className="field num"
            inputMode="numeric"
            value={limit}
            onChange={(e) => setLimit(e.target.value.replace(/\D/g, '').slice(0, 3))}
            placeholder="Без ограничений"
            style={{ width: 168 }}
            disabled={busy}
          />
        </span>
        <span className="cap">
          Пусто — без ограничений. Когда у клиента набралось столько подписок этой категории, новую оформить нельзя: покупка тарифа этой категории продлит одну из них. Подписки, которые уже есть, остаются.
        </span>
        {multi && !multi.enabled ? (
          <p className="tf-warn">
            Сейчас у клиента может быть только одна подписка, поэтому ограничение не действует.{' '}
            {onMulti ? (
              <button type="button" className="tf-link" onClick={onMulti} disabled={busy}>
                Разрешить несколько подписок
              </button>
            ) : null}
          </p>
        ) : null}
      </div>
      <div className="tf-bot-menu">
        <div className="field-row">
          <span className="tf-switchrow">
            <Switch on={nested} onToggle={() => setNested(!nested)} label="Вложенный выбор в боте" disabled={busy} />
            <strong aria-hidden="true">Вложенный выбор в боте</strong>
          </span>
          <span className="cap">Клиент сначала выберет категорию, затем тариф. Если доступен один тариф, бот покажет его сразу.</span>
        </div>
        {nested ? (
          <>
            <div className="tf-menu-picker">
              <select className="field" aria-label="Что редактировать" value={option ?? ''} disabled={busy} onChange={(e) => setOption(e.target.value ? Number(e.target.value) : null)}>
                <option value="">Описание категории</option>
                {tariffs.map((t) => <option key={t.id} value={t.id}>Кнопка и пояснение · {t.name}</option>)}
              </select>
              <div className="segs" role="group" aria-label="Язык описания">
                <button type="button" aria-pressed={lang === 'ru'} onClick={() => setLang('ru')} disabled={busy}>Русский</button>
                <button type="button" aria-pressed={lang === 'en'} onClick={() => setLang('en')} disabled={busy}>English</button>
              </div>
            </div>
            <DescriptionField
              key={String(option) + lang}
              value={current[part]}
              name={name}
              botLabel={option === null ? 'Текст над тарифами' : 'Пояснение к тарифу'}
              placeholder={option === null ? 'Что общего у тарифов этой категории?' : 'Чем отличается этот тариф?'}
              lang={lang}
              onChange={changeText}
              disabled={busy}
            />
            {option !== null ? (
              <div className="field-row">
                <label htmlFor={labelField}>Подпись кнопки{lang === 'en' ? ' на английском' : ''}</label>
                <input
                  id={labelField}
                  className="field"
                  lang={lang}
                  maxLength={LABEL_MAX}
                  value={notes[option]?.[labelPart] ?? ''}
                  onChange={(e) => setNotes({ ...notes, [option]: { text: '', text_en: '', ...notes[option], [labelPart]: e.target.value } })}
                  placeholder={tariffs.find((t) => t.id === option)?.name}
                  aria-describedby={`${labelField}-d`}
                  disabled={busy}
                />
                <span id={`${labelField}-d`} className="cap">
                  Например, «100 ГБ» вместо полного названия. Пусто — на кнопке будет название тарифа. Подписка клиента называется тарифом в любом случае.
                </span>
              </div>
            ) : null}
            {menuLength > 1024 ? (
              <span className="cap" role="status">
                С описанием и пояснениями в стандартном шаблоне около {menuLength} знаков. Сообщения длиннее 1024 знаков бот отправляет без картинки. После 4096 знаков текст обрезается.
              </span>
            ) : null}
            <span className="cap">
              {lang === 'en' ? 'Если английского текста нет, бот покажет русский. ' : null}
              {tariffs.length ? 'Выберите тариф в списке над редактором, чтобы добавить пояснение или свою подпись кнопки.' : 'После добавления тарифов здесь можно будет задать пояснения и подписи кнопок.'}
              {canEditTemplate ? <> <a className="tf-menu-link" target="_blank" rel="noopener" href={TEMPLATE_LINK}>Общий шаблон сообщения</a></> : null}
            </span>
            <div className="field-row">
              <span className="tf-switchrow">
                <Switch on={useDescriptions} onToggle={() => setUseDescriptions(!useDescriptions)} label="Использовать описания тарифов" disabled={busy} />
                <strong aria-hidden="true">Использовать описания тарифов</strong>
              </span>
              <span className="cap">Если у тарифа нет своего пояснения, бот подставит «Описание для бота», а если оно пустое — «Описание для клиента». Тарифы без текста останутся только кнопками.</span>
            </div>
            <div className="field-row">
              <span className="tf-switchrow">
                <Switch on={prices} onToggle={() => setPrices(!prices)} label="Показывать цены на кнопках" disabled={busy} />
                <strong aria-hidden="true">Показывать цены на кнопках</strong>
              </span>
              <span className="cap">В каталоге будет указана минимальная цена категории. Если у тарифа несколько сроков, на кнопке появится цена «от».</span>
            </div>
          </>
        ) : null}
      </div>
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        <button type="button" className="btn-main btn" onClick={() => void save()} disabled={busy || !name.trim()}>
          {busy ? (category ? 'Сохраняем…' : 'Создаём…') : category ? 'Сохранить' : 'Создать'}
        </button>
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Отменить
        </button>
        {onDelete ? (
          <button type="button" className="tf-del end" onClick={onDelete} disabled={busy}>
            Удалить категорию
          </button>
        ) : null}
      </div>
    </Dialog>
  );
}

function MultiDialog({ value, onClose, onDone }: { value: Multi; onClose: () => void; onDone: (value: Multi) => void }) {
  const kept = value.renewal ?? 'any';
  const [enabled, setEnabled] = useState(value.enabled);
  const [own, setOwn] = useState(kept !== 'any');
  const [near, setNear] = useState(kept === 'category');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const renewal: RenewalScope = !own ? 'any' : near ? 'category' : 'own';
  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      onDone(await api<Multi>('/api/admin/settings/multi_subscriptions', { method: 'PUT', body: { enabled, renewal } }));
    } catch (err) {
      setError(failText(err, 'Настройка не сохранилась'));
      setBusy(false);
    }
  };
  return (
    <Dialog title="Подписки клиента" busy={busy} onClose={onClose} wide>
      <span className="tf-switchrow">
        <Switch on={enabled} onToggle={() => setEnabled(!enabled)} label="Несколько подписок у клиента" disabled={busy} />
        <span style={{ fontWeight: 600 }} aria-hidden="true">
          Несколько подписок у клиента
        </span>
      </span>
      {enabled ? (
        <p className="cap">
          Клиент может держать несколько подписок. В боте при покупке он выбирает, какую продлить, или оформляет новую.
          {own ? ' ' : ' Тариф той же категории продлевает выбранную подписку, другой категории — переводит её на новый тариф. '}
          Сколько подписок одной категории может быть у клиента, задаётся в настройках категории.
        </p>
      ) : (
        <p className="cap">
          У клиента одна подписка. Покупка тарифа той же категории продлевает её. Тариф другой категории — переход: перед оплатой клиент видит, что текущая подписка будет удалена, а новая станет доступна сразу. Оставшиеся дни не переносятся, ссылка подписки остаётся прежней. Если у клиента уже несколько подписок, они сохранятся, новые не появятся.
        </p>
      )}
      {enabled ? (
        <>
          <span className="tf-switchrow">
            <Switch on={own} onToggle={() => setOwn(!own)} label="При продлении — только тот же тариф" disabled={busy} />
            <span style={{ fontWeight: 600 }} aria-hidden="true">
              При продлении — только тот же тариф
            </span>
          </span>
          <p className="cap">
            {own && near
              ? 'Клиент продлевает подписку по её тарифу или по другому из той же категории. Тарифы других категорий оформляет новой подпиской. Если в категории ничего не продаётся, предлагаются любые.'
              : own
              ? 'Клиент продлевает подписку по её тарифу и выбирает только срок и устройства. Если сроки заведены отдельными тарифами с одинаковыми условиями, они тоже видны. Другой тариф клиент оформляет новой подпиской. Если тариф снят с продажи, предлагаются остальные из его категории, а если их нет — любые.'
              : 'Сейчас при продлении клиент может выбрать любой тариф. Включите, чтобы предлагался только тариф самой подписки.'}
          </p>
          {own ? (
            <>
              <span className="tf-switchrow">
                <Switch on={near} onToggle={() => setNear(!near)} label="И другие тарифы той же категории" disabled={busy} />
                <span style={{ fontWeight: 600 }} aria-hidden="true">
                  И другие тарифы той же категории
                </span>
              </span>
              <p className="cap">Например, 100, 200 и 300 ГБ — отдельные тарифы одной категории. Клиент сможет выбрать между ними, его тариф отмечен заранее.</p>
            </>
          ) : null}
        </>
      ) : null}
      <p className="cap">Имя в Remnawave — ник Telegram или имя из почты: у первой подписки без номера, у второй с _2, у третьей с _3. Если имя занято, берётся следующий свободный номер.</p>
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        <button type="button" className="btn-main btn" onClick={() => void save()} disabled={busy || (enabled === value.enabled && renewal === kept)}>
          {busy ? 'Сохраняем…' : 'Сохранить'}
        </button>
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
    </Dialog>
  );
}

function variantDraft(variant: TrialVariant, index: number): VariantDraft {
  return {
    key: `v${variant.id || index}`,
    id: variant.id,
    name: variant.name,
    enabled: variant.enabled,
    days: String(variant.days),
    devices: String(variant.devices),
    gb: variant.traffic.limit_bytes ? String(Math.round(variant.traffic.limit_bytes / GIB)) : '',
    squads: variant.squads,
  };
}

function variantLabel(draft: VariantDraft, index: number): string {
  return draft.name.trim() ? `вариант «${draft.name.trim()}»` : `вариант ${index + 1}`;
}

function TrialDialog({ trial, multi, squads, onClose, onDone }: { trial: Trial; multi: boolean; squads: Squad[]; onClose: () => void; onDone: (trial: Trial) => void }) {
  const [enabled, setEnabled] = useState(trial.enabled);
  const [after, setAfter] = useState<TrialAfter>(trial.after ?? 'home');
  const [each, setEach] = useState(trial.each_variant === true);
  const [beside, setBeside] = useState(trial.with_subscription === true);
  const [drafts, setDrafts] = useState<VariantDraft[]>(() => trial.variants.map(variantDraft));
  const [added, setAdded] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const ids = useId();
  const many = drafts.length > 1;
  const patch = (key: string, change: Partial<VariantDraft>) => setDrafts((list) => list.map((d) => (d.key === key ? { ...d, ...change } : d)));
  const add = () => {
    setDrafts((list) => [...list, { key: `n${added}`, id: 0, name: '', enabled: true, days: '3', devices: '1', gb: '', squads: [] }]);
    setAdded(added + 1);
  };
  const remove = (key: string) => setDrafts((list) => (list.length > 1 ? list.filter((d) => d.key !== key) : list));
  const save = async () => {
    const variants: TrialVariant[] = [];
    const names: string[] = [];
    for (const [index, draft] of drafts.entries()) {
      const label = variantLabel(draft, index);
      const name = draft.name.trim();
      if (many && !name) {
        setError(`Укажите название, ${label}: по нему клиент выбирает вариант`);
        return;
      }
      if (name.length > TRIAL_NAME_MAX) {
        setError(`Название, ${label}: до ${TRIAL_NAME_MAX} знаков`);
        return;
      }
      if (name && names.includes(name.toLowerCase())) {
        setError(`Название «${name}» уже есть у другого варианта`);
        return;
      }
      names.push(name.toLowerCase());
      const days = Number(draft.days);
      if (!Number.isInteger(days) || days < 1 || days > 90) {
        setError(many ? `Срок, ${label}: от 1 до 90 дней` : 'Срок пробного периода: от 1 до 90 дней');
        return;
      }
      const devices = Number(draft.devices);
      if (!Number.isInteger(devices) || devices < 1 || devices > 100) {
        setError(many ? `Устройств, ${label}: от 1 до 100` : 'Устройств: от 1 до 100');
        return;
      }
      const limit = draft.gb.trim() ? Number(draft.gb) : null;
      if (limit !== null && (!Number.isInteger(limit) || limit < 1)) {
        setError(many ? `Трафик, ${label}: целое число ГБ или пусто` : 'Трафик: целое число ГБ или пусто');
        return;
      }
      if (enabled && draft.enabled && draft.squads.length === 0) {
        setError(many ? `Выберите хотя бы один сквад, ${label}` : 'Выберите хотя бы один сквад');
        return;
      }
      if (enabled && draft.enabled && squads.length > 0 && draft.squads.some((uuid) => !squads.some((s) => s.uuid === uuid))) {
        setError(many ? `Уберите сквад с пометкой «нет в панели», ${label}` : 'Уберите сквад с пометкой «нет в панели» и выберите другой');
        return;
      }
      variants.push({ id: draft.id, name, enabled: draft.enabled, days, devices, squads: draft.squads, traffic: { limit_bytes: limit === null ? null : limit * GIB, reset: 'no_reset' } });
    }
    if (enabled && !variants.some((v) => v.enabled)) {
      setError('Включите хотя бы один вариант или выключите пробный период');
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const next = await api<Trial>('/api/admin/settings/trial', { method: 'PUT', body: { enabled, variants, after, each_variant: each, with_subscription: beside } });
      onDone(next);
    } catch (err) {
      setError(failText(err, 'Настройки не сохранились'));
      setBusy(false);
    }
  };
  return (
    <Dialog title="Пробный период" busy={busy} onClose={onClose} wide>
      <span className="tf-switchrow">
        <Switch on={enabled} onToggle={() => setEnabled(!enabled)} label="Выдавать пробный период" />
        <span style={{ fontWeight: 600 }} aria-hidden="true">
          Выдавать пробный период новым клиентам
        </span>
      </span>
      {drafts.map((draft, index) => {
        const label = variantLabel(draft, index);
        return (
          <section key={draft.key} className={many ? 'tf-variant' : 'tf-block'} aria-label={many ? label : undefined}>
            {many ? (
              <div className="tf-variant-head">
                <label className="tf-field tf-variant-name" htmlFor={`${ids}-${draft.key}-n`}>
                  <span>Название для клиента</span>
                  <input id={`${ids}-${draft.key}-n`} className="field" value={draft.name} maxLength={TRIAL_NAME_MAX} placeholder="Например, Европа" onChange={(e) => patch(draft.key, { name: e.target.value })} disabled={busy} />
                </label>
                <span className="tf-switchrow">
                  <Switch on={draft.enabled} onToggle={() => patch(draft.key, { enabled: !draft.enabled })} label={`Выдавать: ${label}`} />
                  <span className="muted" aria-hidden="true">
                    {draft.enabled ? 'выдаётся' : 'не выдаётся'}
                  </span>
                </span>
                <button type="button" className="tf-link tf-variant-del" onClick={() => remove(draft.key)} disabled={busy}>
                  Убрать
                </button>
              </div>
            ) : null}
            <div className="tf-wrap">
              <label className="tf-field" htmlFor={`${ids}-${draft.key}-d`}>
                <span>Срок</span>
                <span className="tf-inline">
                  <input id={`${ids}-${draft.key}-d`} className="field num" inputMode="numeric" value={draft.days} onChange={(e) => patch(draft.key, { days: e.target.value.replace(/\D/g, '').slice(0, 2) })} style={{ width: 88 }} disabled={busy} />
                  <span className="muted">{plural(Number(draft.days) || 0, 'день', 'дня', 'дней')}</span>
                </span>
              </label>
              <label className="tf-field" htmlFor={`${ids}-${draft.key}-v`}>
                <span>Устройств</span>
                <input id={`${ids}-${draft.key}-v`} className="field num" inputMode="numeric" value={draft.devices} onChange={(e) => patch(draft.key, { devices: e.target.value.replace(/\D/g, '').slice(0, 3) })} style={{ width: 88 }} disabled={busy} />
              </label>
              <label className="tf-field" htmlFor={`${ids}-${draft.key}-g`}>
                <span>Трафик на весь срок</span>
                <span className="tf-inline">
                  <input id={`${ids}-${draft.key}-g`} className="field num" inputMode="numeric" placeholder="Без лимита" value={draft.gb} onChange={(e) => patch(draft.key, { gb: e.target.value.replace(/\D/g, '').slice(0, 6) })} style={{ width: 120 }} disabled={busy} />
                  <span className="muted">ГБ</span>
                </span>
              </label>
            </div>
            <div className="field-row">
              <span style={{ fontWeight: 600 }}>Сквады</span>
              <div role="group" aria-label={many ? `Сквады, ${label}` : 'Сквады пробного периода'} className="chips">
                {squads.map((s) => {
                  const on = draft.squads.includes(s.uuid);
                  return (
                    <button key={s.uuid} type="button" className="chip" aria-pressed={on} onClick={() => patch(draft.key, { squads: on ? draft.squads.filter((x) => x !== s.uuid) : [...draft.squads, s.uuid] })} disabled={busy}>
                      <span>{s.name}</span>
                    </button>
                  );
                })}
                {squads.length === 0 ? <span className="muted">Remnawave не отдал сквады</span> : null}
                {(squads.length > 0 ? draft.squads.filter((uuid) => !squads.some((s) => s.uuid === uuid)) : []).map((uuid) => (
                  <button key={uuid} type="button" className="chip" aria-pressed="true" onClick={() => patch(draft.key, { squads: draft.squads.filter((x) => x !== uuid) })} title="Сквада нет в Remnawave, нажмите, чтобы убрать" disabled={busy}>
                    <span>{uuid.slice(0, 8)}…</span>
                    <span className="chip-n">нет в панели</span>
                  </button>
                ))}
              </div>
            </div>
          </section>
        );
      })}
      <div className="tf-variant-more">
        {drafts.length < TRIAL_VARIANTS_MAX ? (
          <button type="button" className="btn-line hov" onClick={add} disabled={busy}>
            Добавить вариант
          </button>
        ) : null}
        <span className="muted">
          {many
            ? each
              ? 'Клиент выбирает вариант в боте, кабинете или мини-приложении.'
              : 'Клиент выбирает вариант в боте, кабинете или мини-приложении. Пробный период даётся один раз, какой бы вариант клиент ни выбрал.'
            : 'Несколько вариантов нужны, если пробный период разный, например по локациям: свои сквады, срок, устройства и трафик.'}
        </span>
      </div>
      {many || each ? (
        <div className="field-row">
          <span className="tf-switchrow">
            <Switch on={each} onToggle={() => setEach(!each)} label="Каждый вариант отдельно" disabled={busy} />
            <strong aria-hidden="true">Каждый вариант отдельно</strong>
          </span>
          <span className="cap">
            {each
              ? `Клиент берёт каждый вариант один раз, в любом порядке. ${beside && multi ? 'Ждать конца прошлого не нужно.' : 'Следующий появляется, когда прошлый закончился и нет действующей подписки.'} Кто уже брал пробный период, сможет взять остальные варианты.`
              : 'Клиент сможет взять каждый вариант по одному разу, один за другим.'}
          </span>
        </div>
      ) : null}
      {each ? (
        <div className="field-row">
          <span className="tf-switchrow">
            <Switch on={beside && multi} onToggle={() => setBeside(!beside)} label="Давать и тем, у кого подписка уже есть" disabled={busy || !multi} />
            <strong aria-hidden="true">Давать и тем, у кого подписка уже есть</strong>
          </span>
          <span className="cap">
            {multi
              ? 'Клиент может взять все варианты сразу. Каждый станет отдельной подпиской со своей ссылкой, другие подписки не изменятся.'
              : 'Работает, когда у клиента может быть несколько подписок. Сейчас одна, это меняется кнопкой «Подписок у клиента» вверху раздела.'}
          </span>
        </div>
      ) : null}
      <div className="field-row">
        <span style={{ fontWeight: 600 }}>Что открыть в мини-приложении после включения</span>
        <div role="group" aria-label="Что открыть в мини-приложении после включения" className="chips">
          {TRIAL_AFTER.map(([key, name]) => (
            <button key={key} type="button" className="chip" aria-pressed={after === key} onClick={() => setAfter(key)} disabled={busy}>
              <span>{name}</span>
            </button>
          ))}
        </div>
        <span className="muted">{after === 'connect' ? 'Клиент сразу видит ссылку и шаги настройки. После оплаты открывается «Главная».' : 'Клиент видит подписку и кнопку «Подключить».'}</span>
      </div>
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        <button type="button" className="btn-main btn" onClick={() => void save()} disabled={busy}>
          {busy ? 'Сохраняем…' : 'Сохранить'}
        </button>
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
    </Dialog>
  );
}
