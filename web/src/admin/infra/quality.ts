import { count, groupDigits, NBSP, plural } from '../../lib/format';

export type Metric = 'speed' | 'stuck' | 'loss' | 'delay';
export type Metrics = Record<Metric, number | null>;
export type Worse = { level: 'bad' | 'warn'; reason: Metric };
export type Cell = { people: number; now: Metrics; usual: Metrics | null; worse: Worse[] };
export type Operator = { key: string; name: string; kind: 'mobile' | 'home' | 'relay' | 'other'; merged: number };
export type QualityServer = { id: number; name: string; node: string | null; state: 'ok' | 'lost' | 'soon'; cells: Array<Cell | null> };
export type Why = 'agent' | 'ports' | 'kernel';
export type Skipped = { id: number; name: string; why: Why };
export type Span = 'hours' | 'day' | 'week';

export type QualityView = {
  on: boolean;
  now: string;
  ready: boolean;
  problem: string | null;
  operators: Operator[];
  servers: QualityServer[];
  skipped: Skipped[];
};

export type HourSeries = { from: string; step: number } & Record<Metric, Array<number | null>>;

export type Place = { server: QualityServer; operator: Operator; index: number; cell: Cell };

export const SPANS: Array<{ key: Span; label: string; column: string; chart: string }> = [
  { key: 'hours', label: '3 часа', column: 'за 3 часа', chart: 'за сутки' },
  { key: 'day', label: 'Сутки', column: 'за сутки', chart: 'за сутки' },
  { key: 'week', label: 'Неделя', column: 'за неделю', chart: 'за неделю' },
];

export const METRICS: Array<{ key: Metric; label: string; row: string; chart: string }> = [
  { key: 'speed', label: 'Скорость', row: 'Скорость', chart: 'Скорость' },
  { key: 'stuck', label: 'Замирания', row: 'Замирает подключений', chart: 'Замирает подключений' },
  { key: 'loss', label: 'Потери', row: 'Потери', chart: 'Потери пакетов' },
  { key: 'delay', label: 'Задержка', row: 'Задержка', chart: 'Задержка' },
];

const JOIN = '\u2060';

export function shortNumber(value: number): string {
  if (value >= 9.95) {
    return groupDigits(Math.round(value));
  }
  const rounded = value > 0 ? Math.max(0.1, Math.round(value * 10) / 10) : 0;
  return rounded.toFixed(1).replace(/\.0$/, '').replace('.', ',');
}

export function metricText(metric: Metric, value: number | null): string {
  if (value === null) {
    return '—';
  }
  switch (metric) {
    case 'speed':
      return `${shortNumber(value)}${NBSP}Мбит/с`;
    case 'delay':
      return `${groupDigits(Math.round(value))}${NBSP}мс`;
    default:
      return `${shortNumber(value)}${NBSP}%`;
  }
}

export function axisText(metric: Metric, value: number): string {
  return metric === 'stuck' || metric === 'loss' ? metricText(metric, value) : shortNumber(value);
}

export function kindText(operator: Operator): string {
  switch (operator.kind) {
    case 'mobile':
      return 'мобильный';
    case 'home':
      return 'домашний';
    case 'relay':
      return 'адреса серверов';
    default:
      return operator.merged > 0 ? `ещё ${count(operator.merged, 'оператор', 'оператора', 'операторов')}` : 'прочие сети';
  }
}

export function titleOf(operator: Operator, server: { name: string }): string {
  return `${operator.kind === 'other' ? 'Остальные операторы' : operator.name} на ${server.name}`;
}

export function noteOf(cell: Cell): string | null {
  const first = cell.worse[0];
  if (!first) {
    return null;
  }
  const value = cell.now[first.reason];
  switch (first.reason) {
    case 'stuck':
      return `замирает ${metricText('stuck', value)}`;
    case 'speed':
      return `обычно ${shortNumber(cell.usual?.speed ?? 0)}`;
    case 'loss':
      return `потери ${metricText('loss', value)}`;
    default:
      return `задержка ${metricText('delay', value)}`;
  }
}

export function placeText({ cell }: Place): string {
  const first = cell.worse[0];
  if (!first) {
    return '';
  }
  const now = cell.now[first.reason];
  const usual = cell.usual?.[first.reason] ?? null;
  switch (first.reason) {
    case 'stuck':
      return `замирает ${metricText('stuck', now)} подключений, обычно ${usual === null || usual < 1 ? 'почти ни одного' : metricText('stuck', usual)}`;
    case 'speed':
      return `${metricText('speed', now)}, обычно ${shortNumber(usual ?? 0)}`;
    case 'loss':
      return `теряется ${metricText('loss', now)} пакетов, обычно ${metricText('loss', usual)}`;
    default:
      return `задержка ${metricText('delay', now)}, обычно ${metricText('delay', usual)}`;
  }
}

export function worsePlaces(view: QualityView): Place[] {
  const places: Place[] = [];
  for (const server of view.servers) {
    server.cells.forEach((cell, index) => {
      const operator = view.operators[index];
      if (cell && operator && cell.worse.length) {
        places.push({ server, operator, index, cell });
      }
    });
  }
  const rank = (place: Place) => (place.cell.worse[0]?.level === 'bad' ? 0 : 1);
  return places.sort((a, b) => rank(a) - rank(b) || b.cell.people - a.cell.people);
}

