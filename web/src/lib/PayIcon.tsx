import { payKind, type PayKind, type PayRef } from './payKind';
import './payIcon.css';

const PATHS: Record<PayKind, string> = {
  card: 'M2.5 7a2 2 0 0 1 2-2h15a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2h-15a2 2 0 0 1-2-2z M2.5 10h19 M6 15h4',
  transfer: 'M4 8.5h15 M15 4.5l4 4-4 4 M20 15.5H5 M9 11.5l-4 4 4 4',
  crypto: 'M3 12a9 9 0 1 0 18 0a9 9 0 1 0-18 0 M12 7l4 5-4 5-4-5z',
  wallet: 'M3 6a2 2 0 0 1 2-2h13v4 M3 6v12a2 2 0 0 0 2 2h16V8H5a2 2 0 0 1-2-2 M17 14h.01',
  phone: 'M7 2h10a2 2 0 0 1 2 2v16a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2z M9 11.5l2.2 2.2L15 9.8',
  all: 'M4 4h6v6H4z M14 4h6v6h-6z M4 14h6v6H4z M14 14h6v6h-6z',
  star: 'M12 2.8l2.9 5.9 6.4.9-4.7 4.5 1.1 6.4-5.7-3-5.7 3 1.1-6.4-4.7-4.5 6.4-.9z',
  balance: 'M3 6a2 2 0 0 1 2-2h13v4 M3 6v12a2 2 0 0 0 2 2h16V8H5a2 2 0 0 1-2-2 M17 14h.01',
  bill: 'M5 2h14v20l-3-2-2 2-2-2-2 2-2-2-3 2z M9 8h6 M9 12h6',
};

export function PayIcon({ of, currency }: { of: PayRef; currency?: string }) {
  const kind = payKind(of, currency);
  return (
    <span className="pay-icon" data-kind={kind} aria-hidden="true">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
        <path d={PATHS[kind]} />
      </svg>
    </span>
  );
}
