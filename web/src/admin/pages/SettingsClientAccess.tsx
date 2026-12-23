import { useCallback, useEffect, useState, type ReactNode } from 'react';
import { Link } from 'react-router';
import { api, ApiError } from '../../lib/api';
import type { ModuleConfig, ModulesData } from '../modules/model';
import { useSession } from '../session';
import { Switch } from '../ui';
import '../form.css';
import './admins.css';
import { bonusLimitText, unitOf } from './emailReminder';
import { SettingsLayout } from './SettingsLayout';
import { TelegramButtons } from './TelegramButtons';
import { loadTelegramBonus, saveTelegramBonus, telegramBonusChanged, telegramBonusMinor, telegramBonusRaw, type TelegramBonusView } from './telegramBonus';

type Access = { miniapp: boolean; miniapp_fullscreen: boolean; menu_button: boolean; site_login: boolean; self_devices: boolean; self_reissue: boolean; self_delete?: boolean; locations: boolean; access_codes?: boolean; site_link?: boolean; buy_ask?: boolean; guest_buy?: boolean };
type Core = { settings?: { public_url?: string | null } };

const LOGIN_TEXT: Record<string, string> = {
  password: 'по почте и паролю',
  password_confirm: 'по почте и паролю, при регистрации почта подтверждается кодом из письма',
  password_closed: 'по почте и паролю; регистрация по почте закрыта, пока письма не отправляются',
  code: 'по почте, кодом из письма',
};

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function Toggle({ title, text, note, on, busy, onToggle }: { title: string; text: string; note?: ReactNode; on: boolean; busy: boolean; onToggle: () => void }) {
  return (
    <div className="row adm-row">
      <span className="adm-who">
        <span className="adm-email">{title}</span>
        <span className="adm-status">{text}</span>
        {note}
      </span>
      <span className="adm-acts">
        <Switch on={on} onToggle={onToggle} label={title} disabled={busy} />
      </span>
    </div>
  );
}

const TELEGRAM_BONUS_HINT =
  'Пусто — без бонуса. Клиентам сайта без Telegram кабинет показывает карточку «Привяжите Telegram» с суммой, её можно скрыть на 30 дней. Бонус приходит на баланс сразу после подтверждения в боте, один раз на клиента и на аккаунт Telegram. Заблокированным и при привязке администратором не начисляется, при отвязке не снимается.';

function TelegramBonusRow({ view, onSaved }: { view: TelegramBonusView; onSaved: (view: TelegramBonusView) => void }) {
  const [raw, setRaw] = useState(() => telegramBonusRaw(view));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const minor = telegramBonusMinor(raw, view.currency);
  const bad = minor === 'bad';
  const changed = telegramBonusChanged(view, raw);

  const save = async () => {
    if (minor === 'bad' || !changed || busy) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const saved = await saveTelegramBonus(minor);
      onSaved(saved);
      setRaw(telegramBonusRaw(saved));
    } catch (err) {
      setError(failText(err, 'Не сохранилось'));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="row">
      <label htmlFor="tg-bonus" className="rl">
        Бонус за привязку Telegram
      </label>
      <div className="rc">
        <span className="gen-line">
          <input
            id="tg-bonus"
            className="fld num"
            style={{ width: 110 }}
            inputMode="decimal"
            placeholder="0"
            value={raw}
            aria-invalid={bad}
            aria-describedby="tg-bonus-hint"
            onChange={(e) => {
              setRaw(e.target.value);
              setError(null);
            }}
            onKeyDown={(e) => {
              if (e.key === 'Enter') {
                void save();
              }
            }}
            disabled={busy}
          />
          <span className="muted">{unitOf(view.currency)}</span>
          {changed ? (
            <button type="button" className="btn-main btn" onClick={() => void save()} disabled={busy}>
              Сохранить
            </button>
          ) : null}
        </span>
        <span id="tg-bonus-hint" className={bad || error ? 'err' : 'cap'} role={error ? 'alert' : undefined}>
          {bad ? `Сумма от 0 до ${bonusLimitText(view.currency)}` : (error ?? TELEGRAM_BONUS_HINT)}
        </span>
      </div>
    </div>
  );
}

