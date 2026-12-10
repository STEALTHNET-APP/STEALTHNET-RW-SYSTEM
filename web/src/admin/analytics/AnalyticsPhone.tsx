import { useState } from 'react';
import { useSearchParams } from 'react-router';
import { Icon } from '../../lib/icons';
import { NoAccess } from '../promo/Promo';
import { PhoneHeader } from '../phone';
import { Chips, CompareSelect, CustomDates, FilterFields, NO_ACCESS, Off, PREPARING, PeriodSelect, comparison, rowChange, useExcel, type Excel, type Page } from './Analytics';
import { downloadRows, metricRows } from './csv';
import { MetricDetail } from './detail';
import { ListDrawer } from './ListDrawer';
import { PathView } from './PathView';
import { DAYS_TAB, daysOf, format, metricList, PATH_TAB, periodText, TABS, usesFilters } from './model';
import { DaysTable } from './DaysTable';
import '../home/phone.css';
import './analytics.css';

function ExcelButton({ excel }: { excel: Excel }) {
  return (
    <>
      <button type="button" className="axp-open" disabled={excel.busy} onClick={() => void excel.run()}>
        {excel.busy ? 'Готовим файл…' : excel.label}
      </button>
      {excel.error ? (
        <p className="anp-note ax-menu-error" role="alert">
          {excel.error}
        </p>
      ) : null}
    </>
  );
}

