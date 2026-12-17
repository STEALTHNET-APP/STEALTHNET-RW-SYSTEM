import { useCallback, useEffect, useId, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import type { Renewal } from '../clients/types';
import { useSession } from '../session';
import { Dialog } from './dialogs';
import { blockedText, blockNotes, contractText, freeTariffs, madeText, REASON_MAX, reasonProblem, type BlocksView, type HeldTariff, type TariffBlock } from './tariffBlockModel';

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

export function useTariffBlocks(clientId: number) {
  const [view, setView] = useState<BlocksView | null>(null);
  const load = useCallback(async () => {
    try {
      setView(await api<BlocksView>(`/api/admin/clients/${clientId}/tariff-blocks`));
    } catch {
      setView(null);
    }
  }, [clientId]);
  useEffect(() => {
    setView(null);
    void load();
  }, [load]);
  return { view, setView, load };
}

type DialogProps = { clientId: number; view: BlocksView; onClose: () => void; onDone: (next: BlocksView, text: string) => void };

export function TariffBlockDialog({ clientId, view, onClose, onDone }: DialogProps) {
  const [picked, setPicked] = useState<number[]>([]);
  const [reason, setReason] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const id = useId();
  const tariffs = freeTariffs(view);
  const problem = reasonProblem(reason);

  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      const next = await api<BlocksView>(`/api/admin/clients/${clientId}/tariff-blocks`, { method: 'POST', body: { tariff_ids: picked, reason: reason.trim() || null } });
      onDone(next, blockedText(tariffs.filter((tariff) => picked.includes(tariff.id)).map((tariff) => tariff.name)));
    } catch (err) {
      setError(failText(err, 'Запрет не сохранился, попробуйте ещё раз'));
      setBusy(false);
    }
  };

  return (
    <Dialog title="Запретить тарифы" busy={busy} onClose={onClose} wide>
      {tariffs.length === 0 ? (
        <p className="muted">Все тарифы уже запрещены.</p>
      ) : (
        <>
          <div className="field-row">
            <span className="dsc-label">Тарифы</span>
            <div role="group" aria-label="Какие тарифы запретить" className="chips">
              {tariffs.map((tariff) => {
                const on = picked.includes(tariff.id);
                return (
                  <button key={tariff.id} type="button" className="chip" aria-pressed={on} onClick={() => setPicked(on ? picked.filter((n) => n !== tariff.id) : [...picked, tariff.id])} disabled={busy}>
                    <span>{tariff.name}</span>
                    {tariff.on_sale ? null : <span className="chip-n">снят с продажи</span>}
                  </button>
                );
              })}
            </div>
          </div>
          <div className="field-row">
            <label htmlFor={id}>Причина для клиента</label>
            <textarea
              id={id}
              className="field"
              rows={2}
              maxLength={REASON_MAX}
              value={reason}
              placeholder="Например: тариф только для новых клиентов"
              onChange={(event) => setReason(event.target.value)}
              aria-invalid={problem !== null || undefined}
              aria-describedby={`${id}-n`}
              disabled={busy}
            />
            <span id={`${id}-n`} className={problem ? 'cap err' : 'cap'}>
              {problem ?? 'Клиент увидит её, когда выберет тариф. Если оставить пустой, предложим выбрать другой тариф или написать в поддержку.'}
            </span>
          </div>
          <p className="cap">Клиент не сможет купить, продлить или подарить эти тарифы и получить их по коду. Действующая подписка доработает срок. Вы сможете выдать тариф сами.</p>
        </>
      )}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <div className="dialog-actions">
        {tariffs.length ? (
          <button type="button" className="btn-main btn" onClick={() => void save()} disabled={busy || picked.length === 0 || problem !== null}>
            {busy ? 'Сохраняем…' : 'Запретить'}
          </button>
        ) : null}
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
    </Dialog>
  );
}

type Props = {
  clientId: number;
  view: BlocksView | null;
  phone?: boolean;
  onAdd: () => void;
  onView: (next: BlocksView) => void;
  onReload: () => Promise<void>;
  onChanged: (text: string) => void;
};

