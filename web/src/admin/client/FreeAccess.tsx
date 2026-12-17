import { dateLong, timeHM, trafficPair } from '../../lib/format';
import type { CardFree } from './types';

export function FreeAccess({ free, phone }: { free: CardFree; phone?: boolean }) {
  const spent = free.traffic_used_bytes >= free.traffic_limit_bytes;
  const used = trafficPair(free.traffic_used_bytes, free.traffic_limit_bytes);
  const note = `${spent ? 'VPN остановлен, ' : ''}обновится ${dateLong(free.refresh_at)} в ${timeHM(free.refresh_at)}`;

  if (phone) {
    return (
      <div className="pc-fact">
        <dt>Бесплатный доступ</dt>
        <dd>
          <span className={spent ? 'pc-warn' : undefined}>{used}</span>
          <span className="pc-small pc-muted" style={{ display: 'block' }}>
            {note}
          </span>
        </dd>
      </div>
    );
  }
  return (
    <section aria-labelledby="free-h" className="cc-sec cc-list">
      <h2 id="free-h" className="cc-h2">
        Бесплатный доступ в приложении
      </h2>
      <div className="cc-fact">
        <span className="muted">Трафик</span>
        <span className="cc-fact-v cc-renewal">
          <span style={{ color: spent ? 'var(--warn)' : 'inherit' }}>{used}</span>
          <span className="muted cc-renewal-note">{note}</span>
        </span>
      </div>
    </section>
  );
}
