import { Switch } from '../ui';
import { counterProblem, type Counter, type CounterKey, type CountersForm, type CountersView } from './counterForm';
import './counters.css';

const ROWS: Array<{ key: CounterKey; title: string; example: string; digits: boolean }> = [
  { key: 'metrika', title: 'Яндекс Метрика', example: '12345678', digits: true },
  { key: 'google', title: 'Google Analytics 4', example: 'G-ABCD12345', digits: false },
];

const PLACES: Array<['landing' | 'cabinet', string]> = [
  ['landing', 'Лендинг'],
  ['cabinet', 'Кабинет'],
];

type Props = { view: CountersView; form: CountersForm; onChange: (next: CountersForm) => void; busy: boolean };

export function CountersSection({ view, form, onChange, busy }: Props) {
  const edit = (key: CounterKey, patch: Partial<Counter>) => onChange({ ...form, [key]: { ...form[key], ...patch } });
  return (
    <section className="sec" id="counters" aria-labelledby="cnt-h">
      <div className="sec-head">
        <h2 id="cnt-h" className="section-title">
          Счётчики посещений
        </h2>
        <span className="muted">
          Уходит: раздел сайта, откуда пришёл посетитель, UTM и рекламные метки. Не уходит: почта, имя, номер клиента, коды и ссылка подписки.
        </span>
      </div>
      <div className="cnt">
        <div className="cnt-row cnt-top" aria-hidden="true">
          <span>Счётчик</span>
          <span>Номер</span>
          {PLACES.map(([place, title]) => (
            <span key={place}>{title}</span>
          ))}
        </div>
        {ROWS.map(({ key, title, example, digits }) => {
          const counter = form[key];
          const empty = counter.id.trim() === '';
          const problem = counterProblem(key, counter.id);
          return (
            <div className="cnt-row" key={key}>
              <label htmlFor={`cnt-${key}`}>{title}</label>
              <div className="cnt-id">
                <input
                  id={`cnt-${key}`}
                  className="field mono"
                  value={counter.id}
                  placeholder={example}
                  inputMode={digits ? 'numeric' : 'text'}
                  maxLength={40}
                  autoComplete="off"
                  spellCheck={false}
                  aria-invalid={problem !== null}
                  aria-describedby={problem ? `cnt-${key}-bad` : undefined}
                  onChange={(e) => edit(key, { id: e.target.value })}
                  disabled={busy}
                />
                {problem ? (
                  <span id={`cnt-${key}-bad`} className="err">
                    {problem}
                  </span>
                ) : null}
              </div>
              {PLACES.map(([place, name]) => (
                <span className="cnt-place" key={place}>
                  <Switch on={!empty && counter[place]} onToggle={() => edit(key, { [place]: !counter[place] })} label={`${title}: ${name.toLowerCase()}`} disabled={busy || empty} />
                  <span className="cnt-name">{name}</span>
                </span>
              ))}
            </div>
          );
        })}
        {view.own_site ? <p className="cap">На главной сейчас ваш сайт из архива. Его посещения эти счётчики не считают</p> : null}
      </div>
      <div className="row">
        <span className="rl">Согласие на cookie</span>
        <div className="rc">
          <span className="gen-line" style={{ minHeight: 40 }}>
            <Switch
              on={form.ask_consent}
              onToggle={() => onChange({ ...form, ask_consent: !form.ask_consent })}
              label="Сначала спрашивать посетителя"
              describedBy="cnt-ask-hint"
              disabled={busy}
            />
            <span>Сначала спрашивать посетителя</span>
          </span>
          <span id="cnt-ask-hint" className="cap">
            Внизу страницы появится вопрос, счётчики включатся после ответа «Разрешить». Выключено — считают сразу. Нужно ли согласие, зависит от страны и вашей политики
          </span>
        </div>
      </div>
    </section>
  );
}
