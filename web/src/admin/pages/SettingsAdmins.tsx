import { useCallback, useEffect, useState } from 'react';
import { Link } from 'react-router';
import { api, ApiError } from '../../lib/api';
import { dateTime } from '../../lib/format';
import type { AdminRole, ModulePages, Permission } from '../../lib/types';
import { ROLE_LABEL, useSession } from '../session';
import { Switch } from '../ui';
import { AdminLinkBlock } from './AdminLink';
import { AccessEditor, ModulePagesGroup } from './AdminAccess';
import {
  NO_ACCESS,
  accessReady,
  accessSummary,
  newAdminBody,
  pageRows,
  pagesSummary,
  staffRights,
  type Access,
  type ModulePage,
  type UtmLinkBrief,
  type UtmSource,
} from './accessModel';
import '../form.css';
import './admins.css';
import { SettingsLayout } from './SettingsLayout';

type AdminItem = {
  id: number;
  email: string;
  role: AdminRole;
  two_factor: boolean;
  disabled: boolean;
  must_change_password: boolean;
  created_at: string;
  last_login_at: string | null;
  last_login_method?: 'password' | 'totp' | null;
  remna_sync: boolean;
  backups: boolean;
  audit_log: boolean;
  bot_management: boolean;
  clients_export: boolean;
  discounts: boolean;
  balance: boolean;
  withdrawals: boolean;
  permissions?: Permission[];
  utm_links?: number[] | null;
  utm_sources?: string[] | null;
  utm_sums?: boolean;
  module_pages?: ModulePages;
};

type Issued = { admin: AdminItem; password: string };

type Ask = { id: number; kind: 'disable' | 'password' | 'totp' };

const ROLES: AdminRole[] = ['owner', 'admin', 'support', 'read_only', 'custom'];

function accessOf(item: AdminItem): Access {
  const utm_sources = item.utm_sources ?? null;
  return {
    permissions: item.permissions ?? [],
    utm_links: utm_sources ? null : (item.utm_links ?? null),
    utm_sources,
    utm_sums: item.utm_sums === true,
    module_pages: item.module_pages ?? {},
  };
}

const ROLE_NOTE: Record<AdminRole, string> = {
  owner: 'всё, включая администраторов',
  admin: 'всё, кроме администраторов; синхронизацию с Remnawave, копии, журнал действий и дополнительных ботов владелец включает отдельно',
  support: 'клиенты и обращения, без удаления клиентов и выдачи им пароля',
  read_only: 'только просмотр клиентов',
  custom: 'только отмеченные разделы; управлять администраторами нельзя',
};

const ASK_TEXT: Record<Ask['kind'], { text: string; confirm: string }> = {
  disable: { text: 'Доступ закроется, все сессии этого администратора завершатся.', confirm: 'Отключить' },
  password: { text: 'Старый пароль перестанет работать, сессии завершатся. Новый временный пароль покажем один раз.', confirm: 'Выдать новый пароль' },
  totp: { text: 'Вход по коду выключится, сессии завершатся. Включить его снова можно в «Безопасности».', confirm: 'Сбросить 2FA' },
};

function failText(err: unknown, fallback: string): string {
  return err instanceof ApiError ? err.message : fallback;
}

function statusLine(item: AdminItem): { text: string; tone: 'bad' | 'warn' | 'muted' } {
  if (item.disabled) {
    return { text: 'Доступ отключён', tone: 'bad' };
  }
  if (item.must_change_password) {
    return { text: item.last_login_at ? 'Ждём смены временного пароля' : 'Входа ещё не было, пароль временный', tone: 'warn' };
  }
  if (!item.last_login_at) {
    return { text: 'Входа ещё не было', tone: 'muted' };
  }
  const how = item.last_login_method ? `, ${LOGIN_METHOD[item.last_login_method]}` : '';
  return { text: `Последний вход: ${dateTime(item.last_login_at)}${how}`, tone: 'muted' };
}

const LOGIN_METHOD: Record<'password' | 'totp', string> = {
  password: 'по паролю',
  totp: 'по паролю и коду',
};

