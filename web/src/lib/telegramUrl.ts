export function telegramWeb(url: string): string {
  const found = /^tg:\/\/resolve\/?\?(.+)$/i.exec(url);
  const params = new URLSearchParams(found?.[1] ?? '');
  const name = params.get('domain') ?? '';
  if (!/^[A-Za-z0-9_]{4,64}$/.test(name)) {
    return url;
  }
  params.delete('domain');
  const rest = params.toString();
  return `https://t.me/${name}${rest ? `?${rest}` : ''}`;
}
