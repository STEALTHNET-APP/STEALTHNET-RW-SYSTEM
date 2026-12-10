import { useEffect, useState, type ReactNode } from 'react';
import { Link } from 'react-router';
import { api } from '../../lib/api';
import { usePhone } from '../../lib/media';
import { PhoneHeader } from '../phone';
import { usePhoneTabs } from '../phoneTabs';
import { useSession } from '../session';

type Section = 'nodes' | 'squads' | 'hosts' | 'billing' | 'domains' | 'servers' | 'quality';
type TabsProps = { current: Section; nodes?: number; squads?: number; hosts?: number };
type Props = TabsProps & { action?: ReactNode };

let panelCache: string | null | undefined;

export function forgetRemnaPanel(): void {
  panelCache = undefined;
}

export function useRemnaPanel(): string | null {
  const { can } = useSession();
  const allowed = can('settings') || can('infrastructure');
  const [panel, setPanel] = useState<string | null>(panelCache ?? null);
  useEffect(() => {
    if (!allowed || panelCache !== undefined) {
      return;
    }
    api<{ url: string | null }>('/api/admin/remnawave/panel')
      .then((r) => {
        panelCache = r.url;
        setPanel(panelCache);
      })
      .catch(() => {
        panelCache = null;
      });
  }, [allowed]);
  return panel;
}

const LABELS: Record<Section, string> = {
  nodes: 'Ноды',
  squads: 'Сквады',
  hosts: 'Хосты',
  billing: 'Оплата серверов',
  domains: 'Домены',
  servers: 'Серверы',
  quality: 'Качество связи',
};

export function InfraTabs({ current, nodes, squads, hosts }: TabsProps) {
  const { me } = useSession();
  const [squadCount, setSquadCount] = useState<number | null>(squads ?? null);
  const [nodeCount, setNodeCount] = useState<number | null>(nodes ?? null);
  const [hostCount, setHostCount] = useState<number | null>(hosts ?? null);

  useEffect(() => {
    if (squads !== undefined) {
      setSquadCount(squads);
      return;
    }
    api<unknown[]>('/api/admin/infra/squads')
      .then((list) => setSquadCount(list.length))
      .catch(() => setSquadCount(null));
  }, [squads]);

  useEffect(() => {
    if (nodes !== undefined) {
      setNodeCount(nodes);
      return;
    }
    api<{ nodes: unknown[] }>('/api/admin/infra/nodes')
      .then((r) => setNodeCount(r.nodes.length))
      .catch(() => setNodeCount(null));
  }, [nodes]);

  useEffect(() => {
    if (hosts !== undefined) {
      setHostCount(hosts);
      return;
    }
    if (current === 'hosts') {
      return;
    }
    api<{ hosts: unknown[] }>('/api/admin/infra/hosts')
      .then((r) => setHostCount(r.hosts.length))
      .catch(() => setHostCount(null));
  }, [hosts, current]);

  const tabs: Array<[Section, string, number | null]> = [
    ['nodes', '/admin/infra', nodeCount],
    ['squads', '/admin/infra/squads', squadCount],
    ['hosts', '/admin/infra/hosts', hostCount],
    ['billing', '/admin/infra/billing', null],
  ];
  if ((me.modules ?? []).includes('domains') || current === 'domains') {
    tabs.push(['domains', '/admin/infra/domains', null]);
  }
  if ((me.modules ?? []).includes('servers') || current === 'servers' || current === 'quality') {
    tabs.push(['servers', '/admin/infra/servers', null], ['quality', '/admin/infra/quality', null]);
  }

  const { phone, row } = usePhoneTabs([current, nodeCount, squadCount, hostCount, tabs.length].join());

  return (
    <nav ref={row} aria-label="Подразделы инфраструктуры" className={phone ? 'chips flt-scroll ph-tabs' : 'chips'}>
      {tabs.map(([key, to, n]) => (
        <Link key={key} to={to} className="chip inf-tab" aria-current={current === key ? 'page' : undefined}>
          <span>{LABELS[key]}</span>
          {n !== null ? <span className="chip-n">{n}</span> : null}
        </Link>
      ))}
    </nav>
  );
}

export function InfraHead({ action, ...tabs }: Props) {
  const panel = useRemnaPanel();
  const phone = usePhone();
  if (phone) {
    return (
      <div className="inf-phead">
        <PhoneHeader title={LABELS[tabs.current]} back={{ to: '/admin/infra', label: 'Назад' }} />
        <InfraTabs {...tabs} />
        {action}
      </div>
    );
  }
  return (
    <div className="inf-col" style={{ gap: 14 }}>
      <div className="inf-head">
        <h1 className="page-title tight" style={{ flex: '1 1 auto' }}>
          Инфраструктура
        </h1>
        {panel ? (
          <a className="inf-panel" href={panel} target="_blank" rel="noreferrer">
            Открыть в Remnawave
          </a>
        ) : null}
        {action}
      </div>
      <InfraTabs {...tabs} />
    </div>
  );
}
