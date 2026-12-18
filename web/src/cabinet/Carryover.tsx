import { useState } from 'react';
import { ApiError } from '../lib/api';
import { ShotGrid } from '../lib/CarryShots';
import { cancelRequest, dayBounds, daysLeft, formProblem, leftText, sendRequest, STATUS_TEXT, useCarryover, useShots, type CarryLimits, type CarryRequest, type CarryState } from '../lib/carryover';
import { dateLong } from '../lib/format';
import { t } from '../lib/i18n';
import { Card } from './CabinetApp';
import './carryover.css';

export const CARRY_PAGE = '/cabinet/carryover';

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
      const request = await sendRequest({ service: fields.service, ends_on: fields.endsOn, message: fields.message, files: shots.ids });
      shots.reset();
      onSent(request);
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
    <div className="cb-carry-pair">
      <label className="cb-field">
        {t('Сервис')}
        <input value={fields.service} onChange={(e) => setFields({ ...fields, service: e.target.value })} placeholder={t('Название сервиса')} maxLength={limits.service} disabled={busy} />
      </label>
      <label className="cb-field">
        {t('Подписка действует до')}
        <input type="date" value={fields.endsOn} min={bounds.min} max={bounds.max} onChange={(e) => setFields({ ...fields, endsOn: e.target.value })} disabled={busy} />
        <span className="cb-small cb-muted cb-carry-left">{left !== null && left > 0 ? leftText(left) : ' '}</span>
      </label>
    </div>
  );
}

function Shots({ form, limits, big }: { form: Form; limits: CarryLimits; big?: boolean }) {
  return (
    <div className="cb-field">
      {t('Скриншоты подписки')}
      <span className="cb-small cb-muted cb-carry-hint">{t('На скриншоте должны быть видны сервис и дата окончания')}</span>
      <ShotGrid shots={form.shots} limits={limits} busy={form.busy} prefix="cb" big={big} />
    </div>
  );
}

function MessageField({ form, limits }: { form: Form; limits: CarryLimits }) {
  const { fields, setFields, busy } = form;
  return (
    <label className="cb-field">
      <span>
        {t('Сообщение')} <span className="cb-muted cb-carry-opt">{t('необязательно')}</span>
      </span>
      <textarea rows={3} value={fields.message} onChange={(e) => setFields({ ...fields, message: e.target.value })} maxLength={limits.message} disabled={busy} />
    </label>
  );
}

function ErrorLine({ text }: { text: string | null }) {
  return text ? (
    <p className="cb-error" role="alert">
      {text}
    </p>
  ) : null;
}

function SendButton({ form }: { form: Form }) {
  return (
    <button type="button" className="cb-main" onClick={() => void form.submit()} disabled={form.busy || !form.shots.ready}>
      {form.busy ? t('Отправляем…') : t('Отправить заявку')}
    </button>
  );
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
    <Card label={t('Заявка на перенос')} className="cb-carry-form">
      <ol className="cb-carry-steps">
        <li aria-current={step === 1 ? 'step' : undefined} className={step === 2 ? 'done' : undefined}>
          <span className="cb-carry-num">1</span>
          {t('Сервис и срок')}
        </li>
        <li aria-current={step === 2 ? 'step' : undefined}>
          <span className="cb-carry-num">2</span>
          {t('Подтверждение')}
        </li>
      </ol>
      {step === 1 ? (
        <>
          <ServiceFields form={form} limits={limits} />
          <ErrorLine text={form.error} />
          <div className="cb-btns">
            <button type="button" className="cb-main" onClick={next}>
              {t('Дальше')}
            </button>
          </div>
        </>
      ) : (
        <>
          <div className="cb-carry-recap">
            <span>
              <strong>{form.fields.service.trim()}</strong>
              <span className="cb-muted">
                {' · '}
                {t('до {date}', { date: dateLong(form.fields.endsOn) })}
                {form.left ? ` · ${leftText(form.left)}` : ''}
              </span>
            </span>
            <button type="button" className="cb-accent-link" onClick={() => setStep(1)} disabled={form.busy}>
              {t('Изменить')}
            </button>
          </div>
          <Shots form={form} limits={limits} big />
          <MessageField form={form} limits={limits} />
          <ErrorLine text={form.error} />
          <div className="cb-btns">
            <SendButton form={form} />
            <button type="button" className="cb-second" onClick={() => setStep(1)} disabled={form.busy}>
              {t('Назад')}
            </button>
          </div>
        </>
      )}
    </Card>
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
    <Card label={t('Заявка на перенос')}>
      <div className="cb-row wrap">
        <h2 className="cb-h2">{t('Заявка от {date}', { date: dateLong(request.created_at, true) })}</h2>
        <span className={`cb-status ${status.tone}`}>{t(status.text)}</span>
      </div>
      <dl className="cb-carry-facts">
        <dt>{t('Сервис')}</dt>
        <dd>{request.service}</dd>
        <dt>{t('Действует до')}</dt>
        <dd>
          {dateLong(request.ends_on)}
          {request.status === 'open' && left !== null && left > 0 ? <span className="cb-muted"> · {leftText(left)}</span> : null}
        </dd>
        <dt>{t('Скриншоты')}</dt>
        <dd>{request.files}</dd>
      </dl>
      {request.status === 'open' ? <p className="cb-note">{t('Ответ придёт в бот или на почту и появится здесь.')}</p> : null}
      {request.status === 'approved' && request.days ? <p className="cb-carry-answer ok">{t('Начислено {days} дн. подписки.', { days: request.days })}</p> : null}
      {request.answer && request.status !== 'open' ? <p className="cb-carry-answer">{request.answer}</p> : null}
      <ErrorLine text={error} />
      {request.status === 'open' ? (
        <div className="cb-btns">
          <button type="button" className="cb-second" onClick={() => void cancel()} disabled={busy}>
            {busy ? t('Отзываем…') : t('Отозвать заявку')}
          </button>
        </div>
      ) : null}
    </Card>
  );
}

export function CarryoverPage() {
  const { state, off, error, reload, setState } = useCarryover();
  const request = state?.request ?? null;
  const formOpen = state && state.allowed && (!request || request.status === 'rejected' || request.status === 'cancelled');
  const onSent = (next: CarryState) => setState(next);
  return (
    <div className="cb-carry">
      <div className="cb-pay-head">
        <h1 className="cb-title">{t('Перенос подписки')}</h1>
        <p className="cb-lead muted">{t('Если у вас осталась оплаченная подписка в другом сервисе, перенесём оставшиеся дни к нам. Заявку проверяют вручную.')}</p>
      </div>
      {off ? <p className="cb-note">{t('Перенос подписки сейчас недоступен.')}</p> : null}
      {error ? (
        <Card>
          <p className="cb-error" role="alert">
            {error}
          </p>
          <div className="cb-btns">
            <button type="button" className="cb-second" onClick={() => void reload()}>
              {t('Повторить')}
            </button>
          </div>
        </Card>
      ) : null}
      {!state && !off && !error ? <p className="cb-muted">{t('Загружаем…')}</p> : null}
      {request ? <RequestCard request={request} onChange={onSent} /> : null}
      {state && formOpen ? (
        <>
          {request ? <h2 className="cb-h2">{t('Новая заявка')}</h2> : null}
          <FormSteps limits={state.limits} onSent={onSent} />
        </>
      ) : null}
    </div>
  );
}
