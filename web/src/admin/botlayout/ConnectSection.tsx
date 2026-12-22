import { Link } from 'react-router';
import { Icon } from '../../lib/icons';
import { usePhone } from '../../lib/media';
import { Switch } from '../ui';
import { firstPicks, togglePick, type ConnectState, type ConnectView } from './model';

type Props = {
  view: ConnectView;
  state: ConnectState;
  busy: boolean;
  onChange: (next: ConnectState) => void;
};

export function ConnectSection({ view, state, busy, onChange }: Props) {
  const places = view.platforms.filter((place) => place.apps.length > 0);
  const phone = usePhone();
  const picks = state.picks;
  const locked = view.off !== null && !state.on;
  return (
    <section className="sec kb-connect" aria-labelledby="kb-connect-h">
      <div className="toggle-row">
        <Switch on={state.on} onToggle={() => onChange({ ...state, on: !state.on })} label="Подключение прямо в боте" describedBy="kb-connect-d" disabled={busy || locked} />
        <div>
          <span id="kb-connect-h" style={{ fontWeight: 600 }}>
            Подключение прямо в боте
          </span>
          <span id="kb-connect-d" className="cap">
            Кнопка подключения на экране подписки открывает этот экран: клиент скачивает приложение и одним нажатием добавляет в него подписку. Выключено — кнопка ведёт на страницу подписки.
          </span>
          {view.off ? (
            <span className="warn-line">
              {view.off}. <Link to="/admin/settings/general">Адрес сервиса</Link>
            </span>
          ) : null}
        </div>
      </div>
      <div className="toggle-row">
        <Switch on={state.menu} onToggle={() => onChange({ ...state, menu: !state.menu })} label="Кнопка в главном меню" describedBy="kb-connect-m" disabled={busy || (!state.on && !state.menu)} />
        <div>
          <span style={{ fontWeight: 600 }}>Кнопка в главном меню</span>
          <span id="kb-connect-m" className="cap">
            В меню бота появится отдельная кнопка «Подключиться»: она сразу открывает этот экран. Клиенту без действующей подписки — покупку.
          </span>
        </div>
      </div>
      <div className="toggle-row">
        <Switch
          on={state.other}
          onToggle={() => onChange({ ...state, other: !state.other })}
          label="Кнопка «Подключить другое устройство»"
          describedBy="kb-connect-o"
          disabled={busy || (view.off !== null && !state.other)}
        />
        <div>
          <span style={{ fontWeight: 600 }}>Кнопка «Подключить другое устройство»</span>
          <span id="kb-connect-o" className="cap">
            На экране подписки появится кнопка: бот пришлёт QR-код и ссылку на страницу с приложением и инструкцией. Ссылка работает 24 часа, входить никуда не нужно. Работает и без подключения прямо в боте.
          </span>
        </div>
      </div>
      <div className="row">
        <span className="rl">Приложения в боте</span>
        <div className="rc">
          <span className="segs" role="group" aria-label="Какие приложения показывать">
            <button type="button" aria-pressed={picks === null} disabled={busy} onClick={() => onChange({ ...state, picks: null })}>
              Первое для каждого устройства
            </button>
            <button type="button" aria-pressed={picks !== null} disabled={busy} onClick={() => onChange({ ...state, picks: picks ?? firstPicks(view) })}>
              Выбрать самим
            </button>
          </span>
          {picks === null ? null : (
            <div className="kb-picks">
              {places.map((place) => {
                const known = place.apps.filter((app) => (picks[place.platform] ?? []).includes(app.id));
                const list = (
                  <span className="kb-pick-list">
                    {place.apps.map((app) => {
                      const on = known.includes(app);
                      return (
                        <label key={app.id} className="kb-pick-app">
                          <input
                            type="checkbox"
                            checked={on}
                            disabled={busy || (!on && known.length >= view.picks_max)}
                            onChange={() => onChange({ ...state, picks: togglePick(view, picks, place.platform, app.id) })}
                          />
                          <span>{app.name}</span>
                        </label>
                      );
                    })}
                  </span>
                );
                if (phone) {
                  return (
                    <details key={place.platform} className="kb-pick kb-pick-fold">
                      <summary>
                        <span className="kb-pick-text">
                          <span>{place.title}</span>
                          <span className="cap">{known.length ? known.map((app) => app.name).join(', ') : `Первое в списке: ${place.apps[0]?.name ?? ''}`}</span>
                        </span>
                        <Icon name="chevron-down" size={18} />
                      </summary>
                      {list}
                    </details>
                  );
                }
                return (
                  <fieldset key={place.platform} className="kb-pick">
                    <legend className="cap">{place.title}</legend>
                    {list}
                  </fieldset>
                );
              })}
            </div>
          )}
          {picks !== null && Object.keys(picks).length === 0 ? <span className="cap">Ничего не отмечено: бот покажет первое приложение для каждого устройства.</span> : null}
          <span className="cap">
            {places.length ? `Список приложений, их магазины и ссылки — в «Настройки → Remnawave → Страница подключения».${picks ? ` Для одного устройства — не больше ${view.picks_max}.` : ''}` : 'В списке приложений ничего нет, поэтому в боте останутся только ключ и страница подключения.'}{' '}
            <Link to="/admin/settings/remnawave">Список приложений</Link>
          </span>
        </div>
      </div>
    </section>
  );
}
