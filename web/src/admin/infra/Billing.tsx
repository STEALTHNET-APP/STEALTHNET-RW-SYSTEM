import { useSession } from '../session';
import { FinanceBilling } from './FinanceBilling';
import { InfraBilling } from './InfraBilling';

export function Billing() {
  const { me } = useSession();
  return (me.modules ?? []).includes('server_finance') ? <FinanceBilling /> : <InfraBilling />;
}
