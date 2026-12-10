export const BASE = '/api/admin/m/automations';
export const ROOT = '/admin/m/automations';
export const TEMPLATES_ROOT = `${ROOT}/templates`;
export const JOURNAL_ROOT = `${ROOT}/journal`;
export const RULES_ROOT = `${ROOT}/rules`;
export const MODULE_PAGE = '/admin/modules/automations';

export type Status = 'active' | 'limited' | 'expired' | 'disabled';
export type EventKind = 'payment_paid' | 'payment_refunded' | 'ticket_opened' | 'status_changed' | 'client_registered';
export type ScanKind = 'expiring' | 'expired' | 'idle' | 'traffic' | 'torrents' | 'sharing';
export type TriggerKind = EventKind | ScanKind;

export type Trigger =
  | { kind: 'payment_paid' | 'payment_refunded' | 'ticket_opened' | 'client_registered' }
  | { kind: 'status_changed'; status: Status }
  | { kind: 'expiring' | 'expired' | 'idle'; days: number }
  | { kind: 'traffic'; percent: number }
  | { kind: 'torrents'; reports: number }
  | { kind: 'sharing'; score: number };

export type Op = 'eq' | 'ne' | 'gt' | 'ge' | 'lt' | 'le' | 'in' | 'not_in';
export type Shape = 'number' | 'money' | 'flag' | 'choice' | 'tariff';
export type Condition = { field: string; op: Op; value: unknown };
export type Conditions = { match: 'all' | 'any'; items: Condition[] };

export type ActionType = 'notify' | 'disable' | 'squad' | 'enable' | 'unsquad';
export type Action =
  | { type: 'notify'; note?: string | null }
  | { type: 'disable' }
  | { type: 'enable' }
  | { type: 'squad'; squad: string; squad_name?: string | null }
  | { type: 'unsquad' };

export type Step = { delay_hours: number; action: Action };

export type RuleInput = {
  name: string;
  trigger: Trigger;
  conditions: Conditions;
  steps: Step[];
  cooldown_hours: number;
  run_limit: number;
  stop_if_paid: boolean;
  stop_if_support: boolean;
};

export type Counts = { fires: number; last_fired_at: string | null; waiting: number; measures: number };

export type Rule = RuleInput & {
  id: number;
  enabled: boolean;
  template: string | null;
  armed_at: string | null;
  paused_at: string | null;
  paused_reason: string | null;
  created_at: string;
  updated_at: string;
  trigger_text: string;
  conditions_text: string;
  steps_text: string;
  chain_text: string | null;
  measures_in_steps: boolean;
  counts: Counts;
};

export type Choice = { value: string; title: string };
export type FieldInfo = { key: string; title: string; shape: Shape; choices: Choice[]; subscription: boolean };
export type Options = { currency: string; fields: FieldInfo[]; tariffs: Choice[]; providers: string[] };

export type Summary = {
  rules: number;
  working: number;
  paused: number;
  waiting: number;
  measures: number;
  quiet: [number, number] | null;
  skip: number;
  offset_minutes: number;
};

export type Person = {
  client_id: number;
  name: string | null;
  telegram_username: string | null;
  telegram_id: string | null;
  email: string | null;
};

export type DryRun = {
  window: string;
  considered: number;
  matched: number;
  limit: number;
  per_hour: boolean;
  would_pause: boolean;
  sample: Array<{ client_id: number; client: Person | null; subscription_id: number | null }>;
  skipped: Array<{ reason: string; count: number }>;
};

export type StepState = 'waiting' | 'done' | 'skipped' | 'canceled' | 'failed';

export type JournalStep = {
  position: number;
  action: Action;
  due_at: string;
  state: StepState;
  note: string | null;
  done_at: string | null;
};

export type JournalItem = {
  id: number;
  rule_id: number | null;
  rule_name: string;
  client_id: number;
  client: Person | null;
  subscription_id: number | null;
  source: 'event' | 'scan' | 'manual';
  fired_at: string;
  steps: JournalStep[];
};

export type Page<T> = { items: T[]; next: number | null };

export type Measure = {
  id: number;
  subscription_id: number;
  client_id: number;
  rule_id: number | null;
  rule_name: string;
  kind: 'disable' | 'squad';
  squad: string | null;
  previous_squads: string[];
  applied_at: string;
  lifted_at: string | null;
  lift_note: string | null;
  client: Person | null;
};

