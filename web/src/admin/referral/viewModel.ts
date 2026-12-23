export type InvitedView = 'none' | 'summary' | 'list';
export type Reveal = { title: string; on: boolean };
export type GeneralView = { general: InvitedView; personal_count: number; reveals: Reveal[] };
export type PersonalView = { personal: InvitedView | null; general: InvitedView; reveals: Reveal[] };

export const VIEWS: Array<{ key: InvitedView; title: string; short: string; text: string }> = [
  { key: 'none', title: 'Ничего нового', short: 'ничего нового', text: 'Только число приглашённых и заработок, как раньше' },
  { key: 'summary', title: 'Сводку', short: 'сводка', text: 'Сколько приглашённых оплатили и пользуются, конверсия в оплату' },
  { key: 'list', title: 'Сводку и список', short: 'сводка и список', text: 'Ещё и каждый приглашённый: случайный номер, месяц регистрации, статус подписки, число оплат, начисленный бонус. Список открывается от 5 приглашённых' },
];

export const PRIVACY = 'Почты, Telegram и номера клиента в списке нет. Имя видно, только если приглашённый сам его указал.';

export function viewShort(view: InvitedView): string {
  return VIEWS.find((item) => item.key === view)?.short ?? view;
}

export function rowText(view: PersonalView): { title: string; note: string } {
  const title = viewShort(view.personal ?? view.general);
  return {
    title: title.charAt(0).toUpperCase() + title.slice(1),
    note: view.personal === null ? 'как у всех' : `лично, у остальных ${viewShort(view.general)}`,
  };
}

function quoted(titles: string[]): string {
  return titles.map((title) => `«${title}»`).join(', ');
}

export function revealText(reveals: Reveal[]): string | null {
  const on = reveals.filter((item) => item.on).map((item) => item.title);
  const off = reveals.filter((item) => !item.on).map((item) => item.title);
  const parts = [
    on.length ? `В сообщениях бота ${quoted(on)} есть {referral}: пригласивший видит там ник, почту или имя друга.` : null,
    off.length ? `В тексте ${quoted(off)} есть {referral}: сообщение сейчас выключено, а если его включить, пригласивший увидит ник, почту или имя друга.` : null,
  ].filter(Boolean);
  return parts.length ? parts.join(' ') : null;
}

export function personalText(count: number): string {
  return count > 0 ? `Отдельному клиенту можно открыть больше или меньше в его карточке. Своя настройка сейчас у клиентов: ${count}.` : 'Отдельному клиенту можно открыть больше или меньше в его карточке.';
}
