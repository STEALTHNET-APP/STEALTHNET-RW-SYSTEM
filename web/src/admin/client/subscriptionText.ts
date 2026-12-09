import type { AgentFlag, AppLink, PasswordsChanged, RemovedDevice } from './types';

const AGENT_MARKS: Record<AgentFlag, string> = {
  script: 'похоже на скрипт',
  preview: 'предпросмотр в мессенджере',
  empty: 'приложение не назвалось',
};

export function agentMark(flag: AgentFlag | null | undefined): string | null {
  return flag ? AGENT_MARKS[flag] : null;
}

const REMOVED_BY: Record<RemovedDevice['by'], string> = {
  client: 'отключено клиентом',
  admin: 'отключено администратором',
  panel: 'отключено панелью',
  remnawave: 'удалено в Remnawave',
};

export function removedBy(device: Pick<RemovedDevice, 'by' | 'admin'>): string {
  const text = REMOVED_BY[device.by];
  return device.by === 'admin' && device.admin ? `${text} ${device.admin}` : text;
}

export function appLinkName(links: AppLink[], index: number): string {
  const link = links[index];
  if (!link) {
    return '';
  }
  return links.filter((other) => other.name === link.name).length > 1 ? `${link.name} · ${link.platforms.join(', ')}` : link.name;
}

export const PASSWORDS_HEAD = 'Пароли подключения сменятся, ссылка и устройства останутся.';

export const PASSWORDS_NOTE =
  'Подключения прервутся: приложения клиента заработают снова, когда обновят подписку. Конфиги, скопированные мимо подписки, перестанут работать.';

export function passwordsDone(result: PasswordsChanged): { head: string; tail: string } {
  return {
    head: 'Пароли подключения сменились,',
    tail: result.connections_dropped
      ? ' приложения клиента получат новые, когда обновят подписку'
      : ' но Remnawave не прервала подключения: они продержатся до переподключения',
  };
}
