import { Link } from 'react-router';
import { clientMoney } from '../cabinet/clientMoney';
import { t } from '../lib/i18n';
import { Icon } from '../lib/icons';
import { ConsentForm, InvitedFigures, InvitedFilters, InvitedRest, InvitedRows } from '../lib/InvitedParts';
import { useGlance, useInvited } from '../lib/useInvited';
import { friendsPath } from './config';
import { BackHead, useMini } from './MiniApp';

export function MiniInvitedCards({ part }: { part?: string }) {
  const { demo } = useMini();
  const glance = useGlance(demo !== null);
  if (!glance) {
    return null;
  }
  const { summary, list, consent } = glance;
  return (
    <>
      {summary ? (
        <section className="mn-card mn-pad mn-invited" aria-label={t('Приглашения за всё время')} data-part={part}>
          <strong>{t('Приглашения за всё время')}</strong>
          <InvitedFigures summary={summary} />
          {list?.open ? (
            <Link to="/app/friends/list" className="iv-more">
              {t('Мои приглашённые')}
              <Icon name="chevron-right" size={18} />
            </Link>
          ) : list ? (
            <span className="iv-note">{t('Список приглашённых откроется, когда их станет {n}.', { n: list.opens_at })}</span>
          ) : null}
        </section>
      ) : null}
      {consent ? (
        <section className="mn-card mn-pad mn-invited-name" aria-label={t('Вас пригласили')} data-part={part}>
          <strong>{t('Вас пригласили')}</strong>
          <ConsentForm first={consent} switchClass="mn-switch" fieldClass="mn-field" buttonClass="mn-btn2 press" errorClass="mn-error" />
        </section>
      ) : null}
    </>
  );
}

export function MiniInvited() {
  const { site, config } = useMini();
  const money = clientMoney(site);
  const { filter, setFilter, page, closed, error, busy, more, again } = useInvited();
  return (
    <main className="mn-page friends">
      <BackHead title={t('Мои приглашённые')} to={friendsPath(config)} />
      {closed ? <p className="mn-note">{t('Список приглашённых сейчас закрыт.')}</p> : null}
      {error ? (
        <p className="mn-error" role="alert">
          {error}
        </p>
      ) : null}
      {error && !page ? (
        <button type="button" className="mn-btn2 press" onClick={again} disabled={busy}>
          {t('Попробовать ещё раз')}
        </button>
      ) : null}
      {!page && !closed && !error ? <p className="mn-muted">{t('Загружаем…')}</p> : null}
      {page && !closed ? (
        <>
          <InvitedFilters counts={page.counts} chosen={filter} onChoose={setFilter} />
          <section className="mn-card mn-pad mn-invited-list" aria-label={t('Мои приглашённые')}>
            {page.items.length ? <InvitedRows page={page} money={money} /> : <p>{t('С таким статусом никого нет.')}</p>}
            {page.next ? (
              <button type="button" className="mn-btn2 press" onClick={more} disabled={busy}>
                {busy ? t('Загружаем…') : t('Показать ещё')}
              </button>
            ) : null}
            <InvitedRest page={page} money={money} />
          </section>
        </>
      ) : null}
    </main>
  );
}
