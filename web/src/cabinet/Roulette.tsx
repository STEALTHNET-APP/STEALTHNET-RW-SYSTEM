import { dateLong, timeHM } from '../lib/format';
import { t } from '../lib/i18n';
import { Icon } from '../lib/icons';
import { rules, spinsLine, useRoulette, type HistoryItem, type Roulette, type RouletteState } from '../lib/roulette';
import { RouletteReel, type ReelLook } from '../lib/RouletteReel';
import { Card, useCabinet } from './CabinetApp';
import { useSubs } from './SubSwitch';

const WIDE: ReelLook = { prefix: 'cb-rl', tile: 120, gap: 12, edge: 12 };
const NARROW: ReelLook = { prefix: 'cb-rl', tile: 96, gap: 10, edge: 10 };

function Won({ won }: { won: HistoryItem }) {
  const [codeBefore = '', codeAfter = ''] = t('Промокод {code} — введите при оплате').split('{code}');
  const empty = won.prize.kind === 'empty';
  return (
    <div className={empty ? 'cb-rl-won empty' : 'cb-rl-won'} aria-live="polite">
      <Icon name="gift" size={24} />
      <span className="cb-rl-won-text">
        <strong>{empty ? t('В этот раз пусто') : won.title}</strong>
        {empty ? <span>{t('Повезёт в следующий раз')}</span> : null}
        {won.code ? (
          <span>
            {codeBefore}
            <b className="mono cb-rl-code">{won.code}</b>
            {codeAfter}
          </span>
        ) : won.note ? (
          <span>{won.note}</span>
        ) : null}
        {won.state === 'failed' ? <span className="cb-error">{t('Приз не выдался — напишите в поддержку, мы проверим')}</span> : null}
      </span>
    </div>
  );
}

function Board({ game, state }: { game: Roulette; state: RouletteState }) {
  const { phone } = useCabinet();
  const { error, at, moving, busy, lit, won, check, fast, spin, confirm } = game;
  const line = spinsLine(state);
  const total = state.spins.total;
  return (
    <>
      <div className="cb-rl-spins" aria-live="polite">
        <span className="cb-rl-count num">{total}</span>
        <span className="cb-rl-spins-text">
          <strong>{line.head}</strong>
          {line.sub ? <span>{line.sub}</span> : null}
          {line.next ? <span className="cb-rl-next">{line.next}</span> : null}
        </span>
      </div>
      <RouletteReel look={phone ? NARROW : WIDE} sectors={state.sectors} at={at} lit={lit} moving={moving} fast={fast} />
      {won ? <Won won={won} /> : null}
      {error ? (
        <p className="cb-error" role="alert">
          {error}
        </p>
      ) : null}
      {check ? (
        <div className="cb-human" role="group" aria-label={t('Проверка перед вращением')}>
          <p className="cb-ink2">{check.text}</p>
          <button type="button" className="cb-second" disabled={busy} onClick={confirm}>
            {busy ? t('Проверяем…') : t('Я не робот')}
          </button>
        </div>
      ) : (
        <button type="button" className="cb-main big" disabled={busy || total < 1} onClick={spin}>
          {busy ? t('Крутится…') : won && total > 0 ? t('Крутить ещё') : t('Крутить')}
        </button>
      )}
    </>
  );
}

function History({ items }: { items: HistoryItem[] }) {
  return (
    <ul className="cb-payrows">
      {items.map((h) => (
        <li key={h.id} className="cb-payrow">
          <span className="cb-payrow-main">
            <strong>{h.prize.kind === 'empty' ? t('Пусто') : h.title}</strong>
            {h.code ? <span className="cb-small mono">{h.code}</span> : null}
          </span>
          <span className="cb-payrow-side cb-small cb-muted">
            {dateLong(h.at)}, {timeHM(h.at)}
          </span>
        </li>
      ))}
    </ul>
  );
}

export function RoulettePage() {
  const { reload } = useCabinet();
  const subs = useSubs();
  const game = useRoulette(subs.chosen?.subscription.id ?? null, () => void reload());
  const state = game.state;
  if (!state || !state.ready) {
    const text = game.error && !state ? game.error : state ? t('Рулетка ещё не настроена.') : t('Загружаем рулетку…');
    return <p className="cb-muted cb-pad">{text}</p>;
  }
  return (
    <div className="cb-rl">
      <h1 className="cb-title">{t('Рулетка')}</h1>
      <div className="cb-cols">
        <div className="cb-col left">
          <Card className="cb-rl-play" label={t('Рулетка')}>
            <Board game={game} state={state} />
          </Card>
        </div>
        <div className="cb-col right">
          <Card className="cb-rl-about" label={t('Как получить вращения')}>
            <h2 className="cb-h2">{t('Как получить вращения')}</h2>
            <ul className="cb-rl-rules">
              {rules(state).map((r) => (
                <li key={r}>{r}</li>
              ))}
            </ul>
          </Card>
          {state.history.length ? (
            <Card className="cb-rl-history" label={t('История')}>
              <h2 className="cb-h2">{t('История')}</h2>
              <History items={state.history} />
            </Card>
          ) : null}
        </div>
      </div>
    </div>
  );
}
