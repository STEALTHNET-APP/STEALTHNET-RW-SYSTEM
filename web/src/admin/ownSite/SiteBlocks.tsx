import { useId, useRef, useState, type DragEvent } from 'react';
import { ApiError } from '../../lib/api';
import { count } from '../../lib/format';
import { Icon } from '../../lib/icons';
import { Switch } from '../ui';
import {
  fieldProblem,
  groupsOf,
  LINK_TARGETS,
  linkChoice,
  lostNames,
  normalizeLink,
  originalPicture,
  OWN_LINK,
  summaryOf,
  valueOf,
  type FieldGroup,
  type SiteBlock,
  type SiteField,
} from './fields';
import { LOOK_KEY, lookSummary, lookTitle, moveBlock, neighbour, shownBlocks, toggleBlock } from './look';
import { sitePreviewUrl } from './model';
import { SiteLook } from './SiteLook';
import { TariffPick, tariffSummary } from './SiteTariffs';
import { sendSiteImage, type SiteFieldsState } from './useSiteFields';

export function fieldInputId(id: string): string {
  return `osf-${id.replace(/[^\w-]/g, '-')}`;
}

type PartProps = { field: SiteField; site: SiteFieldsState; name: string; onFocus: (field: SiteField) => void };

function TextPart({ field, site, name, onFocus, single }: PartProps & { single: boolean }) {
  const value = valueOf(field, site.draft);
  const problem = site.view ? fieldProblem(field, site.draft, site.view.limits) : null;
  const common = {
    id: fieldInputId(field.id),
    className: 'field',
    value,
    'aria-label': name,
    'aria-invalid': problem ? true : undefined,
    onFocus: () => onFocus(field),
  };
  return (
    <>
      {single && !value.includes('\n') ? (
        <input {...common} onChange={(e) => site.set(field, e.target.value)} />
      ) : (
        <textarea {...common} rows={Math.min(8, Math.max(2, Math.ceil(value.length / 44)))} onChange={(e) => site.set(field, e.target.value)} />
      )}
      {problem ? <span className="err">{problem}</span> : null}
    </>
  );
}

function LinkPart({ field, site, name, onFocus }: PartProps) {
  const value = valueOf(field, site.draft);
  const [own, setOwn] = useState(linkChoice(value) === OWN_LINK);
  const choice = own ? OWN_LINK : linkChoice(value);
  const problem = site.view ? fieldProblem(field, site.draft, site.view.limits) : null;
  return (
    <>
      <select
        id={fieldInputId(field.id)}
        className="field"
        value={choice}
        aria-label={`${name}: куда ведёт`}
        onFocus={() => onFocus(field)}
        onChange={(e) => {
          const next = e.target.value;
          setOwn(next === OWN_LINK);
          if (next !== OWN_LINK) {
            site.set(field, next);
          }
        }}
      >
        {LINK_TARGETS.map((target) => (
          <option key={target.to} value={target.to}>
            {target.name}
          </option>
        ))}
        <option value={OWN_LINK}>Своя ссылка</option>
      </select>
      {choice === OWN_LINK ? (
        <input
          className="field mono"
          value={value}
          placeholder="https://… или t.me/…"
          aria-label={`${name}: ссылка`}
          aria-invalid={problem ? true : undefined}
          inputMode="url"
          autoComplete="off"
          spellCheck={false}
          onFocus={() => onFocus(field)}
          onChange={(e) => site.set(field, normalizeLink(e.target.value))}
        />
      ) : null}
      {problem ? <span className="err">{problem}</span> : null}
    </>
  );
}

