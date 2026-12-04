import type { PasswordHint } from '../lib/password';

export function PasswordRule({ id, hint }: { id: string; hint: PasswordHint }) {
  return (
    <span id={id} className={hint.bad ? 'cb-error cb-hint' : 'cb-small cb-muted cb-hint'}>
      {hint.text}
    </span>
  );
}
