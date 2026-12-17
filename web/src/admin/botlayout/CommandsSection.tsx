import { Link } from 'react-router';
import { Switch } from '../ui';
import type { CommandsView } from './model';

type Props = {
  view: CommandsView;
  on: boolean;
  busy: boolean;
  onChange: (next: boolean) => void;
};

const TITLE = 'Команды /subscriptions и /referral';

export function CommandsSection({ view, on, busy, onChange }: Props) {
  return (
    <section className="sec kb-buy" aria-labelledby="kb-cmd-h">
      <div className="toggle-row">
        <Switch on={on} onToggle={() => onChange(!on)} label={TITLE} describedBy="kb-cmd-d" disabled={busy} />
        <div>
          <span id="kb-cmd-h" style={{ fontWeight: 600 }}>
            {TITLE}
          </span>
          <span id="kb-cmd-d" className="cap">
            /subscriptions открывает подписки клиента, /referral — «Пригласить друга». Обе команды появятся в меню команд Telegram у всех ботов сервиса. Выключено — они открывают главное меню.
          </span>
          {view.off ? (
            <span className={on ? 'warn-line' : 'cap'}>
              {view.off}. <Link to="/admin/modules">Модули</Link>
            </span>
          ) : null}
        </div>
      </div>
    </section>
  );
}
