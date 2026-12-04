export type Reply = { title: string; text: string };

export type RepliesView = {
  items: Reply[];
  builtin: boolean;
  version: number;
  limits: { count: number; title: number; text: number };
};

export const REPLIES = '/api/admin/support/replies';

export function insertReply(current: string, snippet: string, start: number, end: number, limit: number): { value: string; caret: number } {
  const from = Math.max(0, Math.min(start, current.length));
  const to = Math.max(from, Math.min(end, current.length));
  const before = current.slice(0, from);
  const after = current.slice(to);
  const lead = before !== '' && !/\s$/.test(before) ? ' ' : '';
  const tail = after !== '' && !/^\s/.test(after) ? ' ' : '';
  const room = Math.max(0, limit - before.length - after.length - lead.length - tail.length);
  const piece = lead + snippet.slice(0, room) + tail;
  return { value: before + piece + after, caret: before.length + piece.length - tail.length };
}
