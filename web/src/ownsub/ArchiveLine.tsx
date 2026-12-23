import { useState } from 'react';
import { ownName, subName, subState, subTerm } from '../cabinet/subs';
import type { SubscriptionView } from '../cabinet/model';
import { t } from '../lib/i18n';
import type { Site } from '../lib/types';
import { archiveOf, type Changed } from './ownSub';
import { Glyph, OwnSubMenu } from './OwnSubMenu';
import './ownsub.css';

type Props = {
  list: SubscriptionView[];
  site: Site;
  sheet: boolean;
  blocked: boolean;
  onRenew: (id: number) => void;
  onChanged: (kind: Changed, id: number) => Promise<void>;
};

export function ArchiveLine({ list, site, sheet, blocked, onRenew, onChanged }: Props) {
  const [open, setOpen] = useState(false);
  const away = archiveOf(list);
  if (away.length === 0) {
    return null;
  }
  return (
    <div className="os-archive">
      <button type="button" className="os-archive-line" aria-expanded={open} onClick={() => setOpen(!open)}>
        <Glyph name="archive" size={18} />
        {t('Архив')} · {away.length}
        <Glyph name="down" size={16} />
      </button>
      {open ? (
        <ul className="os-rows">
          {away.map((view) => (
            <li key={view.subscription.id}>
              <span className="os-row-text">
                <strong>{subName(view, list, site)}</strong>
                <span>{(ownName(view) ? subState : subTerm)(view, false, site).text}</span>
              </span>
              {blocked ? null : (
                <>
                  <button type="button" className="os-btn sm" onClick={() => onRenew(view.subscription.id)}>
                    {t('Продлить')}
                  </button>
                  <OwnSubMenu view={view} list={list} site={site} devices={view.subscription.mirror.devices_count ?? 0} sheet={sheet} onRenew={() => onRenew(view.subscription.id)} onChanged={onChanged} />
                </>
              )}
            </li>
          ))}
        </ul>
      ) : null}
    </div>
  );
}
