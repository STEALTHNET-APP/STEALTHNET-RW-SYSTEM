import { Link } from 'react-router';
import { FaqList, useFaq } from '../lib/Faq';
import { t } from '../lib/i18n';
import { Icon } from '../lib/icons';
import { Card } from './CabinetApp';

export function FaqPage() {
  const { items, error, load } = useFaq();
  return (
    <div className="cb-history">
      <header className="cb-pay-head">
        <Link to="/cabinet/help" className="cb-accent-link cb-back">
          <Icon name="chevron-left" size={18} />
          {t('Помощь')}
        </Link>
        <h1 className="cb-title">{t('Частые вопросы')}</h1>
      </header>
      {error ? (
        <>
          <p className="cb-error" role="alert">
            {error}
          </p>
          <div className="cb-btns">
            <button type="button" className="cb-second" onClick={load}>
              {t('Повторить')}
            </button>
          </div>
        </>
      ) : null}
      {!items && !error ? <p className="cb-muted">{t('Загружаем…')}</p> : null}
      {items && items.length === 0 ? <p className="cb-muted">{t('Вопросов пока нет')}</p> : null}
      {items && items.length > 0 ? (
        <Card className="cb-faq" label={t('Частые вопросы')}>
          <FaqList items={items} prefix="cb" />
        </Card>
      ) : null}
    </div>
  );
}