export function ClientTariffBlocks({ clientId, view, phone = false, onAdd, onView, onReload, onChanged }: Props) {
  const { can } = useSession();
  const editable = can('clients_write');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => setError(null), [clientId]);

  if (!view || (view.blocks.length === 0 && (!editable || phone))) {
    return null;
  }

  const run = async (work: () => Promise<void>, fallback: string) => {
    setBusy(true);
    setError(null);
    try {
      await work();
    } catch (err) {
      setError(failText(err, fallback));
    } finally {
      setBusy(false);
    }
  };

  const remove = (block: TariffBlock) =>
    void run(async () => {
      onView(await api<BlocksView>(`/api/admin/clients/${clientId}/tariff-blocks/${block.tariff_id}`, { method: 'DELETE' }));
      onChanged(`Тариф «${block.tariff}» снова доступен клиенту`);
    }, 'Запрет не снялся, попробуйте ещё раз');

  const cancel = (held: HeldTariff) =>
    void run(async () => {
      const next = await api<Renewal | null>(`/api/admin/subscriptions/${held.id}/actions/renewal-cancel`, { method: 'POST' });
      await onReload();
      onChanged(next?.status === 'cancelling' ? 'Отмена отправлена, ждём ответа платёжной системы' : 'Автопродление отменено, клиент получит сообщение');
    }, 'Автопродление не отменилось');

  const small = phone ? 'pc-small pc-muted' : 'cc-small muted';
  const body = (
    <>
      {view.blocks.length === 0 ? <p className="dsc-none muted">Клиенту доступны все тарифы</p> : null}
      {view.blocks.map((block) => (
        <div key={block.tariff_id} className="dsc-row">
          <span className="dsc-main">
            <span className="dsc-text">
              <b>{block.tariff}</b>
              {block.reason ? <span>{block.reason}</span> : null}
              {blockNotes(block).map((note) => (
                <span key={note} className={small}>
                  {note}
                </span>
              ))}
              <span className={small}>{madeText(block)}</span>
            </span>
            {editable ? (
              <button type="button" className={phone ? 'pc-text press' : 'b34 hov'} aria-label={`Снять запрет с тарифа «${block.tariff}»`} onClick={() => remove(block)} disabled={busy}>
                Снять
              </button>
            ) : null}
          </span>
          {block.subscriptions.map((held) =>
            held.contract ? (
              <span key={held.id} className="dsc-ask">
                <span>{contractText(held)}</span>
                {editable ? (
                  <span className="dsc-acts">
                    <button type="button" className={phone ? 'pc-ok press' : 'b34 hov'} onClick={() => cancel(held)} disabled={busy}>
                      Отменить автопродление
                    </button>
                  </span>
                ) : null}
              </span>
            ) : null,
          )}
        </div>
      ))}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
    </>
  );

  if (phone) {
    return (
      <section className="pc-group" aria-labelledby="pc-tblock">
        <h2 id="pc-tblock" className="hp-h2">
          Запрещённые тарифы
        </h2>
        <div className="pc-card dsc dsc-phone">{body}</div>
      </section>
    );
  }
  return (
    <section aria-labelledby="tblock-h" className="cc-sec cc-box dsc">
      <div className="dsc-head">
        <h2 id="tblock-h" className="cc-h2">
          Запрещённые тарифы
        </h2>
        {editable ? (
          <button type="button" className="b36 hov" onClick={onAdd}>
            Запретить
          </button>
        ) : null}
      </div>
      {body}
    </section>
  );
}

export function BlockedTariffNote({ clientId, tariffId }: { clientId: number; tariffId: number | null }) {
  const { view } = useTariffBlocks(clientId);
  const block = view?.blocks.find((item) => item.tariff_id === tariffId);
  return block ? (
    <p className="warn-line" role="note">
      Этот тариф запрещён клиенту{block.reason ? `: ${block.reason}` : ''}. Выдать его можно, но сам клиент продлить подписку не сможет.
    </p>
  ) : null;
}
