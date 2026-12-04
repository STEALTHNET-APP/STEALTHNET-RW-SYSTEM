import { unclosedTag } from './telegram';

export type Var = { name: string; hint: string; always: boolean };

const NAME = /^[a-z0-9_]{1,32}$/;

export function textLength(value: string): number {
  return [...value.trim()].length;
}

function braces(value: string): string[] {
  const found: string[] = [];
  const pattern = /\{([^{}\s]{1,32})\}/g;
  let match = pattern.exec(value);
  while (match) {
    found.push(match[1] ?? '');
    match = pattern.exec(value);
  }
  return found;
}

export function problemOf(value: string, vars: Var[], max: number, oneLine: boolean, required: string[] = []): string | null {
  const trimmed = value.trim();
  if (!trimmed) {
    return null;
  }
  if (oneLine && trimmed.includes('\n')) {
    return 'нужна одна строка без переносов';
  }
  if ([...trimmed].length > max) {
    return `длиннее ${max} символов`;
  }
  for (const name of braces(trimmed)) {
    if (vars.some((v) => v.name === name)) {
      continue;
    }
    const allowed = [...new Set(vars.map((v) => `{${v.name}}`))].join(', ');
    const start = NAME.test(name) ? `подстановки {${name}} в этом письме нет` : `подстановка {${name}} записана неверно`;
    return allowed ? `${start}, можно: ${allowed}` : start;
  }
  if (!oneLine) {
    const tag = unclosedTag(trimmed);
    if (tag) {
      return tag;
    }
  }
  const used = braces(trimmed);
  for (const name of required) {
    if (!used.includes(name)) {
      const hint = vars.find((v) => v.name === name)?.hint ?? 'значение';
      return `нужна подстановка {${name}}: без неё клиент не увидит ${hint}`;
    }
  }
  return null;
}

export function rowsOf(value: string, least: number): number {
  return Math.min(12, Math.max(least, value.split('\n').length + (value.length > 90 ? 1 : 0)));
}

export function Chips({ vars, onInsert, disabled }: { vars: Var[]; onInsert: (name: string) => void; disabled: boolean }) {
  if (!vars.length) {
    return null;
  }
  return (
    <span className="bt-vars ml-chips" aria-label="Подстановки">
      {vars.map((v) => (
        <button key={v.name} type="button" className="bt-chip hov" title={v.always ? v.hint : `${v.hint}, бывает не всегда`} onClick={() => onInsert(v.name)} disabled={disabled}>
          {`{${v.name}}`}
          <span className="bt-chip-hint">{v.always ? v.hint : `${v.hint}, не всегда`}</span>
        </button>
      ))}
    </span>
  );
}
