export type CounterKey = 'metrika' | 'google';
export type Counter = { id: string; landing: boolean; cabinet: boolean };
export type CountersForm = Record<CounterKey, Counter> & { ask_consent: boolean };
export type CountersView = CountersForm & { own_site: boolean };

const RULES: Record<CounterKey, { valid: RegExp; problem: string }> = {
  metrika: { valid: /^[1-9][0-9]{0,11}$/, problem: 'Номер счётчика Метрики — только цифры, например 12345678' },
  google: { valid: /^G-[A-Z0-9]{4,20}$/, problem: 'Идентификатор Google Analytics 4 начинается с G-, например G-ABCD12345' },
};

export function cleanId(key: CounterKey, raw: string): string {
  const id = raw.trim();
  return key === 'google' ? id.toUpperCase() : id;
}

export function counterProblem(key: CounterKey, raw: string): string | null {
  const id = cleanId(key, raw);
  return id === '' || RULES[key].valid.test(id) ? null : RULES[key].problem;
}

export function countersForm(view: CountersView): CountersForm {
  return { metrika: { ...view.metrika }, google: { ...view.google }, ask_consent: view.ask_consent };
}

export function countersBody(form: CountersForm): CountersForm {
  const one = (key: CounterKey): Counter => {
    const id = cleanId(key, form[key].id);
    return id === '' ? { id, landing: true, cabinet: true } : { id, landing: form[key].landing, cabinet: form[key].cabinet };
  };
  return { metrika: one('metrika'), google: one('google'), ask_consent: form.ask_consent };
}

export function countersChanged(form: CountersForm | null, view: CountersView | null): boolean {
  return form !== null && view !== null && JSON.stringify(countersBody(form)) !== JSON.stringify(countersBody(view));
}

export function countersProblem(form: CountersForm): string | null {
  return counterProblem('metrika', form.metrika.id) ?? counterProblem('google', form.google.id);
}
