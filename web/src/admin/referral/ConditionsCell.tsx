import type { Referrer } from './model';
import { friendTermsText } from './friendModel';

type Props = { r: Referrer; percent: { text: string; own: boolean } | null; name: string; onEdit: (() => void) | null };

export function ConditionsCell({ r, percent, name, onEdit }: Props) {
  return (
    <span role="cell" className="rf-terms">
      <span className="pr-cell">
        {percent ? (
          <span>
            <span className={percent.own ? 'rf-strong' : 'muted'}>{percent.text}</span> <span className="muted">{percent.own ? 'с оплат' : 'с оплат, общий'}</span>
          </span>
        ) : null}
        {r.friend ? (
          <span className={percent ? 'pr-sub' : undefined}>
            {percent ? 'друзьям ' : ''}
            <b className="rf-cut num">−{r.friend.percent}%</b>
            {percent ? ', ' : ' '}
            {friendTermsText(r.friend)}
          </span>
        ) : (
          <span className="pr-sub">друзьям скидки нет</span>
        )}
      </span>
      {onEdit ? (
        <button type="button" className="rf-copy hov" aria-haspopup="dialog" aria-label={`Изменить условия: ${name}`} onClick={onEdit}>
          Изменить
        </button>
      ) : null}
    </span>
  );
}
