const DAY = 1;
const WEEK = 7;
const MONTH = 365 / 12;
const YEAR = 365;

const UNITS: Record<string, number> = {
  день: DAY,
  дня: DAY,
  дней: DAY,
  дн: DAY,
  сутки: DAY,
  суток: DAY,
  неделя: WEEK,
  неделю: WEEK,
  недели: WEEK,
  недель: WEEK,
  нед: WEEK,
  месяц: MONTH,
  месяца: MONTH,
  месяцев: MONTH,
  мес: MONTH,
  квартал: MONTH * 3,
  полгода: MONTH * 6,
  полугодие: MONTH * 6,
  год: YEAR,
  года: YEAR,
  лет: YEAR,
  day: DAY,
  days: DAY,
  week: WEEK,
  weeks: WEEK,
  month: MONTH,
  months: MONTH,
  quarter: MONTH * 3,
  year: YEAR,
  years: YEAR,
};

const NUMBERS: Record<string, number> = {
  один: 1,
  одна: 1,
  одну: 1,
  два: 2,
  две: 2,
  три: 3,
  четыре: 4,
  пять: 5,
  шесть: 6,
  девять: 9,
  двенадцать: 12,
  one: 1,
  two: 2,
  three: 3,
  six: 6,
  twelve: 12,
};

const LEADS = new Set(['на', 'for']);

function numberOf(word: string | undefined): number | null {
  if (!word) {
    return null;
  }
  return /^\d{1,4}$/.test(word) ? Number(word) : (NUMBERS[word] ?? null);
}

export function daysInName(name: string): number | null {
  const words = name
    .toLowerCase()
    .replace(/(\d)([a-zа-яё])/g, '$1 $2')
    .split(/[^a-zа-яё0-9]+/)
    .filter(Boolean);
  for (const [index, word] of words.entries()) {
    const unit = UNITS[word];
    if (!unit) {
      continue;
    }
    const before = words[index - 1];
    const amount = numberOf(before);
    if (amount) {
      return amount * unit;
    }
    if (words.length === 1 || (before !== undefined && LEADS.has(before))) {
      return unit;
    }
  }
  return null;
}

function rounded(days: number): string {
  return days >= 28 ? `m${Math.round(days / MONTH)}` : `d${Math.round(days)}`;
}

export function planWithTerm(name: string, term: string | null, days: number | null | undefined): string {
  const own = daysInName(name);
  if (!term || (own !== null && days && rounded(own) === rounded(days))) {
    return name;
  }
  return `${name} · ${term}`;
}

export function subscriptionTitle(name: string, term: string | null): string {
  return term && daysInName(name) === null ? `${name} · ${term}` : name;
}

export function sampleTitle(name: string | null, term: string): string {
  return name && daysInName(name) === null ? `${name} · ${term}` : term;
}
