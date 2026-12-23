import { count, plural } from '../../lib/format';
import { BASE, type Lang, type Texts } from './model';

export type Kind = 'single' | 'multi' | 'text';

export type Choice = { key: string; title: Texts };

export type SurveyQuestion = { key: string; kind: Kind; text: Texts; note: Texts; options: Choice[]; required: boolean };

export type Body = { questions: SurveyQuestion[]; thanks: Texts };

export type Occasion = 'manual' | 'renewal_off' | 'ticket_closed' | 'first_purchase' | 'leaving';

export type Survey = {
  id: number;
  title: string;
  occasion: Occasion;
  days: number;
  enabled: boolean;
  version: number;
  body: Body;
  received: number;
  answered: number;
  locked: boolean;
};

export type Template = { key: string; title: string; occasion: Occasion; days: number; body: Body };

export type SurveyLimits = {
  questions: number;
  options_min: number;
  options_max: number;
  question: number;
  note: number;
  option: number;
  thanks: number;
  title: number;
  days: number;
  pause: number;
  answer_days: number;
  words: number;
};

export type Listing = {
  why: { enabled: boolean; days: number; asked: number; answered: number };
  surveys: Survey[];
  pause_days: number;
  english: boolean;
  broadcasts: boolean;
  templates: Template[];
  limits: SurveyLimits;
};

export type OptionCount = { key: string; title: string; count: number; removed: boolean };

export type QuestionCount = { key: string; kind: Kind; text: string; answered: number; removed: boolean; options: OptionCount[] };

export type Said = { client_id: number; name: string; options: string[]; words: string | null; at: string };

export type SurveyReport = {
  received: number;
  answered: number;
  finished: number;
  declined: number;
  questions: QuestionCount[];
  samples: Array<{ question: string; items: Said[] }>;
  names_in_file: boolean;
};

export type SaidPage = { total: number; page: number; more: boolean; items: Said[] };

export type Draft = { title: string; occasion: Occasion; days: number; body: Body };

export const SURVEYS = `${BASE}/surveys`;

export const KINDS: Array<{ key: Kind; title: string }> = [
  { key: 'single', title: 'Один вариант' },
  { key: 'multi', title: 'Несколько' },
  { key: 'text', title: 'Текст' },
];

export const OCCASIONS: Array<{ key: Occasion; title: string; hint: string }> = [
  { key: 'first_purchase', title: 'После первой покупки', hint: 'Считаются только покупки после включения опроса.' },
  { key: 'renewal_off', title: 'Клиент отключил автопродление', hint: 'Опрос придёт сразу, как только клиент сам отключит автопродление.' },
  { key: 'ticket_closed', title: 'После закрытия обращения', hint: 'Через 10 минут после закрытия, если поддержка отвечала клиенту.' },
  { key: 'leaving', title: 'После ответа на «Почему уходят»', hint: 'Опрос продолжит разговор сразу после ответа, даже если срок между опросами не прошёл.' },
  { key: 'manual', title: 'Вручную, рассылкой', hint: 'В рассылке добавьте кнопку «Раздел бота» и выберите этот опрос.' },
];

export function whenText(survey: Pick<Survey, 'occasion' | 'days'>): string {
  switch (survey.occasion) {
    case 'first_purchase':
      return `Через ${count(survey.days, 'день', 'дня', 'дней')} после первой покупки`;
    case 'renewal_off':
      return 'Сразу после отключения автопродления';
    case 'ticket_closed':
      return 'После закрытия обращения';
    case 'leaving':
      return 'После ответа на «Почему уходят»';
    case 'manual':
      return 'Вручную, рассылкой';
  }
}

export function resultText(received: number, answered: number, enabled: boolean): string {
  if (received > 0) {
    return `Ответили ${answered} из ${received}`;
  }
  return enabled ? 'Ответов пока нет' : 'Черновик';
}

export function kindText(question: Pick<SurveyQuestion, 'kind' | 'required'>): string {
  const kind = { single: 'Один вариант', multi: 'Несколько вариантов', text: 'Текст' }[question.kind];
  return question.required ? `${kind}, обязательный` : kind;
}

const both = (ru: string, en: string): Texts => ({ ru, en });

export const EMPTY_TEXT: Texts = { ru: '', en: '' };

let made = 0;

export function freshKey(): string {
  made = (made + 1) % 1296;
  return `k${Date.now().toString(36)}${made.toString(36).padStart(2, '0')}`;
}

export function newQuestion(): SurveyQuestion {
  return {
    key: freshKey(),
    kind: 'single',
    text: EMPTY_TEXT,
    note: EMPTY_TEXT,
    options: [
      { key: freshKey(), title: EMPTY_TEXT },
      { key: freshKey(), title: EMPTY_TEXT },
    ],
    required: false,
  };
}

export function blankDraft(): Draft {
  const start = newQuestion();
  const titles = [both('Всё нравится', 'I like it'), both('Есть что улучшить', 'It could be better')];
  return {
    title: 'Новый опрос',
    occasion: 'first_purchase',
    days: 30,
    body: { questions: [{ ...start, text: both('Как вам сервис?', 'How do you like the service?'), options: start.options.map((option, i) => ({ ...option, title: titles[i] ?? EMPTY_TEXT })) }], thanks: both('Спасибо, ответы записаны.', 'Thank you for your answers.') },
  };
}

export function draftOf(source: Survey | Template): Draft {
  return { title: source.title, occasion: source.occasion, days: source.days, body: source.body };
}

export function withKind(question: SurveyQuestion, kind: Kind): SurveyQuestion {
  if (kind === 'text') {
    return { ...question, kind, options: [] };
  }
  return { ...question, kind, options: question.options.length > 0 ? question.options : newQuestion().options };
}

