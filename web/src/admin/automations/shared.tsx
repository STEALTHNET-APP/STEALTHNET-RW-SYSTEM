import type { ReactNode } from 'react';
import { Link, useLocation } from 'react-router';
import { ApiError } from '../../lib/api';
import { dateLong, timeHM } from '../../lib/format';
import { Icon } from '../../lib/icons';
import { usePhone } from '../../lib/media';
import { PhoneHeader } from '../phone';
import { JOURNAL_ROOT, MODULE_PAGE, ROOT, RULES_ROOT, TEMPLATES_ROOT, quietText, type Summary } from './rules';

export type Failure = { text: string; disabled: boolean };

export function at(iso: string): string {
  return `${dateLong(iso)} в ${timeHM(iso)}`;
}

export function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

export function failure(err: unknown, fallback: string): Failure {
  return { text: failText(err, fallback), disabled: err instanceof ApiError && err.code === 'module.disabled' };
}

export function isConfirmRequired(err: unknown): boolean {
  return err instanceof ApiError && err.code === 'automation.confirm_required';
}

export function FailureCard({ error }: { error: Failure }) {
  return (
    <section className="card card-pad" role="alert">
      <p className="err">{error.text}</p>
      {error.disabled ? (
        <p className="muted">
          Включить модуль можно на <Link to={MODULE_PAGE}>странице модуля</Link>.
        </p>
      ) : null}
    </section>
  );
}

export function AutomationTabs() {
  const { pathname } = useLocation();
  const tab = pathname.startsWith(TEMPLATES_ROOT) ? 'templates' : pathname.startsWith(JOURNAL_ROOT) ? 'journal' : 'rules';
  return (
    <nav aria-label="Разделы автоматизаций" className="bt-tabs bc-tabs">
      <Link to={ROOT} className="hov" aria-current={tab === 'rules' ? 'page' : undefined}>
        Правила
      </Link>
      <Link to={TEMPLATES_ROOT} className="hov" aria-current={tab === 'templates' ? 'page' : undefined}>
        Шаблоны
      </Link>
      <Link to={JOURNAL_ROOT} className="hov" aria-current={tab === 'journal' ? 'page' : undefined}>
        Журнал
      </Link>
    </nav>
  );
}

export function Screen({ children }: { children: ReactNode }) {
  const phone = usePhone();
  if (phone) {
    return (
      <div className="hp bc-phone au-phone">
        <PhoneHeader title="Автоматизации">
          <Link to={`${RULES_ROOT}/new`} className="ph-circ press" aria-label="Новое правило">
            <span className="ph-dot">
              <Icon name="plus" size={20} />
            </span>
          </Link>
        </PhoneHeader>
        <AutomationTabs />
        {children}
      </div>
    );
  }
  return (
    <>
      <div className="bc-top">
        <h1 className="page-title tight">Автоматизации</h1>
        <Link to={`${RULES_ROOT}/new`} className="btn-main btn">
          Новое правило
        </Link>
      </div>
      <AutomationTabs />
      {children}
    </>
  );
}

export function Lead({ summary }: { summary: Summary | null }) {
  const extra: string[] = [];
  const quiet = quietText(summary?.quiet ?? null);
  if (quiet) {
    extra.push(`Тихие часы ${quiet}: в это время шаги ждут, снятие мер идёт без ожидания.`);
  }
  if (summary && summary.skip > 0) {
    extra.push(`В списке «Не трогать» — ${summary.skip}.`);
  }
  return (
    <div className="bc-lead">
      <p>
        Правило само выполняет действие, когда наступает событие или подходит срок. Перед каждым отложенным шагом условия проверяются заново: оплатил клиент или
        написал в поддержку — шаги снимаются.
      </p>
      <p className="muted">
        Сообщения клиентам — в «Рассылки → Автоматические». {extra.join(' ')} Тихие часы и список «Не трогать» — на <Link to={MODULE_PAGE}>странице модуля</Link>.
      </p>
    </div>
  );
}
