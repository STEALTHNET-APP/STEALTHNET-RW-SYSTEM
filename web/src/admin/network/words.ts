import { count, dateLong, money } from '../../lib/format';
import { personTitle } from '../client/referralModel';
import type { NetNode, NetState } from './layout';

export const STATES: Array<[NetState, string]> = [
  ['active', 'Подписка действует'],
  ['ended', 'Закончилась'],
  ['empty', 'Нет подписки'],
  ['blocked', 'Клиент заблокирован'],
];

const STATE_WORD: Record<NetState, string> = {
  active: 'действует',
  ended: 'закончилась',
  empty: 'нет',
  blocked: 'клиент заблокирован',
};

const NAME_MAX = 20;

export const friends = (n: number) => count(n, 'друг', 'друга', 'друзей');

export function shortName(node: NetNode): string {
  const name = personTitle(node);
  return name.length > NAME_MAX ? `${name.slice(0, NAME_MAX - 1).trimEnd()}…` : name;
}

export function stateWord(node: NetNode): string {
  return node.deleted ? 'клиент удалён' : STATE_WORD[node.state];
}

export function tipLines(node: NetNode): string[] {
  const lines = [node.invited > 0 ? friends(node.invited) : 'друзей пока нет'];
  if (node.earned) {
    lines.push(`заработано ${money(node.earned)}`);
  }
  lines.push(node.deleted || node.state === 'blocked' ? stateWord(node) : `подписка: ${stateWord(node)}`);
  return lines;
}

export function branchText(branch: { people: number; more: boolean }): string {
  const people = count(branch.people, 'человек', 'человека', 'человек');
  return branch.more ? `больше ${people}` : people;
}

export function joinedText(node: NetNode): string {
  return dateLong(node.joined_at);
}
