export type MediaKind = 'photo' | 'video';

export type MediaLimits = { image_bytes: number; video_bytes: number };

type Picked = { type: string; name: string; size: number };

export const ACCEPT_PHOTO = 'image/png,image/jpeg';
export const ACCEPT_ANY = `${ACCEPT_PHOTO},video/mp4`;

export function kindOf(file: Pick<Picked, 'type' | 'name'>): MediaKind | 'mov' | null {
  if (file.type === 'image/png' || file.type === 'image/jpeg') {
    return 'photo';
  }
  if (file.type === 'video/mp4') {
    return 'video';
  }
  if (file.type === 'video/quicktime' || /\.mov$/i.test(file.name)) {
    return 'mov';
  }
  return null;
}

export function wholeMb(bytes: number): string {
  return `${Math.round(bytes / 1_000_000)} МБ`;
}

export type DiskLimits = { ready: boolean; max: number; hint: string | null };

export function bigOnDisk(file: Pick<Picked, 'size' | 'type' | 'name'>, limits: MediaLimits, site: boolean, disk?: DiskLimits): boolean {
  return site && kindOf(file) === 'video' && file.size > limits.video_bytes && disk?.ready === true && file.size <= disk.max;
}

export function fileProblem(file: Picked, limits: MediaLimits, bot: boolean, site = false, disk?: DiskLimits): string | null {
  const kind = kindOf(file);
  if (kind === 'mov') {
    return site
      ? 'Это ролик MOV, а на сайте видео показывается из MP4. Сохраните ролик в MP4 и загрузите снова'
      : 'Это ролик MOV, а видео с проигрывателем Telegram показывает из MP4. Сохраните ролик в MP4 и загрузите снова';
  }
  if (kind === null || (kind === 'video' && !bot)) {
    return bot ? 'Нужна картинка JPEG или PNG или видео MP4' : 'В письмо можно приложить только картинку JPEG или PNG: видео уходит только в Telegram';
  }
  if (kind === 'photo' && file.size > limits.image_bytes) {
    return `Картинка больше ${wholeMb(limits.image_bytes)}: Telegram не примет её как фото`;
  }
  if (kind === 'video' && file.size > limits.video_bytes && site) {
    if (disk?.ready && file.size > disk.max) {
      return `Ролик больше ${Math.round(disk.max / 2 ** 30)} ГБ: сожмите его и загрузите снова`;
    }
    if (disk?.ready) {
      return null;
    }
    return disk?.hint ?? `Видео больше ${wholeMb(limits.video_bytes)}: сожмите ролик и загрузите снова`;
  }
  if (kind === 'video' && file.size > limits.video_bytes) {
    const onSite = disk?.ready ? ' Ролик до 2 ГБ с компьютера можно показать в рассылке «Только на сайте»' : '';
    return `Видео больше ${wholeMb(limits.video_bytes)}: файлом бот столько не отправит. Нажмите «Видео через Telegram» и пришлите ролик боту, так можно до 2 ГБ.${onSite}`;
  }
  return null;
}

export function clock(seconds: number | null): string {
  const total = Math.max(0, Math.round(seconds ?? 0));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const rest = (total % 60).toString().padStart(2, '0');
  return hours > 0 ? `${hours}:${minutes.toString().padStart(2, '0')}:${rest}` : `${minutes}:${rest}`;
}

function tenths(value: number): string {
  const fixed = value.toFixed(1);
  return (fixed.endsWith('.0') ? fixed.slice(0, -2) : fixed).replace('.', ',');
}

export function fileSize(bytes: number): string {
  if (bytes < 1_000_000) {
    return `${Math.max(1, Math.round(bytes / 1000))} КБ`;
  }
  return bytes < 1_000_000_000 ? `${tenths(bytes / 1_000_000)} МБ` : `${tenths(bytes / 1_000_000_000)} ГБ`;
}
