function hostOk(name: string): boolean {
  const labels = name.split('.');
  const last = labels[labels.length - 1] ?? '';
  return (
    name.length <= 253 &&
    labels.length >= 2 &&
    labels.every((label) => label.length > 0 && label.length <= 63 && !label.startsWith('-') && !label.endsWith('-') && /^[a-z0-9-]+$/.test(label)) &&
    /[a-z]/.test(last)
  );
}

function segmentOk(segment: string): boolean {
  return segment !== '' && segment !== '.' && segment !== '..' && /^[A-Za-z0-9._~-]+$/.test(segment);
}

export function parseDomain(raw: string): { value: string | null; problem: string | null } {
  const value = raw.trim();
  if (!value) {
    return { value: null, problem: null };
  }
  const lower = value.toLowerCase();
  let rest = value;
  if (lower.startsWith('https://')) {
    rest = value.slice('https://'.length);
  } else if (lower.startsWith('http://')) {
    return { value: null, problem: 'Remnawave отдаёт подписку только по https: укажите домен без http://' };
  } else if (value.includes('://')) {
    return { value: null, problem: 'Укажите домен, например sub2.example.com' };
  }
  rest = rest.replace(/\/+$/, '');
  if ([...rest].length > 200) {
    return { value: null, problem: 'Адрес длиннее 200 символов' };
  }
  const slash = rest.indexOf('/');
  const host = slash < 0 ? rest : rest.slice(0, slash);
  const path = slash < 0 ? null : rest.slice(slash + 1);
  const colon = host.lastIndexOf(':');
  const name = (colon < 0 ? host : host.slice(0, colon)).toLowerCase();
  const port = colon < 0 ? null : host.slice(colon + 1);
  if (!hostOk(name)) {
    return { value: null, problem: 'Укажите домен, например sub2.example.com: латинские буквы, цифры, точки и дефисы' };
  }
  if (port !== null && (!/^\d+$/.test(port) || Number(port) < 1 || Number(port) > 65535)) {
    return { value: null, problem: 'Порт после двоеточия — число от 1 до 65535' };
  }
  if (path !== null && !path.split('/').every(segmentOk)) {
    return { value: null, problem: 'В пути после домена допустимы только латинские буквы, цифры и знаки - . _ ~' };
  }
  return { value: `${name}${port !== null ? `:${Number(port)}` : ''}${path !== null ? `/${path}` : ''}`, problem: null };
}
