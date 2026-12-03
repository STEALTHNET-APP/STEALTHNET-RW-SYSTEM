import { Switch } from '../ui';
import { bonusLimitText, bonusMinor, unitOf, type EmailReminderView, type ReminderForm } from './emailReminder';

function remindText(mail: boolean, on: boolean): string {
  if (!mail) {
    return 'Не действует, пока письма не отправляются: почту привязывают по коду из письма.';
  }
  return on
    ? 'В кабинете и мини-приложении — карточка «Привяжите почту», в боте — строка на главном экране. Клиент может скрыть карточку на 30 дней.'
    : 'Выключено: клиенты без почты напоминаний не видят.';
}

export function ReminderSection({ view, form, onChange, busy, mail }: { view: EmailReminderView; form: ReminderForm; onChange: (form: ReminderForm) => void; busy: boolean; mail: boolean }) {
  const bad = bonusMinor(form, view.currency) === 'bad';
  return (
    <section className="sec" aria-labelledby="mail-remind-h">
      <div className="sec-head">
        <h2 id="mail-remind-h" className="section-title">
          Напоминание о почте
        </h2>
        <span className="muted">Для клиентов без почты: например, тех, кто пришёл из Telegram</span>
      </div>
      <div className="row adm-row">
        <span className="adm-who">
          <span className="adm-email">Напоминать привязать почту</span>
          <span className="adm-status" id="mail-remind-text">
            {remindText(mail, form.on)}
          </span>
        </span>
        <span className="adm-acts">
          <Switch on={form.on} onToggle={() => onChange({ ...form, on: !form.on })} label="Напоминать привязать почту" describedBy="mail-remind-text" disabled={busy} />
        </span>
      </div>
      {form.on ? (
        <div className="row">
          <label htmlFor="mail-bonus" className="rl">
            Бонус за привязку
          </label>
          <div className="rc">
            <span className="gen-line">
              <input
                id="mail-bonus"
                className="fld num"
                style={{ width: 110 }}
                inputMode="decimal"
                placeholder="0"
                value={form.bonus}
                aria-invalid={bad}
                onChange={(e) => onChange({ ...form, bonus: e.target.value })}
                disabled={busy}
              />
              <span className="muted">{unitOf(view.currency)}</span>
            </span>
            <span className={bad ? 'err' : 'cap'}>
              {bad
                ? `Сумма от 0 до ${bonusLimitText(view.currency)}`
                : 'Пусто — без бонуса. Приходит на баланс после кода из письма, один раз на клиента и на адрес, только тем, у кого почты не было. Заблокированным не начисляется, при отвязке не снимается.'}
            </span>
          </div>
        </div>
      ) : null}
    </section>
  );
}
