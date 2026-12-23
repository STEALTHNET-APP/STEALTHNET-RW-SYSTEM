import { useEffect, useRef, useState } from 'react';
import { Link, useLocation, useNavigate } from 'react-router';
import { api, ApiError } from '../lib/api';
import { askSurvey } from '../lib/survey/model';
import { Captcha } from '../lib/captcha';
import { Countries } from '../lib/Countries';
import { dateLong, days } from '../lib/format';
import { namedCountries } from '../lib/geo';
import { answerOf, captchaOf, startWork, type CheckAnswer } from '../lib/humanCheck';
import { t } from '../lib/i18n';
import { Icon } from '../lib/icons';
import { CabinetHighlights } from '../highlights/CabinetHighlights';
import { QrCode } from '../lib/qr';
import { friendGets, giftLabel, siteInviteLink } from '../lib/referral';
import { supportLink, supportTickets } from '../lib/support';
import { ArchiveLine } from '../ownsub/ArchiveLine';
import { managed, nextAfter, type Changed } from '../ownsub/ownSub';
import { OwnSubMenu } from '../ownsub/OwnSubMenu';
import { clientMoney } from './clientMoney';
import { autoRenewOf } from './autorenew';
import { Card, useCabinet, useFriendsName } from './CabinetApp';
import { ConnectSteps } from './ConnectSteps';
import { DevicesCard } from './DevicesCard';
import { OtherDeviceCard } from './OtherDevice';
import { ChannelBonusBlock } from './ChannelBonus';
import { EmailReminderBlock } from './EmailReminder';
import { GuestPurchasesBlock } from './GuestPurchases';
import { InvitationBlock, WelcomeBonusBlock } from './WelcomeBonus';
import { TelegramReminderBlock } from './TelegramReminder';
import { PromoBox } from './PromoBox';
import { SubSwitch, useSubDetail, useSubs } from './SubSwitch';
import { archived, freshTrial, listStamp, ownName, pendingTrial, runningTrials, subName } from './subs';
import { explanation, heldBalance, periodTitle, quotaMeter, statusWord, trafficLine, type Catalog, type Referral } from './model';
import { lastTrialName, loadTrial, NO_TRIAL, requestTrial, trialFacts, trialPlaces, trialTitle, TRIAL_PREPARING, type TrialCheck, type TrialOffer } from './trial';

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

