import { useEffect, useRef, useState } from 'react';
import { Link, useNavigate } from 'react-router';
import { ApiError } from '../lib/api';
import { Captcha } from '../lib/captcha';
import { Countries } from '../lib/Countries';
import { days } from '../lib/format';
import { answerOf, captchaOf, startWork, type CheckAnswer } from '../lib/humanCheck';
import { t } from '../lib/i18n';
import { freshTrial, runningTrials } from '../cabinet/subs';
import { lastTrialName, loadTrial, NO_TRIAL, requestTrial, trialFacts, trialPlaces, trialTitle, type TrialCheck, type TrialOffer } from '../cabinet/trial';
import { afterTrial } from './afterTrial';
import { BackHead, useMini } from './MiniApp';

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

export function MiniTrial() {
  const { site, subs, view, choose, reload, theme } = useMini();
  const navigate = useNavigate();
  const [offer, setOffer] = useState<TrialOffer | null>(null);
  const [pick, setPick] = useState<number | null>(null);
  const [check, setCheck] = useState<TrialCheck | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [paused, setPaused] = useState(false);
  const [round, setRound] = useState(0);
  const work = useRef<Promise<string | null> | null>(null);
  const captcha = captchaOf(check);
  const [busy, setBusy] = useState(false);
  const [started, setStarted] = useState(false);
  const [waiting, setWaiting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const alive = useRef(true);
  const [known, setKnown] = useState(() => runningTrials(subs).map((v) => v.subscription.id));

  useEffect(() => {
    alive.current = true;
    loadTrial()
      .then((loaded) => {
        if (!alive.current) {
          return;
        }
        setOffer(loaded);
        const [only, other] = loaded.variants;
        if (only && !other) {
          setPick(only.id);
        }
      })
      .catch((err) => {
        if (alive.current) {
          setOffer(NO_TRIAL);
          setError(failText(err, t('Пробный период не загрузился')));
        }
      });
    return () => {
      alive.current = false;
    };
  }, []);

  const preparing = started || offer?.preparing === true;

  const each = site.trial?.each === true;
  const next = afterTrial(site.trial?.after, subs, waiting, each, known);
  const fresh = each ? (freshTrial(subs, known)?.subscription.id ?? null) : null;
  const shown = view?.subscription.id ?? null;

  useEffect(() => {
    if (preparing && next) {
      if (fresh !== null && fresh !== shown) {
        choose(fresh);
      }
      navigate(next, { replace: true });
    }
  }, [preparing, next, fresh, shown, choose, navigate]);

  const start = async (variant: number, answer?: CheckAnswer) => {
    setBusy(true);
    setError(null);
    try {
      const asked = await requestTrial(variant, answer);
      if (asked) {
        const failed = asked.again === 'failed';
        setCheck(asked);
        work.current = startWork(asked);
        setNote(failed ? t('Проверка не пройдена. Попробуйте ещё раз.') : null);
        setPaused(failed && asked.check?.kind === 'captcha');
        return;
      }
      setCheck(null);
      setKnown(runningTrials(subs).map((v) => v.subscription.id));
      setStarted(true);
      setWaiting(true);
      for (let i = 0; i < 10 && alive.current; i += 1) {
        await new Promise((r) => window.setTimeout(r, 1500));
        await reload();
      }
      if (alive.current) {
        setWaiting(false);
      }
    } catch (err) {
      setError(failText(err, t('Пробный период не включился')));
      if (answer?.captcha) {
        setPaused(true);
      }
      loadTrial()
        .then((loaded) => alive.current && setOffer(loaded))
        .catch(() => undefined);
    } finally {
      if (alive.current) {
        setBusy(false);
      }
    }
  };

  const refresh = async () => {
    setBusy(true);
    setError(null);
    try {
      await reload();
      const loaded = await loadTrial();
      if (alive.current) {
        setOffer(loaded);
        setStarted(loaded.preparing === true);
      }
    } catch (err) {
      if (alive.current) {
        setError(failText(err, t('Подписка не обновилась')));
      }
    } finally {
      if (alive.current) {
        setBusy(false);
      }
    }
  };

  const choices = !preparing && offer?.available ? offer.variants : [];
  const single = choices.length === 1 ? choices[0] : null;
  const named = lastTrialName(offer ?? NO_TRIAL, each);
  const picked = choices.find((choice) => choice.id === pick) ?? null;
  const singlePlaces = single ? trialPlaces(single) : [];

  return (
    <main className="mn-page trial">
      <BackHead title={t('Пробный период')} />
      {!offer ? <p className="mn-muted">{t('Загружаем…')}</p> : null}
      {offer && !offer.available && !preparing ? (
        <div className="mn-card mn-pad">
          <p>{t('Пробный период сейчас недоступен.')}</p>
          <Link to="/app/plans" className="mn-main sm press">
            {t('Выбрать тариф')}
          </Link>
        </div>
      ) : null}
      {single ? (
        <div className="mn-card mn-pad">
          <strong className="mn-big">{t('{days} бесплатно', { days: days(single.days) })}</strong>
          {named ? <span>{named}</span> : null}
          <span className="mn-muted">{trialFacts(single, false)}</span>
          {singlePlaces.length ? (
            <span className="mn-muted">
              {t('Серверы:')} <Countries codes={singlePlaces} />
            </span>
          ) : null}
        </div>
      ) : null}
      {choices.length > 1 ? (
        <section aria-labelledby="mn-trial-h" className="mn-trial">
          <h2 id="mn-trial-h" className="mn-trial-h">
            {t('Выберите пробный период')}
          </h2>
          <div role="radiogroup" aria-labelledby="mn-trial-h" className="mn-terms">
            {choices.map((choice, index) => {
              const places = trialPlaces(choice);
              return (
                <button key={choice.id} type="button" role="radio" aria-checked={pick === choice.id} className="mn-term press" onClick={() => setPick(choice.id)} disabled={busy}>
                  <span className="mn-dot" aria-hidden="true" />
                  <span className="mn-term-text">
                    <span className="mn-term-top">
                      <strong>{trialTitle(choice, index)}</strong>
                      <strong className="num">{days(choice.days)}</strong>
                    </span>
                    <span className="mn-term-sub">{trialFacts(choice, false)}</span>
                    {places.length ? (
                      <span className="mn-term-sub">
                        {t('Серверы:')} <Countries codes={places} />
                      </span>
                    ) : null}
                  </span>
                </button>
              );
            })}
          </div>
        </section>
      ) : null}
      {error ? <p className="mn-error">{error}</p> : null}
      {preparing ? (
        <div className="mn-card mn-pad">
          <strong className="mn-big">{t('Подписка готовится')}</strong>
          <p className="mn-muted" role="status">
            {t('Пробный период оформляется, обычно это занимает меньше минуты.')}
          </p>
          <button type="button" className="mn-main sm press" onClick={() => void refresh()} disabled={busy}>
            {busy ? t('Обновляем…') : t('Обновить')}
          </button>
        </div>
      ) : null}
      {check && picked ? (
        <>
          <p className="mn-note" aria-live="polite">
            {check.text}
          </p>
          {note ? (
            <p className="mn-error" role="alert">
              {note}
            </p>
          ) : null}
          {!captcha ? (
            <button
              type="button"
              className="mn-main press"
              disabled={busy}
              onClick={async () => {
                setBusy(true);
                await start(picked.id, await answerOf(check, work.current));
              }}
            >
              {busy ? t('Проверяем…') : t('Я не робот')}
            </button>
          ) : paused ? (
            <button
              type="button"
              className="mn-main press"
              onClick={() => {
                setPaused(false);
                setNote(null);
                setError(null);
                setRound((n) => n + 1);
              }}
            >
              {t('Пройти проверку ещё раз')}
            </button>
          ) : (
            <Captcha widget={captcha} theme={theme} round={round} onToken={(token) => void start(picked.id, { confirm: check.token, captcha: token })} />
          )}
        </>
      ) : choices.length ? (
        <button type="button" className="mn-main press" disabled={busy || !picked} onClick={() => picked && void start(picked.id)}>
          {busy ? t('Включаем…') : picked && choices.length > 1 ? t('Включить «{name}»', { name: trialTitle(picked, choices.indexOf(picked)) }) : choices.length > 1 ? t('Выберите вариант') : named ? t('Включить «{name}»', { name: named }) : t('Включить пробный период')}
        </button>
      ) : null}
    </main>
  );
}
