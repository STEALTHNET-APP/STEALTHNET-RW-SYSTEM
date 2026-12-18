import { useState } from 'react';
import { Link } from 'react-router';
import { ApiError } from '../lib/api';
import { cancelRequest, dayBounds, daysLeft, formProblem, leftText, sendRequest, STATUS_TEXT, useCarryover, useShots, type CarryLimits, type CarryRequest, type CarryState } from '../lib/carryover';
import { ShotGrid } from '../lib/CarryShots';
import { dateLong } from '../lib/format';
import { t } from '../lib/i18n';
import { BackHead } from './MiniApp';
import './carryover.css';

export const CARRY_PATH = '/app/carryover';

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

type Fields = { service: string; endsOn: string; message: string };

function useForm(limits: CarryLimits, onSent: (state: CarryState) => void) {
  const [fields, setFields] = useState<Fields>({ service: '', endsOn: '', message: '' });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const shots = useShots(limits);
  const submit = async () => {
    if (busy) {
      return;
    }
    const problem = formProblem(fields.service, fields.endsOn, shots.ids.length, limits);
    if (problem) {
      setError(problem);
      return;
    }
    if (!shots.ready) {
      setError(t('Дождитесь, пока загрузятся скриншоты'));
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const next = await sendRequest({ service: fields.service, ends_on: fields.endsOn, message: fields.message, files: shots.ids });
      shots.reset();
      onSent(next);
    } catch (err) {
      setError(failText(err, t('Заявка не отправилась')));
    } finally {
      setBusy(false);
    }
  };
  const left = fields.endsOn ? daysLeft(fields.endsOn) : null;
  return { fields, setFields, busy, error, setError, shots, submit, left };
}

type Form = ReturnType<typeof useForm>;

function ServiceFields({ form, limits }: { form: Form; limits: CarryLimits }) {
  const { fields, setFields, busy, left } = form;
  const bounds = dayBounds(limits);
  return (
    <>
      <label className="mn-field">
        <span className="mn-carry-label">{t('Сервис')}</span>
        <input value={fields.service} onChange={(e) => setFields({ ...fields, service: e.target.value })} placeholder={t('Название сервиса')} maxLength={limits.service} disabled={busy} />
      </label>
      <label className="mn-field">
        <span className="mn-carry-label">{t('Подписка действует до')}</span>
        <input type="date" value={fields.endsOn} min={bounds.min} max={bounds.max} onChange={(e) => setFields({ ...fields, endsOn: e.target.value })} disabled={busy} />
        {left !== null && left > 0 ? <span className="mn-muted small">{leftText(left)}</span> : null}
      </label>
    </>
  );
}

function MessageField({ form, limits }: { form: Form; limits: CarryLimits }) {
  const { fields, setFields, busy } = form;
  return (
    <label className="mn-field">
      <span className="mn-carry-label">{t('Сообщение')}</span>
      <textarea rows={3} value={fields.message} onChange={(e) => setFields({ ...fields, message: e.target.value })} placeholder={t('Необязательно')} maxLength={limits.message} disabled={busy} />
    </label>
  );
}

function ErrorLine({ text }: { text: string | null }) {
  return text ? (
    <p className="mn-error" role="alert">
      {text}
    </p>
  ) : null;
}

function FormSteps({ limits, onSent }: { limits: CarryLimits; onSent: (state: CarryState) => void }) {
  const form = useForm(limits, onSent);
  const [step, setStep] = useState<1 | 2>(1);
  const next = () => {
    const problem = formProblem(form.fields.service, form.fields.endsOn, 1, limits);
    if (problem) {
      form.setError(problem);
      return;
    }
    form.setError(null);
    setStep(2);
  };
  return (
    <>
      <div className="mn-carry-progress" aria-label={t('Шаг {n} из 2', { n: step })}>
        <span className="mn-carry-step-name">{step === 1 ? t('Шаг 1 из 2 · Сервис и срок') : t('Шаг 2 из 2 · Подтверждение')}</span>
        <span className="mn-carry-bar">
          <span style={{ width: step === 1 ? '50%' : '100%' }} />
        </span>
      </div>
      {step === 1 ? (
        <>
          <div className="mn-card mn-pad mn-carry-form">
            <ServiceFields form={form} limits={limits} />
          </div>
          <p className="mn-notes">{t('Перенесём оставшиеся дни к нам. Заявку проверяют вручную.')}</p>
          <ErrorLine text={form.error} />
          <button type="button" className="mn-main mn-paybtn press" onClick={next}>
            {t('Дальше')}
          </button>
        </>
      ) : (
        <>
          <div className="mn-card mn-pad mn-carry-form">
            <div className="mn-carry-recap">
              <strong>{form.fields.service.trim()}</strong>
              <span className="mn-muted small">
                {t('до {date}', { date: dateLong(form.fields.endsOn) })}
                {form.left ? ` · ${leftText(form.left)}` : ''}
              </span>
              <button type="button" className="mn-link press" onClick={() => setStep(1)} disabled={form.busy}>
                {t('Изменить')}
              </button>
            </div>
            <div className="mn-field">
              <span className="mn-carry-label">{t('Скриншоты подписки')}</span>
              <span className="mn-muted small">{t('На скриншоте должны быть видны сервис и дата окончания')}</span>
              <ShotGrid shots={form.shots} limits={limits} busy={form.busy} prefix="mn" big />
            </div>
            <MessageField form={form} limits={limits} />
          </div>
          <ErrorLine text={form.error} />
          <button type="button" className="mn-main mn-paybtn press" onClick={() => void form.submit()} disabled={form.busy || !form.shots.ready}>
            {form.busy ? t('Отправляем…') : t('Отправить заявку')}
          </button>
        </>
      )}
    </>
  );
}