export function SettingsClientAccess() {
  const siteOpen = useSession().me.site_open === true;
  const [access, setAccess] = useState<Access | null>(null);
  const [telegramBonus, setTelegramBonus] = useState<TelegramBonusView | null>(null);
  const [publicUrl, setPublicUrl] = useState<string | null>(null);
  const [mailMode, setMailMode] = useState<string>('password');
  const [oauthOn, setOauthOn] = useState(false);
  const [several, setSeveral] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [turn, setTurn] = useState(0);

  const load = useCallback(async () => {
    try {
      const [next, core, mail, modules, bonus, multi] = await Promise.all([
        api<Access>('/api/admin/settings/client_access'),
        api<Core>('/api/admin/settings/core'),
        api<ModuleConfig>('/api/admin/modules/mail/config').catch(() => null),
        api<ModulesData>('/api/admin/modules').catch(() => null),
        loadTelegramBonus().catch(() => null),
        api<{ enabled: boolean }>('/api/admin/settings/multi_subscriptions').catch(() => null),
      ]);
      setAccess(next);
      setTelegramBonus(bonus);
      setPublicUrl(core.settings?.public_url ?? null);
      const mailOn = modules?.modules.find((m) => m.info.id === 'mail')?.active ?? false;
      const transport = String(mail?.config.transport ?? 'none');
      const login = mail?.config.login;
      const sends = mailOn && transport !== 'none';
      const confirm = mail?.config.confirm_signup === true && login === 'password';
      setMailMode(sends && login !== 'password' ? 'code' : confirm ? (sends ? 'password_confirm' : 'password_closed') : 'password');
      setOauthOn(modules?.modules.find((m) => m.info.id === 'oauth')?.active ?? false);
      setSeveral(multi?.enabled !== false);
      setError(null);
    } catch (err) {
      setError(failText(err, 'Настройки не загрузились'));
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const flip = async (key: keyof Access) => {
    if (!access || busy) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      setAccess(await api<Access>('/api/admin/settings/client_access', { method: 'PUT', body: { ...access, [key]: !access[key] } }));
      if (key === 'miniapp' || key === 'menu_button') {
        setTurn((value) => value + 1);
      }
    } catch (err) {
      setError(failText(err, 'Не сохранилось'));
    } finally {
      setBusy(false);
    }
  };

  if (!access) {
    return (
      <SettingsLayout>
        {error ? (
          <p className="err" role="alert">
            {error}
          </p>
        ) : (
          <p className="muted">Загружаем…</p>
        )}
      </SettingsLayout>
    );
  }

  const base = (publicUrl ?? '').trim().replace(/\/+$/, '');
  const httpsReady = base.startsWith('https://');
  const appUrl = `${base}/app`;
  const miniText = !access.miniapp
    ? 'Выключено: в боте нет кнопок приложения, а открыть его по ссылке нельзя.'
    : httpsReady
      ? `Кнопка «Открыть приложение» в меню бота ведёт на ${appUrl}`
      : 'Включено, но у сайта нет адреса с https: без него Telegram не откроет приложение.';

  return (
    <SettingsLayout>
      <div className="sec-stack">
        {error ? (
          <p className="err" role="alert">
            {error}
          </p>
        ) : null}
        <section className="sec" aria-labelledby="mini-h">
          <div className="sec-head">
            <h2 id="mini-h" className="section-title">
              Мини-приложение
            </h2>
            <span className="muted">Открывается только внутри Telegram, из бота. Вход без пароля: Telegram сам подтверждает клиента.</span>
          </div>
          <Toggle title="Мини-приложение в Telegram" text={miniText} on={access.miniapp} busy={busy} onToggle={() => void flip('miniapp')} />
          {access.miniapp ? (
            <Toggle
              title="Открывать на весь экран"
              text={
                access.miniapp_fullscreen
                  ? 'На телефоне приложение само просит полный экран при каждом входе, нужен Telegram с ноября 2024 года или новее. На компьютере — как выбрано в @BotFather.'
                  : 'Выключено: приложение открывается так, как выбрано в @BotFather.'
              }
              on={access.miniapp_fullscreen}
              busy={busy}
              onToggle={() => void flip('miniapp_fullscreen')}
            />
          ) : null}
          {access.miniapp ? (
            <Toggle
              title="Кнопка рядом с полем ввода"
              text={
                access.menu_button
                  ? 'Открывает приложение прямо из чата с ботом.'
                  : 'Выключена: на её месте обычное «Меню» с командами. Приложение открывается кнопкой в меню бота.'
              }
              on={access.menu_button}
              busy={busy}
              onToggle={() => void flip('menu_button')}
            />
          ) : null}
          <TelegramButtons turn={turn} miniapp={access.miniapp} appUrl={httpsReady ? appUrl : null} />
          <div className="row">
            <span className="cap">
              Баннеры, порядок блоков, меню внизу и профиль настраиваются в{' '}
              <Link className="link" to="/admin/settings/miniapp">
                «Мини-приложении»
              </Link>
              .
            </span>
          </div>
          {access.miniapp && !httpsReady ? (
            <div className="row">
              <span className="cap">
                Адрес сайта задаётся на сервере командой <code className="mono">stealthnet domain</code>, текущий виден в{' '}
                <Link className="link" to="/admin/settings/general">
                  «Общих»
                </Link>
                .
              </span>
            </div>
          ) : null}
        </section>
        <section className="sec" aria-labelledby="site-h">
          <div className="sec-head">
            <h2 id="site-h" className="section-title">
              Вход на сайт
            </h2>
            <span className="muted">Кабинет на сайте: подписка, оплата и поддержка в браузере.</span>
          </div>
          <Toggle
            title="Пускать в кабинет на сайте"
            text={access.site_login ? 'Клиенты входят на сайте. Уже открытые сессии работают.' : 'Выключено: вход на сайте закрыт, открытые сессии кабинета завершены.'}
            on={access.site_login}
            busy={busy}
            onToggle={() => void flip('site_login')}
          />
          {access.site_login ? (
            <Toggle
              title="Вход по коду доступа"
              text={
                access.access_codes
                  ? 'Клиенты из STEALTHNET SOFTWARE один раз входят по коду SN-… и привязывают Telegram или почту.'
                  : 'Выключено: строки «Войти по коду» на сайте нет, коды не принимаются. Нужно только после переноса кодов из STEALTHNET SOFTWARE.'
              }
              on={access.access_codes === true}
              busy={busy}
              onToggle={() => void flip('access_codes')}
            />
          ) : null}
          {access.site_login ? (
            <div className="row">
              <span className="rc">
                <span className="cap">Через Telegram: бот присылает запрос на вход, клиент подтверждает его.</span>
                <span className="cap">
                  По почте: {LOGIN_TEXT[mailMode] ?? LOGIN_TEXT.password}.{' '}
                  <Link className="link" to="/admin/settings/mail">
                    Изменить
                  </Link>
                </span>
                <span className="cap">
                  Через Google, Apple и Яндекс: {oauthOn ? 'включено' : 'выключено'}.{' '}
                  <Link className="link" to="/admin/modules/oauth">
                    {oauthOn ? 'Настроить' : 'Включить'}
                  </Link>
                </span>
              </span>
            </div>
          ) : null}
          {access.site_login ? (
            <Toggle
              title="Ссылка «На сайт» в кабинете"
              text={
                !access.site_link
                  ? 'Выключена. Если включить, в шапке кабинета появится ссылка на главную страницу сайта.'
                  : siteOpen
                    ? 'В шапке кабинета есть ссылка на главную страницу сайта.'
                    : 'Клиенты ссылку пока не видят: на главной открывается кабинет. Что открывать, выбирают в «Настройки → Лендинг».'
              }
              on={access.site_link === true}
              busy={busy}
              onToggle={() => void flip('site_link')}
            />
          ) : null}
          {access.site_login && telegramBonus ? <TelegramBonusRow view={telegramBonus} onSaved={setTelegramBonus} /> : null}
          <div className="row">
            <span className="cap">
              Свой CSS кабинета настраивается в{' '}
              <Link className="link" to="/admin/settings/cabinet">
                «Кабинете на сайте»
              </Link>
              .
            </span>
          </div>
        </section>
        <section className="sec" aria-labelledby="buy-h">
          <div className="sec-head">
            <h2 id="buy-h" className="section-title">
              Покупка и продление
            </h2>
            <span className="muted">Кабинет на сайте и мини-приложение.</span>
          </div>
          <Toggle
            title="Сначала спрашивать: продлить или оформить новую"
            text={
              access.buy_ask
                ? 'Клиент с подпиской сначала выбирает «Продлить подписку» или «Оформить новую подписку», потом видит подписки и тарифы.'
                : 'Выключено: клиент с подпиской сразу видит тарифы и список, что продлить.'
            }
            note={
              several ? null : (
                <span className={access.buy_ask ? 'warn-line' : 'cap'}>
                  Сейчас у клиента может быть только одна подписка, поэтому вопроса не будет. <Link to="/admin/tariffs">Тарифы</Link>
                </span>
              )
            }
            on={access.buy_ask === true}
            busy={busy}
            onToggle={() => void flip('buy_ask')}
          />
          <Toggle
            title="Покупка без регистрации"
            text={
              access.guest_buy
                ? 'На сайте тариф оплачивают без входа: клиент указывает почту и получает на неё ключ и вход в кабинет.'
                : 'Выключено: перед оплатой на сайте нужно войти или зарегистрироваться. Для включения нужны отправка писем, адрес сайта с https и способ оплаты для сайта.'
            }
            on={access.guest_buy === true}
            busy={busy}
            onToggle={() => void flip('guest_buy')}
          />
          <div className="row">
            <span className="cap">
              Вопрос «продлить или новая» для бота настраивается отдельно:{' '}
              <Link className="link" to="/admin/settings/bot/layout">
                «Бот», вкладка «Порядок кнопок»
              </Link>
              .
            </span>
          </div>
        </section>
        <section className="sec" aria-labelledby="self-h">
          <div className="sec-head">
            <h2 id="self-h" className="section-title">
              Что клиент может сам
            </h2>
            <span className="muted">Выключенное действие пропадает в боте, кабинете и мини-приложении. Сделать его сможет только поддержка из админки.</span>
          </div>
          <Toggle
            title="Отключать свои устройства"
            text="Освободить место под новое устройство без обращения в поддержку."
            on={access.self_devices}
            busy={busy}
            onToggle={() => void flip('self_devices')}
          />
          <Toggle
            title="Выпускать новую ссылку подписки"
            text="Старая ссылка перестаёт работать, все устройства подключаются заново."
            on={access.self_reissue}
            busy={busy}
            onToggle={() => void flip('self_reissue')}
          />
          <Toggle
            title="Удалять свои подписки"
            text={
              access.self_delete
                ? 'В кабинете и мини-приложении есть «Удалить». Остаток срока пропадает, деньги не возвращаются, отключённую вами подписку клиент удалить не может.'
                : 'Выключено: клиент может только переименовать подписку и убрать закончившуюся в архив. В боте удаления нет.'
            }
            on={access.self_delete === true}
            busy={busy}
            onToggle={() => void flip('self_delete')}
          />
        </section>
        <section className="sec" aria-labelledby="see-h">
          <div className="sec-head">
            <h2 id="see-h" className="section-title">
              Что видит клиент
            </h2>
            <span className="muted">Лендинг, кабинет и мини-приложение.</span>
          </div>
          <Toggle
            title="Показывать доступные локации"
            text={
              access.locations
                ? 'Страны серверов видны у тарифов на лендинге, в подписке в кабинете и у вариантов пробного периода.'
                : 'Выключено: стран серверов не видно ни на лендинге, ни в кабинете, ни в мини-приложении. В блоке лендинга «Серверы и приложения» остаются только приложения.'
            }
            on={access.locations}
            busy={busy}
            onToggle={() => void flip('locations')}
          />
          <div className="row">
            <span className="cap">
              В приложении для VPN серверы из подписки видны всегда. Их названия задаются во вкладке{' '}
              <Link className="link" to="/admin/infra/hosts">
                «Хосты»
              </Link>
              .
            </span>
          </div>
        </section>
      </div>
    </SettingsLayout>
  );
}
