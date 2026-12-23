import { useRef, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { count, plural } from '../../lib/format';
import { Icon } from '../../lib/icons';
import { SurveySteps } from '../../lib/survey/SurveySteps';
import { moved, type Lang, type Texts } from './model';
import {
  botView,
  draftOf,
  draftProblem,
  EMPTY_TEXT,
  freshKey,
  KINDS,
  kindText,
  newQuestion,
  OCCASIONS,
  shownText,
  SURVEYS,
  tryCard,
  withKind,
  type Body,
  type Draft,
  type Listing,
  type Occasion,
  type Survey,
  type SurveyLimits,
  type SurveyQuestion,
} from './survey';
import '../broadcast/broadcast.css';

type Props = { survey: Survey; list: Listing; editable: boolean; onSaved: (survey: Survey) => void };

export function Editor({ survey, list, editable, onSaved }: Props) {
  const { limits, english } = list;
  const first = draftOf(survey);
  const [draft, setDraft] = useState<Draft>(first);
  const [lang, setLang] = useState<Lang>('ru');
  const [opened, setOpened] = useState<string | null>(survey.body.questions[0]?.key ?? null);
  const [busy, setBusy] = useState(false);
  const [trying, setTrying] = useState<number | null>(null);
  const [note, setNote] = useState<{ text: string; bad: boolean } | null>(null);
  const side = useRef<HTMLDivElement | null>(null);
  const dirty = JSON.stringify(draft) !== JSON.stringify(first);
  const { questions, thanks } = draft.body;
  const locked = new Set(survey.locked ? survey.body.questions.map((q) => q.key) : []);
  const occasion = OCCASIONS.find((one) => one.key === draft.occasion);
  const current = Math.max(
    0,
    questions.findIndex((q) => q.key === opened),
  );

  const patch = (change: Partial<Draft>) => {
    setDraft((cur) => ({ ...cur, ...change }));
    setNote(null);
  };
  const setBody = (change: Partial<Body>) => patch({ body: { ...draft.body, ...change } });
  const setQuestion = (index: number, next: SurveyQuestion) => setBody({ questions: questions.map((q, i) => (i === index ? next : q)) });

  const add = () => {
    const next = newQuestion();
    setBody({ questions: [...questions, next] });
    setOpened(next.key);
  };

  const wrong = (): boolean => {
    const problem = draftProblem(draft, limits);
    if (!problem) {
      return false;
    }
    setNote({ text: problem.text, bad: true });
    if (problem.question !== null) {
      setOpened(questions[problem.question]?.key ?? null);
    }
    return true;
  };

  const save = async () => {
    if (wrong()) {
      return;
    }
    setBusy(true);
    setNote(null);
    try {
      const days = Number.isInteger(draft.days) ? draft.days : survey.days;
      const saved = await api<Survey>(`${SURVEYS}/${survey.id}`, { method: 'PUT', body: { ...draft, days, version: survey.version } });
      setDraft(draftOf(saved));
      onSaved(saved);
      setNote({ text: 'Сохранено', bad: false });
    } catch (err) {
      setNote({ text: err instanceof ApiError ? err.message : 'Не сохранилось', bad: true });
    } finally {
      setBusy(false);
    }
  };

  const start = () => {
    if (wrong()) {
      return;
    }
    setTrying(0);
    window.setTimeout(() => side.current?.scrollIntoView({ behavior: 'smooth', block: 'nearest' }), 0);
  };

  return (
    <div className="lv-q">
      <fieldset className="sec lv-form" disabled={!editable || busy}>
        <legend className="sr-only">Вопросы</legend>
        {english ? (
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
          <label className="rl" htmlFor="sve-title">
            Название
          </label>
          <div className="rc">
            <input id="sve-title" className="field" value={draft.title} maxLength={limits.title} onChange={(e) => patch({ title: e.target.value })} />
            <span className="cap">Видно только в админке</span>
          </div>
        </div>
        <div className="row">
          <label className="rl" htmlFor="sve-when">
            Когда спрашивать
          </label>
          <div className="rc">
            <select id="sve-when" className="field" value={draft.occasion} onChange={(e) => patch({ occasion: e.target.value as Occasion })}>
              {OCCASIONS.map((one) => (
                <option key={one.key} value={one.key}>
                  {one.title}
                </option>
              ))}
            </select>
            {draft.occasion === 'first_purchase' ? (
              <div className="svl-days">
                <span>через</span>
                <input
                  className="fld"
                  inputMode="numeric"
                  aria-label="Через сколько дней"
                  value={Number.isNaN(draft.days) ? '' : String(draft.days)}
                  onChange={(e) => patch({ days: /^\d{1,3}$/.test(e.target.value) ? Number(e.target.value) : Number.NaN })}
                />
                <span>{plural(draft.days || 0, 'день', 'дня', 'дней')}</span>
              </div>
            ) : null}
            {occasion ? <span className="cap">{occasion.hint}</span> : null}
          </div>
        </div>
        {questions.map((question, index) => (
          <QuestionRow
            key={question.key}
            question={question}
            index={index}
            total={questions.length}
            open={opened === question.key}
            locked={locked.has(question.key)}
            limits={limits}
            lang={lang}
            onOpen={() => {
              setOpened(opened === question.key ? null : question.key);
              setTrying(null);
            }}
            onChange={(next) => setQuestion(index, next)}
            onMove={(to) => setBody({ questions: moved(questions, index, to) })}
            onDrop={() => setBody({ questions: questions.filter((_, i) => i !== index) })}
          />
        ))}
        <div className="sve-q sve-add">
          {questions.length < limits.questions ? (
            <button type="button" className="b38" onClick={add}>
              Добавить вопрос
            </button>
          ) : null}
          <span className="cap">До {count(limits.questions, 'вопроса', 'вопросов', 'вопросов')}</span>
        </div>
        <div className="row">
          <label className="rl" htmlFor="sve-thanks">
            В конце
          </label>
          <div className="rc">
            <input
              id="sve-thanks"
              className="field"
              value={thanks[lang]}
              maxLength={limits.thanks}
              placeholder={lang === 'en' ? thanks.ru : undefined}
              onChange={(e) => setBody({ thanks: { ...thanks, [lang]: e.target.value } })}
            />
          </div>
        </div>
        {survey.locked && editable ? (
          <p className="cap sve-hint">Кто уже начал отвечать, закончит по старым вопросам. Собранные ответы останутся в итогах, даже если вопрос или вариант убрать.</p>
        ) : null}
        {editable ? (
          <div className="lv-save">
            <button type="button" className="btn-main btn" onClick={() => void save()} disabled={!dirty}>
              {busy ? 'Сохраняем…' : 'Сохранить'}
            </button>
            <button type="button" className="b40" onClick={start}>
              Проверить на себе
            </button>
            {note ? (
              <span className={note.bad ? 'err' : 'cap'} role="status">
                {note.text}
              </span>
            ) : null}
          </div>
        ) : (
          <p className="lv-save cap">Менять опрос могут администраторы с правом «Рассылки».</p>
        )}
      </fieldset>
      <div className="lv-side" ref={side}>
        {trying === null ? (
          <BotPreview body={draft.body} index={current} lang={lang} />
        ) : (
          <Trial body={draft.body} index={trying} lang={lang} words={limits.words} onStep={setTrying} />
        )}
      </div>
    </div>
  );
}

type RowProps = {
  question: SurveyQuestion;
  index: number;
  total: number;
  open: boolean;
  locked: boolean;
  limits: SurveyLimits;
  lang: Lang;
  onOpen: () => void;
  onChange: (question: SurveyQuestion) => void;
  onMove: (to: number) => void;
  onDrop: () => void;
};

function QuestionRow({ question, index, total, open, locked, limits, lang, onOpen, onChange, onMove, onDrop }: RowProps) {
  const put = (texts: Texts, value: string): Texts => ({ ...texts, [lang]: value });
  const number = index + 1;
  const { options } = question;
  const option = (at: number, value: string) => onChange({ ...question, options: options.map((o, i) => (i === at ? { ...o, title: put(o.title, value) } : o)) });
  return (
    <div className="sve-q">
      <button type="button" className="sve-head" aria-expanded={open} onClick={onOpen}>
        <span className="sve-n num">{number}</span>
        <span className="sve-t">{shownText(question.text, lang).trim() || 'Новый вопрос'}</span>
        <span className="sve-k">{kindText(question)}</span>
        <Icon name="chevron-down" size={17} stroke={2.2} className={open ? 'lv-turn' : undefined} />
      </button>
      {open ? (
        <div className="sve-body">
          <input
            className="field"
            aria-label={`Вопрос ${number}`}
            value={question.text[lang]}
            maxLength={limits.question}
            placeholder={lang === 'en' && question.text.ru ? question.text.ru : 'Что спросить'}
            onChange={(e) => onChange({ ...question, text: put(question.text, e.target.value) })}
          />
          <input
            className="field"
            aria-label={`Пояснение к вопросу ${number}`}
            value={question.note[lang]}
            maxLength={limits.note}
            placeholder={lang === 'en' && question.note.ru ? question.note.ru : 'Пояснение, необязательно'}
            onChange={(e) => onChange({ ...question, note: put(question.note, e.target.value) })}
          />
          <div className="sve-kind">
            <span className="segs" role="group" aria-label="Вид ответа">
              {KINDS.map((kind) => (
                <button key={kind.key} type="button" aria-pressed={question.kind === kind.key} disabled={locked && question.kind !== kind.key} onClick={() => onChange(withKind(question, kind.key))}>
                  {kind.title}
                </button>
              ))}
            </span>
            {locked ? <span className="cap">На вопрос уже отвечают, вид ответа не изменить. Можно добавить новый вопрос.</span> : null}
          </div>
          {question.kind === 'text' ? (
            <span className="cap">Клиент напишет ответ своими словами, до {limits.words} знаков.</span>
          ) : (
            <>
              {options.map((one, at) => (
                <div key={one.key} className="lv-option-line sve-option">
                  <span className="lv-order">
                    <button type="button" aria-label={`Поднять вариант ${at + 1}`} disabled={at === 0} onClick={() => onChange({ ...question, options: moved(options, at, at - 1) })}>
                      <Icon name="arrow-up" size={15} />
                    </button>
                    <button type="button" aria-label={`Опустить вариант ${at + 1}`} disabled={at === options.length - 1} onClick={() => onChange({ ...question, options: moved(options, at, at + 1) })}>
                      <Icon name="arrow-down" size={15} />
                    </button>
                  </span>
                  <input
                    className="field"
                    aria-label={`Вариант ${at + 1}`}
                    value={one.title[lang]}
                    maxLength={limits.option}
                    placeholder={lang === 'en' && one.title.ru ? one.title.ru : `Вариант ${at + 1}`}
                    onChange={(e) => option(at, e.target.value)}
                  />
                  <button
                    type="button"
                    className="lv-drop"
                    aria-label={`Убрать вариант ${at + 1}`}
                    disabled={options.length <= limits.options_min}
                    onClick={() => onChange({ ...question, options: options.filter((_, i) => i !== at) })}
                  >
                    <Icon name="close" size={16} />
                  </button>
                </div>
              ))}
              {options.length < limits.options_max ? (
                <button type="button" className="b38 sve-more" onClick={() => onChange({ ...question, options: [...options, { key: freshKey(), title: EMPTY_TEXT }] })}>
                  Добавить вариант
                </button>
              ) : null}
            </>
          )}
          <label className="sve-check">
            <input type="checkbox" className="ar-check" checked={question.required} onChange={(e) => onChange({ ...question, required: e.target.checked })} />
            <span>Обязательный вопрос</span>
          </label>
          <div className="sve-tools">
            <button type="button" className="b38" disabled={index === 0} onClick={() => onMove(index - 1)}>
              Выше
            </button>
            <button type="button" className="b38" disabled={index === total - 1} onClick={() => onMove(index + 1)}>
              Ниже
            </button>
            <button type="button" className="svl-drop" disabled={total === 1} onClick={onDrop}>
              Убрать вопрос
            </button>
          </div>
        </div>
      ) : null}
    </div>
  );
}

function BotPreview({ body, index, lang }: { body: Body; index: number; lang: Lang }) {
  const view = botView(body, index, lang);
  if (!view) {
    return null;
  }
  return (
    <div className="bc-preview" aria-label="Как выглядит вопрос в боте">
      <span className="bc-preview-cap">Так увидит клиент в боте</span>
      <div className="bt-preview">
        <div className="bt-bubble sve-bubble">
          <b>{view.text}</b>
          {view.note ? `\n${view.note}` : ''}
        </div>
      </div>
      <div className="bc-keys">
        {view.rows.map((row, at) => (
          <span key={at} className="sve-keys">
            {row.map((title, i) => (
              <span key={i} className="bt-tg-btn bc-key">
                <span>{title}</span>
              </span>
            ))}
          </span>
        ))}
      </div>
    </div>
  );
}

type TrialProps = { body: Body; index: number; lang: Lang; words: number; onStep: (index: number | null) => void };

function Trial({ body, index, lang, words, onStep }: TrialProps) {
  const card = tryCard(body, index, lang, words);
  return (
    <div className="bc-preview" aria-label="Проверка опроса">
      <span className="bc-preview-cap">Проверка: так опрос идёт в кабинете и мини-приложении. Ответы не сохраняются.</span>
      <div className="sec sve-trial">
        {card ? (
          <SurveySteps key={`${index}:${card.question}`} card={card} main="btn-main btn" onAnswer={() => onStep(index + 1)} onSkip={() => onStep(index + 1)} onClose={() => onStep(null)} onNever={() => onStep(null)} />
        ) : (
          <div className="svq">
            <p className="svq-h">{shownText(body.thanks, lang)}</p>
            <div className="svq-btns">
              <button type="button" className="b40" onClick={() => onStep(0)}>
                Пройти ещё раз
              </button>
              <button type="button" className="svq-link" onClick={() => onStep(null)}>
                Закрыть
              </button>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
