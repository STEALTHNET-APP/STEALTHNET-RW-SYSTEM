import { useEffect, useState } from 'react';
import { useNavigate } from 'react-router';
import { api } from '../../lib/api';
import { useSession } from '../session';
import { BASE, RULES_ROOT, planText, type Rule, type Template } from './rules';
import { FailureCard, Screen, failText, failure, type Failure } from './shared';

export function Templates() {
  const navigate = useNavigate();
  const { can } = useSession();
  const [items, setItems] = useState<Template[] | null>(null);
  const [error, setError] = useState<Failure | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);

  useEffect(() => {
    api<Template[]>(`${BASE}/templates`)
      .then(setItems)
      .catch((err) => setError(failure(err, 'Шаблоны не загрузились')));
  }, []);

  const create = async (template: Template) => {
    setBusy(template.key);
    setNote(null);
    try {
      const rule = await api<Rule>(`${BASE}/templates/${encodeURIComponent(template.key)}`, { method: 'POST' });
      navigate(`${RULES_ROOT}/${rule.id}`);
    } catch (err) {
      setNote(failText(err, 'Правило не создалось'));
      setBusy(null);
    }
  };

  return (
    <Screen>
      <div className="bc-lead">
        <p>Шаблон создаёт правило выключенным: его можно поправить, посмотреть пробный прогон и только потом включить.</p>
      </div>
      {error ? <FailureCard error={error} /> : null}
      {note ? (
        <p className="err" role="alert">
          {note}
        </p>
      ) : null}
      {items === null && !error ? <p className="muted">Загружаем шаблоны…</p> : null}
      {items && items.length > 0 ? (
        <section className="card bc-list au-tpls" aria-label="Шаблоны">
          {items.map((template) => (
            <div key={template.key} className="bc-rule au-tpl">
              <span className="bc-row">
                <span className="bc-main">
                  <span className="bc-line">{template.title}</span>
                  <span className="bc-meta">{template.description}</span>
                  <span className="bc-meta">
                    {template.trigger_text} → {planText(template.steps_text, template.chain_text).replace(/^./, (c) => c.toLowerCase())}
                  </span>
                  {template.measures_in_steps ? <span className="bc-meta warn">С мерами: включается только после подтверждения</span> : null}
                </span>
              </span>
              {can('modules') ? (
                <button type="button" className="btn-line hov" onClick={() => void create(template)} disabled={busy !== null}>
                  {busy === template.key ? 'Создаём…' : 'Создать правило'}
                </button>
              ) : null}
            </div>
          ))}
        </section>
      ) : null}
    </Screen>
  );
}
