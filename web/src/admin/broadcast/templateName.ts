const ENTITIES: Record<string, string> = { amp: '&', lt: '<', gt: '>', quot: '"', nbsp: ' ' };

export function cleanName(raw: string): string {
  return raw.trim().replace(/\s+/g, ' ');
}

export function suggestName(text: string, subject: string | null, limit: number): string {
  const line = text
    .replace(/<[^>]*>/g, '')
    .replace(/&(amp|lt|gt|quot|nbsp);/g, (_, name: string) => ENTITIES[name] ?? ' ')
    .split('\n')
    .map((part) => part.trim())
    .find(Boolean);
  const sentence = line?.split(/(?<=[.!?…:;])\s/)[0]?.replace(/[.:;]$/, '');
  const flat = cleanName(subject?.trim() || sentence || '');
  const max = Math.min(limit, 60);
  if (flat.length <= max) {
    return flat;
  }
  const cut = flat.slice(0, max);
  const space = cut.lastIndexOf(' ');
  return (space > max / 2 ? cut.slice(0, space) : cut).replace(/[\s,.:;—-]+$/, '');
}
