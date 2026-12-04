import { dateLong, timeHM } from '../lib/format';
import { t } from '../lib/i18n';
import { Icon } from '../lib/icons';
import { rules, spinsLine, useRoulette } from '../lib/roulette';
import { MINI_REEL, RouletteReel } from '../lib/RouletteReel';
import { BackHead, useMini } from './MiniApp';

export function MiniRoulette() {
  const { view, reload } = useMini();
  const { state, error, at, moving, busy, lit, won, check, fast, spin, confirm } = useRoulette(view?.subscription.id ?? null, () => void reload());

  if (error && !state) {
    return (
      <main className="mn-page mr-page">
        <BackHead title={t('Рулетка')} />
        <p className="mn-note">{error}</p>
      </main>
    );
  }
  if (!state) {
    return (
      <main className="mn-page mr-page" aria-busy="true">
        <BackHead title={t('Рулетка')} />
      </main>
    );
  }
  if (!state.ready) {
    return (
      <main className="mn-page mr-page">
        <BackHead title={t('Рулетка')} />
        <p className="mn-note">{t('Рулетка ещё не настроена.')}</p>
      </main>
    );
  }

  const line = spinsLine(state);
  const total = state.spins.total;
  const [codeBefore = '', codeAfter = ''] = t('Промокод {code} — введите при оплате').split('{code}');

  return (
    <main className="mn-page mr-page">
      <BackHead title={t('Рулетка')} />

      <section className="mr-spins" aria-live="polite">
        <span className="mr-count num">{total}</span>
        <span className="mr-spins-text">
          <b>{line.head}</b>
          {line.sub ? <span>{line.sub}</span> : null}
          {line.next ? <span className="mr-next">{line.next}</span> : null}
        </span>
      </section>

      <RouletteReel look={MINI_REEL} sectors={state.sectors} at={at} lit={lit} moving={moving} fast={fast} />

      {won ? (
        <section className={won.prize.kind === 'empty' ? 'mr-won empty' : 'mr-won'} aria-live="polite">
          <Icon name="gift" size={24} />
          <span className="mr-won-text">
            <b>{won.prize.kind === 'empty' ? t('В этот раз пусто') : won.title}</b>
            {won.prize.kind === 'empty' ? <span>{t('Повезёт в следующий раз')}</span> : null}
            {won.code ? (
              <span>
                {codeBefore}
                <b className="mono mr-code">{won.code}</b>
                {codeAfter}
              </span>
            ) : won.note ? (
              <span>{won.note}</span>
            ) : null}
            {won.state === 'failed' ? <span className="mn-error">{t('Приз не выдался — напишите в поддержку, мы проверим')}</span> : null}
          </span>
        </section>
      ) : null}

      {error ? <p className="mn-error">{error}</p> : null}

      {check ? (
        <>
          <p className="mr-human" aria-live="polite">
            {check.text}
          </p>
          <button type="button" className="mn-main press" disabled={busy} onClick={confirm}>
            {busy ? t('Проверяем…') : t('Я не робот')}
          </button>
        </>
      ) : (
        <button type="button" className="mn-main press" disabled={busy || total < 1} onClick={spin}>
          {busy ? t('Крутится…') : won && total > 0 ? t('Крутить ещё') : t('Крутить')}
        </button>
      )}

      <div className="mr-rules">
        {rules(state).map((r) => (
          <span key={r}>{r}</span>
        ))}
      </div>

      {state.history.length ? (
        <>
          <p className="mr-title">{t('История')}</p>
          <div className="mn-list">
            {state.history.map((h) => (
              <div key={h.id} className="mn-row mr-row">
                <span className="mn-row-name">
                  {h.prize.kind === 'empty' ? t('Пусто') : h.title}
                  {h.code ? <span className="mr-hcode mono">{h.code}</span> : null}
                </span>
                <span className="mn-row-val">
                  {dateLong(h.at)}, {timeHM(h.at)}
                </span>
              </div>
            ))}
          </div>
        </>
      ) : null}
    </main>
  );
}
