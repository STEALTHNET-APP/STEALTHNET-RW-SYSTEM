export const SURVEY = '/api/client/m/leaving/survey';
export const SURVEY_EVENT = 'sn:survey';

export type SurveyKind = 'single' | 'multi' | 'text';

export type SurveyCard = {
  invite: number;
  number: number;
  total: number;
  question: string;
  kind: SurveyKind;
  text: string;
  note: string;
  options: Array<{ key: string; title: string }>;
  row: boolean;
  required: boolean;
  words_max: number;
};

export type SurveyView = { card: SurveyCard | null; thanks: string | null; already: boolean };

export type SurveyAnswer = { options: string[]; words: string };

export const NOTHING: SurveyAnswer = { options: [], words: '' };

export function picked(kind: SurveyKind, chosen: string[], key: string): string[] {
  if (kind !== 'multi') {
    return [key];
  }
  return chosen.includes(key) ? chosen.filter((one) => one !== key) : [...chosen, key];
}

export function answered(card: Pick<SurveyCard, 'kind'>, answer: SurveyAnswer): boolean {
  return card.kind === 'text' ? answer.words.trim() !== '' : answer.options.length > 0;
}

const QUIET = ['/cabinet/pay', '/cabinet/topup', '/cabinet/addons', '/app/plans', '/app/trial', '/app/topup', '/app/addons', '/app/connect'];

export function surveyFits(pathname: string): boolean {
  const path = pathname.replace(/\/+$/, '');
  return !QUIET.includes(path) && !/^\/cabinet\/help\/\d+$/.test(path) && !/^\/app\/support\/(new|\d+)$/.test(path);
}

export function surveyFrom(search: string): number | null {
  const raw = new URLSearchParams(search).get('survey') ?? '';
  return /^[1-9]\d{0,15}$/.test(raw) ? Number(raw) : null;
}

export function askSurvey(): void {
  window.dispatchEvent(new Event(SURVEY_EVENT));
}
