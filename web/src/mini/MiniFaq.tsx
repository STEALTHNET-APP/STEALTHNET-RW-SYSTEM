import { Navigate, useNavigate } from 'react-router';
import { FaqList, useFaq } from '../lib/Faq';
import { t } from '../lib/i18n';
import { sectionPath } from './config';
import { BackHead, useMini } from './MiniApp';
import { openExternal } from './telegram';

export function MiniFaq() {
  const { site } = useMini();
  return site.faq ? <Questions /> : <Navigate to={sectionPath('support')} replace />;
}

function Questions() {
  const navigate = useNavigate();
  const { items, error, load } = useFaq();
  const back = () => {
    const idx = (window.history.state as { idx?: number } | null)?.idx ?? 0;
    if (idx > 0) {
      navigate(-1);
    } else {
      navigate(sectionPath('support'), { replace: true });
    }
  };
  return (
    <main className="mn-page support">
      <BackHead title={t('Частые вопросы')} onBack={back} />
      {error ? (
        <div className="mn-card mn-pad">
          <span className="mn-error" role="alert">
            {error}
          </span>
          <button type="button" className="mn-btn2 press" onClick={load}>
            {t('Повторить')}
          </button>
        </div>
      ) : null}
      {!items && !error ? <p className="mn-muted">{t('Загружаем…')}</p> : null}
      {items && items.length === 0 ? <p className="mn-muted">{t('Вопросов пока нет')}</p> : null}
      {items && items.length > 0 ? (
        <div className="mn-list">
          <FaqList items={items} prefix="mn" onLink={openExternal} />
        </div>
      ) : null}
    </main>
  );
}