export function headline(view: QualityView | null): string {
  if (!view) {
    return 'Загружаем замеры…';
  }
  const places = worsePlaces(view).length;
  if (places > 0) {
    return `Хуже обычного ${places === 1 ? 'в одном месте' : `в${NBSP}${count(places, 'месте', 'местах', 'местах')}`}`;
  }
  const cells = view.servers.flatMap((server) => server.cells).filter((cell) => cell !== null);
  if (cells.some((cell) => cell.usual)) {
    return 'Везде как обычно';
  }
  if (cells.length > 0) {
    return 'Замеры идут. Сравнение с обычным уровнем появится через два дня';
  }
  return view.servers.length > 0 ? 'Ждём первых замеров: они придут в течение десяти минут' : 'Замеров пока нет';
}

function timesText(ratio: number): string {
  if (ratio < 2.5) {
    return 'примерно вдвое';
  }
  const times = Math.round(ratio);
  return `в${NBSP}${count(times, 'раз', 'раза', 'раз')}`;
}

function reasonText(cell: Cell, operator: Operator): string {
  const first = cell.worse[0];
  switch (first?.reason) {
    case 'stuck':
      return `Подключения замирают после первых 12–${JOIN}24${NBSP}КБ: похоже на фильтрацию${operator.kind === 'relay' ? '' : ' у оператора'}.`;
    case 'speed':
      return `Скорость упала ${timesText((cell.usual?.speed ?? 0) / Math.max(0.01, cell.now.speed ?? 0))}.`;
    case 'loss':
      return 'Теряется заметно больше пакетов, чем обычно.';
    case 'delay':
      return 'Задержка заметно выше обычной.';
    default:
      return '';
  }
}

function elsewhereText(operator: Operator, usual: boolean): string {
  const [name, works] = operator.kind === 'other' ? ['остальные операторы', 'работают'] : operator.kind === 'relay' ? ['мосты и CDN', 'работают'] : [operator.name, 'работает'];
  return usual ? `На других серверах ${name} ${works} как обычно.` : `На других серверах ${name} тоже ${works} хуже: похоже, дело не в сервере.`;
}

function whereText(view: QualityView, server: QualityServer, index: number): string {
  const operator = view.operators[index];
  if (!operator) {
    return '';
  }
  const known = (cell: Cell | null | undefined): cell is Cell => Boolean(cell?.usual);
  const same = view.servers.filter((s) => s.id !== server.id).map((s) => s.cells[index]).filter(known);
  const beside = server.cells.filter((cell, i): cell is Cell => i !== index && known(cell));
  const bad = (cells: Cell[]) => cells.filter((cell) => cell.worse.length).length;
  const everywhere = same.length > 0 && bad(same) * 2 >= same.length;
  const allHere = beside.length > 1 && bad(beside) * 2 >= beside.length;
  if (everywhere && allHere) {
    return 'Хуже и у других операторов, и на других серверах: неполадка шире одного сервера.';
  }
  if (allHere) {
    return `На ${server.name} хуже и у других операторов: похоже, дело в самом сервере или его хостере.`;
  }
  if (everywhere) {
    return elsewhereText(operator, false);
  }
  return same.length > 0 && bad(same) === 0 ? elsewhereText(operator, true) : '';
}

export function explain(view: QualityView, server: QualityServer, index: number): string {
  const cell = server.cells[index];
  const operator = view.operators[index];
  if (!cell || !operator) {
    return '';
  }
  if (!cell.usual) {
    return 'Сравнить пока не с чем: обычный уровень станет известен после двух дней замеров.';
  }
  if (cell.worse.length === 0) {
    return 'Всё как обычно.';
  }
  return [reasonText(cell, operator), whereText(view, server, index)].filter(Boolean).join(' ');
}

export function cellLabel(server: QualityServer, operator: Operator, cell: Cell): string {
  const note = noteOf(cell);
  const speed = cell.now.speed === null ? 'скорость не измерена' : metricText('speed', cell.now.speed);
  return `${titleOf(operator, server)}: ${speed}${note ? `, ${note}, хуже обычного` : ''}`;
}

export function skippedText(why: Why, many: boolean): string {
  switch (why) {
    case 'agent':
      return many ? 'Обновите агент на серверах' : 'Обновите агент на сервере';
    case 'ports':
      return 'Укажите порты, к которым подключаются клиенты';
    default:
      return many ? 'Ядро Linux не показывает подключения на серверах' : 'Ядро Linux не показывает подключения на сервере';
  }
}

export function skippedGroups(skipped: Skipped[]): Array<{ why: Why; servers: Skipped[] }> {
  const order: Why[] = ['agent', 'ports', 'kernel'];
  return order.map((why) => ({ why, servers: skipped.filter((s) => s.why === why) })).filter((group) => group.servers.length > 0);
}

export function peopleText(people: number): string {
  return `до${NBSP}${groupDigits(people)}`;
}

export const PORTS_MOST = 16;

export function portsFrom(raw: string): number[] | string {
  const parts = raw.split(/[\s,;]+/).filter(Boolean);
  const ports = parts.map((part) => (/^\d{1,5}$/.test(part) ? Number(part) : NaN));
  if (ports.some((port) => !(port >= 1 && port <= 65_535))) {
    return 'Порты: числа от 1 до 65535 через запятую';
  }
  const unique = [...new Set(ports)].sort((a, b) => a - b);
  return unique.length > PORTS_MOST ? `Портов может быть не больше ${PORTS_MOST}, а ${plural(unique.length, 'указан', 'указано', 'указано')} ${unique.length}` : unique;
}
