import { Link } from 'react-router';
import type { HistoryFrom } from './history';

export function CreditFrom({ from, className }: { from: HistoryFrom; className: string }) {
  return (
    <span className={className}>
      <Link to={`/admin/clients/${from.clientId}`}>{from.name}</Link>
      {' · '}
      <Link to={`/admin/money?payment=${from.payment}`}>платёж №{from.payment}</Link>
      {from.date ? `, ${from.date}` : ''}
    </span>
  );
}
