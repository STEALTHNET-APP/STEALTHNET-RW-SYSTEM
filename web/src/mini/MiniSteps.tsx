import { useEffect, useState, type CSSProperties, type ReactNode } from 'react';
import { AppMark, AppStar } from '../cabinet/ConnectSteps';
import { GROUP_OF, PLATFORM_NAME, adviceLine, fillLink, local, stepLink, useConnectApps, usePicked, type ClientApp, type Group, type LinkButton, type Step } from '../cabinet/connect';
import { ApiError } from '../lib/api';
import { t } from '../lib/i18n';
import { QrCode } from '../lib/qr';
import { mouseScroll } from '../lib/scrollRow';
import { jump, jumpNow, keepReady, needsJump, prepare, readyAhead, type Spot } from './jump';
import { openExternal } from './telegram';
import './connect.css';

type Props = {
  subscription: number;
  url: string | null;
  happ?: string | null;
  brand: string;
  copied: boolean;
  onCopy: () => void;
  qr: boolean;
  onQr: () => void;
  reissue: ReactNode;
  waiting: string;
};

type Fill = (link: string) => string | null;

type ButtonsProps = { buttons: LinkButton[]; busy?: boolean; fill: Fill; onOpen: (link: string, index: number) => void };

type Jump = { at: string; state: 'busy' | 'sent' | 'failed'; text: string };

function StepButtons({ buttons, busy, fill, onOpen }: ButtonsProps) {
  return (
    <>
      {buttons.map((button, index) => {
        const link = fill(button.url);
        return (
          <button key={`${button.url}-${local(button.label)}`} type="button" className="mn-btn2 press" onClick={() => link && onOpen(link, index)} disabled={busy || !link}>
            {local(button.label)}
          </button>
        );
      })}
    </>
  );
}

function Buttons(props: ButtonsProps) {
  return props.buttons.length ? (
    <span className="mn-step-btns">
      <StepButtons {...props} />
    </span>
  ) : null;
}

function addSpot(platform: string | null, app: ClientApp | null, url: string | null, brand: string): Spot | null {
  if (!platform || !app || !url || !readyAhead()) {
    return null;
  }
  const step = app.steps.findIndex((item) => item.kind === 'add' && item.link !== null && needsJump(fillLink(item.link, url, brand)));
  return step < 0 ? null : { platform, app: app.id, step };
}