export type Template = {
  key: string;
  title: string;
  description: string;
  trigger_text: string;
  steps_text: string;
  chain_text: string | null;
  measures_in_steps: boolean;
};

export type Totals = { waiting: number; measures: number };
export type RunOutcome = { outcome: 'fired'; found: number; fired: number } | { outcome: 'paused'; found: number };
export type LiftOutcome =
  | { outcome: 'restored' }
  | { outcome: 'changed'; note: string }
  | { outcome: 'blocked' }
  | { outcome: 'ended' }
  | { outcome: 'gone' };
export type Released = { lifted: number; failed: number; left: number; canceled: number };
export type Confirm = { dry_run: boolean; measures: boolean; release: boolean };

export const EVENTS: Array<{ kind: EventKind; title: string; hint: string }> = [
  { kind: 'payment_paid', title: 'Оплата', hint: 'Клиент оплатил заказ' },
  { kind: 'payment_refunded', title: 'Возврат платежа', hint: 'Платёж вернули полностью или частично' },
  { kind: 'ticket_opened', title: 'Обращение в поддержку', hint: 'Клиент открыл новое обращение' },
  { kind: 'status_changed', title: 'Состояние подписки в Remnawave', hint: 'Подписку выключили, у неё кончился трафик или срок, она снова работает' },
  { kind: 'client_registered', title: 'Регистрация клиента', hint: 'Подписки ещё нет, поэтому подходит только уведомление' },
];

export const SCANS: Array<{ kind: ScanKind; title: string; unit: string; min: number; max: number; initial: number; hint: string }> = [
  { kind: 'expiring', title: 'Скоро конец подписки', unit: 'дн. или меньше', min: 1, max: 60, initial: 3, hint: 'Срабатывает, когда до конца подписки остаётся столько дней' },
  { kind: 'expired', title: 'Подписка закончилась', unit: 'дн. назад', min: 0, max: 90, initial: 1, hint: 'Прошло столько дней после конца, а подписку не продлили' },
  { kind: 'idle', title: 'Нет подключений', unit: 'дн.', min: 1, max: 180, initial: 7, hint: 'Клиент не подключался столько дней' },
  { kind: 'traffic', title: 'Трафик на исходе', unit: '%', min: 1, max: 100, initial: 90, hint: 'Израсходована такая доля лимита трафика' },
  { kind: 'torrents', title: 'Торренты', unit: 'за 7 дней', min: 1, max: 1000, initial: 3, hint: 'Ноды прислали столько отчётов о торрентах за 7 дней' },
  { kind: 'sharing', title: 'Анти-шаринг', unit: 'баллов', min: 20, max: 95, initial: 80, hint: 'Подозрение набрало столько баллов. Одного общего устройства мало: нужны лишние сети или две страны сразу' },
];

export const STATUSES: Array<{ status: Status; title: string }> = [
  { status: 'disabled', title: 'Подписку выключили' },
  { status: 'limited', title: 'Закончился трафик' },
  { status: 'expired', title: 'Подписка закончилась' },
  { status: 'active', title: 'Подписка снова работает' },
];

export const ACTIONS: Array<{ type: ActionType; title: string }> = [
  { type: 'notify', title: 'Уведомить администраторов' },
  { type: 'disable', title: 'Выключить подписку' },
  { type: 'squad', title: 'Перевести в сквад' },
  { type: 'enable', title: 'Включить подписку, выключенную правилом' },
  { type: 'unsquad', title: 'Вернуть прежние сквады' },
];

const COMPARE: Array<{ op: Op; title: string }> = [
  { op: 'ge', title: 'не меньше' },
  { op: 'le', title: 'не больше' },
  { op: 'gt', title: 'больше' },
  { op: 'lt', title: 'меньше' },
  { op: 'eq', title: 'равно' },
  { op: 'ne', title: 'не равно' },
];

const PICK: Array<{ op: Op; title: string }> = [
  { op: 'eq', title: 'это' },
  { op: 'ne', title: 'не это' },
  { op: 'in', title: 'одно из' },
  { op: 'not_in', title: 'ни одно из' },
];

export function opsFor(shape: Shape): Array<{ op: Op; title: string }> {
  switch (shape) {
    case 'number':
    case 'money':
      return COMPARE;
    case 'flag':
      return [{ op: 'eq', title: 'равно' }];
    default:
      return PICK;
  }
}

export function firstOp(shape: Shape): Op {
  return opsFor(shape)[0]?.op ?? 'eq';
}

