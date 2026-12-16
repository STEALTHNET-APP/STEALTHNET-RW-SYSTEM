export type HomeNote = { note: string };

export function homeNoteOf(state: unknown): string | null {
  const note = typeof state === 'object' && state !== null ? (state as { note?: unknown }).note : null;
  return typeof note === 'string' && note ? note : null;
}
