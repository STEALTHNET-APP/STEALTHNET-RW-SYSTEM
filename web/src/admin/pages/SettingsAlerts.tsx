import { useCallback, useEffect, useRef, useState } from 'react';
import { Link } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { NBSP } from '../../lib/format';
import { Switch } from '../ui';
import '../form.css';
import './admins.css';
import { SettingsLayout } from './SettingsLayout';

type Kind = 'support' | 'support_replies' | 'prizes' | 'orders' | 'stars' | 'refunds' | 'withdrawals' | 'payments' | 'traffic' | 'nodes' | 'clients' | 'sales' | 'trials' | 'security' | 'sync' | 'backups' | 'bot' | 'proxy' | 'captcha' | 'domains' | 'support_late' | 'automations' | 'reports' | 'servers' | 'torrents' | 'antishare' | 'blocks' | 'payments_down' | 'revenue_low' | 'carryover';

type Below = 'third' | 'half' | 'two_thirds';

type KindView = { kind: Kind; title: string; default_topic: string; on: boolean; topic: string | null };

type Pending = { topics: number; checks: number; wait_secs: number | null };

type Problem = { rights: boolean; reason: string; closed: string | null };

type View = {
  chat_id: number | null;
  title: string | null;
  forum: boolean;
  topics_problem: Problem | null;
  topics_pending: Pending | null;
  bot_username: string | null;
  kinds: KindView[];
  test_pending: boolean;
  revenue_below?: Below;
};

type Route = { on: boolean; topic: string };

