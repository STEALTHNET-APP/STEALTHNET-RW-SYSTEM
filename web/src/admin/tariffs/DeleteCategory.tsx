import { useId, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { plural } from '../../lib/format';
import { Dialog } from '../client/dialogs';
import { removalPath, type Category } from './model';

type Props = {
  category: Category;
  others: Category[];
  tariffs: number;
  botTexts: boolean;
  onCreate: () => void;
  onClose: () => void;
  onDeleted: (movedTo: number | null) => Promise<void>;
};

export function DeleteCategory({ category, others, tariffs, botTexts, onCreate, onClose, onDeleted }: Props) {
  const [target, setTarget] = useState<number | null>(others.length === 1 ? others[0]!.id : null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const field = useId();
  const filled = tariffs > 0;
  const stuck = filled && others.length === 0;
  const amount = `${tariffs} ${plural(tariffs, 'тариф', 'тарифа', 'тарифов')}`;

  const remove = async () => {
    setBusy(true);
    setError(null);
    try {
      await api(removalPath(category.id, filled ? target : null), { method: 'DELETE' });
      await onDeleted(filled ? target : null);
    } catch (err) {
      setError(err instanceof ApiError ? err.message : 'Категория не удалилась');
      setBusy(false);
    }
  };

  return (
    <Dialog title="Удалить категорию" busy={busy} onClose={onClose}>
      {stuck ? (
        <p className="muted">
          В категории «{category.name}» {amount}, а других категорий нет. Создайте новую, чтобы перенести {tariffs === 1 ? 'его' : 'их'} туда, или удалите {tariffs === 1 ? 'тариф' : 'тарифы'}.
        </p>
      ) : filled ? (
        <p className="muted">
          В категории «{category.name}» {amount}. {tariffs === 1 ? 'Он перейдёт' : 'Они перейдут'} в другую категорию: цены, сроки и подписки клиентов останутся как есть.
        </p>
      ) : (
        <p className="muted">Категория «{category.name}» пропадёт из списка и из каталога для клиентов.</p>
      )}
      {filled && !stuck ? (
        <div className="field-row">
          <label htmlFor={field}>Куда перенести тарифы</label>
          <select id={field} className="field" value={target ?? ''} onChange={(e) => setTarget(e.target.value ? Number(e.target.value) : null)} disabled={busy} autoFocus>
            {others.length > 1 ? <option value="">Выберите категорию</option> : null}
            {others.map((c) => (
              <option key={c.id} value={c.id}>
                {c.visible ? c.name : `${c.name} · скрыта от клиентов`}
              </option>
            ))}
          </select>
          <span className="cap">
            Внутри одной категории клиент переходит на другой тариф с сохранением оставшихся дней, поэтому выбирайте категорию с похожими тарифами.
          </span>
        </div>
      ) : null}
      {botTexts && !stuck ? <p className="muted">Описание категории и пояснения к тарифам, которые видны в боте, удалятся вместе с ней.</p> : null}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        {stuck ? (
          <button type="button" className="btn-main" onClick={onCreate}>
            Новая категория
          </button>
        ) : (
          <button type="button" className="btn-bad" onClick={() => void remove()} disabled={busy || (filled && target === null)}>
            {busy ? 'Выполняем…' : filled ? 'Перенести и удалить' : 'Удалить категорию'}
          </button>
        )}
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          {stuck ? 'Закрыть' : 'Отменить'}
        </button>
      </div>
    </Dialog>
  );
}
