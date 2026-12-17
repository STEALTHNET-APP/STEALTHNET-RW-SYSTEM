import { useCallback, useRef, useState, type ReactNode } from 'react';
import { Icon } from '../../lib/icons';
import { Sheet, useDismiss } from './Conditions';
import {
  KINDS,
  KIND_WORD,
  SORT_WORD,
  TERMS,
  flipped,
  kindText,
  listOf,
  renewText,
  sortOf,
  tariffText,
  termOf,
  termText,
  type TariffName,
} from './subscriptionList';

type Patch = Record<string, string | null>;

type Props = {
  params: URLSearchParams;
  tariffs: TariffName[];
  phone: boolean;
  onPatch: (patch: Patch) => void;
  tail?: ReactNode;
};

type DropProps = {
  title: string;
  text: string | null;
  phone: boolean;
  onClear: () => void;
  children: (close: () => void) => ReactNode;
};

function Drop({ title, text, phone, onClear, children }: DropProps) {
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const close = useCallback(() => setOpen(false), []);
  useDismiss(open && !phone, close, box);
  return (
    <div className="flt-item" ref={box}>
      {text ? (
        <span className={open ? 'flt-chip open' : 'flt-chip'}>
          <button type="button" className="flt-chip-text" aria-expanded={open} title={text} onClick={() => setOpen(!open)}>
            {text}
          </button>
          <button type="button" className="flt-chip-x" aria-label={`Убрать условие: ${title}`} onClick={onClear}>
            <Icon name="close" size={14} stroke={2.2} />
          </button>
        </span>
      ) : (
        <button type="button" className="flt-add sl-drop" aria-expanded={open} onClick={() => setOpen(!open)}>
          {title}
          <Icon name="chevron-down" size={15} stroke={2.3} />
        </button>
      )}
      {open && !phone ? (
        <div className="flt-pop sl-pop" role="dialog" aria-label={title}>
          {children(close)}
        </div>
      ) : null}
      {open && phone ? (
        <Sheet title={title} onClose={close}>
          <div className="flt-sheet-body">{children(close)}</div>
        </Sheet>
      ) : null}
    </div>
  );
}

function Checks({ items, on, onFlip }: { items: Array<[string, string]>; on: string[]; onFlip: (value: string) => void }) {
  return (
    <div className="flt-list">
      {items.map(([value, label]) => (
        <label key={value} className="flt-check">
          <input type="checkbox" checked={on.includes(value)} onChange={() => onFlip(value)} />
          <span>{label}</span>
        </label>
      ))}
    </div>
  );
}

function Picks({ items, on, onPick }: { items: Array<[string, string]>; on: string | null; onPick: (value: string) => void }) {
  return (
    <div className="flt-menu-list">
      {items.map(([value, label]) => (
        <button key={value} type="button" className="flt-menu-item sl-pick hov" aria-pressed={on === value} onClick={() => onPick(value)}>
          {label}
          {on === value ? <Icon name="check" size={16} stroke={2.4} /> : null}
        </button>
      ))}
    </div>
  );
}

export function SubscriptionFilters({ params, tariffs, phone, onPatch, tail }: Props) {
  const tariff = listOf(params, 'tariff');
  const kind = listOf(params, 'kind');
  const term = termOf(params);
  const tariffItems: Array<[string, string]> = [
    ...tariffs.map((item): [string, string] => [String(item.id), item.deleted ? `${item.name}, удалён` : item.name]),
    ['none', 'Без тарифа'],
  ];
  return (
    <div className="flt-bar" role="group" aria-label="Условия отбора">
      <Drop title="Тариф" text={tariffText(params, tariffs)} phone={phone} onClear={() => onPatch({ tariff: null })}>
        {() => <Checks items={tariffItems} on={tariff} onFlip={(value) => onPatch({ tariff: flipped(tariff, value) })} />}
      </Drop>
      <Drop title="Вид" text={kindText(params)} phone={phone} onClear={() => onPatch({ kind: null })}>
        {() => (
          <Checks items={KINDS.map((item): [string, string] => [item, KIND_WORD[item]])} on={kind} onFlip={(value) => onPatch({ kind: flipped(kind, value) })} />
        )}
      </Drop>
      <Drop title="Срок" text={term ? termText(term) : null} phone={phone} onClear={() => onPatch({ ends: null, ended: null })}>
        {(close) => (
          <Picks
            items={TERMS.map((item): [string, string] => [`${item.key}:${item.days}`, termText(item)])}
            on={term ? `${term.key}:${term.days}` : null}
            onPick={(value) => {
              const [key = '', days = ''] = value.split(':');
              onPatch({ ends: null, ended: null, [key]: days });
              close();
            }}
          />
        )}
      </Drop>
      <Drop title="Автопродление" text={renewText(params)} phone={phone} onClear={() => onPatch({ autorenew: null })}>
        {(close) => (
          <Picks
            items={[
              ['yes', 'Включено'],
              ['no', 'Выключено'],
            ]}
            on={params.get('autorenew')}
            onPick={(value) => {
              onPatch({ autorenew: value });
              close();
            }}
          />
        )}
      </Drop>
      {phone ? <PhoneSort sort={sortOf(params)} onPick={(sort) => onPatch({ sort })} /> : null}
      {tail ? <span className="flt-tail">{tail}</span> : null}
    </div>
  );
}

function PhoneSort({ sort, onPick }: { sort: string; onPick: (sort: string) => void }) {
  const [open, setOpen] = useState(false);
  const word = SORT_WORD.find(([value]) => value === sort)?.[1];
  return (
    <div className="flt-item">
      <button type="button" className="flt-add" aria-expanded={open} aria-label={`Порядок: ${word}`} onClick={() => setOpen(true)}>
        <Icon name="arrow-down" size={15} stroke={2.3} />
        {word}
      </button>
      {open ? (
        <Sheet title="Порядок" onClose={() => setOpen(false)}>
          <div className="flt-sheet-body">
            <Picks
              items={SORT_WORD}
              on={sort}
              onPick={(value) => {
                onPick(value);
                setOpen(false);
              }}
            />
          </div>
        </Sheet>
      ) : null}
    </div>
  );
}
