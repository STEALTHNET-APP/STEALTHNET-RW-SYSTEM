import { useState } from 'react';
import { Icon } from '../../lib/icons';
import { Sheet } from './Conditions';
import { DEFAULT_SORT, SORTS, allowed, dirsOf, sameSort, sortText, type Sort, type SortAccess } from './sort';

type Props = {
  sort: Sort;
  access: SortAccess;
  onChange: (next: Sort) => void;
};

export function SortMenu({ sort, access, onChange }: Props) {
  const [open, setOpen] = useState(false);
  const moved = !sameSort(sort, DEFAULT_SORT);
  const pick = (next: Sort) => {
    onChange(next);
    setOpen(false);
  };
  return (
    <div className="flt-item">
      {moved ? (
        <span className={open ? 'flt-chip open' : 'flt-chip'}>
          <button type="button" className="flt-chip-text" aria-expanded={open} onClick={() => setOpen(!open)}>
            {sortText(sort)}
          </button>
          <button type="button" className="flt-chip-x" aria-label="Сортировка по умолчанию" onClick={() => onChange(DEFAULT_SORT)}>
            <Icon name="close" size={14} stroke={2.2} />
          </button>
        </span>
      ) : (
        <button type="button" className="flt-add" aria-expanded={open} onClick={() => setOpen(!open)}>
          <Icon name="arrow-down" size={15} stroke={2.3} />
          Сортировка
        </button>
      )}
      {open ? (
        <Sheet title="Сверху показывать" onClose={() => setOpen(false)}>
          <div className="flt-sheet-body">
            <div className="cl-sort-list" role="group" aria-label="Сортировка">
              {SORTS.filter((def) => allowed(def.key, access)).map((def) => (
                <div key={def.key} className="cl-sort-line">
                  <span className="cl-sort-name">{def.column}</span>
                  <span className="segs" role="group" aria-label={def.column}>
                    {dirsOf(def.key).map((dir) => (
                      <button key={dir} type="button" aria-pressed={sort.key === def.key && sort.dir === dir} onClick={() => pick({ key: def.key, dir })}>
                        {def.short[dir]}
                      </button>
                    ))}
                  </span>
                </div>
              ))}
            </div>
          </div>
        </Sheet>
      ) : null}
    </div>
  );
}
