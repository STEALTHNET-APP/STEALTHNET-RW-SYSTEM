import { RenewalTerms } from './RenewalTerms';

type Props = {
  switchedOff: boolean;
  sbpOn: boolean;
};

const HINT =
  'Antilopay списывает раз в неделю, месяц, три месяца или год. Сумма берётся на день оформления: если поменять цену срока, оформленные подписки продолжат платить прежнюю. Со скидкой, промокодом или доп. устройствами галочки нет: первая сумма отличалась бы от следующих.';

function warning({ switchedOff, sbpOn }: Props): string | null {
  if (switchedOff) {
    return '«Автопродление через Antilopay» выключено: галочки у клиентов не будет.';
  }
  return sbpOn ? null : 'Отметьте «СБП» в способах оплаты ниже, иначе галочки у клиентов не будет.';
}

export function AntilopaySetup(props: Props) {
  return <RenewalTerms provider="antilopay" title="Antilopay" hint={HINT} warning={warning(props)} />;
}