export function shownText(texts: Texts, lang: Lang): string {
  return lang === 'en' && texts.en.trim() ? texts.en : texts.ru;
}

function long(value: Texts, max: number): boolean {
  return [...value.ru.trim()].length > max || [...value.en.trim()].length > max;
}

export type DraftProblem = { text: string; question: number | null };

export function draftProblem(draft: Draft, limits: SurveyLimits): DraftProblem | null {
  const at = (text: string, question: number | null = null): DraftProblem => ({ text, question });
  if (!draft.title.trim()) {
    return at('Напишите название');
  }
  if (draft.occasion === 'first_purchase' && (!Number.isInteger(draft.days) || draft.days < 1 || draft.days > limits.days)) {
    return at(`Когда спрашивать: число дней от 1 до ${limits.days}`);
  }
  if (draft.body.questions.length === 0) {
    return at('Добавьте вопрос');
  }
  for (const [index, question] of draft.body.questions.entries()) {
    const whose = `Вопрос ${index + 1}`;
    if (!question.text.ru.trim()) {
      return at(`${whose}: напишите текст`, index);
    }
    if (long(question.text, limits.question)) {
      return at(`${whose}: текст длиннее ${limits.question} знаков`, index);
    }
    if (long(question.note, limits.note)) {
      return at(`${whose}: пояснение длиннее ${limits.note} знаков`, index);
    }
    if (question.kind === 'text') {
      continue;
    }
    if (question.options.length < limits.options_min) {
      return at(`${whose}: нужно хотя бы ${count(limits.options_min, 'вариант', 'варианта', 'вариантов')}`, index);
    }
    const titles = new Set<string>();
    for (const [number, option] of question.options.entries()) {
      const title = option.title.ru.trim().toLowerCase();
      if (!title) {
        return at(`${whose}: напишите вариант ${number + 1}`, index);
      }
      if (titles.has(title)) {
        return at(`${whose}: варианты ответа повторяются`, index);
      }
      titles.add(title);
    }
  }
  if (!draft.body.thanks.ru.trim()) {
    return at('Напишите, что сказать в конце');
  }
  return null;
}

function short(options: Choice[], lang: Lang): boolean {
  return options.every((option) => [...shownText(option.title, lang)].length <= 3);
}

export type TryCard = {
  invite: number;
  number: number;
  total: number;
  question: string;
  kind: Kind;
  text: string;
  note: string;
  options: Array<{ key: string; title: string }>;
  row: boolean;
  required: boolean;
  words_max: number;
};

export function tryCard(body: Body, index: number, lang: Lang, words: number): TryCard | null {
  const question = body.questions[index];
  if (!question) {
    return null;
  }
  return {
    invite: 0,
    number: index + 1,
    total: body.questions.length,
    question: question.key,
    kind: question.kind,
    text: shownText(question.text, lang) || 'Текст вопроса',
    note: shownText(question.note, lang),
    options: question.options.map((option, number) => ({ key: option.key, title: shownText(option.title, lang) || `Вариант ${number + 1}` })),
    row: question.kind === 'single' && short(question.options, lang),
    required: question.required,
    words_max: words,
  };
}

export type BotView = { text: string; note: string; rows: string[][] };

const BOT_WORDS = {
  ru: { many: 'Можно выбрать несколько.', write: 'Напишите одним сообщением.', done: 'Готово', reply: 'Ответить', skip: 'Пропустить', later: 'Не сейчас', never: 'Больше не присылать опросы' },
  en: { many: 'You can choose several.', write: 'Please write it in one message.', done: 'Done', reply: 'Answer', skip: 'Skip', later: 'Not now', never: 'Stop sending surveys' },
};

export function botView(body: Body, index: number, lang: Lang): BotView | null {
  const question = body.questions[index];
  if (!question) {
    return null;
  }
  const words = BOT_WORDS[lang];
  const titles = question.options.map((option, number) => shownText(option.title, lang) || `Вариант ${number + 1}`);
  const rows = question.kind === 'single' && short(question.options, lang) ? [titles] : titles.map((title) => [title]);
  if (question.kind === 'multi') {
    rows.push([words.done]);
  }
  if (index === 0) {
    if (question.kind === 'text') {
      rows.unshift([words.reply]);
    }
    rows.push([words.later], [words.never]);
  } else if (!question.required) {
    rows.push([words.skip]);
  }
  const hint = question.kind === 'multi' ? words.many : question.kind === 'text' ? words.write : '';
  return {
    text: shownText(question.text, lang) || 'Текст вопроса',
    note: [shownText(question.note, lang), hint].filter((part) => part.trim()).join('\n'),
    rows,
  };
}

export function answeredText(question: QuestionCount): string {
  if (question.answered === 0) {
    return 'Ответов пока нет';
  }
  if (question.kind === 'text') {
    return `${plural(question.answered, 'Написал', 'Написали', 'Написали')} ${question.answered}`;
  }
  const total = question.options.reduce((sum, option) => sum + option.count, 0);
  const lead = `${plural(question.answered, 'Ответил', 'Ответили', 'Ответили')} ${question.answered}`;
  return total > question.answered ? `${lead}. Можно было выбрать несколько, поэтому в сумме больше 100 %` : lead;
}

export function exportUrl(id: number, days: string): string {
  return `${SURVEYS}/${id}/export${days ? `?days=${days}` : ''}`;
}

export function writeTo(survey: number, question: string, option: string, title: string): string {
  return `/admin/m/broadcast/new?${new URLSearchParams({ survey: String(survey), question, option, reason: title }).toString()}`;
}
