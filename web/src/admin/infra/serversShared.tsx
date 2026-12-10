import { useEffect, useState } from 'react';
import { Link } from 'react-router';
import { api } from '../../lib/api';
import { InfraHead } from './InfraHead';
import type { NodeChoice } from './servers';

export function ServersOff({ current }: { current: 'servers' | 'quality' }) {
  return (
    <div className="inf">
      <InfraHead current={current} />
      <section className="inf-card">
        <p className="inf-empty sv-off">
          Модуль «Мониторинг серверов» выключен.{' '}
          <Link className="link" to="/admin/modules/servers">
            Включить в «Модулях»
          </Link>
        </p>
      </section>
    </div>
  );
}

export function useNodes(): NodeChoice[] {
  const [nodes, setNodes] = useState<NodeChoice[]>([]);
  useEffect(() => {
    api<{ nodes: Array<{ node: { uuid: string; name: string; countryCode: string } }> }>('/api/admin/infra/nodes')
      .then((r) => setNodes(r.nodes.map((n) => ({ uuid: n.node.uuid, name: n.node.name, country: n.node.countryCode }))))
      .catch(() => setNodes([]));
  }, []);
  return nodes;
}
