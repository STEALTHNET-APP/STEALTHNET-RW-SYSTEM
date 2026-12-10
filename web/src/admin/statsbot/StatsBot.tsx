import { useId, useState } from 'react';
import { Link, useNavigate, useSearchParams } from 'react-router';
import { Icon } from '../../lib/icons';
import { usePhone } from '../../lib/media';
import { ConfirmDialog } from '../client/dialogs';
import { PhoneHeader } from '../phone';
import { NoAccess } from '../promo/Promo';
import { useSession } from '../session';
import { Switch } from '../ui';
import { botLine, lastText, moment, sourceNote, useStatsBot, type Data, type Page, type Person, type Waiting } from './model';
import { choices, flipped, ready, telegramId, type Form, type Source } from './people';
import '../form.css';
import '../home/phone.css';
import '../pages/admins.css';
import '../promo/promo.css';
import './statsbot.css';

const HOME = '/admin/m/stats_bot';
const EMPTY: Form = { name: '', telegramId: '', sources: [] };
const ID_HINT = 'Telegram ID человек видит в боте после «Старт». Можно добавить заранее, до первого сообщения.';
const TOKEN_HINT = 'Создайте нового бота в @BotFather и вставьте его токен. Токен основного или дополнительного бота не подойдёт.';
const PANEL_TEXT = 'Запросы принимает обычный бот панели и отвечает только тем, кому открыта статистика. Со своим ботом партнёр не видит магазин.';
const NO_SOURCES = 'Источников пока нет: они появятся, когда в «UTM-метках» заведут ссылку или кто-нибудь придёт по метке.';

type Props = { page: Page; data: Data };

function who(person: { telegram_id: number; username: string | null }) {
  return (
    <>
      <span className="mono">{person.telegram_id}</span>
      {person.username ? ` · @${person.username}` : ''}
    </>
  );
}

function Pick({ all, own, value, onChange, disabled }: { all: Source[]; own: string[]; value: string[]; onChange: (next: string[]) => void; disabled: boolean }) {
  const list = choices(all, own);
  if (!list.length) {
    return <span className="cap">{NO_SOURCES}</span>;
  }
  return (
    <span className="sb-pick">
      {list.map((s) => (
        <label key={s.name} className="key-grant sb-src">
          <input type="checkbox" checked={value.includes(s.name)} onChange={() => onChange(flipped(value, s.name))} disabled={disabled} />
          <span>
            <span className="mono">{s.name}</span> <span className="muted">{sourceNote(s.links)}</span>
          </span>
        </label>
      ))}
    </span>
  );
}

type EditorProps = {
  page: Page;
  data: Data;
  start: Form;
  own: string[];
  save: string;
  send: (form: Form) => Promise<string | null>;
  onClose: () => void;
  onRemove?: () => void;
};

function Editor({ page, data, start, own, save, send, onClose, onRemove }: EditorProps) {
  const [form, setForm] = useState(start);
  const [error, setError] = useState<string | null>(null);
  const run = async () => {
    const fail = await send(form);
    setError(fail);
    if (!fail) {
      onClose();
    }
  };
  return (
    <div className="row acc-row">
      <span className="rc sb-edit">
        <label className="pf-field sb-name">
          <span className="pf-label">Имя в списке</span>
          <input className="field" value={form.name} maxLength={60} onChange={(e) => setForm({ ...form, name: e.target.value })} disabled={data.busy} />
        </label>
        <span className="pf-field" role="group" aria-label="Какие источники можно запрашивать">
          <span className="pf-label">Какие источники можно запрашивать</span>
          <Pick all={page.sources} own={own} value={form.sources} onChange={(sources) => setForm({ ...form, sources })} disabled={data.busy} />
        </span>
        {error ? (
          <span className="err" role="alert">
            {error}
          </span>
        ) : null}
        <span className="acc-acts">
          <button type="button" className="btn-main btn" disabled={data.busy || !ready(form)} onClick={() => void run()}>
            {data.busy ? 'Сохраняем…' : save}
          </button>
          <button type="button" className="btn-line hov" disabled={data.busy} onClick={onClose}>
            Отменить
          </button>
          {onRemove ? (
            <button type="button" className="b40 hov sb-del" disabled={data.busy} onClick={onRemove}>
              Убрать из списка
            </button>
          ) : null}
        </span>
      </span>
    </div>
  );
}