function RequestCard({ request, onChange }: { request: CarryRequest; onChange: (state: CarryState) => void }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const status = STATUS_TEXT[request.status];
  const left = daysLeft(request.ends_on);
  const cancel = async () => {
    setBusy(true);
    setError(null);
    try {
      onChange(await cancelRequest(request.id));
    } catch (err) {
      setError(failText(err, t('Не получилось отозвать заявку')));
    } finally {
      setBusy(false);
    }
  };
  return (
    <section className="mn-card mn-pad mn-carry-req" aria-label={t('Заявка на перенос')}>
      <div className="mn-carry-req-top">
        <strong>{t('Заявка от {date}', { date: dateLong(request.created_at, true) })}</strong>
        <span className={`mn-tone ${status.tone}`}>{t(status.text)}</span>
      </div>
      <dl className="mn-carry-facts">
        <dt>{t('Сервис')}</dt>
        <dd>{request.service}</dd>
        <dt>{t('Действует до')}</dt>
        <dd>
          {dateLong(request.ends_on)}
          {request.status === 'open' && left !== null && left > 0 ? <span className="mn-muted"> · {leftText(left)}</span> : null}
        </dd>
        <dt>{t('Скриншоты')}</dt>
        <dd className="num">{request.files}</dd>
      </dl>
      {request.status === 'open' ? <p className="mn-muted small">{t('Ответ придёт в бот или на почту и появится здесь.')}</p> : null}
      {request.status === 'approved' && request.days ? <p className="mn-carry-answer ok">{t('Начислено {days} дн. подписки.', { days: request.days })}</p> : null}
      {request.answer && request.status !== 'open' ? <p className="mn-carry-answer">{request.answer}</p> : null}
      <ErrorLine text={error} />
      {request.status === 'open' ? (
        <button type="button" className="mn-btn2 press" onClick={() => void cancel()} disabled={busy}>
          {busy ? t('Отзываем…') : t('Отозвать заявку')}
        </button>
      ) : null}
    </section>
  );
}

export function MiniCarryover() {
  const { state, off, error, reload, setState } = useCarryover();
  const request = state?.request ?? null;
  const formOpen = state && state.allowed && (!request || request.status === 'rejected' || request.status === 'cancelled');
  const onSent = (next: CarryState) => setState(next);
  return (
    <main className="mn-page carry">
      <BackHead title={t('Перенос подписки')} to="/app/profile" />
      {off ? (
        <div className="mn-card mn-pad">
          <p className="mn-muted">{t('Перенос подписки сейчас недоступен.')}</p>
          <Link to="/app/profile" className="mn-btn2 press mn-btn-link">
            {t('В профиль')}
          </Link>
        </div>
      ) : null}
      {error ? (
        <div className="mn-card mn-pad">
          <span className="mn-error" role="alert">
            {error}
          </span>
          <button type="button" className="mn-btn2 press" onClick={() => void reload()}>
            {t('Повторить')}
          </button>
        </div>
      ) : null}
      {!state && !off && !error ? <p className="mn-muted">{t('Загружаем…')}</p> : null}
      {request ? <RequestCard request={request} onChange={onSent} /> : null}
      {state && formOpen ? (
        <>
          {request ? <h2 className="mn-tk-h">{t('Новая заявка')}</h2> : null}
          <FormSteps limits={state.limits} onSent={onSent} />
        </>
      ) : null}
    </main>
  );
}