function ImagePart({ field, site, name, onFocus, page }: PartProps & { page: string }) {
  const input = useRef<HTMLInputElement>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const view = site.view;
  if (!view) {
    return null;
  }
  const own = site.draft[field.id];
  const src = own ? `${view.images}${own}` : originalPicture(sitePreviewUrl(view.version ?? ''), page, field.original);
  const send = async (file: File | undefined) => {
    if (!file) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      site.set(field, (await sendSiteImage(file, view.limits.image_bytes)).value);
      onFocus(field);
    } catch (err) {
      setError(err instanceof ApiError ? err.message : 'Картинка не загрузилась');
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="lde-image">
      {src ? <img className="lde-thumb" src={src} alt="" draggable={false} /> : null}
      <div className="lde-image-side">
        <span className="lde-btns">
          <button id={fieldInputId(field.id)} type="button" className="btn-line hov" aria-label={`${name}: заменить`} disabled={busy} onClick={() => input.current?.click()}>
            {busy ? 'Загружаем…' : 'Заменить'}
          </button>
        </span>
        <span className="cap">PNG, JPEG, WebP до 1 МБ или SVG до 256 КБ</span>
        {error ? (
          <span className="err" role="alert">
            {error}
          </span>
        ) : null}
      </div>
      <input
        ref={input}
        type="file"
        accept="image/png,image/jpeg,image/webp,image/svg+xml"
        hidden
        onChange={(e) => {
          const file = e.target.files?.[0];
          e.target.value = '';
          void send(file);
        }}
      />
    </div>
  );
}

function Group({ group, site, page, onFocus }: { group: FieldGroup; site: SiteFieldsState; page: string; onFocus: (field: SiteField) => void }) {
  const id = useId();
  const parts = [group.text, group.link, group.image].filter((field) => field !== undefined);
  const changed = parts.some((field) => site.draft[field.id] !== undefined);
  const linkKey = group.link && site.draft[group.link.id] === undefined ? 'original' : 'own';
  return (
    <div className="lde-field" role="group" aria-labelledby={id}>
      <span className="ows-field-head">
        <span id={id} className="lde-label">
          {group.name}
        </span>
        {changed ? (
          <button type="button" className="ows-back" aria-label={`${group.name}: вернуть из архива`} onClick={() => parts.forEach((field) => site.set(field, null))}>
            Вернуть из архива
          </button>
        ) : null}
      </span>
      {group.text ? <TextPart field={group.text} site={site} name={group.name} onFocus={onFocus} single={!!group.link} /> : null}
      {group.link ? <LinkPart key={linkKey} field={group.link} site={site} name={group.name} onFocus={onFocus} /> : null}
      {group.image ? <ImagePart field={group.image} site={site} name={group.name} onFocus={onFocus} page={page} /> : null}
    </div>
  );
}

type Props = {
  site: SiteFieldsState;
  open: string | null;
  phone: boolean;
  onOpen: (key: string | null) => void;
  onFocus: (field: SiteField) => void;
};

