export type ChannelType = 'discord' | 'slack' | 'email' | 'webhook';

export type Quiet = { from: number; to: number };

export type Channel = {
  id: number;
  type: ChannelType;
  name: string;
  target: string | null;
  email: string | null;
  endpoint_id: number | null;
  kinds: string[];
  quiet: Quiet | null;
  active: boolean;
  failures: number;
  last_ok_at: string | null;
  last_error: string | null;
  last_error_at: string | null;
  pending: number;
  held: number;
  problem: string | null;
};

export type KindChoice = { kind: string; title: string; topic: string; group: string; critical: boolean };

export type Rules = { channels_max: number; attempts: number; keep_days: number; stale_hours: number };

export type EndpointChoice = { id: number; name: string; host: string; active: boolean };

export type Overview = {
  channels: Channel[];
  kinds: KindChoice[];
  rules: Rules;
  group: { linked: boolean; title: string | null };
  mail: { ready: boolean; problem: string | null };
  webhooks: { enabled: boolean; endpoints: EndpointChoice[] };
  utc_offset: string;
};

export type Checked = { ok: boolean; error: string | null };

export type Draft = {
  type: ChannelType;
  name: string;
  url: string;
  email: string;
  endpoint: number | null;
  kinds: string[];
  quiet: Quiet | null;
};

export type Tone = 'ok' | 'bad' | 'muted';

type When = (iso: string) => string;

export const TYPES: ChannelType[] = ['discord', 'slack', 'email', 'webhook'];

export const TYPE_TITLES: Record<ChannelType, string> = {
  discord: 'Discord',
  slack: 'Slack',
  email: 'Почта',
  webhook: 'Вебхук',
};

export const QUIET_DEFAULT: Quiet = { from: 23, to: 8 };

export const HOURS: number[] = Array.from({ length: 24 }, (_, h) => h);

export function hour(h: number): string {
  return `${String(h).padStart(2, '0')}:00`;
}

export function groups(kinds: KindChoice[]): Array<{ title: string; items: KindChoice[] }> {
  const out: Array<{ title: string; items: KindChoice[] }> = [];
  for (const kind of kinds) {
    const found = out.find((g) => g.title === kind.group);
    if (found) {
      found.items.push(kind);
    } else {
      out.push({ title: kind.group, items: [kind] });
    }
  }
  return out;
}

export function criticalKinds(kinds: KindChoice[]): string[] {
  return kinds.filter((k) => k.critical).map((k) => k.kind);
}

export function kindsLine(chosen: string[], kinds: KindChoice[]): string {
  if (kinds.length > 0 && kinds.every((k) => chosen.includes(k.kind))) {
    return 'Все уведомления';
  }
  return kinds
    .filter((k) => chosen.includes(k.kind))
    .map((k) => k.topic)
    .join(', ');
}

export function quietLine(quiet: Quiet | null): string {
  return quiet ? `Тихие часы ${hour(quiet.from)}–${hour(quiet.to)}` : 'Без тихих часов';
}

export function quietNote(quiet: Quiet, offset: string): string {
  return `В тихие часы приходят только уведомления с пометкой «и в тихие часы». Остальное панель придержит и пришлёт одним сообщением в ${hour(quiet.to)}. Время — по часам панели, UTC${offset}.`;
}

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

export function stateLine(channel: Channel, when: When): { text: string; tone: Tone } {
  if (!channel.active) {
    return { text: 'Выключен: уведомления сюда не отправляются', tone: 'muted' };
  }
  const held = channel.held > 0 ? ` · до конца тихих часов ${plural(channel.held, 'ждёт', 'ждут', 'ждут')} ${channel.held}` : '';
  if (channel.problem) {
    return { text: `${channel.problem.charAt(0).toUpperCase()}${channel.problem.slice(1)}${held}`, tone: 'bad' };
  }
  if (channel.failures > 0 && channel.last_error) {
    const waiting = channel.pending - channel.held;
    const queue = waiting > 0 ? `. Ждут повтора: ${waiting}` : '';
    return { text: `Не доставляется: ${channel.last_error}${queue}${held}`, tone: 'bad' };
  }
  if (channel.last_ok_at) {
    const sent = channel.type === 'email' ? 'письмо ушло' : 'последнее сообщение';
    return { text: `Работает · ${sent} ${when(channel.last_ok_at)}${held}`, tone: 'muted' };
  }
  return { text: `Включён · сообщений ещё не было${held}`, tone: 'muted' };
}

export function checkedText(checked: Checked): string {
  return checked.ok ? 'Пробное сообщение отправлено — проверьте канал' : `Проверка не прошла: ${checked.error ?? 'ошибка'}`;
}

export function blank(kinds: KindChoice[], type: ChannelType = 'discord'): Draft {
  return { type, name: '', url: '', email: '', endpoint: null, kinds: criticalKinds(kinds), quiet: null };
}

export function fromChannel(channel: Channel): Draft {
  return {
    type: channel.type,
    name: channel.name,
    url: '',
    email: channel.email ?? '',
    endpoint: channel.endpoint_id,
    kinds: channel.kinds,
    quiet: channel.quiet,
  };
}

export function requestBody(draft: Draft): Record<string, unknown> {
  const body: Record<string, unknown> = { type: draft.type, name: draft.name.trim(), kinds: draft.kinds, quiet: draft.quiet };
  if (draft.type === 'discord' || draft.type === 'slack') {
    const url = draft.url.trim();
    if (url) {
      body.url = url;
    }
  } else if (draft.type === 'email') {
    body.email = draft.email.trim();
  } else {
    body.endpoint_id = draft.endpoint;
  }
  return body;
}

export function urlPlaceholder(type: ChannelType): string {
  return type === 'slack' ? 'https://hooks.slack.com/services/…' : 'https://discord.com/api/webhooks/…';
}

export function howTo(type: ChannelType): string {
  if (type === 'slack') {
    return 'В Slack: создайте приложение на api.slack.com/apps, включите Incoming Webhooks, нажмите «Add New Webhook to Workspace», выберите канал и скопируйте Webhook URL. Адрес хранится зашифрованным, дальше в панели виден только его конец.';
  }
  return 'В Discord: настройки канала → «Интеграции» → «Вебхуки» → «Новый вебхук» → «Копировать URL». Адрес хранится зашифрованным, дальше в панели виден только его конец.';
}