function CopyPassword({ issued, onDone }: { issued: Issued; onDone: () => void }) {
  const [copied, setCopied] = useState(false);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(issued.password);
      setCopied(true);
    } catch {
      setCopied(false);
    }
  };
  return (
    <div className="row adm-issued" role="status">
      <span className="rc">
        <span>
          Временный пароль для <b>{issued.admin.email}</b>
        </span>
        <span className="adm-pass mono">{issued.password}</span>
        <span className="cap">Передайте его лично. При первом входе админка попросит заменить его своим. Пароль показан один раз.</span>
      </span>
      <span className="adm-acts">
        <button type="button" className="b34 hov" onClick={() => void copy()}>
          {copied ? 'Скопировано' : 'Скопировать'}
        </button>
        <button type="button" className="b34 hov" onClick={onDone}>
          Готово
        </button>
      </span>
    </div>
  );
}

export function SettingsAdmins() {
  const { me } = useSession();
  const [items, setItems] = useState<AdminItem[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [ask, setAsk] = useState<Ask | null>(null);
  const [busy, setBusy] = useState<number | 'new' | null>(null);
  const [rowError, setRowError] = useState<{ id: number | 'new'; text: string } | null>(null);
  const [issued, setIssued] = useState<Issued | null>(null);
  const [email, setEmail] = useState('');
  const [role, setRole] = useState<AdminRole>('support');
  const [editing, setEditing] = useState<{ id: number | 'new'; access: Access } | null>(null);
  const [marking, setMarking] = useState<{ id: number; pages: ModulePages } | null>(null);
  const [links, setLinks] = useState<UtmLinkBrief[] | null>(null);
  const [sources, setSources] = useState<UtmSource[] | null>(null);
  const [pages, setPages] = useState<ModulePage[] | null>(null);
  const [newAccess, setNewAccess] = useState<Access>(NO_ACCESS);

  useEffect(() => {
    api<UtmLinkBrief[]>('/api/admin/admins/utm-links')
      .then(setLinks)
      .catch(() => setLinks([]));
    api<UtmSource[]>('/api/admin/admins/utm-sources')
      .then(setSources)
      .catch(() => setSources([]));
    api<ModulePage[]>('/api/admin/admins/module-pages')
      .then(setPages)
      .catch(() => undefined);
  }, []);

  const saveAccess = async (id: number, access: Access) => {
    setBusy(id);
    setRowError(null);
    try {
      put(await api<AdminItem>(`/api/admin/admins/${id}/access`, { method: 'PUT', body: access }));
      setEditing(null);
    } catch (err) {
      setRowError({ id, text: failText(err, 'Доступ не сохранился') });
    } finally {
      setBusy(null);
    }
  };

  const load = useCallback(async () => {
    try {
      setItems(await api<AdminItem[]>('/api/admin/admins'));
      setError(null);
    } catch (err) {
      setError(failText(err, 'Список не загрузился'));
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const put = (next: AdminItem) => setItems((list) => (list ? list.map((item) => (item.id === next.id ? next : item)) : list));

  const act = async (id: number, path: string, body?: unknown): Promise<boolean> => {
    setBusy(id);
    setRowError(null);
    try {
      const result = await api<AdminItem | Issued>(`/api/admin/admins/${id}/${path}`, { method: 'POST', body: body ?? {} });
      if ('password' in result) {
        put(result.admin);
        setIssued(result);
      } else {
        put(result);
      }
      setAsk(null);
      return true;
    } catch (err) {
      setRowError({ id, text: failText(err, 'Не получилось') });
      return false;
    } finally {
      setBusy(null);
    }
  };

  const savePages = async (id: number, module_pages: ModulePages) => {
    if (await act(id, 'module-pages', { module_pages })) {
      setMarking(null);
    }
  };

  const create = async () => {
    if (!email.trim()) {
      return;
    }
    setBusy('new');
    setRowError(null);
    try {
      const result = await api<Issued>('/api/admin/admins', {
        method: 'POST',
        body: newAdminBody(email.trim(), role, newAccess),
      });
      setItems((list) => (list ? [...list, result.admin] : [result.admin]));
      setIssued(result);
      setEmail('');
      setNewAccess(NO_ACCESS);
    } catch (err) {
      setRowError({ id: 'new', text: failText(err, 'Администратор не добавился') });
    } finally {
      setBusy(null);
    }
  };

  const newRights = staffRights(role);

  return (
    <SettingsLayout>
      <AdminLinkBlock />
      <section className="sec" aria-labelledby="adm-h">
        <div className="sec-head">
          <h2 id="adm-h" className="section-title">
            Администраторы
          </h2>
          <span className="muted">Кто входит в админку и что может делать. Свой пароль и вход по коду меняются в «Безопасности».</span>
        </div>
        {error ? (
          <div className="row">
            <span className="err" role="alert">
              {error}
            </span>
          </div>
        ) : null}
        {items === null && !error ? (
          <div className="row">
            <span className="cap">Загружаем…</span>
          </div>
        ) : null}
        {(items ?? []).map((item) => {
          const self = item.id === me.admin.admin_id;
          const status = statusLine(item);
          const open = ask?.id === item.id ? ask : null;
          const marks = item.module_pages ?? {};
          const rights = editing?.id === item.id ? null : staffRights(item.role, item.discounts, item.balance, item.withdrawals);
          const mark = marking?.id === item.id && !item.disabled ? marking : null;
          return (
            <div key={item.id} className="adm-item">
              <div className="row adm-row">
                <span className="adm-who">
                  <span className="adm-email" title={item.email}>
                    {item.email}
                    {self ? <span className="muted"> · вы</span> : null}
                  </span>
                  <span className={`adm-status ${status.tone}`}>
                    {status.text}
                    {item.two_factor ? <span className="muted"> · вход по коду включён</span> : null}
                  </span>
                </span>
                <label className="adm-role">
                  <span className="sr-only">Роль {item.email}</span>
                  <select
                    className="field"
                    value={editing?.id === item.id ? 'custom' : item.role}
                    disabled={self || busy !== null}
                    onChange={(e) => {
                      const next = e.target.value as AdminRole;
                      setMarking(null);
                      if (next === 'custom') {
                        setEditing({ id: item.id, access: item.role === 'custom' ? accessOf(item) : { ...NO_ACCESS, module_pages: marks } });
                        return;
                      }
                      setEditing(null);
                      void act(item.id, 'role', { role: next });
                    }}
                  >
                    {ROLES.map((r) => (
                      <option key={r} value={r}>
                        {ROLE_LABEL[r]}
                      </option>
                    ))}
                  </select>
                </label>
                <span className="adm-acts">
                  {self ? (
                    <Link to="/admin/security" className="b34 hov">
                      Безопасность
                    </Link>
                  ) : item.disabled ? (
                    <button type="button" className="b34 hov" disabled={busy !== null} onClick={() => void act(item.id, 'enable')}>
                      Включить доступ
                    </button>
                  ) : (
                    <>
                      <button
                        type="button"
                        className="b34 hov"
                        aria-expanded={open?.kind === 'password'}
                        disabled={busy !== null}
                        onClick={() => setAsk(open?.kind === 'password' ? null : { id: item.id, kind: 'password' })}
                      >
                        Новый пароль
                      </button>
                      {item.two_factor ? (
                        <button
                          type="button"
                          className="b34 hov"
                          aria-expanded={open?.kind === 'totp'}
                          disabled={busy !== null}
                          onClick={() => setAsk(open?.kind === 'totp' ? null : { id: item.id, kind: 'totp' })}
                        >
                          Сбросить 2FA
                        </button>
                      ) : null}
                      <button
                        type="button"
                        className="b34 bad hov"
                        aria-expanded={open?.kind === 'disable'}
                        disabled={busy !== null}
                        onClick={() => setAsk(open?.kind === 'disable' ? null : { id: item.id, kind: 'disable' })}
                      >
                        Отключить
                      </button>
                    </>
                  )}
                </span>
              </div>
              {item.role === 'custom' && editing?.id !== item.id ? (
                <div className="row adm-grant">
                  <span className="cap acc-line">Доступ: {accessSummary(accessOf(item), pages)}</span>
                  {!self && !item.disabled ? (
                    <button type="button" className="b34 hov" disabled={busy !== null} onClick={() => setEditing({ id: item.id, access: accessOf(item) })}>
                      Изменить доступ
                    </button>
                  ) : null}
                </div>
              ) : null}
              {editing?.id === item.id ? (
                <div className="row acc-row">
                  <span className="rc">
                    <AccessEditor
                      value={editing.access}
                      onChange={(access) => setEditing({ id: item.id, access })}
                      links={links}
                      sources={sources}
                      pages={pages}
                      disabled={busy !== null}
                      idPrefix={`adm-${item.id}`}
                    />
                    <span className="acc-acts">
                      <button
                        type="button"
                        className="btn-main btn"
                        disabled={busy !== null || !accessReady(editing.access)}
                        onClick={() => void saveAccess(item.id, editing.access)}
                      >
                        {busy === item.id ? 'Сохраняем…' : 'Сохранить доступ'}
                      </button>
                      <button type="button" className="btn-line hov" disabled={busy !== null} onClick={() => setEditing(null)}>
                        Отменить
                      </button>
                    </span>
                  </span>
                </div>
              ) : null}
              {rights && !mark && pageRows(marks, pages, rights).length ? (
                <div className="row adm-grant">
                  <span className="cap acc-line">Страницы модулей: {pagesSummary(marks, pages)}</span>
                  {!self && !item.disabled ? (
                    <button
                      type="button"
                      className="b34 hov"
                      aria-label={`Изменить страницы модулей для ${item.email}`}
                      disabled={busy !== null}
                      onClick={() => setMarking({ id: item.id, pages: marks })}
                    >
                      Изменить
                    </button>
                  ) : null}
                </div>
              ) : null}
              {rights && mark ? (
                <div className="row acc-row">
                  <span className="rc">
                    <div className="acc" role="group" aria-label={`Страницы модулей для ${item.email}`}>
                      <ModulePagesGroup
                        value={mark.pages}
                        onChange={(next) => setMarking({ id: item.id, pages: next })}
                        pages={pages}
                        rights={rights}
                        disabled={busy !== null}
                      />
                    </div>
                    <span className="acc-acts">
                      <button type="button" className="btn-main btn" disabled={busy !== null} onClick={() => void savePages(item.id, mark.pages)}>
                        {busy === item.id ? 'Сохраняем…' : 'Сохранить'}
                      </button>
                      <button type="button" className="btn-line hov" disabled={busy !== null} onClick={() => setMarking(null)}>
                        Отменить
                      </button>
                    </span>
                  </span>
                </div>
              ) : null}
              {item.role === 'support' && !self && !item.disabled ? (
                <div className="row adm-grant">
                  <span className="cap">Личные скидки: выдавать и отзывать их в карточке клиента. Платежи и суммы при этом не открываются</span>
                  <Switch
                    on={item.discounts}
                    onToggle={() => void act(item.id, 'discounts', { on: !item.discounts })}
                    label={`Личные скидки для ${item.email}`}
                    disabled={busy !== null}
                  />
                </div>
              ) : null}
              {item.role === 'support' && !self && !item.disabled ? (
                <div className="row adm-grant">
                  <span className="cap">Изменение баланса: пополнять и списывать основной и реферальный баланс в карточке клиента. Платежи и суммы при этом не открываются</span>
                  <Switch
                    on={item.balance}
                    onToggle={() => void act(item.id, 'balance', { on: !item.balance })}
                    label={`Изменение баланса для ${item.email}`}
                    disabled={busy !== null}
                  />
                </div>
              ) : null}
              {item.role === 'support' && !self && !item.disabled ? (
                <div className="row adm-grant">
                  <span className="cap">Заявки на вывод: подтверждать и отклонять вывод реферальных денег. Платежи и другие суммы при этом не открываются</span>
                  <Switch
                    on={item.withdrawals}
                    onToggle={() => void act(item.id, 'withdrawals', { on: !item.withdrawals })}
                    label={`Заявки на вывод для ${item.email}`}
                    disabled={busy !== null}
                  />
                </div>
              ) : null}
              {item.role === 'admin' && !self && !item.disabled ? (
                <div className="row adm-grant">
                  <span className="cap">Синхронизация с Remnawave: перенос клиентов и подписок в Remnawave и обратно</span>
                  <Switch
                    on={item.remna_sync}
                    onToggle={() => void act(item.id, 'remna-sync', { on: !item.remna_sync })}
                    label={`Синхронизация с Remnawave для ${item.email}`}
                    disabled={busy !== null}
                  />
                </div>
              ) : null}
              {item.role === 'admin' && !self && !item.disabled ? (
                <div className="row adm-grant">
                  <span className="cap">
                    Резервные копии: делать, скачивать и восстанавливать базу из копии. В копии есть ключ ко всем секретам панели: токенам, ключам
                    платёжек и паролям, поэтому давайте это право только тем, кому доверяете как себе
                  </span>
                  <Switch
                    on={item.backups}
                    onToggle={() => void act(item.id, 'backups', { on: !item.backups })}
                    label={`Резервные копии для ${item.email}`}
                    disabled={busy !== null}
                  />
                </div>
              ) : null}
              {item.role === 'admin' && !self && !item.disabled ? (
                <div className="row adm-grant">
                  <span className="cap">Журнал действий: кто, что и когда менял в панели</span>
                  <Switch
                    on={item.audit_log}
                    onToggle={() => void act(item.id, 'audit-log', { on: !item.audit_log })}
                    label={`Журнал действий для ${item.email}`}
                    disabled={busy !== null}
                  />
                </div>
              ) : null}
              {item.role === 'admin' && !self && !item.disabled ? (
                <div className="row adm-grant">
                  <span className="cap">Дополнительные боты: добавлять ботов по токену, включать, выключать и удалять их</span>
                  <Switch
                    on={item.bot_management}
                    onToggle={() => void act(item.id, 'bot-management', { on: !item.bot_management })}
                    label={`Дополнительные боты для ${item.email}`}
                    disabled={busy !== null}
                  />
                </div>
              ) : null}
              {item.role === 'admin' && !self && !item.disabled ? (
                <div className="row adm-grant">
                  <span className="cap">Клиенты: выгрузка — скачивать список клиентов в CSV и JSON. Каждая выгрузка попадает в журнал действий</span>
                  <Switch
                    on={item.clients_export}
                    onToggle={() => void act(item.id, 'clients-export', { on: !item.clients_export })}
                    label={`Выгрузка клиентов для ${item.email}`}
                    disabled={busy !== null}
                  />
                </div>
              ) : null}
              {open ? (
                <div className="row adm-ask">
                  <span className="cap">{ASK_TEXT[open.kind].text}</span>
                  <span className="adm-acts">
                    <button
                      type="button"
                      className={open.kind === 'disable' ? 'btn-bad' : 'btn-main btn'}
                      disabled={busy !== null}
                      onClick={() => void act(item.id, open.kind === 'disable' ? 'disable' : open.kind === 'password' ? 'password' : '2fa/reset')}
                    >
                      {busy === item.id ? 'Выполняем…' : ASK_TEXT[open.kind].confirm}
                    </button>
                    <button type="button" className="btn-line hov" disabled={busy !== null} onClick={() => setAsk(null)}>
                      Отменить
                    </button>
                  </span>
                </div>
              ) : null}
              {rowError?.id === item.id ? (
                <div className="row">
                  <span className="err" role="alert">
                    {rowError.text}
                  </span>
                </div>
              ) : null}
              {issued?.admin.id === item.id ? <CopyPassword issued={issued} onDone={() => setIssued(null)} /> : null}
            </div>
          );
        })}
        <form
          className="row adm-new"
          onSubmit={(e) => {
            e.preventDefault();
            void create();
          }}
        >
          <span className="rc">
            <span className="adm-new-fields">
              <input
                className="field"
                type="email"
                placeholder="Почта нового администратора"
                aria-label="Почта нового администратора"
                value={email}
                maxLength={254}
                onChange={(e) => setEmail(e.target.value)}
                disabled={busy !== null}
              />
              <select className="field adm-new-role" aria-label="Роль нового администратора" value={role} onChange={(e) => setRole(e.target.value as AdminRole)} disabled={busy !== null}>
                {ROLES.map((r) => (
                  <option key={r} value={r}>
                    {ROLE_LABEL[r]}
                  </option>
                ))}
              </select>
              <button type="submit" className="btn-main btn" disabled={busy !== null || !email.trim() || (role === 'custom' && !accessReady(newAccess))}>
                {busy === 'new' ? 'Добавляем…' : 'Добавить'}
              </button>
            </span>
            <span className="cap">
              {ROLE_LABEL[role]}: {ROLE_NOTE[role]}. Пароль придумает система и покажет один раз.
            </span>
            {role === 'custom' ? (
              <AccessEditor value={newAccess} onChange={setNewAccess} links={links} sources={sources} pages={pages} disabled={busy !== null} idPrefix="adm-new" />
            ) : null}
            {newRights && pages?.length ? (
              <div className="acc" role="group" aria-label="Страницы модулей для нового администратора">
                <ModulePagesGroup
                  value={newAccess.module_pages}
                  onChange={(module_pages) => setNewAccess({ ...newAccess, module_pages })}
                  pages={pages}
                  rights={newRights}
                  disabled={busy !== null}
                />
              </div>
            ) : null}
            {rowError?.id === 'new' ? (
              <span className="err" role="alert">
                {rowError.text}
              </span>
            ) : null}
          </span>
        </form>
      </section>
    </SettingsLayout>
  );
}
