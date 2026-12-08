import { useState, type FormEvent } from 'react';
import { Link } from 'react-router';
import { failText, TEMPLATES_ROOT, type Broadcast } from './model';
import { cleanName } from './templateName';

type AskProps = {
  limit: number;
  suggest: string;
  save: (name: string) => Promise<Broadcast>;
  onCancel: () => void;
  onSaved: (template: Broadcast) => void;
};

export function TemplateAsk({ limit, suggest, save, onCancel, onSaved }: AskProps) {
  const [name, setName] = useState(suggest);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const clean = cleanName(name);
    if (!clean) {
      setError('Напишите название шаблона');
      return;
    }
    setBusy(true);
    setError(null);
    try {
      onSaved(await save(clean));
    } catch (err) {
      setError(failText(err, 'Шаблон не сохранился'));
      setBusy(false);
    }
  };

  return (
    <form className="bc-ask" aria-label="Сохранение шаблона" onSubmit={(event) => void submit(event)}>
      <label className="bc-ask-field">
        <span>Название шаблона</span>
        <input
          className="field"
          value={name}
          maxLength={limit}
          autoFocus
          aria-invalid={error !== null}
          placeholder="Например: Плановые работы"
          onChange={(event) => {
            setName(event.target.value);
            setError(null);
          }}
        />
      </label>
      {error ? (
        <span className="err" role="alert">
          {error}
        </span>
      ) : (
        <span className="cap">Шаблон появится на вкладке «Шаблоны». Сам он не отправляется: из него создают новые рассылки.</span>
      )}
      <div className="bc-ask-btns">
        <button type="submit" className="btn-main btn" disabled={busy}>
          {busy ? 'Сохраняем…' : 'Сохранить шаблон'}
        </button>
        <button type="button" className="btn-line hov" onClick={onCancel} disabled={busy}>
          Отмена
        </button>
      </div>
    </form>
  );
}

export function SavedTemplate({ template }: { template: Broadcast }) {
  return (
    <>
      Сохранено в шаблоны: <Link to={`${TEMPLATES_ROOT}/${template.id}`}>«{template.template}»</Link>
    </>
  );
}
