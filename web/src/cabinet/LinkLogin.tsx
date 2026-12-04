import { useEffect, useState, type FormEvent } from 'react';
import { api, ApiError } from '../lib/api';
import { BrandMark } from '../lib/brand';
import { t } from '../lib/i18n';
import { passwordFits, passwordHint } from '../lib/password';
import type { Site } from '../lib/types';
import { PasswordRule } from './PasswordRule';
import { TelegramWait, useTelegramLink } from './TelegramLink';

type Options = { telegram: boolean; email: boolean; password: boolean };
type Step = 'choose' | 'email' | 'code';

const BASE = '/api/client/auth/code';

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

export function LinkLogin({ site, phone, onDone, onLogout }: { site: Site; phone: boolean; onDone: () => void; onLogout: () => void }) {
  const [options, setOptions] = useState<Options | null>(null);
  const [step, setStep] = useState<Step>('choose');
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
  const [code, setCode] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const hint = passwordHint(password);

  useEffect(() => {
    api<Options>(`${BASE}/link`)
      .then(setOptions)
      .catch((err: unknown) => {
        setOptions({ telegram: false, email: false, password: false });
        setError(failText(err, t('Не удалось узнать, что можно привязать')));
      });
  }, []);

  const finish = async () => {
    setBusy(true);
    setError(null);
    try {
      await api(`${BASE}/finish`, { method: 'POST', body: {} });
      onDone();
    } catch (err) {
      setError(failText(err, t('Вход не завершён, попробуйте ещё раз')));
    } finally {
      setBusy(false);
    }
  };

  const telegram = useTelegramLink(`${BASE}/telegram`, () => void finish(), () => setError(null));

  const sendEmail = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await api(`${BASE}/email`, { method: 'POST', body: { email: email.trim(), password: options?.password ? password : undefined } });
      setCode('');
      setStep('code');
    } catch (err) {
      setError(failText(err, t('Письмо не отправилось')));
    } finally {
      setBusy(false);
    }
  };

  const confirm = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      await api(`${BASE}/email/confirm`, {
        method: 'POST',
        body: { email: email.trim(), code, password: options?.password ? password : undefined },
      });
      setPassword('');
      await finish();
    } catch (err) {
      setError(failText(err, t('Код не подошёл')));
      setBusy(false);
    }
  };

  const back = () => {
    setError(null);
    setStep('choose');
  };

  const nothing = options !== null && !options.telegram && !options.email;

  return (
    <div className="cb-solo" data-part="login">
      <div className="cb-solo-box cb-login">
        <div className="cb-brand" aria-hidden="true">
          <BrandMark name={site.brand_name} logo={site.logo_url} className="cb-mark" />
          <span className="cb-brand-name">{site.brand_name.toUpperCase()}</span>
        </div>
        <h1>{step === 'choose' ? t('Привяжите вход') : t('Привяжите почту')}</h1>
        {step === 'choose' && telegram.wait ? (
          <TelegramWait linking={telegram} phone={phone} />
        ) : step === 'choose' ? (
          <>
            <p>
              {t('Код подошёл. Он нужен только для переезда: привяжите Telegram или почту и дальше входите через них. После привязки код перестанет работать.')}
            </p>
            {telegram.over === 'rejected' ? <p className="cb-login-note">{t('Привязка отменена в боте.')}</p> : null}
            {telegram.over === 'expired' ? <p className="cb-login-note">{t('Время на подтверждение вышло, начните заново.')}</p> : null}
            {nothing ? (
              <p className="cb-login-note">
                {t('Привязать вход сейчас нельзя: на сайте не настроены ни бот, ни письма.')}{' '}
                {site.support_url ? (
                  <a className="cb-accent-link" href={site.support_url}>
                    {t('Напишите в поддержку')}
                  </a>
                ) : (
                  t('Напишите в поддержку')
                )}
                .
              </p>
            ) : null}
            <div className="cb-btns col" aria-busy={options === null ? true : undefined}>
              {options?.telegram ? (
                <button type="button" className="cb-main" onClick={() => void telegram.begin()} disabled={busy || telegram.busy}>
                  {telegram.busy ? t('Готовим привязку…') : t('Привязать {provider}', { provider: 'Telegram' })}
                </button>
              ) : null}
              {options?.email ? (
                <button type="button" className={options.telegram ? 'cb-second' : 'cb-main'} onClick={() => setStep('email')} disabled={busy}>
                  {t('Привязать почту')}
                </button>
              ) : null}
            </div>
          </>
        ) : step === 'email' ? (
          <form className="cb-login-form" onSubmit={sendEmail}>
            <p>{t('Пришлём на почту код. Введите его, и дальше сможете входить по почте.')}</p>
            <label className="cb-field">
              <span>{t('Почта')}</span>
              <input type="email" value={email} onChange={(e) => setEmail(e.target.value)} autoComplete="email" placeholder="you@example.com" autoFocus />
            </label>
            {options?.password ? (
              <>
                <label className="cb-field">
                  <span>{t('Пароль для входа')}</span>
                  <input
                    type="password"
                    value={password}
                    onChange={(e) => setPassword(e.target.value)}
                    autoComplete="new-password"
                    aria-invalid={hint.bad || undefined}
                    aria-describedby="cb-link-password-hint"
                  />
                </label>
                <PasswordRule id="cb-link-password-hint" hint={hint} />
              </>
            ) : null}
            <button type="submit" className="cb-main" disabled={busy || !email.includes('@') || (!!options?.password && !passwordFits(password))}>
              {busy ? t('Отправляем…') : t('Прислать код')}
            </button>
            <button type="button" className="cb-text" onClick={back} disabled={busy}>
              {t('Назад')}
            </button>
          </form>
        ) : (
          <form className="cb-login-form" onSubmit={confirm}>
            <p className="cb-login-note" role="status">
              {t('Код отправлен на {email}. Он действует 15 минут.', { email: email.trim() })}
            </p>
            <label className="cb-field">
              <span>{t('Код из письма')}</span>
              <input
                value={code}
                onChange={(e) => setCode(e.target.value.replace(/\D/g, '').slice(0, 6))}
                inputMode="numeric"
                autoComplete="one-time-code"
                placeholder={t('6 цифр')}
                autoFocus
              />
            </label>
            <button type="submit" className="cb-main" disabled={busy || code.length !== 6}>
              {busy ? t('Проверяем…') : t('Подтвердить')}
            </button>
            <button type="button" className="cb-text" onClick={() => setStep('email')} disabled={busy}>
              {t('Изменить почту')}
            </button>
          </form>
        )}
        {error || telegram.error ? (
          <p className="cb-error" role="alert">
            {error ?? telegram.error}
          </p>
        ) : null}
        <button type="button" className="cb-text" onClick={onLogout} disabled={busy}>
          {t('Выйти')}
        </button>
      </div>
    </div>
  );
}
