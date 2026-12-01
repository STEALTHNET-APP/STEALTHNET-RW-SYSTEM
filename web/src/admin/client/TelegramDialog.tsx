import { useId, useState } from 'react';
import { api, ApiError } from '../../lib/api';
import { Dialog } from './dialogs';
import { OwnerCard } from './OwnerCard';
import { ownerOf, telegramReady, type LoginOwner } from './loginOwner';
import type { Identity } from './types';
import './email.css';
import './login.css';

type Saved = { telegram_id: string; previous: string | null; from_client: number | null; closed_client: number | null };

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

export function telegramTitle(tg: Identity): string {
  return tg.meta?.username ? `@${tg.meta.username}` : tg.value;
}

export function TelegramRow({ telegram, editable, onEdit }: { telegram: Identity | undefined; editable: boolean; onEdit: () => void }) {
  return (
    <div className="cc-prof">
      <span className="muted">Telegram</span>
      <span className="em-row">
        <span>{telegram ? telegramTitle(telegram) : 'нет'}</span>
        {editable ? (
          <button type="button" className="em-edit" onClick={onEdit}>
            {telegram ? 'Изменить' : 'Указать'}
          </button>
        ) : null}
      </span>
    </div>
  );
}

function doneText(saved: Saved): string {
  if (saved.closed_client) {
    return `Telegram ${saved.telegram_id} перенесён, пустой аккаунт №${saved.closed_client} закрыт`;
  }
  if (saved.from_client) {
    return `Telegram ${saved.telegram_id} перенесён от клиента №${saved.from_client}`;
  }
  return saved.previous ? `Telegram изменён на ${saved.telegram_id}` : `Telegram ${saved.telegram_id} привязан`;
}

type Props = {
  clientId: number;
  current: Identity | undefined;
  hasOtherLogin: boolean;
  hasEmail: boolean;
  clientName: string;
  onClose: () => void;
  onDone: (text: string) => void;
};

export function TelegramDialog({ clientId, current, hasOtherLogin, hasEmail, clientName, onClose, onDone }: Props) {
  const [step, setStep] = useState<'edit' | 'remove' | 'move'>('edit');
  const [value, setValue] = useState('');
  const [owner, setOwner] = useState<LoginOwner | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const fieldId = useId();
  const hintId = useId();
  const telegram = value.trim();
  const ready = telegramReady(telegram) && telegram !== current?.value;
  const path = `/api/admin/clients/${clientId}/telegram`;
  const notice = hasEmail ? 'клиенту придёт сообщение в бот и письмо на почту' : 'клиенту придёт сообщение в бот';

  const save = async (from?: number) => {
    if (!ready || busy) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const saved = await api<Saved>(path, { method: 'PUT', body: from ? { telegram_id: telegram, from } : { telegram_id: telegram } });
      onDone(doneText(saved));
    } catch (err) {
      const found = err instanceof ApiError && err.code === 'client.telegram_taken' ? ownerOf(err.details) : null;
      if (found) {
        setOwner(found);
        setStep('move');
      } else {
        setError(failText(err, 'Telegram не сохранился'));
        if (step === 'move') {
          setStep('edit');
        }
      }
      setBusy(false);
    }
  };

  const remove = async () => {
    setBusy(true);
    setError(null);
    try {
      await api(path, { method: 'DELETE' });
      onDone('Telegram отвязан');
    } catch (err) {
      setError(failText(err, 'Telegram не отвязался'));
      setBusy(false);
    }
  };

  const errorLine = error ? (
    <p className="err" role="alert">
      {error}
    </p>
  ) : null;

  const back = () => {
    setStep('edit');
    setError(null);
  };

  if (step === 'move' && owner) {
    return (
      <Dialog title="Telegram уже у другого клиента" busy={busy} onClose={onClose} wide>
        <p className="lo-note">
          Telegram <b>{telegram}</b> сейчас открывает этот аккаунт:
        </p>
        <OwnerCard owner={owner} kind="telegram" target={clientName} onOpen={onClose} />
        {errorLine}
        <div className="dialog-actions">
          <button type="button" className="btn-main btn" onClick={() => void save(owner.client_id)} disabled={busy}>
            {busy ? 'Переносим…' : 'Перенести сюда'}
          </button>
          <button type="button" className="btn-line hov" onClick={back} disabled={busy}>
            Назад
          </button>
        </div>
      </Dialog>
    );
  }

  if (step === 'remove' && current) {
    return (
      <Dialog title="Отвязать Telegram" busy={busy} onClose={onClose}>
        {hasOtherLogin ? (
          <p className="muted">
            Telegram {telegramTitle(current)} отвяжется от клиента: бот и мини-приложение под ним перестанут открывать этот аккаунт, а при следующем входе в бот создастся новый. Все входы закроются{hasEmail ? ', клиенту придёт письмо на почту' : ''}.
          </p>
        ) : (
          <p className="lo-note lo-warn">Клиент входит только через Telegram: без него доступ к аккаунту пропадёт. Сначала укажите почту или другой Telegram.</p>
        )}
        {errorLine}
        <div className="dialog-actions">
          {hasOtherLogin ? (
            <button type="button" className="btn-bad" onClick={() => void remove()} disabled={busy}>
              {busy ? 'Отвязываем…' : 'Отвязать Telegram'}
            </button>
          ) : null}
          <button type="button" className="btn-line hov" onClick={back} disabled={busy}>
            Назад
          </button>
        </div>
      </Dialog>
    );
  }

  return (
    <Dialog title={current ? 'Telegram клиента' : 'Указать Telegram'} busy={busy} onClose={onClose}>
      <p className="muted">
        {current
          ? `Новый Telegram заменит ${telegramTitle(current)}: бот и мини-приложение будут открывать этот аккаунт под новым Telegram, прежний перестанет в него пускать. Все входы закроются, ${notice}.`
          : `Клиент сможет входить в бот и мини-приложение под этим Telegram. Входы в кабинет на сайте закроются, ${notice}.`}
      </p>
      <form
        className="field-row"
        onSubmit={(event) => {
          event.preventDefault();
          void save();
        }}
      >
        <label htmlFor={fieldId}>Telegram ID</label>
        <input
          id={fieldId}
          className="field"
          inputMode="numeric"
          autoComplete="off"
          maxLength={16}
          value={value}
          placeholder={current?.value ?? '5093118422'}
          aria-describedby={hintId}
          onChange={(event) => {
            setValue(event.target.value);
            setError(null);
          }}
          disabled={busy}
          autoFocus
        />
        <span id={hintId} className="lo-hint">
          Число из профиля Telegram. Если человек уже писал боту с этого Telegram, номер есть в карточке, которая тогда создалась.
        </span>
      </form>
      {errorLine}
      <div className="dialog-actions">
        <button type="button" className="btn-main btn" onClick={() => void save()} disabled={busy || !ready}>
          {busy ? 'Проверяем…' : 'Сохранить'}
        </button>
        <button type="button" className="btn-line hov" onClick={onClose} disabled={busy}>
          Отменить
        </button>
      </div>
      {current ? (
        <button
          type="button"
          className="em-remove"
          onClick={() => {
            setStep('remove');
            setError(null);
          }}
          disabled={busy}
        >
          Отвязать Telegram
        </button>
      ) : null}
    </Dialog>
  );
}
