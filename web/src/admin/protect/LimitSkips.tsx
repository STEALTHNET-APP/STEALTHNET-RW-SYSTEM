import { useCallback, useEffect, useState } from 'react';
import { Link } from 'react-router';
import { api } from '../../lib/api';
import { personName } from '../home/model';
import { useSession } from '../session';
import { ClientSearch } from './ClientSearch';
import type { LimitsData } from './Limits';
import { holdText, skipText, type SkipHold, type SkippedClient } from './limitClients';
import { failText, LIMITS } from './model';
import { QUOTAS } from './quotaModel';

const CONFIG = '/api/admin/modules/limits/config';

const ABOUT = 'Правила и квоты на этих клиентов не действуют. Ограничение, которое уже наложено, остаётся до своего срока: снять его можно здесь же.';

export function useSkips(off: boolean) {
  const [list, setList] = useState<SkippedClient[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setList(await api<SkippedClient[]>(`${LIMITS}/skips`));
      setError(null);
    } catch (err) {
      setError(failText(err, 'Список «Не трогать» не загрузился'));
    }
  }, []);

  useEffect(() => {
    if (!off) {
      void load();
    }
  }, [load, off]);

  const change = async (edit: (ids: number[]) => number[]) => {
    const now = await api<SkippedClient[]>(`${LIMITS}/skips`);
    const skip = skipText(edit(now.map((c) => c.id)));
    await api(CONFIG, { method: 'PUT', body: { config: { skip }, clear: [] } });
    await load();
  };

  const add = (id: number) => change((ids) => [...ids, id]);
  const remove = (id: number) => change((ids) => ids.filter((x) => x !== id));
  const lift = async (hold: SkipHold) => {
    await api(hold.kind === 'quota' ? `${QUOTAS}/events/${hold.id}/lift` : `${LIMITS}/exceeds/${hold.id}/lift`, { method: 'POST', body: {} });
    await load();
  };

  return { list, error, add, remove, lift };
}

export type SkipsData = ReturnType<typeof useSkips>;

export function Skips({ data, skips, phone }: { data: LimitsData; skips: SkipsData; phone?: boolean }) {
  const { can } = useSession();
  const [adding, setAdding] = useState(false);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const editable = can('modules');
  const writable = can('clients_write');
  const list = skips.list ?? [];

  if (data.off) {
    return null;
  }

  const run = async (work: () => Promise<void>, done: string) => {
    setBusy(true);
    setFailed(null);
    setNote(null);
    try {
      await work();
      setNote(done);
      return true;
    } catch (err) {
      setFailed(failText(err, 'Не получилось'));
      return false;
    } finally {
      setBusy(false);
    }
  };

  const pill = phone ? 'hp-pill press' : 'b34 hov';
  const toggle = (
    <button type="button" className={phone ? 'pr-padd press' : 'b34 hov'} aria-expanded={adding} onClick={() => setAdding(!adding)} disabled={skips.list === null}>
      <span>{adding ? 'Готово' : 'Добавить клиента'}</span>
    </button>
  );

  const body = (
    <>
      {phone ? null : <p className="muted lm-skip-pad">{ABOUT}</p>}
      {adding ? (
        <div className="lm-skip-pad lm-skip-add">
          <ClientSearch
            id="lm-skip-q"
            label="Кого не трогать"
            taken={list.map((c) => c.id)}
            onPick={(client) => void run(() => skips.add(client.id), `${client.name}: правила и квоты больше не действуют`)}
            disabled={busy}
          />
        </div>
      ) : null}
      {note ? (
        <p className="lm-skip-pad muted" role="status">
          {note}
        </p>
      ) : null}
      {(failed ?? skips.error) ? (
        <p className="lm-skip-pad err" role="alert">
          {failed ?? skips.error}
        </p>
      ) : null}
      {list.length ? (
        <ul className="lm-skips" aria-label="Не трогать">
          {list.map((c) => {
            const name = personName(c.client, c.id);
            const hold = c.holds[0];
            const returned = hold?.kind === 'quota';
            return (
              <li key={c.id}>
                <span className="pr-cell">
                  <Link to={`/admin/clients/${c.id}`} className="pt-name pt-strong">
                    {name}
                  </Link>
                  {c.holds.map((item) => (
                    <span key={`${item.kind}${item.id}`} className="pr-state warn">
                      {holdText(item)}
                    </span>
                  ))}
                </span>
                <span className="lm-skip-acts">
                  {writable && hold ? (
                    <button
                      type="button"
                      className={pill}
                      disabled={busy}
                      onClick={() =>
                        void run(
                          async () => {
                            await skips.lift(hold);
                            await data.reload();
                          },
                          returned ? 'Сквад возвращён' : 'Ограничение снято',
                        )
                      }
                    >
                      <span>{returned ? 'Вернуть сквад' : 'Снять ограничение'}</span>
                    </button>
                  ) : null}
                  {editable ? (
                    <button type="button" className={pill} disabled={busy} aria-label={`Убрать из списка: ${name}`} onClick={() => void run(() => skips.remove(c.id), `${name}: правила и квоты снова действуют`)}>
                      <span>Убрать</span>
                    </button>
                  ) : null}
                </span>
              </li>
            );
          })}
        </ul>
      ) : skips.list !== null && !adding ? (
        <p className="lm-skip-pad muted">В списке никого: правила и квоты действуют на всех.</p>
      ) : null}
    </>
  );

  if (phone) {
    return (
      <section className="hp-group" aria-labelledby="lm-ps-h">
        <h2 id="lm-ps-h" className="hp-h2">
          Не трогать
        </h2>
        <div className="hp-card lm-skip-card">{body}</div>
        {editable ? toggle : null}
        {list.length ? <p className="hp-quiet">{ABOUT}</p> : null}
      </section>
    );
  }
  return (
    <section className="card pr-list" aria-labelledby="lm-s-h">
      <div className="pr-top">
        <h2 id="lm-s-h" className="section-title">
          Не трогать
        </h2>
        {editable ? toggle : null}
      </div>
      {body}
    </section>
  );
}