const ABOUT: Record<Kind, string> = {
  support: 'Новое обращение или новое сообщение клиента в старом',
  support_replies: 'Администратор ответил клиенту: кто, в каком обращении и что написал. Ответы ИИ-чата сюда не входят. Несколько ответов в одном обращении приходят одним сообщением',
  prizes: 'Клиенту выпал приз, который выдаёт администратор: в игре из внешнего модуля или в конкурсе. Когда модуль передаст контакты для вручения, придёт ещё одно сообщение',
  orders: 'Подписку не удалось выдать автоматически, платёжная система задержала оплату для проверки или не удалось выяснить, прошло ли списание с карты за автопродление',
  stars: 'Оплата звёздами, которую не получилось сопоставить со счётом',
  refunds: 'Оплату заблокированного клиента вернули автоматически, или подписку после возврата нужно поменять вручную',
  withdrawals: 'Клиент попросил вывести заработанное по рефералке',
  payments: 'Спор или чарджбэк, возврат без привязки к оплате, деньги для ручного зачисления',
  traffic: 'Клиент превысил порог трафика за сутки или за неделю',
  nodes: 'Нода не отвечает дольше минуты. Когда она снова в сети, придёт ещё одно сообщение',
  clients: 'Клиент зарегистрировался в боте, кабинете или мини-приложении. Новые за минуту приходят одним сообщением',
  sales: 'Оплачена покупка, продление, смена тарифа, дополнение или пополнение баланса. Новые за минуту приходят одним сообщением. При оплате с баланса видно, сколько на нём осталось',
  trials: 'Клиент получил пробный период: срок, трафик, устройства и когда он закончится. Новые за минуту приходят одним сообщением',
  security: 'Вход администратора по коду из приложения закрылся после неверных кодов: 5 за 15 минут или 20 за сутки. Пароль при этом ввели верно',
  sync: 'Закончился или остановился перенос клиентов и подписок в Remnawave или забор из неё: сколько создано, исправлено и пропущено',
  backups: 'Резервная копия не сделана или не ушла в Telegram или S3, панель восстановлена из копии или восстановление не прошло. Файлы копий бот кладёт в эту же тему, если в «Резервных копиях» выбрана отправка в группу уведомлений',
  bot: 'Telegram дольше 5 минут не может доставить обновления на вебхук бота, бот сам вернулся к опросу или вебхук снова работает; бот заблокировал аккаунты за флуд или отложил регистрации из-за наплыва новых аккаунтов',
  proxy: 'Исходящий прокси из «Настройки → Общие» две минуты не отвечает или снова заработал. Если Telegram идёт через этот прокси, сообщение о сбое бот пробует отправить напрямую',
  captcha: 'Сервис капчи из «Антибота» не отвечает, не принял ключ или капчу прошли на домене не из списка. Не чаще одного сообщения в час',
  domains: 'Модуль «Домены и сертификаты»: TLS-сертификат или регистрация домена скоро закончится, уже закончились или сертификат не проходит проверку. По каждому домену — одно сообщение на порог (по умолчанию за 14 и за 3 дня), одно при окончании и одно, когда всё снова в порядке',
  support_late: 'Клиент ждёт ответа дольше срока из модуля «Очередь и SLA»: тема, срок и у кого обращение в работе. Об одном ожидании — одно сообщение. Есть, пока модуль включён',
  automations: 'Правило из «Автоматизаций» дошло до шага «Уведомить администраторов» или встало на паузу, упёршись в предел срабатываний',
  antishare: 'Модуль «Анти-шаринг» заметил подписку, которой, похоже, пользуются посторонние: имя клиента, причина и балл. Адресов в сообщении нет. Об одной подписке — одно сообщение, пока она в списке. Есть, пока модуль включён',
  reports: 'Сводка за день, неделю или месяц с изменением к прошлому периоду: деньги, клиенты, продления, поддержка. Дни и время — на странице модуля «Каналы уведомлений», цифры — из «Бизнес-аналитики»',
  servers: 'Модуль «Мониторинг серверов»: сервер не на связи, под атакой или перегружен, кончается память или место на диске. Когда всё снова в порядке, придёт ещё одно сообщение. Пороги у каждого сервера свои, уведомления по одному серверу можно выключить: «Инфраструктура → Серверы»',
  torrents: 'Модуль «Торренты»: ноды заметили торренты у клиента. Кто, на какой ноде и сколько отчётов за 7 дней, без адреса. Об одном клиенте — не чаще раза в сутки',
  blocks: 'Модуль «Блокировки»: у клиента появилось устройство из списка блокировок, и что панель с ним сделала. Без кода устройства и адреса. Об одном клиенте и одном устройстве — не чаще раза в сутки',
  payments_down: 'Платёжная система перестала выставлять счета, или счета создаются, а оплат давно нет. Панель сравнивает с тем, как через эту систему платят обычно, поэтому при малом числе оплат сообщит только об ошибках. Одно сообщение о сбое и одно, когда оплаты пошли снова',
  revenue_low: 'За день пришло заметно меньше, чем в такие же дни недели к этому часу. С 10:00 до 23:00, не больше одного сообщения в день. Нужны три недели истории и хотя бы 10 оплат к этому часу',
  carryover: 'Модуль «Перенос подписки»: клиент прислал заявку на перенос из другого сервиса. Кто, какой сервис и до какой даты оплачено. Есть, пока модуль включён',
};

const BELOW: Array<[Below, string]> = [
  ['two_thirds', 'Когда ниже на треть'],
  ['half', 'Когда ниже вдвое'],
  ['third', 'Когда ниже втрое'],
];

const CHECKS = 10;
const CHECK_EVERY = 2000;
const WATCH = 120;
const WATCH_EVERY = 5000;
const HOLD_SECS = 300;

const pause = (ms: number) => new Promise((resolve) => window.setTimeout(resolve, ms));

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function waitText(secs: number): string {
  return secs < 60 ? `${secs}${NBSP}с` : `${Math.ceil(secs / 60)}${NBSP}мин`;
}

function problemText(problem: Problem): string {
  if (problem.closed) {
    return problem.rights
      ? `Тема «${problem.closed}» закрыта в Telegram, а открыть её бот не может: у него нет права «Управление темами». Пока её уведомления приходят в общий чат. Откройте тему или дайте право и нажмите «Отправить проверку».`
      : `Тема «${problem.closed}» закрыта в Telegram, открыть её не получилось, Telegram ответил: ${problem.reason}. Пока её уведомления приходят в общий чат.`;
  }
  return problem.rights
    ? 'Темы не создались: бот не администратор группы или у него нет права «Управление темами». Пока всё приходит в общий чат. Дайте право и нажмите «Отправить проверку».'
    : `Темы не создались, Telegram ответил: ${problem.reason}. Пока всё приходит в общий чат.`;
}

