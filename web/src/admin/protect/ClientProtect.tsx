import { useCallback, useEffect, useState } from 'react';
import { Link } from 'react-router';
import { api } from '../../lib/api';
import { dateTime } from '../../lib/format';
import { useSession } from '../session';
import { ANTISHARE, ANTISHARE_PAGE, caseBrief, heldText, mainReason, type ClientShare } from './shareModel';
import { ANTIBOT, exceedState, failText, LIMITS, reasonsText, usageText, type ClientMark, type Exceed, type Page } from './model';
import { protectSections, seesProtect } from './sections';
import './protect.css';
import './antishare.css';

type Props = { clientId: number; phone?: boolean; onChanged?: () => void };

export function ClientProtect({ clientId, phone, onChanged }: Props) {
  const { me, can } = useSession();
  const [mark, setMark] = useState<ClientMark | null>(null);
  const [limited, setLimited] = useState<Exceed[]>([]);
  const [shared, setShared] = useState<ClientShare['cases']>([]);
  const [held, setHeld] = useState<ClientShare['suspended']>([]);
  const [asking, setAsking] = useState<'mark' | number | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const inside = seesProtect(can);
  const writable = inside && can('clients_write');
  const readable = can('clients_read');

  const { antibot, limits } = protectSections(me.modules, readable);
  const { antishare } = protectSections(me.modules, inside);

  const load = useCallback(async () => {
    if (!antibot && !limits && !antishare) {
      setMark(null);
      setLimited([]);
      setShared([]);
      setHeld([]);
      return;
    }
    const [found, page, share] = await Promise.all([
      antibot ? api<ClientMark>(`${ANTIBOT}/marks/${clientId}`).catch(() => null) : null,
      limits ? api<Page<Exceed>>(`${LIMITS}/exceeds?state=current&client=${clientId}&limit=20`).catch(() => null) : null,
      antishare ? api<ClientShare>(`${ANTISHARE}/clients/${clientId}`).catch(() => null) : null,
    ]);
    setMark(found);
    setLimited((page?.items ?? []).filter((e) => exceedState(e).active));
    setShared(share?.cases ?? []);
    setHeld(share?.suspended ?? []);
  }, [clientId, antibot, limits, antishare]);

  useEffect(() => {
    void load();
  }, [load]);

  const act = async (work: () => Promise<unknown>) => {
    setBusy(true);
    setError(null);
    try {
      await work();
      setAsking(null);
      await load();
      onChanged?.();
    } catch (err) {
      setError(failText(err, 'Не получилось'));
    } finally {
      setBusy(false);
    }
  };

  const marked = mark?.marked ? mark : null;
  if (!marked && limited.length === 0 && shared.length === 0 && held.length === 0) {
    return null;
  }
  const box = phone ? 'pc-group' : 'cc-sec cc-box';
  const title = phone ? 'hp-h2' : 'cc-h2';
  const body = phone ? 'hp-card pt-card pt-pitem' : 'pt-card';

  return (
    <>
      {marked ? (
        <section className={box} aria-labelledby="pt-ab-h">
          <h2 id="pt-ab-h" className={title}>
            Антибот
          </h2>
          <div className={body}>
            <span className="pt-card-text">
              Отмечен как подозрительный: {reasonsText(marked.reasons)}.{' '}
              {marked.confirmed_at ? `Прошёл проверку «Я не робот» ${dateTime(marked.confirmed_at).toLowerCase()}.` : ''}
            </span>
            {inside ? (
              <Link to={`/admin/clients/antibot?client=${clientId}`} className="pr-inline-link">
                Журнал антибота
              </Link>
            ) : null}
            {writable ? (
              asking === 'mark' ? (
                <div className="pr-ask">
                  <span>
                    <b>Снять отметку?</b> Пробный период, дни по промокодам, подписки по промо-ссылкам, бонусы пригласившему, бесплатные вращения рулетки и конкурсы станут доступны.
                  </span>
                  <span className="pr-ask-btns">
                    <button type="button" className="b34 on-surface hov" disabled={busy} onClick={() => void act(() => api(`${ANTIBOT}/marks/${clientId}/clear`, { method: 'POST', body: {} }))}>
                      {busy ? 'Снимаем…' : 'Снять отметку'}
                    </button>
                    <button type="button" className="b34 on-surface hov" disabled={busy} onClick={() => setAsking(null)}>
                      Отменить
                    </button>
                  </span>
                </div>
              ) : (
                <button type="button" className="b36 hov pt-pbtn" onClick={() => setAsking('mark')}>
                  Снять отметку
                </button>
              )
            ) : null}
          </div>
        </section>
      ) : null}
      {limited.map((e) => (
        <section key={e.id} className={box} aria-labelledby={`pt-lm-h-${e.id}`}>
          <h2 id={`pt-lm-h-${e.id}`} className={title}>
            Лимит трафика
          </h2>
          <div className={body}>
            <span className="pt-card-text">
              {exceedState(e).text}: {usageText(e)}.
            </span>
            {writable ? (
              asking === e.id ? (
                <div className="pr-ask">
                  <span>
                    <b>Снять ограничение сейчас?</b> Подписка снова заработает, не дожидаясь конца окна.
                  </span>
                  <span className="pr-ask-btns">
                    <button type="button" className="b34 on-surface hov" disabled={busy} onClick={() => void act(() => api(`${LIMITS}/exceeds/${e.id}/lift`, { method: 'POST', body: {} }))}>
                      {busy ? 'Снимаем…' : 'Снять'}
                    </button>
                    <button type="button" className="b34 on-surface hov" disabled={busy} onClick={() => setAsking(null)}>
                      Отменить
                    </button>
                  </span>
                </div>
              ) : (
                <button type="button" className="b36 hov pt-pbtn" onClick={() => setAsking(e.id)}>
                  Снять ограничение
                </button>
              )
            ) : null}
          </div>
        </section>
      ))}
      {held.map((item) => (
        <section key={`off-${item.id}`} className={box} aria-labelledby={`as-off-h-${item.id}`}>
          <h2 id={`as-off-h-${item.id}`} className={title}>
            Анти-шаринг
          </h2>
          <div className={body}>
            <span className="pt-card-text">Панель выключила подписку{item.until ? `, ${heldText(item.until)}` : ''}.</span>
            <Link to={`${ANTISHARE_PAGE}/${item.subscription_id}`} className="pr-inline-link">
              Посмотреть улики
            </Link>
            {writable ? (
              <button
                type="button"
                className="b36 hov pt-pbtn"
                disabled={busy}
                onClick={() => void act(() => api(`${ANTISHARE}/measures/${item.id}/lift`, { method: 'POST', body: {} }))}
              >
                {busy ? 'Возвращаем…' : 'Вернуть доступ'}
              </button>
            ) : null}
          </div>
        </section>
      ))}
      {shared.map((item) => (
        <section key={item.subscription_id} className={box} aria-labelledby={`as-cl-h-${item.subscription_id}`}>
          <div className="as-card-top">
            <h2 id={`as-cl-h-${item.subscription_id}`} className={title}>
              Анти-шаринг
            </h2>
            <b>{item.score}</b>
          </div>
          <div className={body}>
            <span className="pt-card-text">
              {mainReason(item)}. {caseBrief(item)}
            </span>
            <Link to={`${ANTISHARE_PAGE}/${item.subscription_id}`} className={phone ? 'hp-pill press as-open' : 'b36 hov as-open'}>
              <span>Посмотреть улики</span>
            </Link>
          </div>
        </section>
      ))}
      {error ? (
        <p className="err" role="alert">
          {error}
        </p>
      ) : null}
    </>
  );
}
