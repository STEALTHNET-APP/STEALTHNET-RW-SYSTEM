import { useCallback, useEffect, useState } from 'react';
import { Link, useSearchParams } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { count, dateLong, dateTime, groupDigits } from '../../lib/format';
import { Icon } from '../../lib/icons';
import { useSession } from '../session';
import { percent, PERIODS } from './model';
import { answeredText, exportUrl, SURVEYS, whenText, writeTo, type OptionCount, type QuestionCount, type Said, type SaidPage, type Survey, type SurveyReport } from './survey';

type Props = { survey: Survey; broadcasts: boolean };

export function SurveyResults({ survey, broadcasts }: Props) {
  const { can } = useSession();
  const [params, setParams] = useSearchParams();
  const [report, setReport] = useState<SurveyReport | null>(null);
  const [error, setError] = useState<string | null>(null);
  const days = PERIODS.some((p) => p.key === params.get('days')) ? (params.get('days') as string) : '90';
  const picked = params.get('q');
  const option = params.get('o');

  useEffect(() => {
    let alive = true;
    api<SurveyReport>(`${SURVEYS}/${survey.id}/report${days ? `?days=${days}` : ''}`)
      .then((found) => {
        if (alive) {
          setReport(found);
          setError(null);
        }
      })
      .catch((err) => alive && setError(err instanceof ApiError ? err.message : 'Итоги не загрузились'));
    return () => {
      alive = false;
    };
  }, [survey.id, days]);

  if (error) {
    return (
      <p className="err" role="alert">
        {error}
      </p>
    );
  }
  if (!report) {
    return <p className="muted">Загружаем ответы…</p>;
  }

  const pick = (question: string | null, key: string | null) => {
    const next = new URLSearchParams(params);
    next.delete('q');
    next.delete('o');
    if (question) {
      next.set('q', question);
      if (key) {
        next.set('o', key);
      }
    }
    setParams(next, { replace: true });
  };

  return (
    <>
      <div className="lv-top">
        <p>
          {report.received > 0 ? (
            <>
              Опрос получили <b className="num">{count(report.received, 'человек', 'человека', 'человек')}</b>, ответили <b className="num">{groupDigits(report.answered)}</b>
              {report.declined > 0 ? (
                <>
                  , отказались <b className="num">{groupDigits(report.declined)}</b>
                </>
              ) : null}
            </>
          ) : (
            <span className="muted">За это время опрос никто не получал</span>
          )}
        </p>
        <div className="svr-tools">
          <label className="anp-chip">
            <span className="sr-only">Период</span>
            <select
              value={days}
              onChange={(e) => {
                const next = new URLSearchParams(params);
                next.set('days', e.target.value);
                setParams(next, { replace: true });
              }}
            >
              {PERIODS.map((p) => (
                <option key={p.key} value={p.key}>
                  {p.title}
                </option>
              ))}
            </select>
            <Icon name="chevron-down" size={16} stroke={2.2} />
          </label>
          {report.answered > 0 ? (
            <a className="b40 svr-csv" href={exportUrl(survey.id, days)} download title={report.names_in_file ? undefined : 'Без имён: для них нужно право «Клиенты: выгрузка»'}>
              Скачать CSV
            </a>
          ) : null}
        </div>
      </div>
      {report.answered === 0 ? (
        <section className="sec lv-empty">
          <p>{survey.enabled ? `Ответы появятся здесь. Когда придёт опрос: ${lower(whenText(survey))}.` : 'Опрос выключен. Включите его, и ответы появятся здесь.'}</p>
        </section>
      ) : (
        <section className="sec">
          {report.questions.map((question) => (
            <Block
              key={question.key}
              survey={survey}
              question={question}
              sample={report.samples.find((one) => one.question === question.key)?.items ?? []}
              days={days}
              open={picked === question.key ? (option ?? '') : null}
              tools={can('broadcast') && broadcasts}
              onPick={pick}
            />
          ))}
        </section>
      )}
    </>
  );
}

function lower(text: string): string {
  return text.charAt(0).toLowerCase() + text.slice(1);
}

type BlockProps = {
  survey: Survey;
  question: QuestionCount;
  sample: Said[];
  days: string;
  open: string | null;
  tools: boolean;
  onPick: (question: string | null, option: string | null) => void;
};

