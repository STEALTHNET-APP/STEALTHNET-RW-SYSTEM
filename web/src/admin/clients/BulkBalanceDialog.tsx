import { useEffect, useId, useRef, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { dateTime, groupDigits, moneyExact, type Money } from '../../lib/format';
import type { Currency } from '../../lib/types';
import { Dialog, parseMinor } from '../client/dialogs';
import { newKey } from '../client/RefundDialog';
import {
  canUndo,
  notifyNote,
  operationState,
  operationTitle,
  ordered,
  orderedReport,
  personTitle,
  previewLead,
  reportLead,
  rowLine,
  runLabel,
  undoText,
  willChange,
  type BalancePreview,
  type BalanceReport,
} from './bulkBalance';
import './bulkBalance.css';

const POLL_MS = 1000;

const PATH = '/api/admin/clients/bulk-balance';

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function Failure({ text }: { text: string | null }) {
  return text ? (
    <p className="err" role="alert">
      {text}
    </p>
  ) : null;
}

type Props = { ids: number[]; currency: Currency; onClose: () => void; onChanged: () => void };

export function BulkBalanceDialog({ ids, currency, onClose, onChanged }: Props) {
  const [targets] = useState(() => ids);
  const [mode, setMode] = useState<'add' | 'take'>('add');
  const [amount, setAmount] = useState('');
  const [reason, setReason] = useState('');
  const [notify, setNotify] = useState(false);
  const [preview, setPreview] = useState<{ minor: number; data: BalancePreview } | null>(null);
  const [report, setReport] = useState<BalanceReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const operation = useRef<{ print: string; id: string } | null>(null);
  const amountId = useId();
  const reasonId = useId();
  const notifyId = useId();
  const value = parseMinor(amount);
  const minor = value === null ? null : mode === 'add' ? value : -value;
  const delta: Money | null = minor === null ? null : { minor, currency };
  const ready = preview !== null && preview.minor === minor;

  useEffect(() => {
    if (minor === null) {
      setPreview(null);
      setError(null);
      return;
    }
    const control = new AbortController();
    const timer = window.setTimeout(() => {
      api<BalancePreview>(`${PATH}/preview`, { method: 'POST', body: { ids: targets, delta: { minor, currency } }, signal: control.signal })
        .then((data) => {
          setPreview({ minor, data });
          setError(null);
        })
        .catch((err) => {
          if (!control.signal.aborted) {
            setPreview(null);
            setError(failText(err, 'Не получилось посчитать, у кого изменится баланс'));
          }
        });
    }, 300);
    return () => {
      window.clearTimeout(timer);
      control.abort();
    };
  }, [minor, currency, targets]);

  const run = async () => {
    const body = { ids: targets, delta, reason: reason.trim(), notify };
    const print = JSON.stringify(body);
    if (operation.current?.print !== print) {
      operation.current = { print, id: newKey() };
    }
    setBusy(true);
    setError(null);
    try {
      setReport(await api<BalanceReport>(PATH, { method: 'POST', body: { ...body, operation_id: operation.current.id } }));
    } catch (err) {
      setError(failText(err, 'Связь прервалась. Нажмите ещё раз: дважды операция не пройдёт'));
    } finally {
      setBusy(false);
    }
  };

  if (report) {
    return <BalanceReportDialog initial={report} onClose={onClose} onChanged={onChanged} />;
  }

  const changes = preview ? willChange(preview.data).length : 0;
  const sign = currency === 'RUB' ? '₽' : '$';
  return (
    <Dialog title={`Баланс отмеченных: ${groupDigits(targets.length)}`} busy={busy} onClose={onClose} wide>
      <div role="group" aria-label="Что сделать" className="segs" style={{ alignSelf: 'flex-start' }}>
        <button type="button" aria-pressed={mode === 'add'} onClick={() => setMode('add')} disabled={busy}>
          Начислить
        </button>
        <button type="button" aria-pressed={mode === 'take'} onClick={() => setMode('take')} disabled={busy}>
          Списать
        </button>
      </div>
      <div className="field-row">
        <label htmlFor={amountId}>Сумма каждому, {sign}</label>
        <input id={amountId} className="field num" inputMode="decimal" value={amount} onChange={(event) => setAmount(event.target.value)} placeholder={currency === 'RUB' ? '500' : '5.00'} disabled={busy} autoFocus />
      </div>
      <div className="field-row">
        <label htmlFor={reasonId}>Причина</label>
        <input
          id={reasonId}
          className="field"
          value={reason}
          maxLength={300}
          onChange={(event) => setReason(event.target.value)}
          placeholder={mode === 'add' ? 'Например: компенсация за перебои 12 ноября' : 'Например: ошибочное начисление 12 ноября'}
          disabled={busy}
        />
        <span className="cap">Причину увидят администраторы в истории клиента и в журнале действий</span>
      </div>
      <label className="bb-check" htmlFor={notifyId}>
        <input id={notifyId} type="checkbox" checked={notify} onChange={(event) => setNotify(event.target.checked)} disabled={busy} />
        <span>
          Написать клиентам
          <span className="cap">{notifyNote(ready ? preview.data : null)}</span>
        </span>
      </label>
      {preview && delta ? (
        <>
          <p className="bb-lead" aria-live="polite">
            {ready ? previewLead(preview.data, delta, moneyExact) : 'Считаем…'}
          </p>
          <ul className="bb-list" aria-label="Что изменится">
            {ordered(preview.data.clients).map((row) => (
              <li key={row.client_id} className="bb-row">
                <span className="bb-who">{personTitle(row)}</span>
                {row.after ? (
                  <span className="bb-what">
                    {moneyExact(row.balance)} → {moneyExact(row.after)}
                  </span>
                ) : (
                  <span className="bb-what warn">есть {moneyExact(row.balance)}, не хватит</span>
                )}
              </li>
            ))}
          </ul>
        </>
      ) : null}
      <Failure text={error} />
      <div className="dialog-actions">
        <button type="button" className="btn-main btn" onClick={() => void run()} disabled={busy || !ready || changes === 0 || !reason.trim()}>
          {busy ? 'Запускаем…' : runLabel(delta, ready ? changes : 0, moneyExact)}
        </button>
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
    </Dialog>
  );
}

type ReportProps = { initial: BalanceReport; onClose: () => void; onChanged: () => void; onBack?: () => void };

export function BalanceReportDialog({ initial, onClose, onChanged, onBack }: ReportProps) {
  const [report, setReport] = useState(initial);
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const changed = useRef(onChanged);
  changed.current = onChanged;
  const waiting = report.running || !report.clients;

  useEffect(() => {
    if (!waiting) {
      changed.current();
      return;
    }
    let alive = true;
    let timer = 0;
    const load = async () => {
      try {
        const next = await api<BalanceReport>(`${PATH}/${initial.id}`);
        if (!alive) {
          return;
        }
        setReport(next);
        setError(null);
        if (next.running) {
          timer = window.setTimeout(() => void load(), POLL_MS);
        }
      } catch (err) {
        if (alive) {
          setError(failText(err, 'Отчёт не загрузился, пробуем ещё раз'));
          timer = window.setTimeout(() => void load(), POLL_MS * 4);
        }
      }
    };
    timer = window.setTimeout(() => void load(), initial.clients ? POLL_MS / 2 : 0);
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
  }, [waiting, initial]);

  const undo = async () => {
    setBusy(true);
    setError(null);
    try {
      setReport(await api<BalanceReport>(`${PATH}/${report.id}/undo`, { method: 'POST' }));
      setAsking(false);
    } catch (err) {
      setError(failText(err, 'Отмена не началась, попробуйте ещё раз'));
    } finally {
      setBusy(false);
    }
  };

  const rows = orderedReport(report.clients ?? []);
  return (
    <Dialog title={report.delta.minor > 0 ? 'Начисление на баланс' : 'Списание с баланса'} busy={busy} onClose={onClose} wide>
      <p className="bb-lead" role="status">
        {reportLead(report, moneyExact)}
      </p>
      <p className="cap">
        {report.reason} · {dateTime(report.created_at)}
        {report.admin ? ` · ${report.admin}` : ''}
        {report.notify ? ' · клиентам написали' : ''}
        {report.undone_by ? ` · отмена: ${report.undone_by}` : ''}
      </p>
      {rows.length > 0 ? (
        <ul className="bb-list" aria-label="Результат по клиентам">
          {rows.map((row) => {
            const line = rowLine(row, report, moneyExact);
            return (
              <li key={row.client_id} className="bb-row">
                <a className="bb-who" href={`/admin/clients/${row.client_id}`} target="_blank" rel="noopener">
                  {personTitle(row)}
                </a>
                <span className={line.tone === 'plain' ? 'bb-what' : `bb-what ${line.tone}`}>{line.text}</span>
              </li>
            );
          })}
        </ul>
      ) : null}
      {asking ? <p className="bb-lead">{undoText(report, moneyExact)}</p> : null}
      <Failure text={error} />
      <div className="dialog-actions">
        {asking ? (
          <>
            <button type="button" className="btn-bad" onClick={() => void undo()} disabled={busy}>
              {busy ? 'Отменяем…' : 'Да, отменить операцию'}
            </button>
            <button type="button" className="btn-line hov" onClick={() => setAsking(false)} disabled={busy}>
              Оставить как есть
            </button>
          </>
        ) : (
          <>
            <button type="button" className="btn-main btn" onClick={onClose}>
              Готово
            </button>
            {canUndo(report) ? (
              <button type="button" className="btn-line hov" onClick={() => setAsking(true)}>
                {report.undone_at ? 'Отменить у оставшихся' : 'Отменить операцию'}
              </button>
            ) : null}
            {onBack ? (
              <button type="button" className="btn-line hov" onClick={onBack}>
                К списку
              </button>
            ) : null}
          </>
        )}
      </div>
    </Dialog>
  );
}

type ListProps = { operations: BalanceReport[]; onClose: () => void; onChanged: () => void };

export function BalanceOperationsDialog({ operations, onClose, onChanged }: ListProps) {
  const [picked, setPicked] = useState<BalanceReport | null>(null);
  if (picked) {
    return <BalanceReportDialog initial={picked} onClose={onClose} onChanged={onChanged} onBack={() => setPicked(null)} />;
  }
  return (
    <Dialog title="Операции с балансом" onClose={onClose} wide>
      <p className="cap">Последние начисления и списания сразу нескольким клиентам. Откройте операцию, чтобы увидеть отчёт или отменить её.</p>
      <ul className="bb-ops">
        {operations.map((operation) => (
          <li key={operation.id}>
            <button type="button" className="bb-op hov" onClick={() => setPicked(operation)}>
              <b>{operationTitle(operation, moneyExact)}</b>
              <span>
                {dateTime(operation.created_at)} · {operationState(operation)} · {operation.reason}
              </span>
            </button>
          </li>
        ))}
      </ul>
      <div className="dialog-actions">
        <button type="button" className="btn-line hov" onClick={onClose}>
          Закрыть
        </button>
      </div>
    </Dialog>
  );
}