function checkedText(problem: Problem): string {
  return problem.closed ? `Тема «${problem.closed}» закрыта, проверка для неё пришла в общий чат` : 'Проверка пришла в общий чат: темы не создались';
}

function pendingText(pending: Pending): string {
  if (pending.topics === 0) {
    return `Бот отправляет проверку по темам, осталось: ${pending.checks}.`;
  }
  const left = `Темы ещё создаются, осталось: ${pending.topics}.`;
  if (pending.wait_secs === null) {
    return `${left} Бот создаёт их по очереди, чтобы не упереться в лимит Telegram.`;
  }
  const meanwhile = pending.wait_secs > HOLD_SECS ? 'Пока уведомления для них приходят в общий чат.' : 'Уведомления для них придут, когда темы появятся.';
  return `${left} Telegram попросил паузу, бот продолжит через ${waitText(pending.wait_secs)}. ${meanwhile}`;
}

function routesOf(view: View): Record<string, Route> {
  return Object.fromEntries(view.kinds.map((k) => [k.kind, { on: k.on, topic: k.topic ?? '' }]));
}

export function SettingsAlerts() {
  const [view, setView] = useState<View | null>(null);
  const [routes, setRoutes] = useState<Record<string, Route>>({});
  const [below, setBelow] = useState<Below>('half');
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<{ text: string; bad: boolean } | null>(null);
  const [busy, setBusy] = useState(false);
  const [link, setLink] = useState<{ link: string; expires_at: string } | null>(null);
  const [ask, setAsk] = useState(false);
  const waiting = useRef<number | null>(null);
  const round = useRef(0);

  const load = useCallback(async () => {
    try {
      const next = await api<View>('/api/admin/alerts');
      setView(next);
      setRoutes(routesOf(next));
      setBelow(next.revenue_below ?? 'half');
      setError(null);
      return next;
    } catch (err) {
      setError(failText(err, 'Настройки уведомлений не загрузились'));
      return null;
    }
  }, []);

  useEffect(() => {
    const mine = round.current;
    void load().then((next) => {
      if (next?.topics_pending && mine === round.current) {
        void watch(mine, false);
      }
    });
    return () => {
      round.current += 1;
      if (waiting.current) {
        window.clearInterval(waiting.current);
      }
    };
  }, [load]);

  const stopWaiting = () => {
    if (waiting.current) {
      window.clearInterval(waiting.current);
      waiting.current = null;
    }
  };

  const connect = async () => {
    setBusy(true);
    setStatus(null);
    try {
      const res = await api<{ link: string; expires_at: string }>('/api/admin/alerts/link', { method: 'POST', body: {} });
      setLink(res);
      window.open(res.link, '_blank', 'noopener');
      stopWaiting();
      waiting.current = window.setInterval(async () => {
        const next = await api<View>('/api/admin/alerts').catch(() => null);
        if (next?.chat_id) {
          stopWaiting();
          setLink(null);
          setView(next);
          setRoutes(routesOf(next));
          setBelow(next.revenue_below ?? 'half');
          setStatus({ text: `Группа «${next.title ?? 'без названия'}» подключена`, bad: false });
        }
      }, 3000);
    } catch (err) {
      setStatus({ text: failText(err, 'Ссылка для подключения не получена'), bad: true });
    } finally {
      setBusy(false);
    }
  };

  const disconnect = async () => {
    setBusy(true);
    try {
      const next = await api<View>('/api/admin/alerts/link', { method: 'DELETE' });
      setView(next);
      setRoutes(routesOf(next));
      setBelow(next.revenue_below ?? 'half');
      setAsk(false);
      setStatus({ text: 'Группа отключена, уведомления больше не отправляются', bad: false });
    } catch (err) {
      setStatus({ text: failText(err, 'Группа не отключилась'), bad: true });
    } finally {
      setBusy(false);
    }
  };

  const watch = async (mine: number, report: boolean) => {
    for (let step = 0; step < WATCH; step += 1) {
      await pause(step === 0 ? CHECK_EVERY : WATCH_EVERY);
      const next = await api<View>('/api/admin/alerts').catch(() => null);
      if (mine !== round.current) {
        return;
      }
      if (!next) {
        continue;
      }
      setView((old) => (old ? { ...old, chat_id: next.chat_id, title: next.title, forum: next.forum, topics_problem: next.topics_problem, topics_pending: next.topics_pending } : next));
      if (next.topics_problem || !next.topics_pending) {
        if (report) {
          setStatus(next.topics_problem ? { text: checkedText(next.topics_problem), bad: true } : { text: 'Проверка отправлена в группу', bad: false });
        }
        return;
      }
      if (report) {
        setStatus({ text: 'Проверка уходит в группу по мере создания тем', bad: false });
      }
    }
  };

  const follow = async () => {
    const mine = (round.current += 1);
    for (let step = 0; step < CHECKS; step += 1) {
      await pause(CHECK_EVERY);
      const seen = await api<View>('/api/admin/alerts').catch(() => null);
      if (mine !== round.current) {
        return;
      }
      if (seen && !seen.test_pending) {
        await watch(mine, true);
        return;
      }
    }
    setStatus({ text: 'Бот пока не отправил проверку. Посмотрите, работает ли он: «Настройки → Бот»', bad: true });
  };

  const test = async () => {
    setBusy(true);
    try {
      await api('/api/admin/alerts/test', { method: 'POST', body: {} });
      setStatus({ text: 'Проверка отправится в группу в течение нескольких секунд', bad: false });
      void follow();
    } catch (err) {
      setStatus({ text: failText(err, 'Проверку не удалось запросить'), bad: true });
    } finally {
      setBusy(false);
    }
  };

  const save = async () => {
    if (!view) {
      return;
    }
    setBusy(true);
    setStatus(null);
    try {
      const next = await api<View>('/api/admin/alerts', {
        method: 'PUT',
        body: { routes: view.kinds.map((k) => ({ kind: k.kind, on: routes[k.kind]?.on ?? k.on, topic: routes[k.kind]?.topic ?? '' })), revenue_below: below },
      });
      setView(next);
      setRoutes(routesOf(next));
      setBelow(next.revenue_below ?? 'half');
      setStatus({ text: 'Сохранено', bad: false });
    } catch (err) {
      setStatus({ text: failText(err, 'Настройки не сохранились'), bad: true });
    } finally {
      setBusy(false);
    }
  };

  if (!view) {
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

  const linked = view.chat_id !== null;
  const problem = view.topics_problem;
  const edit = (kind: string, patch: Partial<Route>) => {
    setRoutes({ ...routes, [kind]: { ...(routes[kind] ?? { on: true, topic: '' }), ...patch } });
    setStatus(null);
  };

  return (
    <SettingsLayout>
      <div className="sec-stack">
        <section className="sec" aria-labelledby="alerts-h">
          <div className="sec-head">
            <h2 id="alerts-h" className="section-title">
              Группа для уведомлений
            </h2>
            <span className="muted">
              Бот пишет администраторам в одну группу Telegram о том, что требует внимания. Ещё одну группу, например для менеджеров, можно подключить в модуле{' '}
              <Link className="link" to="/admin/modules/alert_channels">
                «Каналы уведомлений»
              </Link>
            </span>
          </div>
          {linked ? (
            <div className="row adm-row">
              <span className="adm-who">
                <span className="adm-email">{view.title ?? 'Группа без названия'}</span>
                {problem ? (
                  <span className="adm-status warn" role="status">
                    {problemText(problem)}
                  </span>
                ) : view.topics_pending ? (
                  <span className="adm-status" role="status">
                    {pendingText(view.topics_pending)}
                  </span>
                ) : (
                  <span className="adm-status">{view.forum ? 'Темы включены: уведомления раскладываются по темам' : 'Темы выключены: все уведомления приходят в общий чат'}</span>
                )}
                {problem?.rights && view.bot_username ? (
                  <span className="adm-under">
                    <a className="b34 hov" href={`https://t.me/${view.bot_username}?startgroup&admin=manage_topics`} target="_blank" rel="noreferrer">
                      Дать право в Telegram
                    </a>
                  </span>
                ) : null}
              </span>
              <span className="adm-acts">
                <button type="button" className="b34 hov" onClick={() => void test()} disabled={busy}>
                  Отправить проверку
                </button>
                {ask ? null : (
                  <button type="button" className="b34 hov" onClick={() => setAsk(true)} disabled={busy}>
                    Отключить
                  </button>
                )}
              </span>
            </div>
          ) : (
            <div className="row">
              <span className="rc">
                <ol className="alerts-steps">
                  <li>Создайте группу в Telegram. Чтобы раскладывать уведомления по темам, включите в её настройках «Темы».</li>
                  <li>Нажмите «Подключить группу» и выберите эту группу — Telegram добавит в неё бота{view.bot_username ? ` @${view.bot_username}` : ''}.</li>
                  <li>Telegram предложит сделать бота администратором с правом «Управление темами» — оставьте его включённым, иначе бот не создаст темы.</li>
                </ol>
                <span>
                  <button type="button" className="btn-main btn" onClick={() => void connect()} disabled={busy || !view.bot_username}>
                    {link ? 'Получить новую ссылку' : 'Подключить группу'}
                  </button>
                </span>
                {!view.bot_username ? <span className="cap">Сначала подключите бота в разделе «Настройки → Бот».</span> : null}
                {link ? (
                  <span className="cap">
                    Ждём, пока бота добавят в группу. Если Telegram не открылся,{' '}
                    <a className="link" href={link.link} target="_blank" rel="noreferrer">
                      откройте ссылку
                    </a>
                    . Она действует 30 минут.
                  </span>
                ) : null}
              </span>
            </div>
          )}
          {ask ? (
            <div className="row">
              <span className="rc">
                <span className="cap">Бот перестанет писать в группу «{view.title ?? 'без названия'}». Из самой группы его можно удалить вручную.</span>
                <span className="adm-new-fields">
                  <button type="button" className="btn-main btn" onClick={() => void disconnect()} disabled={busy}>
                    Отключить группу
                  </button>
                  <button type="button" className="b34 hov" onClick={() => setAsk(false)} disabled={busy}>
                    Отменить
                  </button>
                </span>
              </span>
            </div>
          ) : null}
        </section>

        <section className="sec" aria-labelledby="alerts-kinds-h">
          <div className="sec-head">
            <h2 id="alerts-kinds-h" className="section-title">
              Что присылать
            </h2>
            <span className="muted">
              {view.forum
                ? 'Тема — куда придёт уведомление. Одинаковое название — одна тема на несколько видов, пустое поле — общий чат. Темы бот создаст сам.'
                : 'Пока в группе нет тем, всё приходит в общий чат. Названия тем пригодятся, когда темы включите.'}
            </span>
          </div>
          {view.kinds.map((k) => {
            const route = routes[k.kind] ?? { on: k.on, topic: k.topic ?? '' };
            return (
              <div key={k.kind} className="row adm-row alerts-kind">
                <span className="adm-who">
                  <span className="adm-email">{k.title}</span>
                  <span className="adm-status">{ABOUT[k.kind]}</span>
                  {k.kind === 'revenue_low' && route.on ? (
                    <select
                      className="field alerts-below"
                      aria-label="Когда сообщать о выручке"
                      value={below}
                      onChange={(e) => setBelow(e.target.value as Below)}
                      disabled={busy}
                    >
                      {BELOW.map(([value, label]) => (
                        <option key={value} value={value}>
                          {label}
                        </option>
                      ))}
                    </select>
                  ) : null}
                </span>
                <span className="adm-acts">
                  <input
                    className="field alerts-topic"
                    aria-label={`Тема для «${k.title}»`}
                    placeholder="Общий чат"
                    maxLength={64}
                    value={route.topic}
                    onChange={(e) => edit(k.kind, { topic: e.target.value })}
                    disabled={busy || !route.on}
                  />
                  <Switch on={route.on} onToggle={() => edit(k.kind, { on: !route.on })} label={k.title} disabled={busy} />
                </span>
              </div>
            );
          })}
        </section>

        <div className="save-row">
          <button type="button" className="btn-main btn" onClick={() => void save()} disabled={busy}>
            {busy ? 'Сохраняем…' : 'Сохранить'}
          </button>
          <span role="status" className={status?.bad ? 'bad' : undefined}>
            {status?.text ?? ''}
          </span>
        </div>
      </div>
    </SettingsLayout>
  );
}
