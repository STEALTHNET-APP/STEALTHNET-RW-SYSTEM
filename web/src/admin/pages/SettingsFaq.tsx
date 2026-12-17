import { useCallback, useEffect, useMemo, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { count } from '../../lib/format';
import type { Lang } from '../../lib/i18n';
import { Icon } from '../../lib/icons';
import { usePhone } from '../../lib/media';
import { tgLine } from '../../lib/tgMarkup';
import { Grip, MoveButtons, useDragOrder } from '../miniapp/fields';
import { moved } from '../miniapp/model';
import { DescriptionField } from '../tariffs/Description';
import { Switch } from '../ui';
import '../form.css';
import '../miniapp/mini-editor.css';
import '../tariffs/tariffs.css';
import './faq.css';
import { blankQuestion, canonical, FAQ_API, fromView, questionProblem, sameFaq, setWords, untranslated, type Faq, type FaqView, type Question } from './faqModel';
import { SettingsLayout } from './SettingsLayout';

const PLACEHOLDER = 'Например: откройте «Подключение», выберите приложение и нажмите «Добавить подписку»';

const ANSWER = {
  label: 'Ответ',
  hint: 'Переносы строк сохраняются. Можно выделить текст и добавить ссылку',
  clean: `${FAQ_API}/clean`,
};

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

type Row = Question & { key: number };

let nextKey = 0;

function keyed(items: Question[]): Row[] {
  return items.map((item) => ({ ...item, key: nextKey++ }));
}

type Draft = { on: boolean; items: Row[] };

export function SettingsFaq() {
  const phone = usePhone();
  const [view, setView] = useState<FaqView | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [open, setOpen] = useState<number | null>(null);
  const [lang, setLang] = useState<Lang>('ru');
  const [busy, setBusy] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState('');

  const show = useCallback((next: FaqView) => {
    setView(next);
    setDraft({ on: next.on, items: keyed(next.items) });
    setOpen(null);
  }, []);

  const load = useCallback(async () => {
    setLoadError(null);
    try {
      show(await api<FaqView>(FAQ_API));
    } catch (err) {
      setLoadError(failText(err, 'Вопросы не загрузились'));
    }
  }, [show]);

  useEffect(() => {
    void load();
  }, [load]);

  const saved = useMemo<Faq | null>(() => (view ? fromView(view) : null), [view]);
  const dirty = !!saved && !!draft && !sameFaq(saved, draft);

  useEffect(() => {
    if (!dirty) {
      return;
    }
    const onLeave = (event: BeforeUnloadEvent) => event.preventDefault();
    window.addEventListener('beforeunload', onLeave);
    return () => window.removeEventListener('beforeunload', onLeave);
  }, [dirty]);

  const change = (next: Draft) => {
    setDraft(next);
    setError(null);
    setNote('');
  };
  const move = (from: number, to: number) => {
    if (draft) {
      change({ ...draft, items: moved(draft.items, from, to) });
    }
  };
  const order = useDragOrder('faq', move);

  if (!view || !draft) {
    return (
      <SettingsLayout>
        {loadError ? (
          <>
            <p className="err" role="alert">
              {loadError}
            </p>
            <div>
              <button type="button" className="b36 hov" onClick={() => void load()}>
                Повторить
              </button>
            </div>
          </>
        ) : (
          <p className="muted">Загружаем вопросы…</p>
        )}
      </SettingsLayout>
    );
  }

  const { limits, landing } = view;
  const shownLang: Lang = view.english ? lang : 'ru';
  const problems = draft.items.map((item) => questionProblem(item, limits));
  const broken = problems.findIndex((problem) => problem !== null);
  const visible = draft.items.filter((item) => item.on).length;

  const add = (items: Question[]) => {
    const rows = keyed(items);
    change({ ...draft, items: [...draft.items, ...rows] });
    if (items.length === 1) {
      setOpen(rows[0]?.key ?? null);
    }
  };

  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      show(await api<FaqView>(FAQ_API, { method: 'PUT', body: canonical(draft) }));
      setNote('Сохранено');
    } catch (err) {
      setError(failText(err, 'Вопросы не сохранились'));
    } finally {
      setBusy(false);
    }
  };

  const cancel = () => {
    setDraft({ on: view.on, items: keyed(view.items) });
    setOpen(null);
    setError(null);
    setNote('');
  };

  const bad = error ?? (broken >= 0 ? `Вопрос ${broken + 1}: ${problems[broken]}` : null);
  const state = !draft.on
    ? 'Сейчас выключено: клиенты раздел не видят'
    : visible === 0
      ? 'Раздел появится, когда в нём будет хотя бы один включённый вопрос'
      : 'Кнопка «Частые вопросы» в «Помощи» кабинета и в «Поддержке» мини-приложения';

  return (
    <SettingsLayout>
      <div className="mce faq">
        <section className="sec" aria-labelledby="faq-h">
          <div className="sec-head">
            <h2 id="faq-h" className="section-title">
              Частые вопросы
            </h2>
            <span className="muted">Список, где ответ раскрывается по нажатию. Ссылку на раздел можно поставить и в профиль мини-приложения: «Мини-приложение → Профиль → Свои ссылки».</span>
          </div>
          <div className="toggle-row">
            <div>
              <strong>Показывать раздел клиентам</strong>
              <span className="cap">{state}</span>
            </div>
            <Switch on={draft.on} onToggle={() => change({ ...draft, on: !draft.on })} label="Показывать раздел клиентам" disabled={busy} />
          </div>
        </section>

        <div className="faq-bar">
          <h3 className="faq-count">{draft.items.length ? count(draft.items.length, 'вопрос', 'вопроса', 'вопросов') : 'Вопросов пока нет'}</h3>
          {view.english ? (
            <span className="segs" role="group" aria-label="Язык текстов">
              {(['ru', 'en'] as Lang[]).map((value) => (
                <button key={value} type="button" aria-pressed={lang === value} onClick={() => setLang(value)}>
                  {value.toUpperCase()}
                </button>
              ))}
            </span>
          ) : null}
        </div>

        {draft.items.length ? (
          <div className="mce-items">
            {draft.items.map((item, index) => {
              const name = item.question.ru.trim() || `Вопрос ${index + 1}`;
              const problem = problems[index];
              const about = problem
                ? problem.charAt(0).toUpperCase() + problem.slice(1)
                : item.on && shownLang === 'en' && untranslated(item)
                  ? 'Не переведено: англоязычный клиент увидит русский текст'
                  : item.on
                    ? tgLine(item.answer.ru)
                    : 'Скрыт от клиентов';
              const expanded = open === item.key;
              const set = (patch: Partial<Question>) => change({ ...draft, items: draft.items.map((other) => (other.key === item.key ? { ...other, ...patch } : other)) });
              return (
                <div key={item.key} className={`mce-item${expanded ? ' open' : ''}${item.on ? '' : ' muted'}${order.mark(index)}`} data-drag="" {...order.row(index)}>
                  <div className="mce-item-head">
                    <Grip order={order} index={index} phone={phone || draft.items.length < 2} name={name} />
                    <button type="button" className="mce-item-main" aria-expanded={expanded} onClick={() => setOpen(expanded ? null : item.key)}>
                      <span className="mce-item-text">
                        <span className="mce-item-name">{name}</span>
                        <span className={problem ? 'err' : 'cap'}>{about}</span>
                      </span>
                      <Icon name="chevron-down" size={16} />
                    </button>
                    <Switch on={item.on} onToggle={() => set({ on: !item.on })} label={`Показывать «${name}»`} disabled={busy} />
                  </div>
                  {expanded ? (
                    <div className="mce-item-body">
                      <label className="mce-field">
                        <span className="mce-label">Вопрос</span>
                        <input
                          className="field"
                          lang={shownLang}
                          value={item.question[shownLang] ?? ''}
                          placeholder={shownLang === 'en' ? item.question.ru : 'Например: как подключить телевизор?'}
                          onChange={(e) => set({ question: setWords(item.question, shownLang, e.target.value) })}
                          disabled={busy}
                          autoFocus={!item.question.ru}
                        />
                      </label>
                      <DescriptionField
                        key={shownLang}
                        value={item.answer[shownLang] ?? ''}
                        name={name}
                        lang={shownLang}
                        onChange={(value) => set({ answer: setWords(item.answer, shownLang, value) })}
                        disabled={busy}
                        answer={ANSWER}
                        placeholder={shownLang === 'en' ? 'Пусто: англоязычный клиент увидит русский текст' : PLACEHOLDER}
                      />
                      <div className="mce-foot">
                        <MoveButtons name={name} first={index === 0} last={index === draft.items.length - 1} onUp={() => move(index, index - 1)} onDown={() => move(index, index + 1)} />
                        <button type="button" className="mce-reset" onClick={() => (change({ ...draft, items: draft.items.filter((other) => other.key !== item.key) }), setOpen(null))} disabled={busy}>
                          Удалить вопрос
                        </button>
                      </div>
                    </div>
                  ) : null}
                </div>
              );
            })}
          </div>
        ) : null}

        <div className="faq-add">
          {draft.items.length < limits.items ? (
            <button type="button" className="b36 hov" onClick={() => add([blankQuestion()])} disabled={busy}>
              Добавить вопрос
            </button>
          ) : (
            <span className="cap">Больше {limits.items} вопросов не поместится</span>
          )}
          {draft.items.length === 0 && landing.length > 0 ? (
            <>
              <button type="button" className="b36 hov" onClick={() => add(landing)} disabled={busy}>
                Взять с лендинга
              </button>
              <span className="cap">Скопируем {count(landing.length, 'вопрос', 'вопроса', 'вопросов')}. Дальше тексты здесь и на лендинге правятся отдельно</span>
            </>
          ) : null}
        </div>

        <div className="mce-save">
          <button type="button" className="btn-main" onClick={() => void save()} disabled={!dirty || busy || broken >= 0}>
            {busy ? 'Сохраняем…' : 'Сохранить'}
          </button>
          <button type="button" className="btn-line hov" onClick={cancel} disabled={!dirty || busy}>
            Отменить
          </button>
          <span role="status" className={bad ? 'bad' : undefined}>
            {bad ?? (dirty ? (draft.on || view.on ? 'Клиенты увидят изменения после сохранения' : 'Есть несохранённые изменения') : note)}
          </span>
        </div>
      </div>
    </SettingsLayout>
  );
}
