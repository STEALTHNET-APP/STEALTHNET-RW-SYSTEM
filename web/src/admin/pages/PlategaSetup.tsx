import { RenewalTerms, type Term } from './RenewalTerms';

type Props = {
  switchedOff: boolean;
  methodOn: boolean;
};

const HINT =
  'Кнопка «СБП с автопродлением» есть у каждого срока, который Platega умеет списывать: 1–31 день, 60–360 дней кратно 30 и год. Списывается цена срока на день оформления: если её поменять, оформленные подписки продолжат платить прежнюю.';

function whyNot(term: Term): string | null {
  return term.amount && term.amount.minor % 100 !== 0 ? 'Цена с копейками: по подписке Platega списывает только целые рубли' : null;
}

function warning({ switchedOff, methodOn }: Props): string | null {
  if (switchedOff) {
    return '«Автопродление через Platega» выключено: кнопки «СБП с автопродлением» у клиентов не будет.';
  }
  return methodOn ? null : 'Отметьте «СБП с автопродлением» в способах оплаты ниже, иначе кнопки у клиентов не будет.';
}

export function PlategaSetup(props: Props) {
  return <RenewalTerms provider="platega" title="Platega" hint={HINT} warning={warning(props)} whyNot={whyNot} />;
}
