import { Link } from 'react-router';
import { Switch } from '../ui';
import type { BuyView } from './model';

type Props = {
  view: BuyView;
  on: boolean;
  web: boolean;
  busy: boolean;
  onChange: (next: boolean) => void;
};

export function BuySection({ view, on, web, busy, onChange }: Props) {
  return (
    <section className="sec kb-buy" aria-labelledby="kb-buy-h">
      <div className="toggle-row">
        <Switch on={on} onToggle={() => onChange(!on)} label="Сначала спрашивать: продлить или оформить новую" describedBy="kb-buy-d" disabled={busy} />
        <div>
          <span id="kb-buy-h" style={{ fontWeight: 600 }}>
            Сначала спрашивать: продлить или оформить новую
          </span>
          <span id="kb-buy-d" className="cap">
            Клиент с подпиской сначала выбирает «Продлить» или «Новая подписка». Список подписок открывается после «Продлить», а если подписка одна — сразу её продление. Выключено — список открывается сразу, под ним кнопка «Новая подписка».
          </span>
          {view.off ? (
            <span className={on ? 'warn-line' : 'cap'}>
              {view.off}. <Link to="/admin/tariffs">Тарифы</Link>
            </span>
          ) : null}
          {on && web && !view.off ? <span className="cap">В веб-режиме «Продлить или сменить тариф» в меню открывает мини-приложение. Вопрос останется у кнопок в сообщениях бота.</span> : null}
        </div>
      </div>
    </section>
  );
}
