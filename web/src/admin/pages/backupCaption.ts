export const CAPTION_VARS: Array<[string, string]> = [
  ['brand', 'название'],
  ['date', 'дата и время'],
  ['kind', 'как сделана'],
  ['size', 'размер файла'],
  ['counts', 'клиенты, подписки, оплаты'],
  ['clients', 'клиенты'],
  ['subscriptions', 'действующие подписки'],
  ['payments', 'оплаты'],
  ['panel_version', 'версия панели'],
  ['remnawave_version', 'версия Remnawave'],
  ['postgres', 'версия PostgreSQL'],
  ['disk', 'место на диске'],
  ['disk_used', 'занято на диске'],
  ['disk_total', 'размер диска'],
  ['disk_percent', 'занято в процентах'],
  ['sha256', 'контрольная сумма'],
  ['encryption', 'шифрование'],
];

const VAR = /\{([a-z0-9_]{1,32})\}/g;

function escapeHtml(value: string): string {
  return value.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
}

export function fillCaption(template: string, samples: Record<string, string>): string {
  return template.replace(VAR, (whole, name: string) => {
    const value = samples[name];
    return value === undefined ? whole : escapeHtml(value);
  });
}

export function unknownCaptionVar(template: string): string | null {
  for (const match of template.matchAll(VAR)) {
    if (!CAPTION_VARS.some(([name]) => name === match[1])) {
      return `Подстановки ${match[0]} нет`;
    }
  }
  return null;
}
