export type Endpoint = {
  id: number;
  name: string;
  url: string;
  events: string[];
  active: boolean;
  disabled_reason: 'manual' | 'failures' | null;
  disabled_at: string | null;
  failure_streak: number;
  failing_since: string | null;
  last_success_at: string | null;
  last_attempt_at: string | null;
  last_status: number | null;
  last_error: string | null;
  created_at: string;
  pending: number;
  failed: number;
  key_hint: string | null;
};

export type EventChoice = {
  kind: string;
  title: string;
  about: string;
  group: string;
  allowed: boolean;
  permission: string;
};

export type Rules = {
  endpoints_max: number;
  attempts: number;
  retry_seconds: number[];
  auto_off_streak: number;
  auto_off_hours: number;
  keep_days: number;
};

export type Overview = { endpoints: Endpoint[]; events: EventChoice[]; rules: Rules };

export type DeliveryStatus = 'pending' | 'done' | 'failed' | 'skipped';

export type Delivery = {
  id: number;
  event_id: number;
  kind: string;
  occurred_at: string;
  status: DeliveryStatus;
  attempts: number;
  next_attempt_at: string | null;
  last_attempt_at: string | null;
  http_status: number | null;
  duration_ms: number | null;
  error: string | null;
  title: string;
  max_attempts: number;
};

export type Journal = { items: Delivery[]; more: boolean };

export type Attempt = {
  attempt: number;
  at: string;
  http_status: number | null;
  duration_ms: number;
  error: string | null;
  response: string | null;
};

export type DeliveryDetails = { delivery: Delivery; body: unknown; hidden: string | null; attempts: Attempt[] };

export type Checked = {
  ok: boolean;
  http_status: number | null;
  duration_ms: number;
  error: string | null;
  response: string | null;
};

export type Created = { endpoint: Endpoint; secret: string };

export type Tone = 'ok' | 'bad' | 'muted';

type When = (iso: string) => string;

function plural(n: number, one: string, few: string, many: string): string {
  const mod10 = n % 10;
  const mod100 = n % 100;
  if (mod10 === 1 && mod100 !== 11) {
    return one;
  }
  if (mod10 >= 2 && mod10 <= 4 && (mod100 < 12 || mod100 > 14)) {
    return few;
  }
  return many;
}

function errors(n: number): string {
  return `${n} ${plural(n, 'ошибка', 'ошибки', 'ошибок')} подряд`;
}

function capital(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1);
}

export function groups(events: EventChoice[]): Array<{ title: string; items: EventChoice[] }> {
  const out: Array<{ title: string; items: EventChoice[] }> = [];
  for (const event of events) {
    const found = out.find((g) => g.title === event.group);
    if (found) {
      found.items.push(event);
    } else {
      out.push({ title: event.group, items: [event] });
    }
  }
  return out;
}

export function eventTitles(kinds: string[], events: EventChoice[]): string {
  if (kinds.length === events.length && events.length > 0) {
    return 'Все события';
  }
  return kinds.map((kind) => events.find((e) => e.kind === kind)?.title ?? kind).join(', ');
}

export function stateLine(endpoint: Endpoint, when: When): { text: string; tone: Tone } {
  if (!endpoint.active) {
    const at = endpoint.disabled_at ? ` ${when(endpoint.disabled_at)}` : '';
    if (endpoint.disabled_reason === 'failures') {
      const last = endpoint.last_error ? `. Последняя — ${endpoint.last_error}` : '';
      return {
        text: `Выключен автоматически${at}: сутки без успешной доставки, ${errors(endpoint.failure_streak)}${last}`,
        tone: 'bad',
      };
    }
    return { text: `Выключен вручную${at}. События, пока адрес выключен, на него не отправляются`, tone: 'muted' };
  }
  const queue = endpoint.pending > 0 ? ` · в очереди ${endpoint.pending}` : '';
  if (endpoint.failure_streak > 0) {
    const since = endpoint.failing_since ? `, первая — ${when(endpoint.failing_since)}` : '';
    const last = endpoint.last_error ? `. Последняя — ${endpoint.last_error}` : '';
    return {
      text: `Не доставляется: ${errors(endpoint.failure_streak)}${since}${last}. Если ошибки продлятся сутки, адрес выключится сам${queue}`,
      tone: 'bad',
    };
  }
  if (endpoint.last_success_at) {
    const code = endpoint.last_status ? `, ответ ${endpoint.last_status}` : '';
    return { text: `Работает · последняя доставка ${when(endpoint.last_success_at)}${code}${queue}`, tone: 'muted' };
  }
  return { text: `Включён · событий ещё не было${queue}`, tone: 'muted' };
}

export function resultLine(delivery: Delivery, when: When): { main: string; sub: string | null; tone: Tone; retry: boolean } {
  const code = delivery.http_status ? `Ответ ${delivery.http_status}` : null;
  const problem = delivery.error ? capital(delivery.error) : code ?? 'Ошибка';
  switch (delivery.status) {
    case 'done':
      return {
        main: code ?? 'Доставлено',
        sub: delivery.duration_ms !== null ? `${delivery.duration_ms} мс` : null,
        tone: 'ok',
        retry: false,
      };
    case 'pending':
      if (delivery.attempts === 0) {
        return { main: 'В очереди', sub: null, tone: 'muted', retry: false };
      }
      return {
        main: problem,
        sub: `попытка ${delivery.attempts} из ${delivery.max_attempts}${delivery.next_attempt_at ? `, следующая ${when(delivery.next_attempt_at)}` : ''}`,
        tone: 'bad',
        retry: false,
      };
    case 'failed':
      return {
        main: problem,
        sub: `${delivery.attempts} ${plural(delivery.attempts, 'попытка', 'попытки', 'попыток')}, больше не повторяем`,
        tone: 'bad',
        retry: true,
      };
    case 'skipped':
      return { main: 'Не отправлено', sub: delivery.error, tone: 'muted', retry: true };
  }
}

export function checkedText(checked: Checked): string {
  if (checked.ok) {
    return `Проверка доставлена: ответ ${checked.http_status ?? ''} за ${checked.duration_ms} мс`;
  }
  return `Проверка не прошла: ${checked.error ?? 'ошибка'}`;
}

export function retryPlan(rules: Rules): string {
  const steps = rules.retry_seconds.map((s) => {
    if (s < 60) {
      return `${s} с`;
    }
    return s < 3600 ? `${Math.round(s / 60)} мин` : `${Math.round(s / 3600)} ч`;
  });
  return steps.join(', ');
}
