import { Link } from 'react-router';
import { Switch } from '../ui';
import type { ReferralView } from './model';

type Props = {
  view: ReferralView;
  saved: boolean;
  on: boolean;
  busy: boolean;
  onChange: (next: boolean) => void;
};

export function ReferralSection({ view, saved, on, busy, onChange }: Props) {
  const state = !saved ? 'Стандартный' : view.gift ? 'Стандартный, ваш текст сохранён' : 'Свой';
  return (
    <section className="sec kb-referral" aria-labelledby="kb-referral-h">
      <div className="toggle-row">
        <Switch on={on} onToggle={() => onChange(!on)} label="Показывать вывод и при пустом балансе" describedBy="kb-referral-d" disabled={busy} />
        <div>
          <span id="kb-referral-h" style={{ fontWeight: 600 }}>
            Показывать вывод и при пустом балансе
          </span>
          <span id="kb-referral-d" className="cap">
            Кнопка вывода видна всегда. Если денег не хватает, бот напишет, сколько сейчас на балансе и от какой суммы можно вывести. Выключено — кнопка появляется, только когда на реферальном балансе есть деньги.
          </span>
          {view.off ? (
            <span className={on ? 'warn-line' : 'cap'}>
              {view.off}. <Link to="/admin/modules/referral">Настройки рефералов</Link>
            </span>
          ) : null}
        </div>
      </div>
      <div className="row">
        <span className="rl">Текст экрана</span>
        <div className="rc">
          <span>
            {state} · <Link to="/admin/settings/bot/texts?section=referral">{saved ? 'Изменить' : 'Написать свой'}</Link>
          </span>
          <span className="cap">
            {view.gift
              ? 'Свой текст работает, когда за друзей начисляют проценты. Сейчас за друга даётся подарок, поэтому бот показывает стандартный.'
              : 'В своём тексте можно показать проценты, доход и число приглашённых по уровням, ссылки на бота и на сайт. Есть готовый образец.'}
          </span>
        </div>
      </div>
    </section>
  );
}
