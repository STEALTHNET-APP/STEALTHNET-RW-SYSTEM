export type UploadState = { key: string; size: number; received: number };

export type Chunk = { slice: (start: number, end: number) => Blob };

export type PartIo<T> = {
  begin: () => Promise<UploadState>;
  status: (key: string) => Promise<UploadState>;
  put: (key: string, at: number, part: Blob, onSent: (sent: number) => void) => Promise<UploadState>;
  finish: (key: string) => Promise<T>;
  wait: (ms: number) => Promise<void>;
};

export type PartProgress = { loaded: number; total: number; waiting: boolean };

export const RETRIES = 40;

export function transient(err: unknown): boolean {
  if (typeof err !== 'object' || err === null || !('status' in err)) {
    return false;
  }
  const status = (err as { status: unknown }).status;
  return status === 0 || status === 502 || status === 503 || status === 504;
}

export function pause(attempt: number): number {
  return Math.min(15_000, 1_000 * 2 ** Math.min(attempt, 4));
}

export async function uploadInParts<T>(file: Chunk, part: number, io: PartIo<T>, onProgress: (progress: PartProgress) => void): Promise<T> {
  let state = await io.begin();
  let failures = 0;
  onProgress({ loaded: state.received, total: state.size, waiting: false });
  while (state.received < state.size) {
    const start = state.received;
    const end = Math.min(start + part, state.size);
    try {
      state = await io.put(state.key, start, file.slice(start, end), (sent) => onProgress({ loaded: start + sent, total: state.size, waiting: false }));
      failures = 0;
      onProgress({ loaded: state.received, total: state.size, waiting: false });
    } catch (err) {
      if (!transient(err) || failures >= RETRIES) {
        throw err;
      }
      failures += 1;
      onProgress({ loaded: start, total: state.size, waiting: true });
      await io.wait(pause(failures));
      try {
        state = await io.status(state.key);
      } catch (again) {
        if (!transient(again)) {
          throw again;
        }
      }
    }
  }
  return io.finish(state.key);
}