export const STEPS_MAX = 5;
export const CONDITIONS_MAX = 10;
export const NOTE_MAX = 300;
export const NAME_MAX = 80;

export function isScan(trigger: Trigger): boolean {
  return SCANS.some((s) => s.kind === trigger.kind);
}

export function hasSubscription(trigger: Trigger): boolean {
  return trigger.kind !== 'client_registered';
}

export function triggerOf(kind: TriggerKind, previous?: Trigger): Trigger {
  const scan = SCANS.find((s) => s.kind === kind);
  if (scan) {
    const unit = (trigger: Trigger) => ('percent' in trigger ? 'percent' : 'reports' in trigger ? 'reports' : 'score' in trigger ? 'score' : 'days');
    const blank: Trigger =
      kind === 'traffic'
        ? { kind: 'traffic', percent: scan.initial }
        : kind === 'torrents'
          ? { kind: 'torrents', reports: scan.initial }
          : kind === 'sharing'
            ? { kind: 'sharing', score: scan.initial }
            : { kind: kind as 'expiring' | 'expired' | 'idle', days: scan.initial };
    const old = previous && unit(previous) === unit(blank) ? triggerValue(previous) : null;
    return old !== null && old >= scan.min && old <= scan.max ? withValue(blank, old) : blank;
  }
  if (kind === 'status_changed') {
    return { kind: 'status_changed', status: previous && 'status' in previous ? previous.status : 'disabled' };
  }
  return { kind: kind as 'payment_paid' | 'payment_refunded' | 'ticket_opened' | 'client_registered' };
}

export function triggerValue(trigger: Trigger): number | null {
  if ('days' in trigger) {
    return trigger.days;
  }
  if ('percent' in trigger) {
    return trigger.percent;
  }
  if ('reports' in trigger) {
    return trigger.reports;
  }
  if ('score' in trigger) {
    return trigger.score;
  }
  return null;
}

export function withValue(trigger: Trigger, value: number): Trigger {
  if ('days' in trigger) {
    return { ...trigger, days: value };
  }
  if ('percent' in trigger) {
    return { ...trigger, percent: value };
  }
  if ('reports' in trigger) {
    return { ...trigger, reports: value };
  }
  if ('score' in trigger) {
    return { ...trigger, score: value };
  }
  return trigger;
}

export function fieldAllowed(field: FieldInfo, trigger: Trigger): boolean {
  if (field.key === 'amount') {
    return trigger.kind === 'payment_paid' || trigger.kind === 'payment_refunded';
  }
  if (field.key === 'provider') {
    return trigger.kind === 'payment_paid';
  }
  return !field.subscription || hasSubscription(trigger);
}

export function actionAllowed(type: ActionType, trigger: Trigger): boolean {
  return type === 'notify' || hasSubscription(trigger);
}

export function isMeasure(action: Action): boolean {
  return action.type === 'disable' || action.type === 'squad';
}

export function hasMeasures(steps: Step[]): boolean {
  return steps.some((s) => isMeasure(s.action));
}

export function blankInput(): RuleInput {
  return {
    name: '',
    trigger: { kind: 'expiring', days: 3 },
    conditions: { match: 'all', items: [] },
    steps: [{ delay_hours: 0, action: { type: 'notify' } }],
    cooldown_hours: 24,
    run_limit: 20,
    stop_if_paid: true,
    stop_if_support: true,
  };
}

export function inputOf(rule: RuleInput): RuleInput {
  return {
    name: rule.name,
    trigger: rule.trigger,
    conditions: rule.conditions,
    steps: rule.steps,
    cooldown_hours: rule.cooldown_hours,
    run_limit: rule.run_limit,
    stop_if_paid: rule.stop_if_paid,
    stop_if_support: rule.stop_if_support,
  };
}

function canonValue(value: unknown): unknown {
  if (Array.isArray(value)) {
    return value.map(canonValue);
  }
  if (typeof value === 'number') {
    return String(value);
  }
  if (typeof value === 'string') {
    return value.trim().replace(',', '.');
  }
  return value;
}

function canon(value: unknown): unknown {
  if (Array.isArray(value)) {
    return value.map(canon);
  }
  if (value && typeof value === 'object') {
    const out: Record<string, unknown> = {};
    for (const key of Object.keys(value).sort()) {
      const item = (value as Record<string, unknown>)[key];
      if (item === null || item === undefined || (key === 'note' && typeof item === 'string' && item.trim() === '')) {
        continue;
      }
      if (key === 'value') {
        out[key] = canonValue(item);
      } else {
        out[key] = canon(typeof item === 'string' ? item.trim() : item);
      }
    }
    return out;
  }
  return value;
}