function Block({ survey, question, sample, days, open, tools, onPick }: BlockProps) {
  const options = question.kind === 'multi' ? [...question.options].sort((a, b) => b.count - a.count) : question.options;
  const chosen = open ? question.options.find((one) => one.key === open) : undefined;
  const all = open === '' && question.kind === 'text';
  return (
    <div className="svr">
      <div className="svr-q">
        <h2>{question.text}</h2>
        <span className="muted">
          {answeredText(question)}
          {question.removed ? '. Вопрос убран из опроса' : ''}
        </span>
      </div>
      <div className="svr-a">
        {question.kind === 'text' ? (
          all ? (
            <People survey={survey.id} question={question.key} option={null} days={days} />
          ) : (
            <Texts items={sample} />
          )
        ) : (
          options.map((one) => (
            <Bar key={one.key} option={one} answered={question.answered} on={open === one.key} onPick={() => onPick(open === one.key ? null : question.key, one.key)} />
          ))
        )}
        {question.kind === 'text' && question.answered > sample.length ? (
          <button type="button" className="b38 svr-more" onClick={() => onPick(all ? null : question.key, null)}>
            {all ? 'Свернуть' : `Показать все ${groupDigits(question.answered)}`}
          </button>
        ) : null}
        {chosen && chosen.count > 0 ? (
          <div className="svr-open">
            <div className="lv-rhead">
              <h3>
                Ответили «{chosen.title}»: {count(chosen.count, 'человек', 'человека', 'человек')}
              </h3>
              {tools ? (
                <Link to={writeTo(survey.id, question.key, chosen.key, chosen.title)} className="b38 svr-write">
                  Написать этим людям
                </Link>
              ) : null}
            </div>
            <People key={`${chosen.key}:${days}`} survey={survey.id} question={question.key} option={chosen.key} days={days} />
          </div>
        ) : null}
      </div>
    </div>
  );
}

function Bar({ option, answered, on, onPick }: { option: OptionCount; answered: number; on: boolean; onPick: () => void }) {
  const share = percent(option.count, answered);
  return (
    <button type="button" className="svr-bar" aria-expanded={on} disabled={option.count === 0} onClick={onPick}>
      <span className="svr-name">
        {option.title}
        {option.removed ? <span className="muted"> (убран)</span> : null}
      </span>
      <span className="svr-line" aria-hidden="true">
        <i style={{ width: `${share}%` }} />
      </span>
      <span className="svr-num num">
        <b>{share} %</b> <span className="muted">{groupDigits(option.count)}</span>
      </span>
    </button>
  );
}

function Texts({ items }: { items: Said[] }) {
  if (items.length === 0) {
    return <p className="muted svr-none">За это время никто не написал</p>;
  }
  return (
    <>
      {items.map((one) => (
        <Link key={`${one.client_id}:${one.at}`} to={`/admin/clients/${one.client_id}`} className="svr-say">
          <span>{one.words}</span>
          <span>
            {one.name}, {dateLong(one.at)}
          </span>
        </Link>
      ))}
    </>
  );
}

function People({ survey, question, option, days }: { survey: number; question: string; option: string | null; days: string }) {
  const [items, setItems] = useState<Said[] | null>(null);
  const [page, setPage] = useState(0);
  const [more, setMore] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(
    async (wanted: number) => {
      setBusy(true);
      try {
        const query = new URLSearchParams({ question, page: String(wanted) });
        if (option) {
          query.set('option', option);
        }
        if (days) {
          query.set('days', days);
        }
        const found = await api<SaidPage>(`${SURVEYS}/${survey}/people?${query.toString()}`);
        setItems((cur) => (wanted === 0 ? found.items : [...(cur ?? []), ...found.items]));
        setPage(wanted);
        setMore(found.more);
        setError(null);
      } catch (err) {
        setError(err instanceof ApiError ? err.message : 'Список не загрузился');
      } finally {
        setBusy(false);
      }
    },
    [survey, question, option, days],
  );

  useEffect(() => {
    void load(0);
  }, [load]);

  return (
    <>
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      {items ? (
        option ? (
          items.map((one) => (
            <Link key={`${one.client_id}:${one.at}`} to={`/admin/clients/${one.client_id}`} className="svr-say">
              <span>{one.name}</span>
              <span>{dateTime(one.at)}</span>
            </Link>
          ))
        ) : (
          <Texts items={items} />
        )
      ) : error ? null : (
        <p className="muted svr-none">Загружаем…</p>
      )}
      {more ? (
        <button type="button" className="b38 svr-more" onClick={() => void load(page + 1)} disabled={busy}>
          {busy ? 'Загружаем…' : 'Показать ещё'}
        </button>
      ) : null}
    </>
  );
}
