import { useCallback, useEffect, useState, type FormEvent } from 'react';
import { Link } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { dateTime } from '../../lib/format';
import { useSession } from '../session';

type Guest = {
  email: string | null;
  order_id: number | null;
  paid_at: string | null;
  delivered_at: string | null;
  letter: 'queued' | 'sent' | 'failed' | null;
  letter_sent_at: string | null;
  letter_error: string | null;
  entered_at: string | null;
  owner_id: number | null;
};

function letterText(guest: Guest): string {
  if (!guest.delivered_at) {
    return 'уйдёт, когда подписка будет готова';
  }
  if (guest.letter === 'failed') {
    return `не ушло: ${guest.letter_error ?? 'причина неизвестна'}`;
  }
  return guest.letter === 'sent' ? `отправлено ${dateTime(guest.letter_sent_at).toLowerCase()}` : 'в очереди на отправку';
}

export function GuestCard({ clientId, phone = false }: { clientId: number; phone?: boolean }) {
  const { can } = useSession();
  const [guest, setGuest] = useState<Guest | null>(null);
  const [email, setEmail] = useState<string | null>(null);
  const [note, setNote] = useState<{ text: string; bad: boolean } | null>(null);
  const [busy, setBusy] = useState(false);
  const path = `/api/admin/clients/${clientId}/guest`;

  const load = useCallback(async () => {
    setGuest(await api<Guest | null>(path));
  }, [path]);

  useEffect(() => {
    setGuest(null);
    load().catch(() => undefined);
  }, [load]);

  if (!guest || !guest.paid_at) {
    return null;
  }
  const open = !guest.entered_at && !guest.owner_id;

  const run = async (work: () => Promise<unknown>, done: string) => {
    setBusy(true);
    setNote(null);
    try {
      await work();
      setEmail(null);
      setNote({ text: done, bad: false });
      await load();
    } catch (err) {
      setNote({ text: err instanceof ApiError ? err.message : 'Не получилось. Попробуйте ещё раз', bad: true });
    } finally {
      setBusy(false);
    }
  };

  const save = (event: FormEvent) => {
    event.preventDefault();
    void run(() => api(path, { method: 'PUT', body: { email: (email ?? '').trim() } }), 'Почта изменена. Новый ключ уйдёт на неё, прежний больше не работает');
  };

  return (
    <section aria-labelledby="guest-h" className={phone ? 'pc-card' : 'cc-sec cc-list'} style={phone ? { padding: 16, marginTop: 24 } : undefined}>
      <h2 id="guest-h" className="cc-h2" style={{ marginBottom: 8 }}>
        Покупка без регистрации
      </h2>
      <div className="cc-fact">
        <span className="muted">Почта для ключа</span>
        <span className="cc-fact-v" style={{ overflowWrap: 'anywhere' }}>
          {guest.email ?? 'не сохранена'}
        </span>
      </div>
      {open ? (
        <div className="cc-fact">
          <span className="muted">Письмо</span>
          <span className="cc-fact-v" style={{ color: guest.letter === 'failed' ? 'var(--bad)' : 'inherit', overflowWrap: 'anywhere' }}>
            {letterText(guest)}
          </span>
        </div>
      ) : null}
      <div className="cc-fact">
        <span className="muted">Вход в кабинет</span>
        <span className="cc-fact-v">
          {guest.owner_id ? <Link to={`/admin/clients/${guest.owner_id}`}>добавлена клиенту №{guest.owner_id}</Link> : guest.entered_at ? dateTime(guest.entered_at).toLowerCase() : 'ещё не было'}
        </span>
      </div>
      {open && email !== null ? (
        <form onSubmit={save} style={{ display: 'flex', flexWrap: 'wrap', gap: 8, marginTop: 10 }}>
          <input className="fld" type="email" aria-label="Новая почта для ключа" placeholder="name@example.com" value={email} onChange={(event) => setEmail(event.target.value)} autoFocus style={{ flex: '1 1 180px', minWidth: 0 }} />
          <button type="submit" className="btn btn-main" disabled={busy || !email.includes('@')}>
            Сохранить
          </button>
          <button type="button" className="btn btn-line" disabled={busy} onClick={() => setEmail(null)}>
            Отмена
          </button>
          <span className="cap" style={{ flexBasis: '100%' }}>
            Прежний ключ перестанет работать, новый уйдёт письмом.
          </span>
        </form>
      ) : open ? (
        <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8, marginTop: 10 }}>
          {guest.delivered_at && can('clients_write') ? (
            <button type="button" className="btn btn-line" disabled={busy} onClick={() => void run(() => api(`${path}/letter`, { method: 'POST' }), 'Письмо поставлено в очередь')}>
              Отправить письмо ещё раз
            </button>
          ) : null}
          {can('clients_login') ? (
            <button type="button" className="btn btn-line" disabled={busy} onClick={() => setEmail(guest.email ?? '')}>
              Изменить почту
            </button>
          ) : null}
        </div>
      ) : null}
      {note ? (
        <p className={note.bad ? 'err' : 'cap'} role={note.bad ? 'alert' : 'status'}>
          {note.text}
        </p>
      ) : null}
    </section>
  );
}
