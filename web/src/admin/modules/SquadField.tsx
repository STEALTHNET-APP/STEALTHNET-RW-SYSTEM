import { useEffect, useState } from 'react';
import { api } from '../../lib/api';
import type { FieldSlot } from '../SchemaFields';

type Squad = { uuid: string; name: string };

export function SquadField({ slot, busy }: { slot: FieldSlot; busy: boolean }) {
  const [squads, setSquads] = useState<Squad[] | null>(null);

  useEffect(() => {
    let live = true;
    api<Squad[]>('/api/admin/tariffs/squads')
      .then((found) => {
        if (live) {
          setSquads(found);
        }
      })
      .catch(() => {
        if (live) {
          setSquads([]);
        }
      });
    return () => {
      live = false;
    };
  }, []);

  const list = squads ?? [];
  const unlisted = slot.value !== '' && !list.some((s) => s.uuid === slot.value);
  const missing = unlisted && list.length > 0;
  return (
    <>
      <select
        id={slot.id}
        className="field"
        value={slot.value}
        onChange={(e) => slot.set(e.target.value)}
        aria-describedby={slot.hintId}
        aria-invalid={missing || undefined}
        disabled={busy || squads === null}
      >
        <option value="">{squads === null ? 'Загружаем сквады…' : 'Не выбран'}</option>
        {list.map((s) => (
          <option key={s.uuid} value={s.uuid}>
            {s.name}
          </option>
        ))}
        {unlisted ? <option value={slot.value}>{missing ? `${slot.value.slice(0, 8)}…, нет в Remnawave` : `${slot.value.slice(0, 8)}…`}</option> : null}
      </select>
      {slot.hint}
      {squads !== null && list.length === 0 ? <span className="warn-line">Сквады не загрузились: нужно право «Тарифы» и подключённый Remnawave</span> : null}
      {missing ? <span className="err">Этого сквада больше нет в Remnawave, бесплатный доступ не выдаётся. Выберите другой</span> : null}
    </>
  );
}