export function sameInput(a: RuleInput, b: RuleInput): boolean {
  return JSON.stringify(canon(inputOf(a))) === JSON.stringify(canon(inputOf(b)));
}

export function onlyRenamed(before: RuleInput, after: RuleInput): boolean {
  return sameInput({ ...before, name: '' }, { ...after, name: '' });
}

export function needsArming(rule: Pick<Rule, 'enabled'> & RuleInput, next: RuleInput): boolean {
  return rule.enabled && hasMeasures(next.steps) && !onlyRenamed(rule, next);
}

export function plural(n: number, one: string, few: string, many: string): string {
  const abs = Math.abs(n) % 100;
  const last = abs % 10;
  if (abs > 10 && abs < 20) {
    return many;
  }
  if (last === 1) {
    return one;
  }
  if (last >= 2 && last <= 4) {
    return few;
  }
  return many;
}

export function times(n: number): string {
  return `${n} ${plural(n, 'раз', 'раза', 'раз')}`;
}

export function clientsCount(n: number): string {
  return `${n} ${plural(n, 'клиент', 'клиента', 'клиентов')}`;
}

export function stepsCount(n: number): string {
  return `${n} ${plural(n, 'шаг', 'шага', 'шагов')}`;
}

export function measuresCount(n: number): string {
  return `${n} ${plural(n, 'мера', 'меры', 'мер')}`;
}

export function hoursText(hours: number): string {
  return `${hours} ч`;
}

export function personLabel(person: Person | null | undefined, id: number): string {
  if (person?.telegram_username) {
    return `@${person.telegram_username}`;
  }
  if (person?.name) {
    return person.name;
  }
  if (person?.email) {
    return person.email;
  }
  if (person?.telegram_id) {
    return `Telegram ${person.telegram_id}`;
  }
  return `Клиент №${id}`;
}

export function actionText(action: Action): string {
  switch (action.type) {
    case 'notify':
      return 'Уведомить администраторов';
    case 'disable':
      return 'Выключить подписку';
    case 'enable':
      return 'Включить подписку, выключенную правилом';
    case 'squad':
      return action.squad_name ? `Перевести в сквад «${action.squad_name}»` : 'Перевести в сквад';
    case 'unsquad':
      return 'Вернуть прежние сквады';
  }
}

export const STATE_TEXT: Record<StepState, string> = {
  waiting: 'ждёт',
  done: 'сделано',
  skipped: 'пропущено',
  canceled: 'отменено',
  failed: 'не выполнено',
};

export function ruleState(rule: Rule): { text: string; tone: 'ink' | 'muted' | 'warn' } {
  if (rule.enabled && rule.paused_at) {
    return { text: 'На паузе', tone: 'warn' };
  }
  if (!rule.enabled) {
    return { text: rule.template && !rule.armed_at && rule.counts.fires === 0 ? 'Выключено · из шаблона' : 'Выключено', tone: 'muted' };
  }
  if (rule.counts.fires === 0) {
    return { text: 'Ещё не срабатывало', tone: 'muted' };
  }
  return { text: `Сработало ${times(rule.counts.fires)}`, tone: 'ink' };
}

export function waitingText(n: number): string {
  return `${plural(n, 'ждёт', 'ждут', 'ждут')} ${stepsCount(n)}`;
}

export function measuresText(n: number): string {
  return `${plural(n, 'действует', 'действуют', 'действуют')} ${measuresCount(n)}`;
}

export function ruleExtra(rule: Rule): string {
  const parts: string[] = [];
  if (rule.counts.waiting > 0) {
    parts.push(waitingText(rule.counts.waiting));
  }
  if (rule.counts.measures > 0) {
    parts.push(measuresText(rule.counts.measures));
  }
  return parts.join(' · ');
}

export function runText(outcome: RunOutcome): string {
  if (outcome.outcome === 'paused') {
    return `Подходят: ${clientsCount(outcome.found)} — больше предела. Правило встало на паузу, ничего не сделано`;
  }
  if (outcome.found === 0) {
    return 'Сейчас под правило никто не подходит';
  }
  if (outcome.fired === outcome.found) {
    return `Правило сработало для ${outcome.fired} ${plural(outcome.fired, 'клиента', 'клиентов', 'клиентов')}`;
  }
  return `Подходят: ${clientsCount(outcome.found)}, сработало для ${outcome.fired}. Остальные — в следующий прогон`;
}

