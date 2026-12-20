import { Link } from 'react-router';
import { useSession } from '../session';
import type { HistoryFrom } from './history';

export function CreditFrom({ from, className }: { from: HistoryFrom; className: string }) {
  const { can } = useSession();
  const label = `платёж №${from.payment}`;
  return (
    <span className={className}>
      <Link to={`/admin/clients/${from.clientId}`}>{from.name}</Link>
      {' · '}
      {can('money') ? <Link to={`/admin/money?payment=${from.payment}`}>{label}</Link> : label}
      {from.date ? `, ${from.date}` : ''}
    </span>
  );
}
