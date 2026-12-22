import { useId, useRef, useState } from 'react';
import { ApiError } from '../../lib/api';
import { count } from '../../lib/format';
import { Icon } from '../../lib/icons';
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
import { sitePreviewUrl } from './model';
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
  onOpen: (block: SiteBlock | null) => void;
  onFocus: (field: SiteField) => void;
};

export function SiteBlocks({ site, open, onOpen, onFocus }: Props) {
  const view = site.view;
  if (!view) {
    return <div className="card lde-list" aria-busy="true" style={{ minHeight: 320 }} />;
  }
  return (
    <div className="card lde-list">
      {view.blocks.map((block) => {
        const isOpen = open === block.key;
        const bodyId = `osb-${block.key}`;
        return (
          <div key={block.key} className={isOpen ? 'lde-block open' : 'lde-block'}>
            <div className="lde-row ows-row">
              <button type="button" className="lde-row-main" aria-expanded={isOpen} aria-controls={bodyId} onClick={() => onOpen(isOpen ? null : block)}>
                <span className="lde-row-text">
                  <span className="lde-row-name">{block.name}</span>
                  {isOpen ? null : <span className="lde-row-sum">{summaryOf(block, site.draft)}</span>}
                </span>
                <Icon name="chevron-down" size={18} />
              </button>
            </div>
            {isOpen ? (
              <div className="lde-body" id={bodyId}>
                {groupsOf(block).map((group) => (
                  <Group key={group.key} group={group} site={site} page={block.page} onFocus={onFocus} />
                ))}
              </div>
            ) : null}
          </div>
        );
      })}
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
