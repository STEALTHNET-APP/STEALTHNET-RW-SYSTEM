import { useEffect, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { count, groupDigits, plural } from '../../lib/format';
import { Icon } from '../../lib/icons';
import { at, clients } from '../broadcast/model';
import { Preview } from '../broadcast/Preview';
import { visibleLength } from '../pages/telegram';
import { useSession } from '../session';
import { BASE, THEN, formProblem, moved, newKey, progress, type AnswerOption, type EarlierRun, type Form, type Lang, type State, type Texts, type Then } from './model';
import '../broadcast/broadcast.css';

type Props = { state: State; onState: (state: State) => void };

type QuestionProps = Props & { on: boolean };

export function Question({ state, on, onState }: QuestionProps) {
  const { can } = useSession();
  const editable = can('broadcast');
  const { limits } = state;
  const [form, setForm] = useState<Form>(state.form);
  const [lang, setLang] = useState<Lang>('ru');
  const [opened, setOpened] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<{ text: string; bad: boolean } | null>(null);
  const dirty = JSON.stringify(form) !== JSON.stringify(state.form);

  const patch = (change: Partial<Form>) => {
    setForm((cur) => ({ ...cur, ...change }));
    setNote(null);
  };
  const option = (index: number, change: Partial<AnswerOption>) => patch({ options: form.options.map((o, i) => (i === index ? { ...o, ...change } : o)) });
  const put = (texts: Texts, value: string): Texts => ({ ...texts, [lang]: value });
  const shown = (texts: Texts) => (lang === 'en' && texts.en.trim() ? texts.en : texts.ru);

  const save = async () => {
    const problem = formProblem(form, limits);
    if (problem) {
      setNote({ text: problem, bad: true });
      return;
    }
    setBusy(true);
    setNote(null);
    try {
      const saved = await api<State>(`${BASE}/form`, { method: 'PUT', body: form });
      setForm(saved.form);
      onState(saved);
      setNote({ text: 'Сохранено', bad: false });
    } catch (err) {
      setNote({ text: err instanceof ApiError ? err.message : 'Не сохранилось', bad: true });
    } finally {
      setBusy(false);
    }
  };

  const reset = async () => {
    try {
      patch(await api<Form>(`${BASE}/form`));
    } catch (err) {
      setNote({ text: err instanceof ApiError ? err.message : 'Не получилось', bad: true });
    }
  };

  const add = () => {
    const key = newKey(form.options.map((o) => o.key));
    patch({ options: [...form.options, { key, title: { ru: '', en: '' }, reply: { ru: 'Спасибо за ответ!', en: 'Thank you for your answer!' }, then: 'thanks' }] });
    setOpened(key);
  };

  const length = visibleLength(form.question[lang]);

  return (
    <div className="lv-q">
      <fieldset className="sec lv-form" disabled={!editable || busy}>
        <legend className="sr-only">Вопрос клиенту</legend>
        {state.english ? (
          <div className="lv-lang">
            <div className="segs" role="group" aria-label="Язык текста">
              {(['ru', 'en'] as const).map((value) => (
                <button key={value} type="button" aria-pressed={lang === value} onClick={() => setLang(value)}>
                  {value === 'ru' ? 'Русский' : 'English'}
                </button>
              ))}
            </div>
            {lang === 'en' ? <span className="cap">Где пусто, клиент увидит русский текст.</span> : null}
          </div>
        ) : null}
        <div className="row">
          <label className="rl" htmlFor="lv-days">
            Когда спрашивать
          </label>
          <div className="rc lv-days">
            <span>через</span>
            <input
              id="lv-days"
              className="fld"
              inputMode="numeric"
              value={Number.isNaN(form.days) ? '' : String(form.days)}
              onChange={(e) => patch({ days: /^\d{1,3}$/.test(e.target.value) ? Number(e.target.value) : Number.NaN })}
            />
            <span>{plural(form.days || 0, 'день', 'дня', 'дней')} после окончания платной подписки, если её не продлили</span>
          </div>
        </div>
        <div className="row">
          <label className="rl" htmlFor="lv-question">
            Вопрос
          </label>
          <div className="rc">
            <textarea id="lv-question" className="field" rows={3} value={form.question[lang]} placeholder={lang === 'en' ? form.question.ru : undefined} onChange={(e) => patch({ question: put(form.question, e.target.value) })} />
            {length > 1000 ? <span className="cap">{groupDigits(length)} знаков</span> : null}
          </div>
        </div>
        <div className="row">
          <div className="rl">
            Ответы
            <span className="cap lv-rlcap">и что бот скажет после нажатия</span>
          </div>
          <div className="rc lv-options">
            {form.options.map((o, index) => {
              const open = opened === o.key;
              return (
                <div key={o.key} className="lv-option">
                  <div className="lv-option-line">
                    <span className="lv-order">
                      <button type="button" aria-label={`Поднять «${o.title.ru}»`} disabled={index === 0} onClick={() => patch({ options: moved(form.options, index, index - 1) })}>
                        <Icon name="arrow-up" size={15} />
                      </button>
                      <button type="button" aria-label={`Опустить «${o.title.ru}»`} disabled={index === form.options.length - 1} onClick={() => patch({ options: moved(form.options, index, index + 1) })}>
                        <Icon name="arrow-down" size={15} />
                      </button>
                    </span>
                    <input
                      className="field lv-option-title"
                      aria-label={`Надпись на кнопке ${index + 1}`}
                      value={o.title[lang]}
                      maxLength={limits.title}
                      placeholder={lang === 'en' ? o.title.ru : 'Надпись на кнопке'}
                      onChange={(e) => option(index, { title: put(o.title, e.target.value) })}
                    />
                    <button type="button" className="b40 lv-option-open" aria-expanded={open} onClick={() => setOpened(open ? null : o.key)}>
                      {THEN.find((t) => t.key === o.then)?.title}
                      <Icon name="chevron-down" size={15} stroke={2.2} className={open ? 'lv-turn' : undefined} />
                    </button>
                    <button
                      type="button"
                      className="lv-drop"
                      aria-label={`Убрать «${o.title.ru}»`}
                      disabled={form.options.length <= limits.options_min}
                      onClick={() => patch({ options: form.options.filter((_, i) => i !== index) })}
                    >
                      <Icon name="close" size={16} />
                    </button>
                  </div>
                  {open ? (
                    <div className="lv-option-more">
                      <label>
                        <span className="cap">После нажатия</span>
                        <select className="field" value={o.then} onChange={(e) => option(index, { then: e.target.value as Then })}>
                          {THEN.map((t) => (
                            <option key={t.key} value={t.key}>
                              {t.title}
                            </option>
                          ))}
                        </select>
                      </label>
                      <label>
                        <span className="cap">Что скажет бот</span>
                        <textarea className="field" rows={2} value={o.reply[lang]} placeholder={lang === 'en' ? o.reply.ru : undefined} onChange={(e) => option(index, { reply: put(o.reply, e.target.value) })} />
                      </label>
                      {o.then === 'words' ? <span className="cap">Следующее сообщение клиента станет ответом, а не обращением в поддержку. Клиент может нажать «Пропустить».</span> : null}
                    </div>
                  ) : null}
                </div>
              );
            })}
            {form.options.length < limits.options_max ? (
              <button type="button" className="b38 lv-add" onClick={add}>
                <Icon name="plus" size={16} />
                Добавить ответ
              </button>
            ) : null}
          </div>
        </div>
        <div className="row">
          <label className="rl" htmlFor="lv-thanks">
            Спасибо
          </label>
          <div className="rc">
            <input id="lv-thanks" className="field" value={form.thanks[lang]} placeholder={lang === 'en' ? form.thanks.ru : undefined} onChange={(e) => patch({ thanks: put(form.thanks, e.target.value) })} />
            <span className="cap">Когда клиент написал словами или нажал «Пропустить»</span>
          </div>
        </div>
        <div className="row">
          <span className="rl">Пробный период</span>
          <div className="rc">
            <label className="bc-opt">
              <input type="checkbox" className="ar-check" checked={form.trials} onChange={(e) => patch({ trials: e.target.checked })} />
              <span className="bc-opt-text">
                <span className="bc-opt-title">Спрашивать и тех, у кого закончился только пробный</span>
              </span>
            </label>
          </div>
        </div>
        {editable ? (
          <div className="lv-save">
            <button type="button" className="btn btn-main" onClick={() => void save()} disabled={!dirty}>
              {busy ? 'Сохраняем…' : 'Сохранить'}
            </button>
            <button type="button" className="b40" onClick={() => void reset()}>
              Вернуть начальный вопрос
            </button>
            {note ? (
              <span className={note.bad ? 'err' : 'cap'} role="status">
                {note.text}
              </span>
            ) : null}
          </div>
        ) : (
          <p className="lv-save cap">Менять вопрос могут администраторы с правом «Рассылки».</p>
        )}
      </fieldset>
      <div className="lv-side">
        <Preview text={shown(form.question)} image={null} buttons={form.options.map((o) => ({ text: shown(o.title) }))} />
      </div>
      {editable && on ? <Before state={state} onState={onState} /> : null}
    </div>
  );
}

function sentText(run: EarlierRun): string {
  const people = (n: number) => count(n, 'клиента', 'клиентов', 'клиентов');
  const sent = run.sent > 0 ? `Вопрос отправлен ${clients(run.sent)}` : 'Вопрос никому не отправлен';
  return [
    run.state === 'stopped' ? `Отправка остановлена ${at(run.finished_at)}. ${sent}.` : `${sent}, ${at(run.last_at ?? run.finished_at)}.`,
    run.blocked > 0 ? `У ${people(run.blocked)} бот остановлен.` : '',
    run.failed > 0 ? `Не дошёл до ${people(run.failed)}${run.error ? `: ${run.error.replace(/^[А-ЯЁ](?=[а-яё])/, (c) => c.toLowerCase())}` : ''}.` : '',
  ]
    .filter(Boolean)
    .join(' ');
}

function Before({ state, onState }: Props) {
  const { limits, earlier } = state;
  const [days, setDays] = useState(limits.earlier_days[0] ?? 30);
  const [total, setTotal] = useState<number | null>(null);
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [again, setAgain] = useState(0);
  const going = progress(earlier);
  const running = going !== null;

  useEffect(() => {
    if (running) {
      return;
    }
    let alive = true;
    setTotal(null);
    setAsking(false);
    api<{ total: number }>(`${BASE}/earlier?days=${days}`)
      .then((found) => alive && setTotal(found.total))
      .catch((err) => alive && setError(err instanceof ApiError ? err.message : 'Не получилось посчитать'));
    return () => {
      alive = false;
    };
  }, [days, running, again]);

  useEffect(() => {
    if (!running) {
      return;
    }
    const timer = window.setInterval(() => {
      api<State>(`${BASE}/state`)
        .then(onState)
        .catch(() => undefined);
    }, 3_000);
    return () => window.clearInterval(timer);
  }, [running, onState]);

  const act = async (run: () => Promise<State>) => {
    setBusy(true);
    setError(null);
    try {
      onState(await run());
    } catch (err) {
      setError(err instanceof ApiError ? err.message : 'Не получилось');
      setAgain((n) => n + 1);
    } finally {
      setAsking(false);
      setBusy(false);
    }
  };

  return (
    <section className="sec lv-before" aria-labelledby="lv-before-h">
      <div className="sec-head">
        <h2 id="lv-before-h" className="section-title">
          Ушедшие раньше
        </h2>
        <span className="muted">
          Бот сам спрашивает только тех, у кого подписка закончилась после включения вопроса. Здесь можно один раз спросить и остальных. Кого бот уже спрашивал за последние {count(limits.again_days, 'день', 'дня', 'дней')}, он не тронет.
        </span>
      </div>
      <div className="row lv-before-row">
        {going ? (
          <>
            <p>
              Отправляем вопрос:{' '}
              <b className="num">
                {groupDigits(going.passed)} из {groupDigits(going.total)}
              </b>
            </p>
            <button type="button" className="b40" onClick={() => void act(() => api<State>(`${BASE}/earlier/stop`, { method: 'POST' }))} disabled={busy}>
              Остановить
            </button>
          </>
        ) : asking && total ? (
          <>
            <p>
              Бот напишет <b className="num">{count(total, 'клиенту', 'клиентам', 'клиентам')}</b>. Отправить?
            </p>
            <button type="button" className="btn btn-main" onClick={() => void act(() => api<State>(`${BASE}/earlier`, { method: 'POST', body: { days, expected: total } }))} disabled={busy}>
              {busy ? 'Отправляем…' : 'Отправить вопрос'}
            </button>
            <button type="button" className="b40" onClick={() => setAsking(false)} disabled={busy}>
              Отмена
            </button>
          </>
        ) : (
          <>
            <label className="lv-since">
              <span>Подписка закончилась за последние</span>
              <select className="field" value={days} onChange={(e) => setDays(Number(e.target.value))}>
                {limits.earlier_days.map((n) => (
                  <option key={n} value={n}>
                    {count(n, 'день', 'дня', 'дней')}
                  </option>
                ))}
              </select>
            </label>
            <button type="button" className="b40" onClick={() => setAsking(true)} disabled={!total}>
              {total === null ? 'Считаем…' : total > 0 ? `Спросить ${count(total, 'клиента', 'клиентов', 'клиентов')}` : 'Спрашивать некого'}
            </button>
          </>
        )}
      </div>
      {error ? (
        <p className="err lv-before-msg" role="alert">
          {error}
        </p>
      ) : null}
      {earlier?.wait ? (
        <p className="cap lv-before-msg" role="status">
          {earlier.wait}
        </p>
      ) : null}
      {earlier && !going ? <p className="cap lv-before-msg">{sentText(earlier)}</p> : null}
    </section>
  );
}