export function SiteBlocks({ site, open, phone, onOpen, onFocus }: Props) {
  const [drag, setDrag] = useState<SiteBlock | null>(null);
  const [drop, setDrop] = useState<{ key: string; after: boolean } | null>(null);
  const view = site.view;
  if (!view) {
    return <div className="card lde-list" aria-busy="true" style={{ minHeight: 320 }} />;
  }
  const order = site.look.order;
  const place = (key: string, target: string | null, after: boolean) => {
    if (target) {
      site.setLook((look) => moveBlock(view.blocks, look, key, target, after));
    }
  };
  const dragStart = (block: SiteBlock) => (event: DragEvent<HTMLSpanElement>) => {
    setDrag(block);
    event.dataTransfer.effectAllowed = 'move';
    event.dataTransfer.setData('text/plain', block.key);
    const row = event.currentTarget.closest('.lde-block');
    if (row instanceof HTMLElement) {
      event.dataTransfer.setDragImage(row, 24, 24);
    }
  };
  const dragOver = (block: SiteBlock) => (event: DragEvent<HTMLDivElement>) => {
    if (!drag || drag.key === block.key || drag.group !== block.group) {
      return;
    }
    event.preventDefault();
    event.dataTransfer.dropEffect = 'move';
    const rect = event.currentTarget.getBoundingClientRect();
    const after = event.clientY > rect.top + Math.min(rect.height, 58) / 2;
    setDrop((now) => (now && now.key === block.key && now.after === after ? now : { key: block.key, after }));
  };
  const dragEnd = () => {
    setDrag(null);
    setDrop(null);
  };
  const dropOn = (event: DragEvent<HTMLDivElement>) => {
    event.preventDefault();
    if (drag && drop) {
      place(drag.key, drop.key, drop.after);
    }
    dragEnd();
  };
  const title = lookTitle(view.appearance);
  const lookOpen = open === LOOK_KEY;
  return (
    <div className="card lde-list">
      {shownBlocks(view.blocks, order).map((block) => {
        const isOpen = open === block.key;
        const bodyId = `osb-${block.key}`;
        const free = block.group !== null;
        const on = !free || !site.look.hidden.includes(block.key);
        const before = neighbour(view.blocks, order, block.key, -1);
        const after = neighbour(view.blocks, order, block.key, 1);
        const lines = block.tariffs.length ? tariffSummary(block, site) : null;
        const summary = on ? (lines ?? summaryOf(block, site.draft)) : 'Скрыт на сайте';
        const classes = ['lde-block', isOpen ? 'open' : '', on ? '' : 'off', drag?.key === block.key ? 'dragging' : '', drop?.key === block.key ? (drop.after ? 'drop-after' : 'drop-before') : ''];
        const empty = !block.fields.length && !block.tariffs.length && !before && !after;
        return (
          <div key={block.key} className={classes.filter(Boolean).join(' ')} onDragOver={dragOver(block)} onDrop={dropOn}>
            <div className="lde-row">
              {free && !phone && (before || after) ? (
                <span className="lde-grip" draggable onDragStart={dragStart(block)} onDragEnd={dragEnd} title="Перетащите, чтобы поменять порядок" aria-hidden="true">
                  <Icon name="menu" size={18} />
                </span>
              ) : (
                <span className="lde-grip-space" aria-hidden="true" />
              )}
              <button type="button" className="lde-row-main" aria-expanded={isOpen} aria-controls={bodyId} onClick={() => onOpen(isOpen ? null : block.key)}>
                <span className="lde-row-text">
                  <span className="lde-row-name">{block.name}</span>
                  {!isOpen && summary ? <span className="lde-row-sum">{summary}</span> : null}
                </span>
                <Icon name="chevron-down" size={18} />
              </button>
              {free ? <Switch on={on} onToggle={() => site.setLook((look) => toggleBlock(look, block.key))} label={`Показывать блок «${block.name}» на сайте`} /> : null}
            </div>
            {isOpen ? (
              <div className="lde-body" id={bodyId}>
                {groupsOf(block).map((group) => (
                  <Group key={group.key} group={group} site={site} page={block.page} onFocus={onFocus} />
                ))}
                {block.tariffs.map((id) => (
                  <TariffPick key={id} id={id} site={site} several={block.tariffs.length > 1} />
                ))}
                {empty ? <span className="cap">Полей для правки в этом блоке нет</span> : null}
                {before || after ? (
                  <div className="lde-body-foot">
                    <button type="button" className="b36" disabled={!before} onClick={() => place(block.key, before, false)}>
                      <Icon name="arrow-up" size={16} />
                      Выше
                    </button>
                    <button type="button" className="b36" disabled={!after} onClick={() => place(block.key, after, true)}>
                      <Icon name="arrow-down" size={16} />
                      Ниже
                    </button>
                  </div>
                ) : null}
              </div>
            ) : null}
          </div>
        );
      })}
      {title ? (
        <div className={lookOpen ? 'lde-block open' : 'lde-block'}>
          <div className="lde-row">
            <span className="lde-grip-space" aria-hidden="true" />
            <button type="button" className="lde-row-main" aria-expanded={lookOpen} aria-controls="osb-look-parts" onClick={() => onOpen(lookOpen ? null : LOOK_KEY)}>
              <span className="lde-row-text">
                <span className="lde-row-name">{title}</span>
                {lookOpen ? null : <span className="lde-row-sum">{lookSummary(site.look, view.appearance)}</span>}
              </span>
              <Icon name="chevron-down" size={18} />
            </button>
          </div>
          {lookOpen ? (
            <div className="lde-body" id="osb-look-parts">
              <SiteLook site={site} />
            </div>
          ) : null}
        </div>
      ) : null}
      {view.lost.length ? (
        <div className="ows-lost">
          <span className="muted">
            В этом архиве нет {count(view.lost.length, 'поля', 'полей', 'полей')}: {lostNames(view.lost)}. Ваши правки сохранены и вернутся вместе с полем.
          </span>
          <button type="button" className="ows-back" disabled={site.busy} onClick={() => void site.forgetLost()}>
            Удалить эти правки
          </button>
        </div>
      ) : null}
    </div>
  );
}
