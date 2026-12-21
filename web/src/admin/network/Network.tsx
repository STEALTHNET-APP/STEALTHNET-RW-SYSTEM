import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Link, useLocation, useNavigate, useParams } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { money } from '../../lib/format';
import { Icon } from '../../lib/icons';
import { usePhone } from '../../lib/media';
import { Avatar } from '../Avatar';
import { personContact, personTitle, type ReferralPerson } from '../client/referralModel';
import type { ClientRow } from '../clients/types';
import { PhoneHeader } from '../phone';
import { NoAccess } from '../promo/Promo';
import { useSession } from '../session';
import { attach, build, canOpen, fold, plan as draw, shownKids, type Net, type NetNode, type Network as NetworkData, type Placed } from './layout';
import { NetworkMap } from './NetworkMap';
import { branchText, friends, stateWord, STATES, tipLines } from './words';
import '../home/phone.css';
import '../promo/promo.css';
import './network.css';

const PATH = '/api/admin/referral-network';

type Page = { nodes: NetNode[]; next: number | null };
type Back = { to: string; label: string };
type Found = { person: ReferralPerson; invited: number | null };
type Branch = { people: number; more: boolean };

export function networkPath(id?: number): string {
  return id === undefined ? '/admin/clients/network' : `/admin/clients/network/${id}`;
}

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function Search({ onPick }: { onPick: (id: number) => void }) {
  const [query, setQuery] = useState('');
  const [open, setOpen] = useState(false);
  const [found, setFound] = useState<{ query: string; list: Found[] } | null>(null);
  const [failed, setFailed] = useState(false);
  const [at, setAt] = useState(0);
  const q = query.trim();

  useEffect(() => {
    if (!open) {
      return;
    }
    const control = new AbortController();
    const timer = window.setTimeout(
      () => {
        const ask: Promise<Found[]> = q
          ? api<{ items: ClientRow[] }>(`/api/admin/clients?limit=8&q=${encodeURIComponent(q)}`, { signal: control.signal }).then((page) =>
              page.items.map((row) => ({
                person: { client_id: row.client.id, name: row.name, telegram_username: row.telegram_username, telegram_id: row.telegram_id, email: row.email },
                invited: null,
              })),
            )
          : api<Page>(PATH, { signal: control.signal }).then((page) => page.nodes.map((node) => ({ person: node, invited: node.invited })));
        ask
          .then((list) => {
            setFound({ query: q, list });
            setFailed(false);
            setAt(0);
          })
          .catch(() => {
            if (!control.signal.aborted) {
              setFailed(true);
            }
          });
      },
      q ? 250 : 0,
    );
    return () => {
      window.clearTimeout(timer);
      control.abort();
    };
  }, [q, open]);

  const choose = (id: number) => {
    setOpen(false);
    setQuery('');
    (document.activeElement as HTMLElement | null)?.blur();
    onPick(id);
  };
  const list = found?.query === q ? found.list : [];

  return (
    <div className="net-search">
      <label className="net-field">
        <Icon name="search" size={18} stroke={1.9} />
        <span className="sr-only">Найти клиента</span>
        <input
          type="search"
          role="combobox"
          aria-expanded={open}
          aria-controls="net-found"
          aria-activedescendant={open && list[at] ? `net-found-${at}` : undefined}
          placeholder="Найти клиента"
          value={query}
          maxLength={200}
          autoComplete="off"
          onFocus={() => setOpen(true)}
          onBlur={() => setOpen(false)}
          onChange={(event) => {
            setQuery(event.target.value);
            setOpen(true);
          }}
          onKeyDown={(event) => {
            const step = event.key === 'ArrowDown' ? 1 : event.key === 'ArrowUp' ? -1 : 0;
            const now = list[at];
            if (step && list.length) {
              event.preventDefault();
              setAt((at + step + list.length) % list.length);
            } else if (event.key === 'Enter' && now) {
              choose(now.person.client_id);
            } else if (event.key === 'Escape') {
              setOpen(false);
            }
          }}
        />
      </label>
      {open ? (
        <div className="net-found" id="net-found" role="listbox" aria-label={q ? 'Найденные клиенты' : 'Кто пригласил больше всех'}>
          {!q && list.length ? <p className="net-found-head">Кто пригласил больше всех</p> : null}
          {failed ? <p className="net-found-note">Поиск не сработал, попробуйте ещё раз</p> : null}
          {!failed && found?.query === q && list.length === 0 ? <p className="net-found-note">{q ? 'Никого не нашли' : 'Приглашений пока нет'}</p> : null}
          {list.map(({ person, invited }, index) => {
            const contact = personContact(person);
            return (
              <button
                key={person.client_id}
                id={`net-found-${index}`}
                type="button"
                role="option"
                aria-selected={index === at}
                tabIndex={-1}
                className="net-opt"
                onPointerDown={(event) => event.preventDefault()}
                onClick={() => choose(person.client_id)}
              >
                <Avatar id={person.client_id} name={personTitle(person)} className="net-ava small" />
                <span className="net-opt-who">
                  <b>{personTitle(person)}</b>
                  {contact ? <span className="muted"> {contact}</span> : null}
                </span>
                {invited !== null ? <span className="muted num">{friends(invited)}</span> : null}
              </button>
            );
          })}
        </div>
      ) : null}
    </div>
  );
}