export function SubscriptionPage() {
  const { me, site, phone, theme } = useCabinet();
  const friendsTitle = useFriendsName();
  const money = clientMoney(site);
  const location = useLocation();
  const navigate = useNavigate();
  const subs = useSubs();
  const detail = useSubDetail(subs.chosen);
  const view = subs.list === undefined ? undefined : detail.view;
  const devices = detail.devices;
  const chosenId = subs.chosen?.subscription.id ?? null;
  const [referral, setReferral] = useState<Referral | null>(null);
  const [catalog, setCatalog] = useState<Catalog | null>(null);
  const [pageError, setError] = useState<string | null>(null);
  const [ask, setAsk] = useState<string>('');
  const [reissued, setReissued] = useState(false);
  const [busy, setBusy] = useState(false);
  const [copied, setCopied] = useState<string | null>(null);
  const [qr, setQr] = useState(false);
  const [trial, setTrial] = useState<TrialOffer>(NO_TRIAL);
  const [trialOpen, setTrialOpen] = useState(false);
  const [trialPick, setTrialPick] = useState<number | null>(null);
  const [trialVariant, setTrialVariant] = useState<number | null>(null);
  const [trialBusy, setTrialBusy] = useState(false);
  const [trialCheck, setTrialCheck] = useState<TrialCheck | null>(null);
  const [trialNote, setTrialNote] = useState<string | null>(null);
  const [trialPaused, setTrialPaused] = useState(false);
  const [trialRound, setTrialRound] = useState(0);
  const trialWork = useRef<Promise<string | null> | null>(null);
  const trialCaptcha = captchaOf(trialCheck);
  const error = pageError ?? subs.error;
  const trialOn = !!site.trial?.enabled;
  const trialEach = trialOn && site.trial?.each === true;
  const noSub = view === null;
  const trialStamp = trialEach && subs.list ? listStamp(subs.list) : '';

  useEffect(() => {
    if (!trialOn || !(noSub || trialStamp)) {
      setTrial(NO_TRIAL);
      return;
    }
    let live = true;
    loadTrial()
      .then((offer) => live && setTrial(offer))
      .catch(() => live && setTrial(NO_TRIAL));
    return () => {
      live = false;
    };
  }, [trialOn, noSub, trialStamp]);

  useEffect(() => {
    api<Referral>('/api/client/m/referral/me')
      .then(setReferral)
      .catch(() => setReferral(null));
    api<Catalog>('/api/client/catalog')
      .then(setCatalog)
      .catch(() => setCatalog(null));
  }, []);

  useEffect(() => {
    setAsk('');
    setReissued(false);
    setQr(false);
    setCopied(null);
    setError(null);
  }, [chosenId]);

  useEffect(() => {
    const id = location.hash.replace('#', '');
    if (id && view !== undefined) {
      window.setTimeout(() => document.getElementById(id)?.scrollIntoView({ behavior: 'smooth', block: 'start' }), 50);
    }
  }, [location.hash, view]);

  const copy = async (text: string, key: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(key);
      window.setTimeout(() => setCopied(null), 2000);
    } catch {
      setError(t('Браузер не дал скопировать: выделите ссылку вручную'));
    }
  };

  const reissue = async () => {
    if (!view) {
      return;
    }
    setBusy(true);
    try {
      const res = await api<{ subscription_url: string; happ_link?: string }>(`/api/client/subscriptions/${view.subscription.id}/reissue`, { method: 'POST', body: {} });
      detail.setView({ ...view, subscription_url: res.subscription_url, happ_link: res.happ_link ?? null });
      detail.setDevices([]);
      setReissued(true);
      setAsk('');
    } catch (err) {
      setError(failText(err, t('Новая ссылка не выпущена')));
    } finally {
      setBusy(false);
    }
  };

  const renewalOff = async () => {
    if (!view) {
      return;
    }
    setBusy(true);
    try {
      await api(`/api/client/subscriptions/${view.subscription.id}/autorenew`, {
        method: 'PUT',
        body: { enabled: false, period_id: view.subscription.autorenew.period_id },
      });
      askSurvey();
      setAsk('');
      const fresh = await api<typeof view>(`/api/client/subscriptions/${view.subscription.id}`).catch(() => null);
      if (fresh) {
        detail.setView(fresh);
      }
    } catch (err) {
      setError(failText(err, t('Автопродление не отключилось')));
    } finally {
      setBusy(false);
    }
  };

  const toggleAuto = async () => {
    if (!view) {
      return;
    }
    if (view.renewal?.status === 'active') {
      setAsk(ask === 'renewal' ? '' : 'renewal');
      return;
    }
    const enabled = !view.subscription.autorenew.enabled;
    const prev = view;
    detail.setView({ ...view, subscription: { ...view.subscription, autorenew: { ...view.subscription.autorenew, enabled } } });
    try {
      await api(`/api/client/subscriptions/${view.subscription.id}/autorenew`, {
        method: 'PUT',
        body: { enabled, period_id: view.subscription.autorenew.period_id },
      });
      if (!enabled) {
        askSurvey();
      }
    } catch (err) {
      detail.setView(prev);
      setError(failText(err, t('Автопродление не переключилось')));
    }
  };

  const startTrial = async (variant: number | null, answer?: CheckAnswer) => {
    setTrialBusy(true);
    setError(null);
    try {
      const check = await requestTrial(variant, answer);
      if (check) {
        const failed = check.again === 'failed';
        setTrialVariant(variant);
        setTrialCheck(check);
        trialWork.current = startWork(check);
        setTrialNote(failed ? t('Проверка не пройдена. Попробуйте ещё раз.') : null);
        setTrialPaused(failed && check.check?.kind === 'captcha');
        return;
      }
      setTrialCheck(null);
      setTrialOpen(false);
      setTrial(TRIAL_PREPARING);
      const known = runningTrials(subs.list ?? []).map((v) => v.subscription.id);
      for (let i = 0; i < 10; i += 1) {
        await new Promise((r) => window.setTimeout(r, 1500));
        const list = await subs.reload();
        const fresh = trialEach ? freshTrial(list, known) : null;
        if (fresh && list.length > 1) {
          subs.choose(fresh.subscription.id);
        }
        if (trialEach ? fresh : list.some((item) => !pendingTrial(item))) {
          break;
        }
      }
    } catch (err) {
      setError(failText(err, t('Пробный период не включился')));
      if (answer?.captcha) {
        setTrialPaused(true);
      }
      loadTrial()
        .then(setTrial)
        .catch(() => setTrial(NO_TRIAL));
    } finally {
      setTrialBusy(false);
    }
  };

  const refreshTrial = async () => {
    setTrialBusy(true);
    setError(null);
    try {
      if ((await subs.reload()).length === 0 || trialEach) {
        setTrial(await loadTrial());
      }
    } catch (err) {
      setError(failText(err, t('Подписка не обновилась')));
    } finally {
      setTrialBusy(false);
    }
  };

  const confirmTrial = async () => {
    if (!trialCheck) {
      return;
    }
    setTrialBusy(true);
    await startTrial(trialVariant, await answerOf(trialCheck, trialWork.current));
  };

  const againTrial = () => {
    setTrialPaused(false);
    setTrialNote(null);
    setError(null);
    setTrialRound((n) => n + 1);
  };

  if (view === undefined) {
    return <p className="cb-muted cb-pad">{t('Загружаем подписку…')}</p>;
  }

  const blocked = me.client.status === 'blocked';
  const ownChanged = async (kind: Changed, id: number) => {
    const next = nextAfter(kind, subs.list ?? [], id, chosenId);
    if (next !== null) {
      subs.choose(next);
    }
    await subs.reload();
  };
  const archiveLine = (
    <ArchiveLine
      list={subs.list ?? []}
      site={site}
      sheet={phone}
      blocked={blocked}
      onRenew={(id) => {
        subs.choose(id);
        navigate(`/cabinet/pay?sub=${id}`);
      }}
      onChanged={ownChanged}
    />
  );
  const preparing = !blocked && (pendingTrial(view) || ((!view || view.status === 'expired') && trial.preparing === true));
  const trialChoices = trial.available ? trial.variants : [];
  const trialSingle = trialChoices.length === 1 ? trialChoices[0] : null;
  const trialName = lastTrialName(trial, trialEach);
  const trialPicked = trialChoices.find((choice) => choice.id === trialPick) ?? null;
  const status = statusWord(view, blocked);
  const note = explanation(view, blocked);
  const traffic = view ? trafficLine(view) : null;
  const quotas = view && !blocked && view.status !== 'expired' ? (view.quotas ?? []).map(quotaMeter) : [];
  const expire = view?.subscription.mirror.expire_at ?? null;
  const expired = view?.status === 'expired';
  const left = view?.progress?.days_left ?? 0;
  const total = view?.progress?.days_total ?? 0;
  const share = expired || !total ? 0 : Math.min(1, left / total);
  const mode = site.connect?.mode ?? 'ours';
  const url = view?.subscription_url ?? null;
  const { on: autoOn, locked: autoLocked, text: autoText, renewal } = autoRenewOf({ format: money, view, me, catalog, daysBefore: site.autorenew_days_before, short: phone });
  const balanceOff = me.balance_enabled === false;
  const held = heldBalance(me);
  const showBalance = !balanceOff || me.balance.minor > 0 || held !== null;

  const quotaFacts = quotas.map((quota) => (
    <span key={quota.id}>
      {quota.title}:{' '}
      <strong className={quota.out ? 'cb-warn' : undefined}>{t('{n} из {limit}', { n: quota.used, limit: quota.limit })}</strong> · {[quota.tail, quota.checked].filter(Boolean).join(' · ')}
    </span>
  ));

  const mayReissue = site.client_access?.reissue !== false;
  const reissueBlock = !mayReissue ? null : reissued ? (
    <p role="status" className="cb-result">
      <strong>{t('Новая ссылка выпущена.')}</strong> {t('Подключите нужные устройства заново.')}
    </p>
  ) : ask === 'link' ? (
    <div className="cb-ask">
      <p>{t('Старая ссылка перестанет работать, а с ней все устройства. Нужные устройства подключите заново по новой ссылке.')}</p>
      <span className={phone ? 'cb-ask-btns col' : 'cb-ask-btns'}>
        <button type="button" className="cb-main sm" onClick={() => void reissue()} disabled={busy}>
          {t('Выпустить новую ссылку')}
        </button>
        <button type="button" className="cb-cancel" onClick={() => setAsk('')} disabled={busy}>
          {t('Отменить')}
        </button>
      </span>
    </div>
  ) : (
    <button type="button" className="cb-text" onClick={() => setAsk('link')} disabled={!view || busy}>
      {t('Выпустить новую ссылку')}
    </button>
  );

  const trialButtons = (
    <>
      {trialSingle && !trialCheck ? (
        <button type="button" className="cb-second" onClick={() => void startTrial(trialSingle.id)} disabled={trialBusy}>
          {trialBusy ? t('Включаем…') : trialName ? t('Попробовать «{name}» {days}', { name: trialName, days: days(trialSingle.days) }) : t('Попробовать бесплатно {days}', { days: days(trialSingle.days) })}
        </button>
      ) : null}
      {trialChoices.length > 1 && !trialCheck && !trialOpen ? (
        <button type="button" className="cb-second" onClick={() => setTrialOpen(true)}>
          {view ? t('Выбрать вариант') : t('Попробовать бесплатно')}
        </button>
      ) : null}
    </>
  );

  const trialPanels = (
    <>
      {trialChoices.length > 1 && trialOpen && !trialCheck ? (
        <div className="cb-trial" role="group" aria-labelledby="cb-trial-h">
          <h2 id="cb-trial-h" className="cb-trial-h">
            {t('Выберите пробный период')}
          </h2>
          <div role="radiogroup" aria-labelledby="cb-trial-h" className="cb-method-grid">
            {trialChoices.map((choice, index) => {
              const places = trialPlaces(choice);
              return (
                <button key={choice.id} type="button" role="radio" aria-checked={trialPick === choice.id} className="cb-method" onClick={() => setTrialPick(choice.id)} disabled={trialBusy}>
                  <span className="cb-radio" aria-hidden="true" />
                  <span className="cb-method-text">
                    <strong>{trialTitle(choice, index)}</strong>
                    <span>{trialFacts(choice)}</span>
                    {places.length ? (
                      <span>
                        {t('Серверы:')} <Countries codes={places} />
                      </span>
                    ) : null}
                  </span>
                </button>
              );
            })}
          </div>
          <span className={phone ? 'cb-ask-btns col' : 'cb-ask-btns'}>
            <button type="button" className="cb-main sm" onClick={() => trialPicked && void startTrial(trialPicked.id)} disabled={trialBusy || !trialPicked}>
              {trialBusy ? t('Включаем…') : trialPicked ? t('Включить «{name}»', { name: trialTitle(trialPicked, trialChoices.indexOf(trialPicked)) }) : t('Выберите вариант')}
            </button>
            <button
              type="button"
              className="cb-cancel"
              onClick={() => {
                setTrialOpen(false);
                setTrialPick(null);
              }}
              disabled={trialBusy}
            >
              {t('Отменить')}
            </button>
          </span>
        </div>
      ) : null}
      {trialCheck ? (
        <div className={trialCaptcha ? 'cb-human col' : 'cb-human'} role="group" aria-label={t('Проверка перед пробным периодом')}>
          <p className="cb-ink2">{trialCheck.text}</p>
          {trialNote ? (
            <p className="cb-warn" role="alert">
              {trialNote}
            </p>
          ) : null}
          {!trialCaptcha ? (
            <button type="button" className="cb-second" onClick={() => void confirmTrial()} disabled={trialBusy}>
              {trialBusy ? t('Проверяем…') : t('Я не робот')}
            </button>
          ) : trialPaused ? (
            <button type="button" className="cb-second" onClick={againTrial}>
              {t('Пройти проверку ещё раз')}
            </button>
          ) : (
            <Captcha widget={trialCaptcha} theme={theme} round={trialRound} onToken={(token) => void startTrial(trialVariant, { confirm: trialCheck.token, captcha: token })} />
          )}
          {trialBusy && trialCaptcha ? (
            <p className="cb-muted" role="status">
              {t('Проверяем…')}
            </p>
          ) : null}
        </div>
      ) : null}
    </>
  );

  const trialPlacesLeft = trialSingle ? trialPlaces(trialSingle) : [];
  const trialCard =
    trialEach && view && !preparing && !blocked && (trialChoices.length || trial.preparing) ? (
      <Card className="cb-sub" label={t('Попробовать бесплатно')}>
        <h2 className="cb-h2">{trial.preparing ? t('Пробный период') : t('Попробовать бесплатно')}</h2>
        {trial.preparing ? (
          <p className="cb-ink2" role="status">
            {t('Пробный период оформляется, обычно это занимает меньше минуты.')}
          </p>
        ) : trialSingle ? (
          <p className="cb-ink2">
            {trialName ? `${trialName}: ` : ''}
            {trialFacts(trialSingle).replace(/(\d) /g, '$1\u00a0')}
            {trialPlacesLeft.length ? (
              <>
                {'. '}
                {t('Серверы:')} <Countries codes={trialPlacesLeft} />
              </>
            ) : null}
          </p>
        ) : (
          <p className="cb-ink2">{t('Каждый вариант можно попробовать один раз.')}</p>
        )}
        <div className={phone ? 'cb-btns col' : 'cb-btns'}>
          {trial.preparing ? (
            <button type="button" className="cb-second" onClick={() => void refreshTrial()} disabled={trialBusy}>
              {trialBusy ? t('Обновляем…') : t('Обновить')}
            </button>
          ) : (
            trialButtons
          )}
        </div>
        {trialPanels}
      </Card>
    ) : null;

  const subCard = preparing ? (
    <Card className="cb-sub" label={t('Подписка')}>
      <h1 className="cb-h1">{t('Подписка готовится')}</h1>
      <p className="cb-ink2" role="status">
        {t('Пробный период оформляется, обычно это занимает меньше минуты.')}
      </p>
      <div className={phone ? 'cb-btns col' : 'cb-btns'}>
        <button type="button" className="cb-main" onClick={() => void refreshTrial()} disabled={trialBusy}>
          {trialBusy ? t('Обновляем…') : t('Обновить')}
        </button>
      </div>
    </Card>
  ) : !view ? (
    <Card className="cb-sub" label={t('Подписка')}>
      <h1 className="cb-h1">{t('Подписки пока нет')}</h1>
      <p className="cb-ink2">{t('Выберите тариф — подписка начнёт работать сразу после оплаты.')}</p>
      <div className={phone ? 'cb-btns col' : 'cb-btns'}>
        <Link to="/cabinet/pay" className="cb-main">
          {t('Выбрать тариф')}
        </Link>
        {trialButtons}
      </div>
      {trialPanels}
      <PromoBox subs={subs} />
    </Card>
  ) : (
    <Card className="cb-sub" label={t('Подписка')}>
      <div className="cb-row os-head">
        <h1 className="cb-h1">
          {ownName(view) ? (
            <>
              {subName(view, subs.list ?? [], site)}
              <span className="os-plan">{periodTitle(view)}</span>
            </>
          ) : (
            periodTitle(view)
          )}
        </h1>
        <span className="os-side">
          <span className={`cb-status ${status.tone}`}>{archived(view) ? t('В архиве') : status.text}</span>
          {managed(view, blocked) ? <OwnSubMenu key={view.subscription.id} view={view} list={subs.list ?? []} site={site} devices={devices?.length ?? view.subscription.mirror.devices_count ?? 0} sheet={phone} onChanged={ownChanged} /> : null}
        </span>
      </div>
      <div className="cb-term">
        <span className="cb-days">{expired ? days(0) : days(left)}</span>
        <span className="cb-muted">{expire ? (expired ? t('закончилась {date}', { date: dateLong(expire, false) }) : t('до {date}', { date: dateLong(expire, true) })) : ''}</span>
      </div>
      <div className="cb-bar" role="img" aria-label={expired && expire ? t('Подписка закончилась {date}', { date: dateLong(expire, false) }) : t('Осталось {left} из {total}', { left: days(left), total })}>
        <span style={{ width: `${Math.round(share * 100)}%` }} />
      </div>
      {phone ? (
        traffic || note || quotas.length ? (
          <div className="cb-meta">
            {traffic ? (
              <span>
                {t('Трафик:')} <span className={traffic.exhausted ? 'cb-warn' : undefined}>{traffic.used}</span>
                {traffic.tail}
              </span>
            ) : null}
            {quotaFacts}
            {note ? <span>{note}</span> : null}
          </div>
        ) : null
      ) : (
        <>
          <div className="cb-facts">
            <span>
              {t('Трафик:')}{' '}
              {traffic ? (
                <>
                  <strong className={traffic.exhausted ? 'cb-warn' : undefined}>{traffic.used}</strong>
                  {traffic.tail}
                </>
              ) : (
                <strong>{t('без лимита')}</strong>
              )}
            </span>
            {quotaFacts}
            {namedCountries(view.countries).length ? (
              <span>
                {t('Серверы:')}{' '}
                <strong>
                  <Countries codes={view.countries} />
                </strong>
              </span>
            ) : null}
          </div>
          {note ? <p className="cb-note">{note}</p> : null}
        </>
      )}
      <div className={phone ? 'cb-btns col' : 'cb-btns'}>
        {blocked ? (
          site.support_url ? (
            <a className="cb-main" href={site.support_url}>
              {t('Написать в поддержку')}
            </a>
          ) : null
        ) : expired ? (
          <Link to={subs.link('/cabinet/pay')} className="cb-main">
            {t('Продлить')}
          </Link>
        ) : (
          <>
            {mode === 'remnawave' && url ? (
              <a className="cb-main" href={url} target="_blank" rel="noreferrer">
                {t('Открыть страницу подключения')}
                <Icon name="external" size={18} />
              </a>
            ) : (
              <button type="button" className="cb-main" onClick={() => document.getElementById('connect')?.scrollIntoView({ behavior: 'smooth' })}>
                {t('Подключить устройство')}
              </button>
            )}
            <Link to={subs.link('/cabinet/pay')} className="cb-second">
              {t('Продлить')}
            </Link>
            {me.options !== false ? (
              <Link to={subs.link('/cabinet/addons')} className="cb-second">
                {t('Докупить')}
              </Link>
            ) : null}
          </>
        )}
      </div>
      <PromoBox subs={subs} />
    </Card>
  );

  const linkButtons = (
    <>
      <button type="button" className="cb-second" onClick={() => url && void copy(url, 'url')} disabled={!url}>
        {copied === 'url' ? t('Скопировано') : t('Скопировать')}
      </button>
      <button type="button" className="cb-second" aria-expanded={qr} onClick={() => setQr(!qr)} disabled={!url}>
        {t('QR-код')}
      </button>
    </>
  );

  const connectCard = view ? (
    <Card id="connect" part="connect" className="cb-connect" label={t('Подключение')}>
      <h2 className="cb-h2">{t('Подключение')}</h2>
      {mode === 'remnawave' ? (
        <>
          <p className="cb-ink2">
            {t('На странице подключения есть приложения для вашего устройства и кнопки, которые сами добавят подписку.')}
            {phone ? '' : ` ${t('Чтобы подключить телефон, отсканируйте QR-код.')}`}
          </p>
          <div className={phone ? 'cb-linkrow col' : 'cb-linkrow'}>
            <span className="cb-link mono">{url ?? (detail.ready ? t('ссылка появится, когда подписка заработает') : t('загружаем ссылку…'))}</span>
            {phone && url && (blocked || expired) ? (
              <a className="cb-main" href={url} target="_blank" rel="noreferrer">
                {t('Открыть страницу подключения')}
                <Icon name="external" size={18} />
              </a>
            ) : null}
            {phone ? <span className="cb-pair">{linkButtons}</span> : linkButtons}
          </div>
          {qr && url ? <QrCode text={url} size={200} label={t('QR-код ссылки подписки')} /> : null}
          {reissueBlock}
        </>
      ) : (
        <ConnectSteps
          url={url}
          happ={view?.happ_link}
          phone={phone}
          brand={site.brand_name}
          copied={copied === 'url'}
          onCopy={() => url && void copy(url, 'url')}
          qr={qr}
          onQr={() => setQr(!qr)}
          reissue={reissueBlock}
          waiting={detail.ready ? t('ссылка появится, когда подписка заработает') : t('загружаем ссылку…')}
        />
      )}
    </Card>
  ) : null;

  const otherCard = view && !blocked && !preparing && view.status !== 'blocked' ? <OtherDeviceCard view={view} devices={devices} link={subs.link} /> : null;

  const devicesCard = preparing && !view ? null : <DevicesCard view={view} devices={devices} loading={!detail.ready} onDevices={detail.setDevices} onError={setError} link={subs.link} addLink />;

  const autoSwitch = view ? (
    <button
      type="button"
      role="switch"
      className={phone ? 'cb-switch big' : 'cb-switch'}
      aria-checked={autoOn}
      aria-label={t('Автопродление')}
      onClick={() => void toggleAuto()}
      disabled={autoLocked || busy}
    >
      <span />
    </button>
  ) : null;

  const renewalAsk =
    renewal && ask === 'renewal' ? (
      <div className="cb-ask">
        <p>
          <strong>{t('Отключить автопродление?')}</strong>{' '}
          {view?.subscription.mirror.expire_at
            ? t('{provider} больше не будет списывать деньги. Подписка доработает до {date}, продлить её можно будет вручную.', {
                provider: renewal.title,
                date: dateLong(view.subscription.mirror.expire_at, false),
              })
            : t('{provider} больше не будет списывать деньги. Продлить подписку можно будет вручную.', { provider: renewal.title })}
        </p>
        <span className={phone ? 'cb-ask-btns col' : 'cb-ask-btns'}>
          <button type="button" className="cb-main sm" onClick={() => void renewalOff()} disabled={busy}>
            {busy ? t('Отключаем…') : t('Отключить автопродление')}
          </button>
          <button type="button" className="cb-cancel" onClick={() => setAsk('')} disabled={busy}>
            {t('Оставить')}
          </button>
        </span>
      </div>
    ) : null;

  const errorLine = error ? (
    <p className="cb-error" role="alert">
      {error}
    </p>
  ) : null;

  const highlights = <CabinetHighlights view={view} trial={trialChoices.length > 0 || trial.preparing === true} />;

  if (phone) {
    return (
      <div className="cb-stack">
        {highlights}
        <SubSwitch subs={subs} />
        {archiveLine}
        {errorLine}
        {subCard}
        {trialCard}
        <GuestPurchasesBlock />
        <InvitationBlock offer={referral?.invitation} />
        <WelcomeBonusBlock bonus={referral?.welcome} />
        <EmailReminderBlock />
        <TelegramReminderBlock />
        <ChannelBonusBlock />
        {connectCard}
        {otherCard}
        {devicesCard}
        {view ? (
          <Card className="cb-auto" label={t('Автопродление')}>
            <span className="cb-auto-text">
              <strong>{t('Автопродление')}</strong>
              <span className="cb-small cb-muted">{autoText}</span>
            </span>
            {autoSwitch}
            {renewalAsk}
          </Card>
        ) : null}
      </div>
    );
  }

  return (
    <div className="cb-cols">
      {highlights}
      <SubSwitch subs={subs} />
      {archiveLine}
      <div className="cb-col left">
        {errorLine}
        {subCard}
        {trialCard}
        {connectCard}
        {otherCard}
        {devicesCard}
      </div>
      <div className="cb-col right">
        <GuestPurchasesBlock />
        <InvitationBlock offer={referral?.invitation} />
        <WelcomeBonusBlock bonus={referral?.welcome} />
        <EmailReminderBlock />
        <TelegramReminderBlock />
        <ChannelBonusBlock />
        {showBalance || view ? (
          <Card className="cb-balance-card" label={showBalance ? t('Баланс') : t('Автопродление')}>
            {showBalance ? (
              <>
                <span className="cb-row">
                  <span className="cb-label">{balanceOff ? t('Остаток на балансе') : t('Баланс')}</span>
                  <Link to="/cabinet/payments" className="cb-accent-link cb-small">
                    {t('История оплат')}
                  </Link>
                </span>
                <span className="cb-sum">{money(me.balance)}</span>
                {held ? <span className="cb-small cb-muted">{t('Удержано до ответа платёжной системы: {amount}', { amount: money(held) })}</span> : null}
                {balanceOff ? (
                  <span className="cb-small cb-muted">{t('Пополнить баланс нельзя. Остатком можно оплатить подписку, если его хватает на всю сумму')}</span>
                ) : (
                  <button type="button" className="cb-main wide" onClick={() => navigate('/cabinet/topup')}>
                    {t('Пополнить')}
                  </button>
                )}
              </>
            ) : null}
            {view ? (
              <div className={showBalance ? 'cb-auto-row' : 'cb-auto-row solo'}>
                <span className="cb-auto-text">
                  <strong>{t('Автопродление')}</strong>
                  <span className="cb-small cb-muted">{autoText}</span>
                </span>
                {autoSwitch}
              </div>
            ) : null}
            {view && renewalAsk ? (
              renewalAsk
            ) : null}
          </Card>
        ) : null}
        {referral ? (
          <Card id="friends" className="cb-friends" label={friendsTitle}>
            <div className="cb-row">
              <h2 className="cb-h2">{friendsTitle}</h2>
              <Link to="/cabinet/friends" className="cb-accent-link cb-small">
                {t('Подробнее')}
              </Link>
            </div>
            <p className="cb-ink2">
              {referral.gift
                ? t('Пригласите друга и получите {gift} за его первую оплату.', { gift: giftLabel(referral.gift) })
                : referral.first
                  ? referral.first.payments === 1
                    ? t('Пригласите друга и получите {percent}% от его первой оплаты на баланс.', { percent: referral.first.percent })
                    : t('Пригласите друга и получайте {percent}% от его первых оплат на баланс.', { percent: referral.first.percent })
                  : t('Пригласите друга и получайте {percent}% от его оплат на баланс.', { percent: referral.levels[0] ?? 0 })}
              {referral.gift?.skip_promo ? ` ${t('Если друг оплатит с промокодом, подарка не будет.')}` : ''}
              {friendGets(referral) ? ` ${friendGets(referral)}` : ''}
            </p>
            <span className="cb-small cb-muted">{t('Ссылка на сайт')}</span>
            <div className="cb-linkrow">
              <span className="cb-link mono">{siteInviteLink(referral.code).replace(/^https?:\/\//, '')}</span>
              <button type="button" className="cb-second" onClick={() => void copy(siteInviteLink(referral.code), 'ref-site')}>
                {copied === 'ref-site' ? t('Скопировано') : t('Скопировать')}
              </button>
            </div>
            {referral.bot_link ? (
              <>
                <span className="cb-small cb-muted">{t('Ссылка на Telegram-бота')}</span>
                <div className="cb-linkrow">
                  <span className="cb-link mono">{referral.bot_link.replace(/^https:\/\//, '')}</span>
                  <button type="button" className="cb-second" onClick={() => void copy(referral.bot_link ?? '', 'ref')}>
                    {copied === 'ref' ? t('Скопировано') : t('Скопировать')}
                  </button>
                </div>
              </>
            ) : null}
            <span className="cb-small cb-muted">
              {referral.gift
                ? t('Пришли по ссылке: {count} · получено подарков: {gifts}', { count: referral.invited, gifts: referral.gift.received })
                : t('Пришли по ссылке: {count} · заработано {amount}', { count: referral.invited, amount: money(referral.earned) })}
            </span>
          </Card>
        ) : null}
        {supportTickets(site) ? (
          <Link id="help" className="cb-card cb-help hov" to="/cabinet/help">
            <span>
              <strong>{t('Нужна помощь?')}</strong>
              <span className="cb-small cb-muted">{t('Напишите нам — ответ появится здесь, в кабинете')}</span>
            </span>
            <Icon name="chevron-right" size={20} />
          </Link>
        ) : supportLink(site) ? (
          <a id="help" className="cb-card cb-help hov" href={supportLink(site) ?? undefined} target="_blank" rel="noreferrer">
            <span>
              <strong>{t('Нужна помощь?')}</strong>
              <span className="cb-small cb-muted">{t('Откроется чат поддержки')}</span>
            </span>
            <Icon name="chevron-right" size={20} />
          </a>
        ) : site.bot_username ? (
          <a id="help" className="cb-card cb-help hov" href={`https://t.me/${site.bot_username}`} target="_blank" rel="noreferrer">
            <span>
              <strong>{t('Нужна помощь?')}</strong>
              <span className="cb-small cb-muted">{t('Напишите в Telegram-бота: раздел «Поддержка»')}</span>
            </span>
            <Icon name="chevron-right" size={20} />
          </a>
        ) : null}
      </div>
    </div>
  );
}

