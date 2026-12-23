import { Link } from 'react-router';
import { t } from '../lib/i18n';
import { Icon } from '../lib/icons';
import { ConsentForm, InvitedFigures, InvitedFilters, InvitedRest, InvitedRows } from '../lib/InvitedParts';
import { useGlance, useInvited } from '../lib/useInvited';
import { Card, useCabinet, useFriendsName } from './CabinetApp';
import { clientMoney } from './clientMoney';

export function InvitedCards() {
  const glance = useGlance();
  if (!glance) {
    return null;
  }
  const { summary, list, consent } = glance;
  return (
    <>
      {summary ? (
        <Card className="cb-invited" label={t('Приглашения за всё время')}>
          <h2 className="cb-h2">{t('Приглашения за всё время')}</h2>
          <InvitedFigures summary={summary} />
          {list?.open ? (
            <Link to="/cabinet/friends/list" className="iv-more">
              {t('Мои приглашённые')}
              <Icon name="chevron-right" size={18} />
            </Link>
          ) : list ? (
            <p className="iv-note">{t('Список приглашённых откроется, когда их станет {n}.', { n: list.opens_at })}</p>
          ) : null}
        </Card>
      ) : null}
      {consent ? (
        <Card className="cb-invited-name" label={t('Вас пригласили')}>
          <h2 className="cb-h2">{t('Вас пригласили')}</h2>
          <ConsentForm first={consent} switchClass="cb-switch" fieldClass="cb-field" buttonClass="cb-main" errorClass="cb-error" />
        </Card>
      ) : null}
    </>
  );
}

export function InvitedListPage() {
  const money = clientMoney(useCabinet().site);
  const friends = useFriendsName();
  const { filter, setFilter, page, closed, error, busy, more, again } = useInvited();
  return (
    <div className="cb-history">
      <header className="cb-pay-head">
        <Link to="/cabinet/friends" className="cb-accent-link cb-back">
          <Icon name="chevron-left" size={18} />
          {friends}
        </Link>
        <h1 className="cb-title">{t('Мои приглашённые')}</h1>
      </header>
      {closed ? (
        <Card label={t('Мои приглашённые')}>
          <p className="cb-ink2">{t('Список приглашённых сейчас закрыт.')}</p>
        </Card>
      ) : (
        <>
          {error ? (
            <>
              <p className="cb-error" role="alert">
                {error}
              </p>
              {page ? null : (
                <button type="button" className="cb-second cb-more" onClick={again} disabled={busy}>
                  {t('Попробовать ещё раз')}
                </button>
              )}
            </>
          ) : null}
          {page ? (
            <>
              <InvitedFilters counts={page.counts} chosen={filter} onChoose={setFilter} />
              <Card className="cb-invited-list" label={t('Мои приглашённые')}>
                {page.items.length ? <InvitedRows page={page} money={money} /> : <p className="cb-ink2">{t('С таким статусом никого нет.')}</p>}
                {page.next ? (
                  <button type="button" className="cb-second cb-more" onClick={more} disabled={busy}>
                    {busy ? t('Загружаем…') : t('Показать ещё')}
                  </button>
                ) : null}
                <InvitedRest page={page} money={money} />
              </Card>
            </>
          ) : error ? null : (
            <p className="cb-muted cb-pad">{t('Загружаем…')}</p>
          )}
        </>
      )}
    </div>
  );
}