type CardProps = {
  node: NetNode;
  inviter: NetNode | undefined;
  root: boolean;
  open: boolean;
  more: boolean;
  phone: boolean;
  busy: boolean;
  onCenter: (id: number) => void;
  onFold: () => void;
  onOpen: () => void;
  onClose: () => void;
};

function Card({ node, inviter, root, open, more, phone, busy, onCenter, onFold, onOpen, onClose }: CardProps) {
  const id = node.client_id;
  const [branch, setBranch] = useState<{ id: number; size: Branch } | null>(null);
  const wide = node.invited > 0 && !phone;
  useEffect(() => {
    if (!wide) {
      return;
    }
    const control = new AbortController();
    const timer = window.setTimeout(() => {
      api<Branch>(`${PATH}/${id}/branch`, { signal: control.signal })
        .then((size) => setBranch({ id, size }))
        .catch(() => undefined);
    }, 150);
    return () => {
      window.clearTimeout(timer);
      control.abort();
    };
  }, [id, wide]);
  const contact = personContact(node);
  return (
    <>
      <div className="net-who">
        <Avatar id={id} name={personTitle(node)} className="net-ava" />
        <span className="net-who-text">
          <b>{personTitle(node)}</b>
          {contact ? <span className="muted">{contact}</span> : null}
        </span>
        <button type="button" className="net-x" aria-label="Закрыть" onClick={onClose}>
          <Icon name="close" size={18} />
        </button>
      </div>
      {phone ? (
        <p className="net-sum">{tipLines(node).join(' · ')}</p>
      ) : (
        <dl className="net-kv">
          <dt>Подписка</dt>
          <dd className={node.deleted ? '' : node.state}>{stateWord(node)}</dd>
          <dt>Друзей</dt>
          <dd className="num">{node.invited}</dd>
          {wide ? (
            <>
              <dt>Вся ветка</dt>
              <dd className="num">{branch?.id === id ? branchText(branch.size) : '…'}</dd>
            </>
          ) : null}
          {inviter ? (
            <>
              <dt>Кто пригласил</dt>
              <dd>
                <button type="button" className="net-link" onClick={() => onCenter(inviter.client_id)}>
                  {personTitle(inviter)}
                </button>
              </dd>
            </>
          ) : null}
          {node.earned ? (
            <>
              <dt>Заработано</dt>
              <dd className="num">{money(node.earned)}</dd>
            </>
          ) : null}
        </dl>
      )}
      <div className="net-acts">
        <Link to={`/admin/clients/${id}`} className="net-main press">
          {phone ? 'Карточка' : 'Открыть карточку'}
        </Link>
        {root ? null : (
          <button type="button" className="b40 press" onClick={() => onCenter(id)}>
            В центр
          </button>
        )}
        {(open || more) && !root ? (
          <button type="button" className="b40 press" disabled={busy} onClick={open ? onFold : onOpen}>
            {open ? (phone ? 'Свернуть' : 'Свернуть друзей') : busy ? 'Загружаем…' : phone ? 'Друзья' : 'Показать друзей'}
          </button>
        ) : null}
      </div>
    </>
  );
}