export function MiniSteps({ subscription, url, happ, brand, copied, onCopy, qr, onQr, reissue, waiting }: Props) {
  const apps = useConnectApps(true);
  const picked = usePicked(apps, true);
  const [last, setLast] = useState<Jump | null>(null);
  const busy = last?.state === 'busy';
  const ahead = addSpot(picked.platform, picked.app, url, brand);
  useEffect(() => (ahead ? keepReady(subscription, ahead) : undefined), [subscription, ahead?.platform, ahead?.app, ahead?.step]);

  const fill: Fill = (link) => stepLink(link, url, brand, happ);
  const openApp = async (link: string, spot: Spot) => {
    if (!needsJump(link)) {
      openExternal(link);
      return;
    }
    const at = `${subscription}-${spot.platform}-${spot.app}-${spot.step}`;
    try {
      if (!jumpNow(subscription, spot)) {
        setLast({ at, state: 'busy', text: '' });
        await jump(subscription, spot);
      }
    } catch (err) {
      setLast({ at, state: 'failed', text: err instanceof ApiError ? err.message : t('Telegram не открыл браузер. Попробуйте ещё раз') });
      return;
    }
    setLast({ at, state: 'sent', text: '' });
    if (readyAhead()) {
      void prepare(subscription, spot);
    }
  };

  const twoButtons = (
    <span className="mn-two">
      <button type="button" className="mn-btn2 press" onClick={onCopy} disabled={!url}>
        {copied ? t('Скопировано') : t('Скопировать')}
      </button>
      <button type="button" className="mn-btn2 press" aria-expanded={qr} onClick={onQr} disabled={!url}>
        {t('QR-код')}
      </button>
    </span>
  );
  const qrCode = qr && url ? <QrCode text={url} size={200} label={t('QR-код ссылки подписки')} /> : null;

  if (apps === undefined) {
    return <p className="mn-empty">{t('Загружаем приложения…')}</p>;
  }
  const app = picked.app;
  if (apps === null || !app || !picked.platform) {
    return (
      <div className="mn-card mn-remna">
        <span className="mn-ink2">{apps === null ? t('Список приложений не загрузился. Скопируйте ссылку и добавьте её в приложение для VPN.') : t('Скопируйте ссылку и добавьте её в приложение для VPN.')}</span>
        <span className="mn-url mono">{url ?? waiting}</span>
        {twoButtons}
        {qrCode}
        {reissue}
      </div>
    );
  }

  const inGroup = (group: Group) => picked.platforms.filter((platform) => GROUP_OF[platform] === group);
  const groups = (
    [
      ['ios', 'iPhone'],
      ['android', 'Android'],
      ['pc', t('Компьютер')],
      ['tv', t('ТВ')],
    ] as Array<[Group, string]>
  ).filter(([group]) => inGroup(group).length > 0);
  const siblings = picked.group === 'pc' || picked.group === 'tv' ? inGroup(picked.group) : [];
  const segStyle: CSSProperties | undefined = groups.length === 3 ? undefined : { gridTemplateColumns: groups.length === 4 ? 'repeat(4, auto)' : `repeat(${groups.length}, minmax(0, 1fr))` };
  const many = picked.apps.length > 1;

  const platform = picked.platform;
  const jumped = (index: number, text: string, hint: string | null) => {
    if (last?.at !== `${subscription}-${platform}-${app.id}-${index}` || last.state === 'busy') {
      return null;
    }
    return last.state === 'sent' ? (
      <span role="status" className="mn-hint">
        {text}
      </span>
    ) : (
      <span role="alert" className="mn-jump-failed">
        <span className="mn-error">{last.text}</span>
        {hint ? <span className="mn-hint">{hint}</span> : null}
      </span>
    );
  };

  const card = (step: Step, number: number) => {
    const key = `${picked.platform}-${app.id}-${number}`;
    const spot: Spot = { platform, app: app.id, step: number - 1 };
    const head = (title: string, text: string) => (
      <>
        <span className="mn-num">{number}</span>
        <span className="mn-step-text">
          <strong>{title}</strong>
          {text ? <span className="mn-pre">{text}</span> : null}
        </span>
      </>
    );
    const extra = (title: string, buttons: LinkButton[]) =>
      buttons.length ? (
        <div key={key} className="mn-card mn-step col">
          <span className={step.kind === 'connect' ? 'mn-step-row top' : 'mn-step-row'}>{head(title, local(step.text))}</span>
          <Buttons buttons={buttons} busy={busy} fill={fill} onOpen={(link, button) => void openApp(link, { ...spot, button })} />
          {jumped(number - 1, t('Открываем {app} через браузер. Если не получилось, нажмите ещё раз.', { app: app.name }), null)}
        </div>
      ) : (
        <div key={key} className="mn-card mn-step">
          {head(title, local(step.text))}
        </div>
      );
    switch (step.kind) {
      case 'install': {
        const text = local(step.text);
        if (!many && step.buttons.length <= 1) {
          return (
            <div key={key} className="mn-card mn-step">
              {head(t('Установите {app}', { app: app.name }), text)}
              <StepButtons buttons={step.buttons} fill={fill} onOpen={openExternal} />
            </div>
          );
        }
        return (
          <div key={key} className="mn-card mn-step col">
            <span className="mn-step-row">{head(many ? t('Установите приложение') : t('Установите {app}', { app: app.name }), many ? adviceLine(picked.apps) : text)}</span>
            {many ? (
              <span ref={mouseScroll} role="group" aria-label={t('Приложение')} className="mn-apps">
                {picked.apps.map((item) => (
                  <button key={item.id} type="button" aria-pressed={item.id === app.id} onClick={() => picked.setApp(item.id)}>
                    <AppMark app={item} className="mn-app-ico" />
                    {item.name}
                    <AppStar app={item} className="mn-app-star" />
                  </button>
                ))}
              </span>
            ) : null}
            {many && text ? <span className="mn-hint mn-pre">{text}</span> : null}
            <Buttons buttons={step.buttons} fill={fill} onOpen={openExternal} />
          </div>
        );
      }
      case 'add': {
        const link = step.link;
        return (
          <div key={key} className="mn-card mn-step col">
            <span className="mn-step-row">{head(t('Добавьте подписку'), local(step.text))}</span>
            {link ? (
              <button type="button" className="mn-main sm press" onClick={() => url && void openApp(fillLink(link, url, brand, happ), spot)} disabled={!url || busy} aria-busy={busy}>
                {t('Добавить в {app}', { app: app.name })}
              </button>
            ) : null}
            {jumped(
              number - 1,
              t('Открываем {app} через браузер. Если не получилось, нажмите ещё раз или скопируйте ссылку.', { app: app.name }),
              t('Или скопируйте ссылку и добавьте её в {app} вручную.', { app: app.name }),
            )}
            {twoButtons}
            {qrCode}
            {reissue}
          </div>
        );
      }
      case 'connect':
        return extra(t('Включите VPN'), step.buttons ?? []);
      default:
        return extra(local(step.title), step.buttons);
    }
  };

  return (
    <div className="mn-steps">
      <div role="group" aria-label={t('Устройство')} className={groups.length === 4 ? 'mn-seg four' : groups.length === 3 ? 'mn-seg three' : 'mn-seg'} style={segStyle}>
        {groups.map(([group, label]) => (
          <button key={group} type="button" aria-pressed={picked.group === group} onClick={() => picked.setGroup(group)}>
            {group === 'pc' ? (
              <>
                <span className="mn-long">{label}</span>
                <span className="mn-short">{t('ПК')}</span>
              </>
            ) : (
              label
            )}
          </button>
        ))}
      </div>
      {siblings.length > 1 ? (
        <div role="group" aria-label={t('Система')} className="mn-seg small" style={{ gridTemplateColumns: `repeat(${siblings.length}, minmax(0, 1fr))` }}>
          {siblings.map((platform) => (
            <button key={platform} type="button" aria-pressed={picked.platform === platform} onClick={() => picked.setPlatform(platform)}>
              {PLATFORM_NAME[platform]}
            </button>
          ))}
        </div>
      ) : null}
      {app.steps.map((step, index) => card(step, index + 1))}
    </div>
  );
}
