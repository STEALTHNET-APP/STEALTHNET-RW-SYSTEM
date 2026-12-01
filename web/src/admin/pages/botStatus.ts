import { NBSP, plural, timeHM } from '../../lib/format';

export type Problem = 'bad_token' | 'unreachable' | 'conflict' | 'duplicate' | 'webhook' | 'telegram' | 'internal';

export type BotStatus =
  | { state: 'off' }
  | { state: 'no_token' }
  | { state: 'starting' }
  | { state: 'running'; username: string | null; since: string; last_ok_at: string }
  | { state: 'failed'; problem: Problem; detail: string | null; at: string; retry_at: string | null };

export type Tone = 'ok' | 'quiet' | 'bad' | 'warn';

export type Shown = {
  head: string;
  tone: Tone;
  meta?: string;
  hint?: string;
  retry?: boolean;
  takeOver?: boolean;
  link?: string;
};

export function contact(iso: string): string {
  const seconds = Math.max(0, Math.round((Date.now() - Date.parse(iso)) / 1000));
  if (seconds < 5) {
    return 'только что';
  }
  if (seconds < 60) {
    return `${seconds}${NBSP}${plural(seconds, 'секунду', 'секунды', 'секунд')} назад`;
  }
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) {
    return `${minutes}${NBSP}${plural(minutes, 'минуту', 'минуты', 'минут')} назад`;
  }
  return `в ${timeHM(iso)}`;
}

function retryText(retryAt: string | null): string {
  return retryAt ? `Повторим сами в ${timeHM(retryAt)}` : 'Повторим сами';
}

export function describe(status: BotStatus): Shown {
  switch (status.state) {
    case 'running':
      return {
        head: 'Работает',
        tone: 'ok',
        meta: [status.username ? `@${status.username}` : null, `на связи ${contact(status.last_ok_at)}`].filter(Boolean).join(' · '),
        link: status.username ? `https://t.me/${status.username}` : undefined,
      };
    case 'starting':
      return { head: 'Подключаемся к Telegram…', tone: 'quiet' };
    case 'no_token':
      return { head: 'Не запущен: нужен токен', tone: 'quiet', hint: 'Вставьте токен ниже: бот запустится сразу после сохранения' };
    case 'off':
      return {
        head: 'Выключен на этом сервере',
        tone: 'quiet',
        hint: 'В файле .env стоит SN_RUN_BOT=false: бот здесь не запускается. Если так не задумано, уберите эту строку и перезапустите систему',
      };
    case 'failed':
      switch (status.problem) {
        case 'bad_token':
          return {
            head: 'Telegram не принял токен',
            tone: 'bad',
            hint: 'Скопируйте токен в @BotFather заново и замените его ниже. Пока токен прежний, проверяем раз в 10 минут',
          };
        case 'unreachable':
          return {
            head: 'Нет связи с Telegram',
            tone: 'bad',
            hint: `Сервер не достучался до api.telegram.org. ${retryText(status.retry_at)}. Если это надолго, проверьте интернет на сервере: у некоторых хостингов Telegram закрыт`,
            retry: true,
          };
        case 'conflict':
          return {
            head: 'Этот бот уже работает в другой программе',
            tone: 'bad',
            hint: 'Telegram отдаёт сообщения только одной программе. Остановите старого бота или выпустите в @BotFather новый токен и замените его ниже',
            retry: true,
          };
        case 'duplicate':
          return {
            head: 'Бот уже запущен в другом процессе панели',
            tone: 'warn',
            hint: 'Обновления обрабатывает один процесс. Этот ждёт и подхватит бота, если тот остановится. Если так не задумано, оставьте SN_RUN_BOT=true только в одном процессе',
            retry: true,
          };
        case 'webhook':
          return {
            head: status.detail ? `Бот подключён к другому сайту: ${status.detail}` : 'Бот подключён к другому сайту',
            tone: 'warn',
            hint: 'Скорее всего, там работает старый бот. Если забрать бота сюда, тот перестанет получать сообщения',
            takeOver: true,
          };
        case 'telegram':
          return {
            head: 'Telegram ответил ошибкой',
            tone: 'bad',
            hint: [status.detail ? `«${status.detail}».` : null, `${retryText(status.retry_at)}.`].filter(Boolean).join(' '),
            retry: true,
          };
        case 'internal':
          return {
            head: 'Бот остановился из-за внутренней ошибки',
            tone: 'bad',
            hint: `${retryText(status.retry_at)}.`,
            retry: true,
          };
      }
  }
}

export function describeExtra(status: BotStatus, enabled: boolean): Shown {
  if (!enabled) {
    return { head: 'Выключен', tone: 'quiet', hint: 'Не отвечает клиентам и не получает оплаты. Клиенты и их подписки остаются в панели' };
  }
  const shown = describe(status);
  if (status.state === 'off') {
    return { ...shown, hint: 'В файле .env стоит SN_RUN_BOT=false: боты на этом сервере не запускаются' };
  }
  if (status.state === 'failed' && status.problem === 'bad_token') {
    return { ...shown, hint: 'Возможно, токен отозвали в @BotFather. Удалите бота и добавьте его заново с новым токеном' };
  }
  if (status.state === 'failed' && status.problem === 'conflict') {
    return { ...shown, hint: 'Telegram отдаёт сообщения только одной программе. Остановите бота там или выпустите в @BotFather новый токен и добавьте бота заново' };
  }
  return { ...shown, retry: false };
}