export function AnalyticsPhone({ page }: { page: Page }) {
  const { tab, setTab, tabs, data, metric, select } = page;
  const [params] = useSearchParams();
  const [detail, setDetail] = useState(params.has('metric'));
  const [filters, setFilters] = useState(false);
  const excel = useExcel(page);
  const report = data.report;
  const days = report ? daysOf(report) : null;
  if (!data.allowed) {
    return <NoAccess title="Аналитика" text={NO_ACCESS} />;
  }
  if (detail && metric && report && !days) {
    const sentence = comparison(metric, report);
    const list = metricList(metric);
    const big = <strong className="axp-big num">{format(metric.value, metric.unit, report.currency)}</strong>;
    return (
      <div className="an anp">
        <header className="ph-head">
          <button type="button" className="ph-back press" onClick={() => setDetail(false)}>
            <Icon name="chevron-left" size={24} stroke={2.2} />
            {TABS.find((t) => t[0] === tab)?.[1]}
          </button>
          <h1 className="ph-title center">{metric.title}</h1>
          <button type="button" className="ph-circ press" aria-label="Скачать CSV" onClick={() => downloadRows(metric.title, metricRows(metric, report))}>
            <span className="ph-dot">
              <Icon name="arrow-down" size={18} stroke={2} />
            </span>
          </button>
        </header>
        <section className="hp-card axp-card">
          <span className="hp-cap">{periodText(report.range.from, report.range.to)}</span>
          {metric.detail.type === 'cohorts' ? null : list ? (
            <button type="button" className="ax-num axp-num" onClick={() => page.open({ ref: list, title: metric.title })}>
              {big}
            </button>
          ) : (
            big
          )}
          {metric.beside ? <span className="axp-vs">{metric.beside}</span> : null}
          {metric.detail.type === 'cohorts' ? null : sentence ? (
            <span className="axp-vs">{sentence}</span>
          ) : metric.note && !metric.beside ? (
            <span className="axp-vs">{metric.note}</span>
          ) : null}
          {metric.hint && metric.detail.type !== 'cohorts' ? <span className="hp-cap">{metric.hint}</span> : null}
        </section>
        <div className={data.loading ? 'anp-body busy' : 'anp-body'}>
          <MetricDetail metric={metric} report={report} q={page.q} setQ={page.setQ} onList={(ref, title) => page.open({ ref, title })} marks={page.marks} compact />
          {excel ? <ExcelButton excel={excel} /> : null}
        </div>
        <ListDrawer opened={page.opened} q={page.q} currency={report.currency} onClose={() => page.open(null)} phone />
      </div>
    );
  }
  return (
    <div className="an anp">
      <PhoneHeader title="Аналитика" />
      {data.off ? (
        <Off />
      ) : (
        <>
          <div className="axp-tools">
            <PeriodSelect page={page} phone />
            {tab === DAYS_TAB || tab === PATH_TAB ? null : <CompareSelect page={page} phone />}
            {usesFilters(tab) ? (
              <button type="button" className="axp-filter" aria-label="Фильтры" aria-expanded={filters} onClick={() => setFilters(true)}>
                <Icon name="sliders" size={18} stroke={2} />
              </button>
            ) : null}
          </div>
          <CustomDates page={page} />
          <Chips page={page} />
          <div className="anp-tabs">
            {tabs.map(([key, label]) => (
              <button key={key} type="button" className={tab === key ? 'on' : undefined} onClick={() => setTab(key)}>
                {label}
              </button>
            ))}
          </div>
          {report?.notes?.map((n) => (
            <p key={n} className="anp-note">
              {n}
            </p>
          ))}
          {data.error ? (
            <div className="hp-card ax-problem" role="alert">
              <span>{data.error}</span>
              <button type="button" className="hp-pill press" onClick={data.reload}>
                <span>Повторить</span>
              </button>
            </div>
          ) : null}
          {report?.preparing ? (
            <p className="anp-note">{PREPARING}</p>
          ) : report && days ? (
            <>
              <DaysTable days={days} report={report} setQ={page.setQ} onList={(ref, title) => page.open({ ref, title })} busy={data.loading} phone />
              {metric ? (
                <button type="button" className="axp-open" onClick={() => downloadRows(`По дням ${report.range.from} ${report.range.to}`, metricRows(metric, report))}>
                  Таблица в CSV
                </button>
              ) : null}
              {excel ? <ExcelButton excel={excel} /> : null}
              <ListDrawer opened={page.opened} q={page.q} currency={report.currency} onClose={() => page.open(null)} phone />
            </>
          ) : report?.path ? (
            <div className={data.loading ? 'anp-body busy' : 'anp-body'}>
              <PathView path={report.path} onList={page.open} phone />
            </div>
          ) : report ? (
            <div className={data.loading ? 'anp-body busy' : 'anp-body'}>
              {report.groups.map((g, gi) => (
                <section key={g.title ?? `g${gi}`} className="hp-group">
                  {g.title ? <h2 className="hp-h2">{g.title}</h2> : null}
                  <div className="hp-card hp-list">
                    {g.metrics.map((m) => (
                      <button
                        key={m.key}
                        type="button"
                        className={m.sub ? 'axp-row sub' : 'axp-row'}
                        onClick={() => {
                          select(m.key);
                          setDetail(true);
                          window.scrollTo(0, 0);
                        }}
                      >
                        <span className="axp-name">
                          {m.title}
                          {m.note ? <span className="axp-note">{m.note}</span> : null}
                        </span>
                        <span className="axp-right">
                          <span className="axp-val num">{format(m.value, m.unit, report.currency, true)}</span>
                          {rowChange(m) ? <span className="axp-chg">{rowChange(m)}</span> : null}
                        </span>
                        <Icon name="chevron-right" size={16} stroke={2.2} className="chev" />
                      </button>
                    ))}
                  </div>
                </section>
              ))}
            </div>
          ) : !data.error ? (
            <p className="anp-note">Считаем…</p>
          ) : null}
        </>
      )}
      {report?.path ? <ListDrawer opened={page.opened} q={page.q} currency={report.currency} onClose={() => page.open(null)} phone /> : null}
      {filters ? (
        <>
          <div className="sheet-back" onClick={() => setFilters(false)} />
          <div className="sheet" role="dialog" aria-label="Фильтры">
            <div className="sheet-grip" />
            <div className="sheet-head">
              <h2 className="dr-title">Фильтры</h2>
            </div>
            <div className="axp-sheet-body">
              <FilterFields page={page} wide />
            </div>
            <div className="sheet-foot">
              <button type="button" onClick={() => page.setQ({ filters: {} })}>
                Сбросить
              </button>
              <button type="button" onClick={() => setFilters(false)}>
                Готово
              </button>
            </div>
          </div>
        </>
      ) : null}
    </div>
  );
}