export function liftText(outcome: LiftOutcome): string {
  switch (outcome.outcome) {
    case 'restored':
      return 'Мера снята, доступ возвращён';
    case 'changed':
      return `Мера снята, но вернуть как было не вышло: ${outcome.note}`;
    case 'blocked':
      return 'Клиент заблокирован: доступ вернёт разблокировка';
    case 'ended':
      return 'Подписка уже закончилась, мера снята';
    case 'gone':
      return 'Мера уже была снята';
  }
}

export function releaseText(result: Released): string {
  const parts = [`Снято мер: ${result.lifted}`];
  if (result.failed > 0) {
    parts.push(`не удалось снять: ${result.failed}`);
  }
  if (result.canceled > 0) {
    parts.push(`отменено ждущих шагов: ${result.canceled}`);
  }
  if (result.left > 0) {
    parts.push(`осталось: ${result.left} — нажмите ещё раз`);
  }
  return parts.join(', ');
}

export function lastResult(item: JournalItem): { text: string; tone: 'ink' | 'muted' | 'bad' } {
  const waiting = item.steps.find((s) => s.state === 'waiting');
  const finished = item.steps.filter((s) => s.state !== 'waiting');
  const last = finished[finished.length - 1];
  if (!last && waiting) {
    return { text: `${actionText(waiting.action)} — ждёт`, tone: 'muted' };
  }
  if (!last) {
    return { text: 'Без шагов', tone: 'muted' };
  }
  const head = `${actionText(last.action)}: ${STATE_TEXT[last.state]}`;
  const tail = last.note ? ` — ${last.note}` : '';
  return { text: `${head}${tail}`, tone: last.state === 'failed' ? 'bad' : last.state === 'done' ? 'ink' : 'muted' };
}

export function canCancel(item: JournalItem): boolean {
  return item.steps.some((s) => s.state === 'waiting' && s.action.type !== 'enable' && s.action.type !== 'unsquad');
}

export function quietText(quiet: [number, number] | null): string | null {
  if (!quiet) {
    return null;
  }
  const pad = (h: number) => `${String(h).padStart(2, '0')}:00`;
  return `${pad(quiet[0])}–${pad(quiet[1])}`;
}

function lowerFirst(text: string): string {
  return text.charAt(0).toLowerCase() + text.slice(1);
}

function upperFirst(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1);
}

export function stepsLine(steps: Step[]): string {
  const parts = steps.map((step) => {
    const what = lowerFirst(actionText(step.action));
    return step.delay_hours === 0 ? what : `через ${hoursText(step.delay_hours)} — ${what}`;
  });
  return upperFirst(parts.join(', затем '));
}

export function planText(steps: string, chain: string | null): string {
  return chain ? `${steps}, затем ${chain}` : steps;
}

export const SOURCE_TEXT: Record<JournalItem['source'], string> = {
  event: 'по событию',
  scan: 'по расписанию',
  manual: 'запуск вручную',
};

export function measureText(measure: Pick<Measure, 'kind'>): string {
  return measure.kind === 'disable' ? 'Подписка выключена' : 'Подписка переведена в другой сквад';
}

export function measureVerbs(steps: Step[]): string {
  const verbs: string[] = [];
  if (steps.some((s) => s.action.type === 'disable')) {
    verbs.push('выключать подписки');
  }
  const squad = steps.find((s) => s.action.type === 'squad');
  if (squad && squad.action.type === 'squad') {
    verbs.push(squad.action.squad_name ? `переводить подписки в сквад «${squad.action.squad_name}»` : 'переводить подписки в другой сквад');
  }
  return verbs.join(' и ');
}

export function stepWarning(steps: Step[], index: number): string | null {
  const current = steps[index];
  const previous = steps[index - 1];
  if (current && previous && current.delay_hours < previous.delay_hours) {
    return 'Задержка не может быть меньше, чем у предыдущего шага';
  }
  return null;
}

export function digits(raw: string, max: number): number {
  const value = Number(raw.replace(/\D/g, '').slice(0, 6) || '0');
  return Math.min(value, max);
}

export function problemOf(input: RuleInput): string | null {
  const index = input.steps.findIndex((s) => s.action.type === 'squad' && !s.action.squad);
  return index >= 0 ? `Шаг ${index + 1}: выберите сквад` : null;
}