function formOf(person: Person): Form {
  return { name: person.name, telegramId: String(person.telegram_id), sources: person.sources };
}

function formOfWaiting(person: Waiting): Form {
  return { name: person.name, telegramId: String(person.telegram_id), sources: [] };
}

function change(data: Data, id: number) {
  return (form: Form) => data.send('PUT', `/people/${id}`, { name: form.name, sources: form.sources });
}

function grant(data: Data) {
  return (form: Form) => data.send('POST', '/people', { telegram_id: telegramId(form.telegramId), name: form.name, sources: form.sources });
}

function Removal({ person, data, onClose, onDone }: { person: Person; data: Data; onClose: () => void; onDone: () => void }) {
  return (
    <ConfirmDialog
      title="Убрать из списка"
      text={`${person.name}: бот сразу перестанет отвечать. Вернуть доступ можно по Telegram ID.`}
      confirm="Убрать"
      onClose={onClose}
      run={async () => {
        await data.must('DELETE', `/people/${person.telegram_id}`);
        onDone();
      }}
    />
  );
}

function PersonRow({ person, page, data }: Props & { person: Person }) {
  const [open, setOpen] = useState(false);
  const [removing, setRemoving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const flip = async () => setError(await data.send('POST', `/people/${person.telegram_id}/pause`, { paused: !person.paused }));
  return (
    <div className="adm-item">
      <div className={person.paused ? 'row adm-row sb-row sb-off' : 'row adm-row sb-row'}>
        <span className="adm-who">
          <span className="adm-email" title={person.name}>
            {person.name}
          </span>
          <span className="adm-status">{who(person)}</span>
        </span>
        <span className="sb-srcs">
          {person.sources.map((s) => (
            <span key={s} className="mono sb-tag">
              {s}
            </span>
          ))}
        </span>
        <span className="sb-last">
          <span className={person.paused ? 'sb-pause' : person.last_at ? '' : 'muted'}>{lastText(person)}</span>
          {person.last_request && !person.paused ? <span className="muted">{person.last_request}</span> : null}
          {error ? (
            <span className="err" role="alert">
              {error}
            </span>
          ) : null}
        </span>
        <span className="adm-acts sb-acts">
          <button type="button" className="b34 hov" aria-expanded={open} disabled={data.busy} onClick={() => setOpen(!open)}>
            Изменить
          </button>
          <Switch on={!person.paused} onToggle={() => void flip()} label={`Бот отвечает: ${person.name}`} disabled={data.busy} />
        </span>
      </div>
      {open ? (
        <Editor
          page={page}
          data={data}
          start={formOf(person)}
          own={person.sources}
          save="Сохранить"
          send={change(data, person.telegram_id)}
          onClose={() => setOpen(false)}
          onRemove={() => setRemoving(true)}
        />
      ) : null}
      {removing ? <Removal person={person} data={data} onClose={() => setRemoving(false)} onDone={() => setRemoving(false)} /> : null}
    </div>
  );
}

function WaitingRow({ person, page, data }: Props & { person: Waiting }) {
  const [open, setOpen] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const forget = async () => setError(await data.send('DELETE', `/waiting/${person.telegram_id}`));
  return (
    <div className="adm-item">
      <div className="row adm-row sb-row">
        <span className="adm-who">
          <span className="adm-email" title={person.name}>
            {person.name}
          </span>
          <span className="adm-status">{who(person)}</span>
        </span>
        <span className="sb-last sb-wide">
          {`Нажатие «Старт» ${moment(person.asked_at)}`}
          {error ? (
            <span className="err" role="alert">
              {error}
            </span>
          ) : null}
        </span>
        <span className="adm-acts sb-acts">
          <button type="button" className="b34 hov" disabled={data.busy} onClick={() => void forget()}>
            Убрать
          </button>
          <button type="button" className="btn-main btn sb-give" aria-expanded={open} disabled={data.busy} onClick={() => setOpen(!open)}>
            Дать доступ
          </button>
        </span>
      </div>
      {open ? (
        <Editor page={page} data={data} start={formOfWaiting(person)} own={[]} save="Дать доступ" send={grant(data)} onClose={() => setOpen(false)} />
      ) : null}
    </div>
  );
}

function TokenForm({ data, onDone, label }: { data: Data; onDone?: () => void; label: string }) {
  const [token, setToken] = useState('');
  const [error, setError] = useState<string | null>(null);
  const connect = async () => {
    const fail = await data.send('PUT', '/token', { token: token.trim() });
    setError(fail);
    if (!fail) {
      setToken('');
      onDone?.();
    }
  };
  return (
    <form
      className="rc"
      onSubmit={(e) => {
        e.preventDefault();
        void connect();
      }}
    >
      <span className="adm-new-fields">
        <input
          className="field mono"
          aria-label="Токен бота"
          placeholder="Токен 123456789:AA…"
          autoComplete="off"
          spellCheck={false}
          data-lpignore="true"
          value={token}
          onChange={(e) => setToken(e.target.value)}
          disabled={data.busy}
        />
        <button type="submit" className="btn-main btn" disabled={data.busy || !token.trim()}>
          {data.busy ? 'Проверяем…' : label}
        </button>
      </span>
      {error ? (
        <span className="err" role="alert">
          {error}
        </span>
      ) : null}
      <span className="cap">{TOKEN_HINT}</span>
    </form>
  );
}

function Unplug({ data, onDone }: { data: Data; onDone: () => void }) {
  const [asking, setAsking] = useState(false);
  return (
    <>
      <button type="button" className="b40 hov sb-del" disabled={data.busy} onClick={() => setAsking(true)}>
        Отключить бота
      </button>
      {asking ? (
        <ConfirmDialog
          title="Отключить бота"
          text="Этот бот сразу перестанет отвечать, токен удалится из панели. Запросы начнёт принимать обычный бот панели, список людей останется."
          confirm="Отключить"
          onClose={() => setAsking(false)}
          run={async () => {
            await data.must('PUT', '/token', { token: null });
            setAsking(false);
            onDone();
          }}
        />
      ) : null}
    </>
  );
}

function Example({ page }: { page: Page }) {
  return (
    <span className="rc">
      <span className="cap">Как выглядит запрос: начало, конец, источник. {`Время ${page.zone}.`}</span>
      <code className="sb-code mono">{page.example}</code>
    </span>
  );
}

function BotBlock({ page, data }: Props) {
  const [changing, setChanging] = useState(false);
  const { own, can_change: canChange } = page.bot;
  const line = own ? botLine(page.bot) : { head: 'Свой бот не подключён', text: PANEL_TEXT, bad: false };
  return (
    <section className="sec" aria-labelledby="sb-bot">
      <div className="sec-head sb-bot">
        <span className="sb-bot-text">
          <h2 id="sb-bot" className={line.bad ? 'section-title sb-bad' : 'section-title'}>
            {line.head}
          </h2>
          <span className="muted">{line.text}</span>
        </span>
        {own && canChange ? (
          <span className="adm-acts">
            <button type="button" className="b40 hov" aria-expanded={changing} onClick={() => setChanging(!changing)}>
              Сменить бота
            </button>
          </span>
        ) : null}
      </div>
      {own && changing && canChange ? (
        <div className="row acc-row sb-token">
          <TokenForm data={data} label="Заменить" onDone={() => setChanging(false)} />
          <Unplug data={data} onDone={() => setChanging(false)} />
        </div>
      ) : null}
      {!own ? (
        <div className="row adm-new">
          {canChange ? <TokenForm data={data} label="Подключить" /> : <span className="cap">Подключить бота может администратор с правом «Модули».</span>}
        </div>
      ) : null}
      {own || page.people.length ? (
        <div className="row">
          <Example page={page} />
        </div>
      ) : null}
    </section>
  );
}

function AddRow({ page, data }: Props) {
  const [form, setForm] = useState(EMPTY);
  const [picking, setPicking] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const filled = form.name.trim() !== '' && telegramId(form.telegramId) !== null;
  const add = async () => {
    const fail = await grant(data)(form);
    setError(fail);
    if (!fail) {
      setForm(EMPTY);
      setPicking(false);
    }
  };
  return (
    <div className="row adm-new">
      <span className={picking ? 'rc sb-edit' : 'rc'}>
        <span className="adm-new-fields">
          <input
            className="field"
            aria-label="Имя в списке"
            placeholder="Имя, например «Агентство»"
            maxLength={60}
            value={form.name}
            onChange={(e) => setForm({ ...form, name: e.target.value })}
            disabled={data.busy}
          />
          <input
            className="field mono sb-tg"
            aria-label="Telegram ID"
            placeholder="Telegram ID"
            inputMode="numeric"
            value={form.telegramId}
            onChange={(e) => setForm({ ...form, telegramId: e.target.value })}
            disabled={data.busy}
          />
          {picking ? null : (
            <button type="button" className="btn-main btn" disabled={!filled} onClick={() => setPicking(true)}>
              Выбрать источники
            </button>
          )}
        </span>
        {picking ? (
          <>
            <span className="pf-field" role="group" aria-label="Какие источники можно запрашивать">
              <span className="pf-label">Какие источники можно запрашивать</span>
              <Pick all={page.sources} own={[]} value={form.sources} onChange={(sources) => setForm({ ...form, sources })} disabled={data.busy} />
            </span>
            <span className="acc-acts">
              <button type="button" className="btn-main btn" disabled={data.busy || !ready(form)} onClick={() => void add()}>
                {data.busy ? 'Сохраняем…' : 'Дать доступ'}
              </button>
              <button
                type="button"
                className="btn-line hov"
                disabled={data.busy}
                onClick={() => {
                  setPicking(false);
                  setError(null);
                }}
              >
                Отменить
              </button>
            </span>
          </>
        ) : null}
        {error ? (
          <span className="err" role="alert">
            {error}
          </span>
        ) : null}
        {picking ? null : <span className="cap">{ID_HINT}</span>}
      </span>
    </div>
  );
}

const NOBODY = 'Пока никому. Попросите партнёра нажать «Старт» в боте и прислать Telegram ID';
const OPEN_NOTE = 'На чужой источник и на запрос без источника бот не отвечает';
const WAIT_NOTE = 'Люди открыли бота и нажали «Старт», но прав у них пока нет';

function Desk({ page, data }: Props) {
  return (
    <>
      <BotBlock page={page} data={data} />
      {page.waiting.length ? (
        <section className="sec" aria-labelledby="sb-wait">
          <div className="sec-head">
            <h2 id="sb-wait" className="section-title">
              Ждут доступа
            </h2>
            <span className="muted">{WAIT_NOTE}</span>
          </div>
          {page.waiting.map((p) => (
            <WaitingRow key={p.telegram_id} person={p} page={page} data={data} />
          ))}
        </section>
      ) : null}
      <section className="sec" aria-labelledby="sb-people">
        <div className="sec-head">
          <h2 id="sb-people" className="section-title">
            Кому открыта статистика
          </h2>
          <span className="muted">{page.people.length ? OPEN_NOTE : NOBODY}</span>
        </div>
        {page.people.map((p) => (
          <PersonRow key={p.telegram_id} person={p} page={page} data={data} />
        ))}
        <AddRow page={page} data={data} />
      </section>
    </>
  );
}

function PhoneSources({ page, own, value, onChange, disabled }: { page: Page; own: string[]; value: string[]; onChange: (next: string[]) => void; disabled: boolean }) {
  const list = choices(page.sources, own);
  return (
    <section className="hp-group">
      <h2 className="hp-h2">Какие источники можно запрашивать</h2>
      <div className="hp-card hp-list">
        {list.length ? null : <p className="hp-quiet">{NO_SOURCES}</p>}
        {list.map((s) => (
          <label key={s.name} className="sb-prow">
            <span className="hp-text">
              <span className="hp-title mono">{s.name}</span>
              <span className="hp-note muted">{sourceNote(s.links)}</span>
            </span>
            <input type="checkbox" className="sb-pcheck" checked={value.includes(s.name)} onChange={() => onChange(flipped(value, s.name))} disabled={disabled} />
          </label>
        ))}
      </div>
    </section>
  );
}

function PhonePerson({ page, data, target }: Props & { target: string }) {
  const navigate = useNavigate();
  const person = page.people.find((p) => String(p.telegram_id) === target);
  const waiting = page.waiting.find((p) => String(p.telegram_id) === target);
  const [form, setForm] = useState<Form>(person ? formOf(person) : waiting ? formOfWaiting(waiting) : EMPTY);
  const [error, setError] = useState<string | null>(null);
  const [removing, setRemoving] = useState(false);
  const back = () => navigate(HOME, { replace: true });
  const save = async () => {
    const fail = await (person ? change(data, person.telegram_id)(form) : grant(data)(form));
    setError(fail);
    if (!fail) {
      back();
    }
  };
  const flip = async () => {
    if (person) {
      setError(await data.send('POST', `/people/${person.telegram_id}/pause`, { paused: !person.paused }));
    }
  };
  const known = person ?? waiting;
  return (
    <>
      <div className="hp-card sb-pedit">
        <label className="pf-field">
          <span className="pf-label">Имя в списке</span>
          <input className="field" value={form.name} maxLength={60} onChange={(e) => setForm({ ...form, name: e.target.value })} disabled={data.busy} />
        </label>
        {known ? (
          <span className="hp-note muted">{who(known)}</span>
        ) : (
          <label className="pf-field">
            <span className="pf-label">Telegram ID</span>
            <input
              className="field mono"
              inputMode="numeric"
              value={form.telegramId}
              onChange={(e) => setForm({ ...form, telegramId: e.target.value })}
              disabled={data.busy}
            />
            <span className="cap">{ID_HINT}</span>
          </label>
        )}
      </div>
      <PhoneSources page={page} own={person?.sources ?? []} value={form.sources} onChange={(sources) => setForm({ ...form, sources })} disabled={data.busy} />
      {person ? (
        <div className="hp-card hp-list">
          <div className="sb-prow">
            <span className="hp-text">
              <span className="hp-title">Бот отвечает</span>
              <span className="hp-note muted">{lastText(person)}</span>
              {person.last_request && !person.paused ? <span className="hp-note muted">{person.last_request}</span> : null}
            </span>
            <Switch on={!person.paused} onToggle={() => void flip()} label="Бот отвечает" disabled={data.busy} />
          </div>
        </div>
      ) : null}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
      <button type="button" className="btn-main btn sb-full" disabled={data.busy || !ready(form)} onClick={() => void save()}>
        {data.busy ? 'Сохраняем…' : person ? 'Сохранить' : 'Дать доступ'}
      </button>
      {person ? (
        <button type="button" className="b44 sb-full sb-del" disabled={data.busy} onClick={() => setRemoving(true)}>
          Убрать из списка
        </button>
      ) : null}
      {!person && waiting ? (
        <button
          type="button"
          className="b44 sb-full sb-del"
          disabled={data.busy}
          onClick={() =>
            void data.send('DELETE', `/waiting/${waiting.telegram_id}`).then((fail) => {
              setError(fail);
              if (!fail) {
                back();
              }
            })
          }
        >
          Убрать из ожидающих
        </button>
      ) : null}
      {removing && person ? <Removal person={person} data={data} onClose={() => setRemoving(false)} onDone={back} /> : null}
    </>
  );
}

function PhoneBot({ page, data }: Props) {
  const navigate = useNavigate();
  const back = () => navigate(HOME, { replace: true });
  return (
    <div className="hp-card sb-pedit">
      <TokenForm data={data} label={page.bot.own ? 'Заменить' : 'Подключить'} onDone={back} />
      {page.bot.own ? <Unplug data={data} onDone={back} /> : null}
    </div>
  );
}

function PhoneHome({ page, data }: Props) {
  const { own, can_change: canChange } = page.bot;
  const line = own ? botLine(page.bot) : { head: 'Свой бот не подключён', text: PANEL_TEXT, bad: false };
  return (
    <>
      <div className="hp-card sb-pbot">
        <b className={line.bad ? 'sb-bad' : ''}>{line.head}</b>
        <span className="muted">{line.text}</span>
        {canChange ? (
          <Link to={`${HOME}?bot=1`} className="hp-pill">
            <span>{own ? 'Сменить бота' : 'Подключить бота'}</span>
          </Link>
        ) : null}
      </div>
      {page.waiting.length ? (
        <section className="hp-group">
          <h2 className="hp-h2">Ждут доступа</h2>
          <div className="hp-card hp-list">
            {page.waiting.map((p) => (
              <div key={p.telegram_id} className="sb-prow">
                <span className="hp-text">
                  <span className="hp-title">{p.name}</span>
                  <span className="hp-note muted">{who(p)}</span>
                  <span className="hp-note muted">{`«Старт» ${moment(p.asked_at)}`}</span>
                </span>
                <Link to={`${HOME}?person=${p.telegram_id}`} className="btn-main btn sb-give" aria-disabled={data.busy}>
                  Дать доступ
                </Link>
              </div>
            ))}
          </div>
        </section>
      ) : null}
      <section className="hp-group">
        <h2 className="hp-h2">Кому открыта статистика</h2>
        <div className="hp-card hp-list">
          {page.people.length ? null : <p className="hp-quiet">{NOBODY}</p>}
          {page.people.map((p) => (
            <Link key={p.telegram_id} to={`${HOME}?person=${p.telegram_id}`} className={p.paused ? 'sb-prow sb-off' : 'sb-prow'}>
              <span className="hp-text">
                <span className="hp-title">{p.name}</span>
                <span className="hp-note mono">{p.sources.join(', ')}</span>
                <span className={p.paused ? 'hp-note warn' : 'hp-note muted'}>{lastText(p)}</span>
              </span>
              <Icon name="chevron-right" size={16} stroke={2.2} className="sb-chev" />
            </Link>
          ))}
        </div>
      </section>
      <Link to={`${HOME}?person=new`} className="btn-main btn sb-full">
        Добавить по Telegram ID
      </Link>
      {own || page.people.length ? (
        <div className="hp-card sb-pedit">
          <Example page={page} />
        </div>
      ) : null}
    </>
  );
}

export function StatsBot() {
  const { can, me } = useSession();
  const phone = usePhone();
  const headId = useId();
  const [params] = useSearchParams();
  const allowed = can('utm') && me.admin.utm_links == null && me.admin.utm_sources == null;
  const data = useStatsBot(allowed);
  if (!allowed) {
    return <NoAccess title="Бот статистики" text="Раздел доступен администраторам с правом «UTM-метки» на все ссылки." />;
  }
  const { page, error } = data;
  const person = params.get('person');
  const bot = params.get('bot') !== null;
  const inner = phone && (person !== null || bot);
  const notice = page ? null : (
    <section className="card card-pad">
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : (
        <p className="muted">Загружаем…</p>
      )}
    </section>
  );
  return (
    <div className="sb-page" aria-labelledby={phone ? undefined : headId}>
      {phone ? (
        <PhoneHeader title={bot ? 'Бот' : person !== null ? 'Доступ' : 'Бот статистики'} back={inner ? { to: HOME, label: 'Назад' } : undefined} />
      ) : (
        <h1 id={headId} className="page-title tight">
          Бот статистики
        </h1>
      )}
      {notice}
      {!page ? null : !phone ? (
        <Desk page={page} data={data} />
      ) : bot ? (
        <PhoneBot page={page} data={data} />
      ) : person !== null ? (
        <PhonePerson key={person} page={page} data={data} target={person} />
      ) : (
        <PhoneHome page={page} data={data} />
      )}
    </div>
  );
}