export function Network() {
  const { can } = useSession();
  const phone = usePhone();
  const navigate = useNavigate();
  const location = useLocation();
  const { id: raw } = useParams();
  const wanted = raw && /^\d+$/.test(raw) ? Number(raw) : null;
  const [data, setData] = useState<NetworkData | null>(null);
  const [net, setNet] = useState<Net | null>(null);
  const [nobody, setNobody] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [selected, setSelected] = useState<number | null>(null);
  const [busy, setBusy] = useState<number | null>(null);
  const [anchor, setAnchor] = useState<Placed[] | null>(null);
  const [again, setAgain] = useState(0);
  const round = useRef(0);
  const allowed = can('clients_read');
  const given = (location.state as { back?: Back } | null)?.back;
  const back: Back = given ?? (can('withdrawals') ? { to: '/admin/m/referral', label: 'Рефералы' } : { to: '/admin/clients', label: 'Клиенты' });

  useEffect(() => {
    if (!allowed) {
      return;
    }
    const turn = (round.current += 1);
    const load = async () => {
      const root = wanted ?? (await api<Page>(PATH)).nodes[0]?.client_id;
      const next = root === undefined ? null : await api<NetworkData>(`${PATH}/${root}`);
      if (round.current !== turn) {
        return;
      }
      setError(null);
      setNote(null);
      setBusy(null);
      setAnchor(null);
      setNobody(next === null);
      setData(next);
      setNet(next && build(next));
      setSelected(next && !phone ? next.root : null);
    };
    load().catch((err) => {
      if (round.current === turn) {
        setError(failText(err, 'Сеть не загрузилась'));
      }
    });
    return () => {
      round.current += 1;
    };
  }, [allowed, wanted, again, phone]);

  const plan = useMemo(() => (net ? draw(net) : null), [net]);
  const anchored = useCallback(() => setAnchor(null), []);

  if (!allowed) {
    return <NoAccess title="Сеть" text="Раздел доступен администраторам с правом «Клиенты: просмотр»." />;
  }

  const center = (id: number) => void navigate(networkPath(id), { state: location.state });
  const marks = (id: number) => [`more-${id}`, `c-${id}`].flatMap((key) => plan?.items.find((item) => item.key === key) ?? []);
  const hold = (id: number) => setAnchor(marks(id).slice(-1));

  const more = async (id: number) => {
    if (!net || busy !== null) {
      return;
    }
    const turn = round.current;
    const from = net.loaded.get(id) ?? 0;
    setBusy(id);
    setNote(null);
    try {
      const page = await api<Page>(`${PATH}/${id}/invited?after=${from}`);
      if (round.current !== turn) {
        return;
      }
      const spots = marks(id);
      const total = net.nodes.get(id)?.invited ?? 0;
      setNet((old) => old && attach(old, id, page.nodes, page.next ?? Math.max(total, from + page.nodes.length)));
      setAnchor(spots);
    } catch (err) {
      if (round.current === turn) {
        setNote(failText(err, 'Друзья не загрузились, нажмите ещё раз'));
      }
    } finally {
      if (round.current === turn) {
        setBusy(null);
      }
    }
  };

  const open = (id: number) => {
    if (net?.folded.has(id)) {
      hold(id);
      setNet(fold(net, id, false));
    } else {
      void more(id);
    }
  };

  const pick = (item: Placed | null) => {
    if (!item || !net) {
      setSelected(null);
      return;
    }
    if (item.more > 0) {
      void more(item.id);
      return;
    }
    setSelected(item.id);
    const node = net.nodes.get(item.id);
    if (node && canOpen(net, item.id)) {
      open(item.id);
    }
  };

  const chosen = selected !== null && net ? net.nodes.get(selected) : undefined;
  const above = data?.above ?? [];
  const inviterOf = (node: NetNode) => (node.client_id === net?.root ? above[above.length - 1] : node.parent === null ? undefined : net?.nodes.get(node.parent));
  const root = net?.nodes.get(net.root);
  const inviter = root ? inviterOf(root) : undefined;
  const alone = root !== undefined && root.invited === 0;

  const body = error ? (
    <div className="net-blank" role="alert">
      <b>Сеть не открылась</b>
      <p className="muted">{error}</p>
      <button type="button" className="b40 press" onClick={() => setAgain((n) => n + 1)}>
        Повторить
      </button>
    </div>
  ) : nobody ? (
    <div className="net-blank">
      <b>Приглашений пока нет</b>
      <p className="muted">Когда клиент приведёт друга по своей ссылке, здесь появится карта: кто кого пригласил.</p>
    </div>
  ) : !net || !plan || !root ? (
    <div className="net-map" aria-busy="true" />
  ) : alone ? (
    <div className="net-blank">
      <Avatar id={root.client_id} name={personTitle(root)} className="net-ava" />
      <b>{personTitle(root)}: друзей пока нет</b>
      <p className="muted">
        {inviter ? `Клиент пришёл по приглашению: ${personTitle(inviter)}. Своих приглашённых пока нет.` : 'Клиент пришёл без приглашения и пока никого не пригласил.'}
      </p>
      <div className="net-acts">
        {inviter ? (
          <button type="button" className="net-main press" onClick={() => center(inviter.client_id)}>
            Показать сеть пригласившего
          </button>
        ) : null}
        <Link to={`/admin/clients/${root.client_id}`} className="b40 press net-btn">
          Открыть карточку
        </Link>
        <Link to={networkPath()} state={location.state} className="b40 press net-btn">
          Кто пригласил больше всех
        </Link>
      </div>
    </div>
  ) : (
    <NetworkMap
      net={net}
      plan={plan}
      selected={selected}
      busy={busy}
      phone={phone}
      anchor={anchor}
      onAnchored={anchored}
      onPick={pick}
      card={
        chosen ? (
          <Card
            node={chosen}
            inviter={inviterOf(chosen)}
            root={chosen.client_id === net.root}
            open={shownKids(net, chosen.client_id).length > 0}
            more={canOpen(net, chosen.client_id)}
            phone={phone}
            busy={busy === chosen.client_id}
            onCenter={center}
            onFold={() => {
              hold(chosen.client_id);
              setNet(fold(net, chosen.client_id, true));
            }}
            onOpen={() => open(chosen.client_id)}
            onClose={() => setSelected(null)}
          />
        ) : null
      }
    />
  );

  const path =
    above.length > 0 && !alone && root ? (
      <nav className="net-path" aria-label="Кто пригласил">
        <span className="muted">Кто пригласил:</span>
        {data?.above_more ? <span className="muted">…</span> : null}
        {above.map((node) => (
          <span key={node.client_id} className="net-step">
            <button type="button" className="net-link" onClick={() => center(node.client_id)}>
              {personTitle(node)}
            </button>
            <Icon name="chevron-right" size={14} />
          </span>
        ))}
        <b>{personTitle(root)}</b>
        {data?.looped ? <span className="muted">Приглашения замкнулись в круг: цепочка возвращается к тем же людям</span> : null}
      </nav>
    ) : null;

  const legend = (
    <div className="net-legend">
      {STATES.map(([state, text]) => (
        <span key={state} className={`net-mark ${state}`}>
          <i aria-hidden="true" />
          {text}
        </span>
      ))}
      <span className="muted">Число в кружке — друзья, «+» — ещё не показаны</span>
    </div>
  );

  return (
    <div className={phone ? 'hp net-page phone' : 'net-page'}>
      {phone ? (
        <PhoneHeader title="Сеть" back={back} />
      ) : (
        <div className="net-head">
          <Link to={back.to} className="net-back">
            <Icon name="chevron-left" size={16} />
            {back.label}
          </Link>
          <h1 className="page-title tight">Сеть</h1>
          <Search onPick={center} />
        </div>
      )}
      {phone ? <Search onPick={center} /> : null}
      {nobody || error || alone ? null : legend}
      {path}
      {note ? (
        <p className="net-note err" role="alert">
          {note}
        </p>
      ) : null}
      {body}
    </div>
  );
}
